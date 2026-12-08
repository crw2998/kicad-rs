/**
 * kicad-rs browser board viewer (M3). Minimal-dependency, no framework: an
 * ES-module TS shell over the existing worker RPC (`web/src`). The engine + the
 * render pipeline run in the worker (wasm); this file only forwards gestures and
 * paints RGBA frames onto a 2D canvas. All viewport math lives in Rust
 * (`kicad-wasm::view`); JS sends pixel deltas and reads back frames.
 *
 * Renderer seam: a `renderer=webgl|raster` flag (query param + toolbar select)
 * selects the render path. webgl (`kicad-gal-glow` on a worker-owned
 * `OffscreenCanvas`) is the default. The raster path is the M1/M2-proven CPU
 * pipeline, byte-identical to native `pcbui render`; it is used when asked for
 * (`?renderer=raster`), and as the fallback only when WebGL2 is not available
 * — the worker probes that at boot, and a backend that still fails to come up
 * falls back at render time (see harness README).
 */

import { KicadClient } from "../src/client.js";
import { SchView, type SchChanged } from "./sch_view.js";
import { attachNavigation } from "./gestures.js";
import type { LayerInfo, RenderFrame, ScenarioInputs } from "../pkg/kicad_wasm";

type Renderer = "raster" | "webgl";

const qs = new URLSearchParams(location.search);
let renderer: Renderer = qs.get("renderer") === "raster" ? "raster" : "webgl";

const client = new KicadClient(new URL("../src/worker.js", import.meta.url));

const el = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const canvas = el<HTMLCanvasElement>("canvas");
const ctx2d = canvas.getContext("2d", { alpha: false })!;
const wrap = el<HTMLDivElement>("canvas-wrap");
const statusEl = el<HTMLSpanElement>("status");
const layersEl = el<HTMLDivElement>("layers");
const emptyEl = el<HTMLDivElement>("empty");
const rendererSel = el<HTMLSelectElement>("renderer");
const themeSel = el<HTMLSelectElement>("theme");

let boardHandle: number | null = null;
let viewerHandle: number | null = null;
let activeLayer = 0;

function setStatus(s: string): void {
  statusEl.textContent = s;
}

// ---- render scheduling ------------------------------------------------------
//
// One render in flight at a time. Gestures never wait on the worker: each pan /
// zoom is folded into a pending screen-space similarity `p' = s·p + t`, shown
// immediately as a CSS transform of the last frame, and sent to the Rust
// viewport as (at most) one zoomAt + one pan right before the next render. When
// that frame lands the preview drops back to whatever is still pending, so a
// slow frame never makes the view lag behind the fingers.

interface Sim {
  s: number;
  tx: number;
  ty: number;
}
const IDENTITY: Sim = { s: 1, tx: 0, ty: 0 };
const isIdentity = (a: Sim) => a.s === 1 && a.tx === 0 && a.ty === 0;
/** `a` applied after `b`. */
const compose = (a: Sim, b: Sim): Sim => ({ s: a.s * b.s, tx: a.s * b.tx + a.tx, ty: a.s * b.ty + a.ty });

let pendingView: Sim = IDENTITY; // gestured, not yet sent to the worker
let sentView: Sim = IDENTITY; // sent, not yet reflected in a painted frame
let renderQueued = false;
let pumping = false;

function updatePreview(): void {
  const t = compose(pendingView, sentView);
  canvas.style.transform = isIdentity(t) ? "" : `matrix(${t.s}, 0, 0, ${t.s}, ${t.tx}, ${t.ty})`;
}

function resetPreview(): void {
  pendingView = IDENTITY;
  sentView = IDENTITY;
  updatePreview();
}

function gesturePan(dx: number, dy: number): void {
  if (viewerHandle === null || (dx === 0 && dy === 0)) return;
  pendingView = compose({ s: 1, tx: dx, ty: dy }, pendingView);
  updatePreview();
  void pump();
}

function gestureZoomAt(factor: number, px: number, py: number): void {
  if (viewerHandle === null || !(factor > 0) || factor === 1) return;
  pendingView = compose({ s: factor, tx: px * (1 - factor), ty: py * (1 - factor) }, pendingView);
  updatePreview();
  void pump();
}

async function scheduleRender(): Promise<void> {
  renderQueued = true;
  await pump();
}

async function pump(): Promise<void> {
  if (pumping) return;
  pumping = true;
  try {
    while (viewerHandle !== null && (renderQueued || !isIdentity(pendingView))) {
      const vh = viewerHandle;
      const op = pendingView;
      if (!isIdentity(op)) {
        pendingView = IDENTITY;
        sentView = compose(op, sentView);
        // s·p + t  ==  zoom by s about pixel (0,0), then pan by t.
        if (op.s !== 1) await client.call("viewerZoomAt", [vh, op.s, 0, 0]);
        if (op.tx !== 0 || op.ty !== 0) await client.call("viewerPan", [vh, op.tx, op.ty]);
      }
      renderQueued = false;
      const frame = await renderFrame(vh);
      sentView = IDENTITY;
      paint(frame);
      updatePreview();
    }
  } catch (e) {
    sentView = IDENTITY;
    updatePreview();
    setStatus(`render error: ${e instanceof Error ? e.message : e}`);
  } finally {
    pumping = false;
  }
}

/** Push the selected backend to the worker's viewer (rebuilds the scene). On
 * webgl-context failure the worker throws at render time; we fall back then. */
async function applyRenderer(vh: number): Promise<void> {
  await client.call("viewerSetRenderer", [vh, renderer]);
}

/** Render one frame through the active renderer path. If the webgl backend
 * fails after all (GL context / shader compile — what the boot-time WebGL2
 * probe cannot foresee), fall back to raster and retry once. */
async function renderFrame(vh: number): Promise<RenderFrame> {
  try {
    return await client.call<RenderFrame>("viewerRender", [vh]);
  } catch (e) {
    if (renderer === "webgl") {
      renderer = "raster";
      rendererSel.value = "raster";
      setStatus(`webgl backend failed (${e instanceof Error ? e.message : e}) — using raster`);
      await client.call("viewerSetRenderer", [vh, "raster"]);
      return client.call<RenderFrame>("viewerRender", [vh]);
    }
    throw e;
  }
}

