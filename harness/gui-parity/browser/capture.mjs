// Browser capture protocol for the M3 T3 tier.
//
// Launches headless Chromium (SwiftShader-deterministic flags), loads the web
// viewer app, and drives its `window.kicadHarness` test surface to render a
// board + scenario. The frame is read back as raw RGBA (base64 from the wasm
// frame — no canvas screenshot, no PNG re-encode: byte-exact + codec-free), then
// base64-decoded to a Buffer node-side.
//
// The same Harness also drives pan/zoom interaction smoke + a pan-loop fps
// measurement (perf runs in the page via performance.now()).

import { chromium } from "playwright";

// Adopted from probe-webgl.mjs: SwiftShader gives a stable WebGL2 pixel; the
// raster path uses a 2D canvas and needs no GPU, but we launch with the same
// deterministic flags so the config is identical for the GL swap-in.
export const LAUNCH_ARGS = [
  "--no-sandbox",
  "--disable-dev-shm-usage",
  "--use-gl=angle",
  "--use-angle=swiftshader",
  "--enable-unsafe-swiftshader",
  "--hide-scrollbars",
  "--mute-audio",
  "--force-color-profile=srgb",
];

export class Harness {
  constructor() {
    this.browser = null;
    this.page = null;
    this.url = null;
  }

  async start(url) {
    this.url = url;
    this.browser = await chromium.launch({ headless: true, args: LAUNCH_ARGS });
    const context = await this.browser.newContext({ viewport: { width: 1400, height: 1100 } });
    this.page = await context.newPage();
    this.page.on("pageerror", (e) => console.error("  [page error]", e.message));
    await this.page.goto(url, { waitUntil: "load" });
    // Wait for the worker to boot (wasm init + storage mount).
    await this.page.evaluate(async () => {
      await window.kicadHarness.ready;
    });
    const storage = await this.page.evaluate(() => window.kicadHarness.storage());
    return { storage };
  }

  async stop() {
    if (this.browser) await this.browser.close();
    this.browser = null;
    this.page = null;
  }

  /**
   * Render one board+scenario → { width, height, rgba: Buffer, firstRenderMs }.
   * `firstRenderMs` times createViewer→applyScenario→render (time-to-first-
   * render after open, the M3 budget metric).
   */
  async renderScenario({ boardB64, name, inputs, width, height, renderer = "raster" }) {
    const r = await this.page.evaluate(
      async ({ boardB64, name, inputs, width, height, renderer }) => {
        const H = window.kicadHarness;
        const bin = atob(boardB64);
        const bytes = new Uint8Array(bin.length);
        for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);

        const t0 = performance.now();
        const handle = await H.openBoard(bytes, name);
        const vh = await H.createViewer(handle, width, height);
        if (renderer === "webgl") await H.setRenderer(vh, "webgl");
        await H.applyScenario(vh, inputs);
        let frame, error = null, active = renderer;
        try {
          frame = await H.render(vh); // direct call — raw GL error propagates
          active = await H.rendererOf(vh);
        } catch (e) {
          error = String(e && e.message ? e.message : e);
        }
        const firstRenderMs = performance.now() - t0;
        // free worker-side handles so a batch stays bounded
        await window.kicadClient.call("closeViewer", [vh]).catch(() => {});
        await window.kicadClient.call("close", [handle]).catch(() => {});
        return frame ? { ...frame, firstRenderMs, active, error } : { error, firstRenderMs, active };
      },
      { boardB64, name, inputs, width, height, renderer },
    );
    if (r.error) return { error: r.error, active: r.active, firstRenderMs: r.firstRenderMs };
    return {
      width: r.width,
      height: r.height,
      rgba: Buffer.from(r.b64, "base64"),
      firstRenderMs: r.firstRenderMs,
      active: r.active,
    };
  }

  /**
   * Interaction smoke: open a board, fit, then pan + zoom, capturing the
   * viewport (scale, cx, cy) and a per-step frame checksum so the caller can
   * assert gestures move the viewport and change the pixels sanely.
   */
  async interaction({ boardB64, name, inputs, width, height }) {
    return this.page.evaluate(
      async ({ boardB64, name, inputs, width, height }) => {
        const H = window.kicadHarness;
        const bin = atob(boardB64);
        const bytes = new Uint8Array(bin.length);
        for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);

        // cheap 32-bit checksum of the frame bytes
        const sum = (u8) => {
          let h = 2166136261 >>> 0;
          for (let i = 0; i < u8.length; i += 257) {
            h = (h ^ u8[i]) >>> 0;
            h = (h * 16777619) >>> 0;
          }
          return h;
        };
        const b64bytes = (b64) => {
          const s = atob(b64);
          const a = new Uint8Array(s.length);
          for (let i = 0; i < s.length; i++) a[i] = s.charCodeAt(i);
          return a;
        };

        const handle = await H.openBoard(bytes, name);
        const vh = await H.createViewer(handle, width, height);
        await H.applyScenario(vh, inputs);

        await H.fit(vh);
        const vpFit = await H.viewport(vh);
        const fFit = await H.render(vh);

        await H.pan(vh, 250, 120);
        const vpPan = await H.viewport(vh);
        const fPan = await H.render(vh);

        await H.zoomAt(vh, 2.0, width / 2, height / 2);
        const vpZoom = await H.viewport(vh);
        const fZoom = await H.render(vh);

        await window.kicadClient.call("closeViewer", [vh]).catch(() => {});
        await window.kicadClient.call("close", [handle]).catch(() => {});
        return {
          fit: { vp: vpFit, sum: sum(b64bytes(fFit.b64)) },
          pan: { vp: vpPan, sum: sum(b64bytes(fPan.b64)) },
          zoom: { vp: vpZoom, sum: sum(b64bytes(fZoom.b64)) },
        };
      },
      { boardB64, name, inputs, width, height },
    );
  }

  /** 20-frame pan-loop fps estimate (render is the cost; pan is a Rust no-op).
   * `cold` = the first render (full record + upload + composite); `warm` = the
   * pan-loop average, which for webgl reuses the cached VBO groups (pan only
   * changes the MVP uniform), and for raster re-rasters the whole scene. */
  async panFps({ boardB64, name, inputs, width, height, frames = 20, renderer = "raster" }) {
    return this.page.evaluate(
      async ({ boardB64, name, inputs, width, height, frames, renderer }) => {
        const H = window.kicadHarness;
        const bin = atob(boardB64);
        const bytes = new Uint8Array(bin.length);
        for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);

        const handle = await H.openBoard(bytes, name);
        const vh = await H.createViewer(handle, width, height);
        if (renderer === "webgl") await H.setRenderer(vh, "webgl");
        await H.applyScenario(vh, inputs);

        const c0 = performance.now();
        await H.render(vh); // cold (first render)
        const coldMs = performance.now() - c0;
        const active = await H.rendererOf(vh);

        const t0 = performance.now();
        for (let i = 0; i < frames; i++) {
          await H.pan(vh, 8, 0);
          await H.render(vh);
        }
        const ms = performance.now() - t0;

        await window.kicadClient.call("closeViewer", [vh]).catch(() => {});
        await window.kicadClient.call("close", [handle]).catch(() => {});
        return { frames, totalMs: ms, msPerFrame: ms / frames, fps: (frames * 1000) / ms, coldMs, active };
      },
      { boardB64, name, inputs, width, height, frames, renderer },
    );
  }
}
