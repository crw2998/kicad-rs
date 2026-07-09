// WebGL2 / SwiftShader determinism probe.
//
// The M3 raster path uses a 2D canvas (no WebGL), but the GL swap-in seam
// (kicad-gal-glow) will need a deterministic software WebGL2 context in headless
// Chromium. This probe launches Chromium under several candidate flag sets,
// creates a WebGL2 context, reports GL_VENDOR/RENDERER + whether a trivial draw
// produces a stable pixel, and prints which flag set to adopt.
//
// Usage: node probe-webgl.mjs

import { chromium } from "playwright";

const PROBE_HTML = `data:text/html,<!doctype html><html><body><canvas id=c width=8 height=8></canvas>
<script>
window.__probe = (function(){
  const c = document.getElementById('c');
  const gl = c.getContext('webgl2', { antialias: false, preserveDrawingBuffer: true });
  if (!gl) return { webgl2: false };
  const dbg = gl.getExtension('WEBGL_debug_renderer_info');
  const vendor = dbg ? gl.getParameter(dbg.UNMASKED_VENDOR_WEBGL) : gl.getParameter(gl.VENDOR);
  const renderer = dbg ? gl.getParameter(dbg.UNMASKED_RENDERER_WEBGL) : gl.getParameter(gl.RENDERER);
  gl.clearColor(0.2, 0.4, 0.6, 1.0);
  gl.clear(gl.COLOR_BUFFER_BIT);
  const px = new Uint8Array(4);
  gl.readPixels(0, 0, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, px);
  return { webgl2: true, vendor: String(vendor), renderer: String(renderer), pixel: Array.from(px) };
})();
</script></body></html>`;

// Flag sets to evaluate, most-to-least preferred for byte-determinism.
const FLAG_SETS = [
  { name: "angle-swiftshader+unsafe", args: ["--use-gl=angle", "--use-angle=swiftshader", "--enable-unsafe-swiftshader"] },
  { name: "angle-swiftshader", args: ["--use-gl=angle", "--use-angle=swiftshader"] },
  { name: "swiftshader-webgl+unsafe", args: ["--use-gl=swiftshader-webgl", "--enable-unsafe-swiftshader"] },
  { name: "disable-gpu+unsafe", args: ["--disable-gpu", "--enable-unsafe-swiftshader"] },
  { name: "default-headless", args: [] },
];

const COMMON = ["--no-sandbox", "--disable-dev-shm-usage", "--hide-scrollbars", "--mute-audio"];

async function probeOnce(flags) {
  const browser = await chromium.launch({ headless: true, args: [...COMMON, ...flags.args] });
  try {
    const page = await browser.newPage();
    await page.goto(PROBE_HTML);
    const r = await page.evaluate(() => window.__probe);
    // Second run (fresh context) to check pixel stability within the same launch.
    const page2 = await browser.newPage();
    await page2.goto(PROBE_HTML);
    const r2 = await page2.evaluate(() => window.__probe);
    const stable = r.webgl2 && r2.webgl2 && JSON.stringify(r.pixel) === JSON.stringify(r2.pixel);
    return { ...r, stable };
  } finally {
    await browser.close();
  }
}

const results = [];
for (const flags of FLAG_SETS) {
  process.stdout.write(`probing ${flags.name} ... `);
  try {
    const r = await probeOnce(flags);
    results.push({ name: flags.name, args: flags.args, ...r });
    console.log(r.webgl2 ? `webgl2 OK renderer="${r.renderer}" pixel=${JSON.stringify(r.pixel)} stable=${r.stable}` : "no webgl2");
  } catch (e) {
    results.push({ name: flags.name, args: flags.args, error: String(e) });
    console.log(`ERROR ${e}`);
  }
}

const swiftshader = results.find(
  (r) => r.webgl2 && /swiftshader|software|google/i.test(r.renderer ?? ""),
);
console.log("\n=== recommendation ===");
if (swiftshader) {
  console.log(`adopt: ${swiftshader.name} → ${JSON.stringify(swiftshader.args)}`);
  console.log(`renderer: ${swiftshader.renderer}`);
} else {
  const any = results.find((r) => r.webgl2);
  console.log(any ? `no explicit swiftshader; webgl2 available via ${any.name} (renderer=${any.renderer})` : "no webgl2 in any flag set");
}
console.log(JSON.stringify(results, null, 2));