function paint(frame: RenderFrame): void {
  const { width, height, rgba } = frame;
  if (canvas.width !== width || canvas.height !== height) {
    canvas.width = width;
    canvas.height = height;
  }
  const img = new ImageData(new Uint8ClampedArray(rgba), width, height);
  ctx2d.putImageData(img, 0, 0);
}

function canvasSize(): [number, number] {
  const w = Math.max(1, Math.floor(wrap.clientWidth));
  const h = Math.max(1, Math.floor(wrap.clientHeight));
  return [w, h];
}

async function openBoardBytes(bytes: Uint8Array, name: string): Promise<void> {
  setStatus(`opening ${name}…`);
  const text = new TextDecoder().decode(bytes);
  const t0 = performance.now();
  // Close any prior viewer/board.
  if (viewerHandle !== null) {
    await client.call("closeViewer", [viewerHandle]).catch(() => {});
    viewerHandle = null;
  }
  resetPreview();
  boardHandle = await client.call<number>("parseBoardString", [text, name]);
  const [w, h] = canvasSize();
  viewerHandle = await client.call<number>("createViewer", [boardHandle, w, h]);
  await applyRenderer(viewerHandle);
  await scheduleRender();
  const dt = Math.round(performance.now() - t0);
  emptyEl.style.display = "none";
  await refreshLayers();
  setStatus(`${name} — first render ${dt} ms (${renderer})`);
}

async function refreshLayers(): Promise<void> {
  if (viewerHandle === null) return;
  const layers = await client.call<LayerInfo[]>("viewerLayers", [viewerHandle]);
  layersEl.textContent = "";
  for (const l of layers) {
    const row = document.createElement("div");
    row.className = "layer-row" + (l.id === activeLayer ? " active" : "");
    const cb = document.createElement("input");
    cb.type = "checkbox";
    cb.checked = l.visible;
    cb.addEventListener("change", async () => {
      await client.call("viewerSetLayerVisible", [viewerHandle, l.id, cb.checked]);
      void scheduleRender();
    });
    const name = document.createElement("span");
    name.className = "name";
    name.textContent = l.name;
    name.title = `${l.name} (id ${l.id}) — click to set active`;
    name.addEventListener("click", async () => {
      activeLayer = l.id;
      await client.call("viewerSetActiveLayer", [viewerHandle, l.id]);
      await refreshLayers();
      void scheduleRender();
    });
    row.append(cb, name);
    layersEl.append(row);
  }
}

// ---- gestures: trackpad/wheel navigation + drag-pan ----------------------

attachNavigation(wrap, { pan: gesturePan, zoomAt: gestureZoomAt });

let panning = false;
let lastX = 0;
let lastY = 0;

wrap.addEventListener("pointerdown", (e: PointerEvent) => {
  if (viewerHandle === null) return;
  panning = true;
  lastX = e.clientX;
  lastY = e.clientY;
  wrap.setPointerCapture(e.pointerId);
  wrap.classList.add("panning");
});

wrap.addEventListener("pointermove", (e: PointerEvent) => {
  if (!panning) return;
  gesturePan(e.clientX - lastX, e.clientY - lastY);
  lastX = e.clientX;
  lastY = e.clientY;
});

function endPan(e: PointerEvent): void {
  if (!panning) return;
  panning = false;
  wrap.releasePointerCapture(e.pointerId);
  wrap.classList.remove("panning");
}
wrap.addEventListener("pointerup", endPan);
wrap.addEventListener("pointercancel", endPan);

// ---- toolbar ----

el<HTMLInputElement>("file").addEventListener("change", async (e) => {
  const input = e.target as HTMLInputElement;
  const file = input.files?.[0];
  if (!file) return;
  const bytes = new Uint8Array(await file.arrayBuffer());
  await openBoardBytes(bytes, file.name);
});

el<HTMLButtonElement>("fit").addEventListener("click", async () => {
  if (project?.isSchematicShown()) {
    schView.fit();
    return;
  }
  if (viewerHandle === null) return;
  pendingView = IDENTITY;
  await client.call("viewerFit", [viewerHandle]);
  void scheduleRender();
});

themeSel.addEventListener("change", async () => {
  if (viewerHandle === null) return;
  await client.call("viewerSetTheme", [viewerHandle, themeSel.value, null]);
  void scheduleRender();
});

rendererSel.value = renderer;
rendererSel.addEventListener("change", async () => {
  renderer = rendererSel.value === "webgl" ? "webgl" : "raster";
  if (viewerHandle !== null) await applyRenderer(viewerHandle);
  void scheduleRender();
});

// Resize: keep the render surface matched to the canvas element.
let resizeTimer: ReturnType<typeof setTimeout> | undefined;
new ResizeObserver(() => {
  clearTimeout(resizeTimer);
  resizeTimer = setTimeout(async () => {
    if (viewerHandle === null) return;
    const [w, h] = canvasSize();
    await client.call("viewerSetCanvasSize", [viewerHandle, w, h]);
    void scheduleRender();
  }, 120);
}).observe(wrap);

// ---- boot + harness hooks --------------------------------------------------

const ready = (async () => {
  const info = await client.ready;
  let status = `ready — storage: ${info.storage}`;
  if (!info.webgl2) {
    // No WebGL2 in the worker: raster is the only path that can render here.
    const webglOpt = rendererSel.querySelector<HTMLOptionElement>('option[value="webgl"]');
    if (webglOpt) {
      webglOpt.disabled = true;
      webglOpt.textContent = "webgl (unavailable)";
    }
    if (renderer === "webgl") {
      renderer = "raster";
      rendererSel.value = "raster";
      status += " — WebGL2 not available, using raster (CPU)";
    }
  }
  setStatus(status);
})();

/** Base64 of a byte buffer (chunked to avoid arg-length limits). */
function toB64(u8: Uint8Array): string {
  let s = "";
  const chunk = 0x8000;
  for (let i = 0; i < u8.length; i += chunk) {
    s += String.fromCharCode.apply(null, Array.from(u8.subarray(i, i + chunk)));
  }
  return btoa(s);
}

