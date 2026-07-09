// Native ground-truth RGBA via `pcbui render` (+ pngjs decode). Lives in
// browser/ so `pngjs` resolves from browser/node_modules.

import { execFileSync } from "node:child_process";
import { readFileSync, existsSync, mkdirSync } from "node:fs";
import { join } from "node:path";
import { PNG } from "pngjs";

/** Render board+scenario with pcbui (cached PNG) → { width, height, data }. */
export function nativeRgba({ pcbui, board, scenarioPath, rig, width, height, cacheDir, key }) {
  mkdirSync(cacheDir, { recursive: true });
  const png = join(cacheDir, `${key}.png`);
  if (!existsSync(png)) {
    execFileSync(pcbui, ["render", board, "--scenario", scenarioPath, "--rig", rig, "--out", png, "--size", `${width}x${height}`], {
      stdio: "pipe",
      timeout: 180000,
    });
  }
  const d = PNG.sync.read(readFileSync(png));
  return { width: d.width, height: d.height, data: d.data };
}
