// Canonical wasm reference renderer (node).
//
// Loads the SAME wasm binary the browser runs (web/pkg-node, emitted by
// scripts/build-web.sh from the identical target/wasm32 .wasm) and renders a
// board+scenario through the kicad-wasm view API. The browser frame MUST be
// byte-identical to this (same binary ⇒ same libm ⇒ same pixels); native
// `pcbui render` differs only by transcendental (libm-vs-glibc) divergence.

import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";
import { join } from "node:path";
import { existsSync } from "node:fs";

const require = createRequire(import.meta.url);
const __dirname = fileURLToPath(new URL(".", import.meta.url));
const PKG = join(__dirname, "..", "..", "..", "web", "pkg-node", "kicad_wasm.js");

let wasm = null;
export function loadWasm() {
  if (!existsSync(PKG)) throw new Error(`missing ${PKG} — run scripts/build-web.sh`);
  if (!wasm) wasm = require(PKG);
  return wasm;
}

/**
 * Render a board+scenario via the canonical wasm build.
 * @returns { width, height, rgba: Buffer }
 */
export function renderCanonical({ boardText, name, inputs, width, height }) {
  const w = loadWasm();
  const s = new w.Session();
  const handle = s.parseBoardString(boardText, name);
  const vh = s.createViewer(handle, width, height);
  s.viewerApplyScenario(vh, inputs);
  const frame = s.viewerRender(vh);
  const rgba = Buffer.from(frame.rgba);
  s.closeViewer(vh);
  s.close(handle);
  return { width: frame.width, height: frame.height, rgba };
}