/**
 * Test surface for the Playwright harness. Byte-exact + codec-free: `render`
 * returns the raw RGBA (base64) straight from the wasm frame — no canvas
 * screenshot, no PNG re-encode.
 */
const harness = {
  ready,
  renderer: () => renderer,
  storage: () => client.storage,
  async openBoard(bytes: Uint8Array, name: string): Promise<number> {
    const text = new TextDecoder().decode(bytes);
    boardHandle = await client.call<number>("parseBoardString", [text, name]);
    return boardHandle;
  },
  async createViewer(handle: number, w: number, h: number): Promise<number> {
    viewerHandle = await client.call<number>("createViewer", [handle, w, h]);
    return viewerHandle;
  },
  async setRenderer(vh: number, r: "raster" | "webgl"): Promise<void> {
    await client.call("viewerSetRenderer", [vh, r]);
  },
  async rendererOf(vh: number): Promise<string> {
    return client.call<string>("viewerRenderer", [vh]);
  },
  async applyScenario(vh: number, inputs: ScenarioInputs): Promise<void> {
    await client.call("viewerApplyScenario", [vh, inputs]);
  },
  async setCanvasSize(vh: number, w: number, h: number): Promise<void> {
    await client.call("viewerSetCanvasSize", [vh, w, h]);
  },
  async render(vh: number): Promise<{ width: number; height: number; b64: string }> {
    const f = await client.call<RenderFrame>("viewerRender", [vh]);
    const frame = f as unknown as RenderFrame;
    paint(frame); // also show it in the live canvas
    return { width: frame.width, height: frame.height, b64: toB64(frame.rgba) };
  },
  async pan(vh: number, dx: number, dy: number): Promise<void> {
    await client.call("viewerPan", [vh, dx, dy]);
  },
  async zoomAt(vh: number, factor: number, px: number, py: number): Promise<void> {
    await client.call("viewerZoomAt", [vh, factor, px, py]);
  },
  async fit(vh: number): Promise<void> {
    await client.call("viewerFit", [vh]);
  },
  async viewport(vh: number): Promise<number[]> {
    return client.call<number[]>("viewerViewport", [vh]);
  },
};

// ---- follow mode (`pcbui serve --watch`) -----------------------------------
//
// `?follow=1` (the default when served by `pcbui serve`): connect the WS on the
// same origin, and on every pushed board frame re-parse + re-render it while
// PRESERVING the current viewport (fit only on the very first board). The view
// stays fully read-only — this only ever *loads* boards the server sends.

interface ChangedItem {
  kiid: string;
  x: number;
  y: number;
}

interface FollowChanged {
  added: ChangedItem[];
  modified: ChangedItem[];
  removed: ChangedItem[];
}

interface HistoryTag {
  tag: string;
  op: string;
  args: string;
  ts: number;
  metrics: Record<string, unknown>;
}

interface FollowMeta {
  type: "board";
  name: string;
  sha: string;
  tag: string | null;
  ts: number;
  seq: number;
  bytes: number;
  /** KIID diff vs the previous push (wave-2 changed-item highlight). */
  changed?: FollowChanged | null;
  /** Recent history tags, newest first (wave-2 read-only history panel). */
  tags?: HistoryTag[];
}

interface DrcMarker {
  x: number;
  y: number;
  /** 0 = error, 1 = warning, 2 = exclusion. */
  severity: number;
  sev: "error" | "warning" | "exclusion";
  code: string;
  message: string;
  kiids: string[];
}

interface DrcFrame {
  type: "drc";
  count: number;
  errors: number;
  warnings: number;
  markers: DrcMarker[];
  error?: string;
}

const followMode = qs.get("follow") === "1";

const followBar = document.getElementById("follow-bar");
const followConn = document.getElementById("follow-conn");
const followName = document.getElementById("follow-name");
const followTag = document.getElementById("follow-tag");
const followTime = document.getElementById("follow-time");
const followToggle = el<HTMLButtonElement>("follow-toggle");
const followPanels = document.getElementById("follow-panels");
const drcSummary = document.getElementById("drc-summary");
const drcListEl = document.getElementById("drc-list");
const drcCountBadge = document.getElementById("drc-count-badge");
const historyListEl = document.getElementById("history-list");

let highlightTimer: ReturnType<typeof setTimeout> | undefined;

// ---- DRC overlay + list ----------------------------------------------------

/** Inject the DRC marker overlay into the current viewer (world-IU positions). */
async function applyDrcMarkers(markers: DrcMarker[]): Promise<void> {
  if (viewerHandle === null) return;
  const specs = markers
    .filter((m) => Number.isFinite(m.x) && Number.isFinite(m.y))
    .map((m) => ({ x: m.x, y: m.y, severity: m.severity }));
  await client.call("viewerSetDrcMarkers", [viewerHandle, JSON.stringify(specs)]).catch(() => {});
  void scheduleRender();
}

/** Center the viewer on a marker (keeps the current zoom) — "go to violation". */
async function panToMarker(m: DrcMarker): Promise<void> {
  if (viewerHandle === null) return;
  const vp = await client.call<number[]>("viewerViewport", [viewerHandle]).catch(() => null);
  const scale = vp && vp.length === 3 ? vp[0] : 0.02;
  await client.call("viewerSetViewport", [viewerHandle, scale, m.x, m.y]).catch(() => {});
  void scheduleRender();
}

function setDrcSummary(text: string): void {
  if (drcSummary) drcSummary.textContent = text;
}

/** Update the status-bar DRC summary + the panel count badge. */
function setDrcCounts(count: number, errors: number, warnings: number): void {
  if (drcSummary) {
    const cls = errors > 0 ? "err" : warnings > 0 ? "warn" : "ok";
    const label = errors > 0 || warnings > 0 ? `${errors} err / ${warnings} warn` : "clean";
    drcSummary.innerHTML = `DRC: <b class="${cls}">${count}</b> (${label})`;
  }
  if (drcCountBadge) drcCountBadge.textContent = count > 0 ? `(${count})` : "";
}

