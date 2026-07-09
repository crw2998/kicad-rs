/**
 * kicad-rs browser board viewer (M3). Minimal-dependency, no framework: an
 * ES-module TS shell over the existing worker RPC (`web/src`). The engine + the
 * render pipeline run in the worker (wasm); this file only forwards gestures and
 * paints RGBA frames onto a 2D canvas. All viewport math lives in Rust
 * (`kicad-wasm::view`); JS sends pixel deltas and reads back frames.
 *
 * Renderer seam: a `renderer=raster|webgl` flag (query param + toolbar select)
 * selects the render path. The raster path is the M1/M2-proven CPU pipeline and
 * is byte-identical to native `pcbui render`. The webgl path is wired behind the
 * flag for the concurrent `kicad-gal-glow` backend; until that lands it falls
 * back to raster with a status note (see TREE-NOTES / harness README).
 */

import { KicadClient } from "../src/client.js";
import type { LayerInfo, RenderFrame, ScenarioInputs } from "../pkg/kicad_wasm";

type Renderer = "raster" | "webgl";

const qs = new URLSearchParams(location.search);
let renderer: Renderer = qs.get("renderer") === "webgl" ? "webgl" : "raster";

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

// ---- render scheduling: coalesce gestures to one in-flight render at a time.
let renderInFlight = false;
let renderQueued = false;

async function scheduleRender(): Promise<void> {
  if (viewerHandle === null) return;
  if (renderInFlight) {
    renderQueued = true;
    return;
  }
  renderInFlight = true;
  try {
    const frame = await renderFrame(viewerHandle);
    paint(frame);
  } catch (e) {
    setStatus(`render error: ${e instanceof Error ? e.message : e}`);
  } finally {
    renderInFlight = false;
    if (renderQueued) {
      renderQueued = false;
      void scheduleRender();
    }
  }
}

/** Push the selected backend to the worker's viewer (rebuilds the scene). On
 * webgl-context failure the worker throws at render time; we fall back then. */
async function applyRenderer(vh: number): Promise<void> {
  await client.call("viewerSetRenderer", [vh, renderer]);
}

/** Render one frame through the active renderer path. If the webgl backend
 * fails (no GL context / shader compile), fall back to raster and retry once. */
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

// ---- gestures: wheel-zoom-at-cursor + drag-pan (forwarded to Rust math) ----

canvas.addEventListener(
  "wheel",
  async (e: WheelEvent) => {
    e.preventDefault();
    if (viewerHandle === null) return;
    const rect = canvas.getBoundingClientRect();
    const px = e.clientX - rect.left;
    const py = e.clientY - rect.top;
    const factor = e.deltaY < 0 ? 1.25 : 1 / 1.25;
    await client.call("viewerZoomAt", [viewerHandle, factor, px, py]);
    void scheduleRender();
  },
  { passive: false },
);

let panning = false;
let lastX = 0;
let lastY = 0;

canvas.addEventListener("pointerdown", (e: PointerEvent) => {
  if (viewerHandle === null) return;
  panning = true;
  lastX = e.clientX;
  lastY = e.clientY;
  canvas.setPointerCapture(e.pointerId);
  canvas.classList.add("panning");
});

canvas.addEventListener("pointermove", async (e: PointerEvent) => {
  if (!panning || viewerHandle === null) return;
  const dx = e.clientX - lastX;
  const dy = e.clientY - lastY;
  lastX = e.clientX;
  lastY = e.clientY;
  if (dx === 0 && dy === 0) return;
  await client.call("viewerPan", [viewerHandle, dx, dy]);
  void scheduleRender();
});

function endPan(e: PointerEvent): void {
  if (!panning) return;
  panning = false;
  canvas.releasePointerCapture(e.pointerId);
  canvas.classList.remove("panning");
}
canvas.addEventListener("pointerup", endPan);
canvas.addEventListener("pointercancel", endPan);

// ---- toolbar ----

el<HTMLInputElement>("file").addEventListener("change", async (e) => {
  const input = e.target as HTMLInputElement;
  const file = input.files?.[0];
  if (!file) return;
  const bytes = new Uint8Array(await file.arrayBuffer());
  await openBoardBytes(bytes, file.name);
});

el<HTMLButtonElement>("fit").addEventListener("click", async () => {
  if (viewerHandle === null) return;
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
  setStatus(`ready — storage: ${info.storage}`);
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

declare global {
  interface Window {
    kicadHarness: typeof harness;
    kicadClient: KicadClient;
  }
}
window.kicadHarness = harness;
window.kicadClient = client;