/** Render the DRC violation list (click a row → pan the viewer to it). */
function renderDrcList(markers: DrcMarker[]): void {
  if (!drcListEl) return;
  drcListEl.textContent = "";
  if (markers.length === 0) {
    const d = document.createElement("div");
    d.className = "muted";
    d.textContent = "No DRC violations.";
    drcListEl.append(d);
    return;
  }
  for (const m of markers) {
    const row = document.createElement("div");
    row.className = `drc-item ${m.sev}`;
    const sev = document.createElement("span");
    sev.className = "sev";
    sev.textContent = m.sev.slice(0, 4);
    const msg = document.createElement("span");
    msg.className = "msg";
    msg.textContent = m.message || m.code;
    msg.title = `${m.code}: ${m.message}`;
    row.append(sev, msg);
    row.addEventListener("click", () => void panToMarker(m));
    drcListEl.append(row);
  }
}

/** Apply a DRC result frame to the UI + the overlay. */
function onDrcResult(frame: DrcFrame): void {
  if (frame.error) {
    setDrcSummary(`DRC error: ${frame.error}`);
    return;
  }
  setDrcCounts(frame.count ?? frame.markers.length, frame.errors ?? 0, frame.warnings ?? 0);
  renderDrcList(frame.markers ?? []);
  void applyDrcMarkers(frame.markers ?? []);
}

/** Reset the DRC panel when the board changes (stale until the next run). */
function clearDrcUi(): void {
  setDrcSummary("");
  if (drcCountBadge) drcCountBadge.textContent = "";
  if (drcListEl) {
    drcListEl.textContent = "";
    const d = document.createElement("div");
    d.className = "muted";
    d.textContent = "Board changed — run DRC to refresh.";
    drcListEl.append(d);
  }
}

// ---- changed-item highlight ------------------------------------------------

/** Flash the added/modified/removed items for ~3 s after a board push. */
async function applyHighlight(changed: FollowChanged | null | undefined): Promise<void> {
  if (viewerHandle === null || !changed) return;
  const boxes: Array<{ x: number; y: number; kind: number }> = [];
  for (const c of changed.added ?? []) boxes.push({ x: c.x, y: c.y, kind: 0 });
  for (const c of changed.modified ?? []) boxes.push({ x: c.x, y: c.y, kind: 1 });
  for (const c of changed.removed ?? []) boxes.push({ x: c.x, y: c.y, kind: 2 });
  if (boxes.length === 0) return;
  await client.call("viewerSetHighlight", [viewerHandle, JSON.stringify(boxes)]).catch(() => {});
  void scheduleRender();
  clearTimeout(highlightTimer);
  highlightTimer = setTimeout(() => {
    if (viewerHandle !== null) {
      void client.call("viewerClearHighlight", [viewerHandle]).then(() => scheduleRender()).catch(() => {});
    }
  }, 3000);
}

// ---- history panel ---------------------------------------------------------

/** Render the read-only history tag list (current tag highlighted). */
function renderHistory(tags: HistoryTag[] | undefined, current: string | null): void {
  if (!historyListEl) return;
  historyListEl.textContent = "";
  if (!tags || tags.length === 0) {
    const d = document.createElement("div");
    d.className = "muted";
    d.textContent = "No tags yet.";
    historyListEl.append(d);
    return;
  }
  for (const t of tags) {
    const row = document.createElement("div");
    row.className = "hist-item" + (t.tag === current ? " current" : "");
    const tag = document.createElement("span");
    tag.className = "tag";
    tag.textContent = t.tag;
    const op = document.createElement("span");
    op.className = "op";
    op.textContent = t.op || "";
    op.title = t.args ? `${t.op} — ${t.args}` : t.op;
    const when = document.createElement("span");
    when.className = "when";
    when.textContent = t.ts ? new Date(t.ts * 1000).toLocaleTimeString() : "";
    row.append(tag, op, when);
    historyListEl.append(row);
  }
}

/**
 * Load a pushed board, preserving the current viewport. A pushed board is a
 * brand-new worker viewer (the engine is whole-board), so we read the outgoing
 * viewport first and re-impose it — only the first board fits.
 */
async function applyFollowBoard(bytes: Uint8Array, name: string): Promise<void> {
  let vp: number[] | null = null;
  if (viewerHandle !== null) {
    vp = await client.call<number[]>("viewerViewport", [viewerHandle]).catch(() => null);
    await client.call("closeViewer", [viewerHandle]).catch(() => {});
    viewerHandle = null;
  }
  resetPreview();
  const text = new TextDecoder().decode(bytes);
  boardHandle = await client.call<number>("parseBoardString", [text, name]);
  const [w, h] = canvasSize();
  viewerHandle = await client.call<number>("createViewer", [boardHandle, w, h]);
  await applyRenderer(viewerHandle);
  await client.call("viewerSetTheme", [viewerHandle, themeSel.value, null]).catch(() => {});
  // Preserve the prior viewport; a null vp (first board) leaves fit-on-render.
  if (vp && vp.length === 3) {
    await client.call("viewerSetViewport", [viewerHandle, vp[0], vp[1], vp[2]]);
  }
  await scheduleRender();
  emptyEl.style.display = "none";
  await refreshLayers();
}

class FollowController {
  private ws: WebSocket | null = null;
  private backoff = 500;
  private pendingBytes: ArrayBuffer | null = null;
  private latest: { bytes: Uint8Array; meta: FollowMeta } | null = null;
  private applying = false;
  private paused = false;
  private pausedLatest: { bytes: Uint8Array; meta: FollowMeta } | null = null;

  lastMeta: FollowMeta | null = null;
  appliedSeq = 0;
  connected = false;
  autoDrc = false;
  lastDrc: DrcFrame | null = null;

  private drcWaiters: Array<(f: DrcFrame) => void> = [];
  private waiters: Array<{ minSeq: number; resolve: (m: FollowMeta) => void }> = [];
  readonly ready: Promise<FollowMeta>;
  private readyResolve!: (m: FollowMeta) => void;

  constructor() {
    this.ready = new Promise((res) => (this.readyResolve = res));
  }

  private wsUrl(): string {
    const proto = location.protocol === "https:" ? "wss://" : "ws://";
    return `${proto}${location.host}/ws`;
  }

  start(): void {
    this.setConn("connecting…", "");
    this.connect();
    followToggle.addEventListener("click", () => this.setPaused(!this.paused));
  }

  private connect(): void {
    let ws: WebSocket;
    try {
      ws = new WebSocket(this.wsUrl());
    } catch {
      this.scheduleReconnect();
      return;
    }
    ws.binaryType = "arraybuffer";
    this.ws = ws;
    ws.onopen = () => {
      this.connected = true;
      this.backoff = 500;
      this.setConn("live", "live");
    };
    ws.onmessage = (ev) => this.onMessage(ev);
    ws.onclose = () => {
      this.connected = false;
      this.ws = null;
      this.scheduleReconnect();
    };
    ws.onerror = () => {
      try {
        ws.close();
      } catch {
        /* ignore */
      }
    };
  }

  private scheduleReconnect(): void {
    this.setConn(`reconnecting in ${Math.round(this.backoff / 100) / 10}s…`, "reconnecting");
    setTimeout(() => this.connect(), this.backoff);
    this.backoff = Math.min(this.backoff * 2, 8000);
  }

  /** Send a control message to the server (read-only: DRC run / auto toggle). */
  send(obj: unknown): void {
    if (this.ws && this.connected) {
      try {
        this.ws.send(JSON.stringify(obj));
      } catch {
        /* ignore — reconnect will resend on next user action */
      }
    }
  }

  /** Ask the server to run DRC now; resolves with the next `drc` frame. */
  requestDrc(timeoutMs = 20000): Promise<DrcFrame> {
    this.send({ type: "drc" });
    return new Promise((resolve, reject) => {
      this.drcWaiters.push(resolve);
      setTimeout(() => {
        const i = this.drcWaiters.indexOf(resolve);
        if (i >= 0) {
          this.drcWaiters.splice(i, 1);
          reject(new Error(`drc: no result within ${timeoutMs}ms`));
        }
      }, timeoutMs);
    });
  }

  /** Toggle server-side auto-DRC (re-run on every board push). */
  setAutoDrc(on: boolean): void {
    this.autoDrc = on;
    this.send({ type: "autodrc", on });
  }

  private onMessage(ev: MessageEvent): void {
    if (ev.data instanceof ArrayBuffer) {
      this.pendingBytes = ev.data;
      return;
    }
    if (typeof ev.data !== "string") return;
    let msg: FollowMeta | DrcFrame;
    try {
      msg = JSON.parse(ev.data) as FollowMeta | DrcFrame;
    } catch {
      return;
    }
    if (msg.type === "drc") {
      this.onDrc(msg as DrcFrame);
      return;
    }
    // Project mode frames (schematic pages, shared presenter view, replies).
    const pmsg = msg as unknown as ProjectFrame;
    if (pmsg.type === "sch" || pmsg.type === "present" || pmsg.type === "cmdResult") {
      project.onFrame(pmsg);
      return;
    }
    if (msg.type !== "board" || !this.pendingBytes) return;
    const meta = msg as FollowMeta;
    const bytes = new Uint8Array(this.pendingBytes);
    this.pendingBytes = null;
    this.lastMeta = meta;
    if (this.paused) {
      this.pausedLatest = { bytes, meta };
      this.setConn("paused (buffering)", "paused");
      return;
    }
    void this.deliver(bytes, meta);
  }

  private onDrc(frame: DrcFrame): void {
    this.lastDrc = frame;
    onDrcResult(frame);
    const waiters = this.drcWaiters;
    this.drcWaiters = [];
    for (const r of waiters) r(frame);
  }

  private async deliver(bytes: Uint8Array, meta: FollowMeta): Promise<void> {
    this.latest = { bytes, meta };
    if (this.applying) return;
    this.applying = true;
    try {
      while (this.latest) {
        const { bytes: b, meta: m } = this.latest;
        this.latest = null;
        try {
          await applyFollowBoard(b, m.name);
          project.onBoard(m.name);
          this.appliedSeq = m.seq;
          this.updateStatus(m);
          // Wave-2: flash changed items, refresh the (read-only) history panel,
          // and reset the DRC panel (stale until the next run — auto-DRC's push
          // will repopulate it right after this board).
          renderHistory(m.tags, m.tag);
          if (!this.autoDrc) clearDrcUi();
          void applyHighlight(m.changed);
          this.readyResolve(m); // idempotent; resolves on the first applied board
          this.resolveWaiters();
        } catch (e) {
          setStatus(`follow apply error: ${e instanceof Error ? e.message : e}`);
        }
      }
    } finally {
      this.applying = false;
    }
  }

  setPaused(p: boolean): void {
    this.paused = p;
    followToggle.textContent = p ? "Resume" : "Pause";
    if (followBar) followBar.classList.toggle("paused", p);
    if (!p && this.pausedLatest) {
      const { bytes, meta } = this.pausedLatest;
      this.pausedLatest = null;
      void this.deliver(bytes, meta);
    } else if (this.lastMeta) {
      this.updateStatus(this.lastMeta);
    }
  }

  private resolveWaiters(): void {
    this.waiters = this.waiters.filter((w) => {
      if (this.appliedSeq >= w.minSeq && this.lastMeta) {
        w.resolve(this.lastMeta);
        return false;
      }
      return true;
    });
  }

  /** Resolve when a board with seq ≥ minSeq has been applied (e2e hook). */
  waitForSeq(minSeq: number, timeoutMs = 10000): Promise<FollowMeta> {
    if (this.appliedSeq >= minSeq && this.lastMeta) return Promise.resolve(this.lastMeta);
    return new Promise((resolve, reject) => {
      const w = { minSeq, resolve };
      this.waiters.push(w);
      setTimeout(() => {
        const i = this.waiters.indexOf(w);
        if (i >= 0) {
          this.waiters.splice(i, 1);
          reject(new Error(`follow: no push with seq≥${minSeq} within ${timeoutMs}ms`));
        }
      }, timeoutMs);
    });
  }

  private setConn(text: string, cls: string): void {
    if (followConn) followConn.textContent = text;
    if (followBar) {
      followBar.classList.remove("live", "reconnecting", "paused");
      if (cls) followBar.classList.add(cls);
    }
  }

  private updateStatus(m: FollowMeta): void {
    if (followName) followName.textContent = m.name;
    if (followTag) followTag.textContent = m.tag ?? "—";
    if (followTime) followTime.textContent = new Date(m.ts).toLocaleTimeString();
    this.setConn(this.paused ? "paused (buffering)" : "live", this.paused ? "paused" : "live");
  }
}

// ---- project mode: schematic pages + the shared presenter view -------------
//
// When `pcbui serve` follows a project with a schematic, the server also sends
// `{type:"sch"}` (the page list; SVGs are fetched per page) and
// `{type:"present"}` (the shared view: which page / the board, zoom target,
// caption). Every navigation control here issues the SAME command language as
// `pcbui show` — over the WS, so the server applies it and every *linked*
// viewer (and the agent's `pcbui show status`) sees it. Unlinked, the controls
// only move this browser's own view.

interface SchSheetInfo {
  idx: number;
  page: string;
  name: string;
  path: string;
  key: string;
  file: string;
  depth: number;
  sha: string;
  changedMs?: number | null;
  changed?: SchChanged | null;
}

interface SchFrame {
  type: "sch";
  project: string;
  seq: number;
  ts: number;
  sheets: SchSheetInfo[];
  warnings: string[];
}

type PresentTarget =
  | { kind: "fit" }
  | { kind: "box"; x0: number; y0: number; x1: number; y1: number }
  | { kind: "point"; x: number; y: number };

interface PresentFrame {
  type: "present";
  seq: number;
  view: { kind: "board" } | { kind: "sheet"; key: string; idx: number | null };
  title: string;
  target: PresentTarget;
  focus: string | null;
  note: string | null;
  by: string;
}

interface CmdResult {
  type: "cmdResult";
  id: number;
  ok: boolean;
  message?: string;
  error?: string;
}

type ProjectFrame = SchFrame | PresentFrame | CmdResult;
type LocalView = { kind: "board" } | { kind: "sheet"; key: string };

const mainEl = el<HTMLDivElement>("main");
const schView = new SchView(el<HTMLDivElement>("sch-wrap"), el<HTMLDivElement>("sch-page"), el<HTMLDivElement>("sch-overlay"));

/** The board canvas may have been sized while hidden (schematic up): match
 * the viewer to the visible canvas before any fit math. */
async function syncBoardCanvas(): Promise<void> {
  if (viewerHandle === null) return;
  const [w, h] = canvasSize();
  await client.call("viewerSetCanvasSize", [viewerHandle, w, h]).catch(() => {});
}

/** Zoom the board view onto a world point (nm) and ring it briefly. */
async function boardFocus(x: number, y: number): Promise<void> {
  if (viewerHandle === null) return;
  const vh = viewerHandle;
  await syncBoardCanvas();
  await client.call("viewerFit", [vh]);
  const vp = await client.call<number[]>("viewerViewport", [vh]).catch(() => null);
  const fitScale = vp && vp.length === 3 ? vp[0] : 0.02;
  await client.call("viewerSetViewport", [vh, fitScale * 8, x, y]).catch(() => {});
  await client.call("viewerSetHighlight", [vh, JSON.stringify([{ x, y, kind: 1 }])]).catch(() => {});
  void scheduleRender();
  clearTimeout(highlightTimer);
  highlightTimer = setTimeout(() => {
    if (viewerHandle !== null) {
      void client.call("viewerClearHighlight", [viewerHandle]).then(() => scheduleRender()).catch(() => {});
    }
  }, 4000);
}

class ProjectController {
  sheets: SchSheetInfo[] = [];
  view: LocalView | null = null;
  lastPresent: PresentFrame | null = null;
  linked = true;
  boardName: string | null = null;
  private appliedPresentSeq = 0;
  private schFrames = 0;
  private cmdSeq = 0;
  private pending = new Map<number, (r: CmdResult) => void>();
  private resultTimer: ReturnType<typeof setTimeout> | undefined;

  private tree = el<HTMLDivElement>("sheet-tree");
  private boardEntry = el<HTMLDivElement>("board-entry");
  private viewField = el<HTMLElement>("follow-view");
  private caption = el<HTMLDivElement>("caption");
  private cmdInput = el<HTMLInputElement>("cmd");
  private cmdResult = el<HTMLSpanElement>("cmd-result");
  private jump = el<HTMLInputElement>("jump-edits");

  constructor(private send: (obj: unknown) => void) {
    const linkedBox = el<HTMLInputElement>("linked");
    linkedBox.addEventListener("change", () => {
      this.linked = linkedBox.checked;
      if (this.linked && this.lastPresent) {
        this.appliedPresentSeq = 0; // re-apply the shared view now
        void this.applyPresent(this.lastPresent);
      }
    });
    el<HTMLButtonElement>("nav-prev").addEventListener("click", () => this.nav("prev"));
    el<HTMLButtonElement>("nav-next").addEventListener("click", () => this.nav("next"));
    el<HTMLButtonElement>("nav-up").addEventListener("click", () => this.nav("up"));
    this.cmdInput.addEventListener("keydown", (e) => {
      if (e.key === "Enter" && this.cmdInput.value.trim()) {
        const line = this.cmdInput.value.trim();
        void this.cmd(line).then((r) => {
          if (r.ok) this.cmdInput.value = "";
        });
      } else if (e.key === "Escape") {
        this.cmdInput.blur();
      }
    });
    document.addEventListener("keydown", (e) => {
      if (e.target instanceof HTMLInputElement) return;
      if (e.key === "PageDown") this.nav("next");
      else if (e.key === "PageUp") this.nav("prev");
      else if (e.key === "/") {
        e.preventDefault();
        this.cmdInput.focus();
      } else if (e.key === "f") el<HTMLButtonElement>("fit").click();
      else return;
      e.preventDefault();
    });
    setInterval(() => this.renderTree(), 5000); // age the "edited" marks
  }

  isSchematicShown(): boolean {
    return this.view?.kind === "sheet";
  }

  onFrame(f: ProjectFrame): void {
    if (f.type === "sch") void this.onSch(f);
    else if (f.type === "present") void this.onPresent(f);
    else this.onCmdResult(f);
  }

  onBoard(name: string): void {
    this.boardName = name;
    this.renderTree();
  }

  /** Run a presenter command on the server (shared view). */
  cmd(line: string, timeoutMs = 15000): Promise<CmdResult> {
    const id = ++this.cmdSeq;
    this.send({ type: "cmd", cmd: line, id });
    return new Promise((resolve) => {
      const done = (r: CmdResult) => {
        this.pending.delete(id);
        this.cmdResult.textContent = r.ok ? r.message ?? "ok" : r.error ?? "failed";
        this.cmdResult.classList.toggle("err", !r.ok);
        clearTimeout(this.resultTimer);
        this.resultTimer = setTimeout(() => (this.cmdResult.textContent = ""), r.ok ? 4000 : 9000);
        resolve(r);
      };
      this.pending.set(id, done);
      setTimeout(() => {
        if (this.pending.has(id)) done({ type: "cmdResult", id, ok: false, error: `${line}: no reply (disconnected?)` });
      }, timeoutMs);
    });
  }

  private onCmdResult(r: CmdResult): void {
    this.pending.get(r.id)?.(r);
  }

  /** Navigation from the UI: shared when linked, local otherwise. */
  private nav(line: string, local?: LocalView): void {
    if (this.linked) {
      void this.cmd(line);
      return;
    }
    const order: LocalView[] = this.sheets.map((s) => ({ kind: "sheet", key: s.key }) as LocalView);
    if (this.boardName) order.push({ kind: "board" });
    const cur = order.findIndex((v) => sameView(v, this.view));
    let next: LocalView | undefined = local;
    if (!next && (line === "next" || line === "prev") && order.length > 0) {
      const n = order.length;
      next = order[line === "next" ? (cur + 1 + n) % n : (cur - 1 + n) % n];
    } else if (!next && line === "up" && this.view?.kind === "sheet") {
      const me = this.sheets.find((s) => s.key === (this.view as { key: string }).key);
      const parent = me ? me.path.replace(/[^/]+\/$/, "") : "";
      const p = this.sheets.find((s) => s.path === parent);
      if (p) next = { kind: "sheet", key: p.key };
    }
    if (next) void this.showView(next, { kind: "fit" });
  }

  private async onSch(f: SchFrame): Promise<void> {
    const first = this.schFrames++ === 0;
    mainEl.classList.add("project");
    el<HTMLElement>("nav-project").textContent = f.project;
    const prevSha = new Map(this.sheets.map((s) => [s.key, s.sha]));
    this.sheets = f.sheets;
    // Pages edited in THIS update (not on the connect snapshot).
    const edited = first ? [] : f.sheets.filter((s) => prevSha.get(s.key) !== s.sha);
    this.renderTree(edited.map((s) => s.key));

    const cur = this.view?.kind === "sheet" ? f.sheets.find((s) => s.key === (this.view as { key: string }).key) : undefined;
    if (cur && edited.some((s) => s.key === cur.key)) {
      await schView.show(cur.idx, cur.key, cur.sha);
      schView.flash(cur.changed);
    } else if (edited.length > 0 && this.jump.checked) {
      const target = edited[0];
      await this.showView({ kind: "sheet", key: target.key }, { kind: "fit" });
      schView.flash(target.changed);
    } else if (cur) {
      await schView.show(cur.idx, cur.key, cur.sha); // idx may have shifted
    }
  }

  private async onPresent(f: PresentFrame): Promise<void> {
    this.lastPresent = f;
    this.caption.classList.toggle("on", !!f.note);
    el<HTMLSpanElement>("caption-text").textContent = f.note ?? "";
    el<HTMLSpanElement>("caption-by").textContent = f.note ? `— ${f.by}` : "";
    if (!this.linked && this.view !== null) return;
    await this.applyPresent(f);
  }

  private async applyPresent(f: PresentFrame): Promise<void> {
    // The server re-sends the current frame after schematic reloads (page
    // indices may shift); only a NEW seq re-applies the zoom target.
    if (f.seq === this.appliedPresentSeq) return;
    this.appliedPresentSeq = f.seq;
    const v: LocalView = f.view.kind === "board" ? { kind: "board" } : { kind: "sheet", key: f.view.key };
    await this.showView(v, f.target, f.focus);
  }

  /** Switch this browser's view and apply a zoom target. */
  private async showView(v: LocalView, target: PresentTarget, focus?: string | null): Promise<void> {
    this.view = v;
    mainEl.classList.toggle("mode-sch", v.kind === "sheet");
    if (v.kind === "sheet") {
      const s = this.sheets.find((x) => x.key === v.key);
      if (!s) return;
      await schView.show(s.idx, s.key, s.sha).catch((e) => setStatus(`page load failed: ${e}`));
      if (target.kind === "box") schView.focusBox(target.x0, target.y0, target.x1, target.y1);
      else schView.fit();
      this.viewField.textContent = `page ${s.page} ${s.path}${focus ? ` · ${focus}` : ""}`;
    } else {
      this.viewField.textContent = `board${focus ? ` · ${focus}` : ""}`;
      if (target.kind === "point") await boardFocus(target.x, target.y);
      else if (viewerHandle !== null) {
        await syncBoardCanvas();
        await client.call("viewerFit", [viewerHandle]).catch(() => {});
        void scheduleRender();
      }
    }
    this.renderTree();
  }

  renderTree(hot: string[] = []): void {
    const now = Date.now();
    this.tree.textContent = "";
    if (this.sheets.length === 0) {
      this.tree.innerHTML = '<div class="muted">no schematic</div>';
    }
    for (const s of this.sheets) {
      const row = document.createElement("div");
      row.className = "nav-row";
      if (this.view?.kind === "sheet" && this.view.key === s.key) row.classList.add("current");
      const age = s.changedMs ? now - s.changedMs : Infinity;
      if (age < 120_000) row.classList.add("edited");
      if (hot.includes(s.key)) row.classList.add("edited-hot");
      row.style.paddingLeft = `${6 + s.depth * 14}px`;
      row.title = `${s.path}  (${s.file})`;
      const pg = document.createElement("span");
      pg.className = "pg";
      pg.textContent = s.page;
      const nm = document.createElement("span");
      nm.className = "nm";
      nm.textContent = s.depth === 0 ? `${s.name} (root)` : s.name;
      const ed = document.createElement("span");
      ed.className = "ed";
      ed.textContent = age < 120_000 ? `${Math.round(age / 1000)}s` : "";
      row.append(pg, nm, ed);
      row.addEventListener("click", () => this.nav(`sheet ${s.path}`, { kind: "sheet", key: s.key }));
      this.tree.append(row);
    }
    this.boardEntry.textContent = "";
    if (this.boardName) {
      const row = document.createElement("div");
      row.className = "nav-row" + (this.view?.kind === "board" ? " current" : "");
      const nm = document.createElement("span");
      nm.className = "nm";
      nm.textContent = this.boardName;
      row.append(nm);
      row.addEventListener("click", () => this.nav("board", { kind: "board" }));
      this.boardEntry.append(row);
    } else {
      this.boardEntry.innerHTML = '<div class="muted">no board</div>';
    }
  }
}

function sameView(a: LocalView | null, b: LocalView | null): boolean {
  if (!a || !b) return false;
  if (a.kind === "board" || b.kind === "board") return a.kind === b.kind;
  return a.key === b.key;
}

const follow = followMode ? new FollowController() : null;
const project = new ProjectController((obj) => follow?.send(obj));

if (follow) {
  followBar?.classList.add("on");
  if (followPanels) followPanels.style.display = "block";
  emptyEl.textContent = "waiting for pcbui serve…";
  // Read-only: hide the manual file-open control in follow mode.
  const fileLabel = el<HTMLInputElement>("file").closest("label");
  if (fileLabel instanceof HTMLElement) fileLabel.style.display = "none";

  // DRC button: request a run; the button disables until the result arrives.
  const drcBtn = el<HTMLButtonElement>("drc-btn");
  drcBtn.addEventListener("click", () => {
    drcBtn.disabled = true;
    setDrcSummary("DRC: running…");
    follow.requestDrc().finally(() => {
      drcBtn.disabled = false;
    });
  });
  // Auto-DRC toggle.
  const drcAuto = el<HTMLInputElement>("drc-auto");
  drcAuto.addEventListener("change", () => follow.setAutoDrc(drcAuto.checked));

  void ready.then(() => follow.start());
}

/** e2e follow test surface (harness/follow-view/e2e.mjs). */
const followHarness = {
  enabled: () => followMode,
  state: () =>
    follow
      ? { connected: follow.connected, appliedSeq: follow.appliedSeq, meta: follow.lastMeta }
      : null,
  waitForSeq: (minSeq: number, timeoutMs?: number) =>
    follow ? follow.waitForSeq(minSeq, timeoutMs) : Promise.reject(new Error("follow off")),
  /** Render the CURRENTLY-loaded (WS-delivered) board via the byte-exact
   * scenario path at (w,h) and return its RGBA — for byte-identity vs native
   * `pcbui render`. Reuses the M3-proven applyScenario pipeline on the live
   * viewer (sizes the surface to the native crop first). Byte-exact on the
   * raster renderer only — load the page with `?renderer=raster`. */
  async renderScenario(
    inputs: ScenarioInputs,
    w: number,
    h: number,
  ): Promise<{ width: number; height: number; b64: string }> {
    if (viewerHandle === null) throw new Error("no viewer");
    await client.call("viewerSetCanvasSize", [viewerHandle, w, h]);
    await client.call("viewerApplyScenario", [viewerHandle, inputs]);
    const f = await client.call<RenderFrame>("viewerRender", [viewerHandle]);
    return { width: f.width, height: f.height, b64: toB64(f.rgba) };
  },
  async viewport(): Promise<number[]> {
    if (viewerHandle === null) throw new Error("no viewer");
    return client.call<number[]>("viewerViewport", [viewerHandle]);
  },
  async pan(dx: number, dy: number): Promise<void> {
    if (viewerHandle === null) throw new Error("no viewer");
    await client.call("viewerPan", [viewerHandle, dx, dy]);
    void scheduleRender();
  },
  setPaused: (p: boolean) => follow?.setPaused(p),
  // ---- wave-2 supervision surfaces (e2e) ----
  /** Request a DRC run and resolve with the `{count, markers, …}` frame. */
  requestDrc: (timeoutMs?: number) =>
    follow ? follow.requestDrc(timeoutMs) : Promise.reject(new Error("follow off")),
  /** The most recent DRC frame (or null). */
  lastDrc: () => follow?.lastDrc ?? null,
  setAutoDrc: (on: boolean) => follow?.setAutoDrc(on),
  /** The changed-item diff from the last board push (wave-2 highlight). */
  changed: () => follow?.lastMeta?.changed ?? null,
  /** The recent history-tag list from the last board push. */
  tags: () => follow?.lastMeta?.tags ?? [],
};

declare global {
  interface Window {
    kicadHarness: typeof harness;
    kicadClient: KicadClient;
    kicadFollow: typeof followHarness;
    kicadProject: typeof projectHarness;
  }
}
window.kicadHarness = harness;
window.kicadClient = client;
window.kicadFollow = followHarness;

/** Project-mode test/automation surface. */
const projectHarness = {
  state: () => ({
    view: project.view,
    linked: project.linked,
    sheets: project.sheets.map((s) => ({ page: s.page, path: s.path, key: s.key, sha: s.sha })),
    present: project.lastPresent,
  }),
  cmd: (line: string) => project.cmd(line),
  schViewport: () => schView.viewport(),
  schKey: () => schView.key,
};
window.kicadProject = projectHarness;

// `?board=<url>`: fetch a .kicad_pcb (same-origin or CORS-enabled) and open it
// at startup, so a static deploy can link straight to a board.
const boardParam = qs.get("board");
if (boardParam && !follow) {
  void ready.then(async () => {
    try {
      const url = new URL(boardParam, location.href);
      setStatus(`loading ${url.pathname.split("/").pop()}…`);
      const res = await fetch(url);
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
      const bytes = new Uint8Array(await res.arrayBuffer());
      const name = decodeURIComponent(url.pathname.split("/").pop() || "board.kicad_pcb");
      await openBoardBytes(bytes, name);
      document.title = `${name} — kicad-rs viewer`;
    } catch (e) {
      setStatus(`could not load board: ${e instanceof Error ? e.message : e}`);
    }
  });
}
