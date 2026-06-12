# wasm-diff: the Phase-5 Node differential harness (phase keystone)

Proves the **wasm32 build** of the engine produces results **byte-identical**
to the native build, by running the real wasm module under Node and comparing
against a native reference runner across a corpus of real boards/schematics.

## Layout

| file | role |
|---|---|
| `gen-manifest.mjs` | corpus + operation lists as code; writes `manifest.json` |
| `manifest.json` | the SHARED operation manifest both runners consume (checked in) |
| `run.mjs` | wasm-side runner: loads the `pkg-node` wasm-bindgen pkg, mounts the case files via `vfs_mount_memory` (the worker seam), builds `Session.mounted()`, runs the ops, writes output bytes |
| `compare.mjs` | byte-comparator + `RESULTS.md` generator |
| `RESULTS.md` | the generated results table (checked in after a full run) |
| `pkg-node/` | generated wasm-bindgen `--target nodejs` pkg (gitignored) |
| `out/` | generated output trees `out/{native,wasm}/<case>/<op>/...` (gitignored) |

The native side is `crates/kicad-wasm/src/bin/native-ref.rs`: it stages each
case's files into a private dir, opens them through the SAME bindings-layer
code (`kicad_wasm::{board_api,sch_api,engines}` over a `NativeFs`-rooted
`SessionVfs`), runs the same ops, and writes bytes. Both sides therefore
differ ONLY in compilation target + VFS backend — which is exactly what the
keystone has to prove equivalent.

## Run

```sh
scripts/run-wasm-diff.sh             # build both sides + full corpus + compare
scripts/run-wasm-diff.sh issue12609  # one case (writes out/RESULTS.partial.md)
SKIP_BUILD=1 scripts/run-wasm-diff.sh ...   # reuse existing binaries/pkg
```

Both sides are built with the root `wasm-diff` cargo profile (opt-level 2, no
LTO) so zone fills run at production-ish speed; byte equality must hold at any
opt level.

## Normalization envelope (and nothing else)

1. **Timestamps**: the wasm build has no wall clock — `unix_now()` is
   epoch-stubbed (docs/wasm-io-audit.md) — so plot/fab creation-date headers
   read 1970 on wasm and the real date natively. The comparator tokenizes
   ISO-8601 datetimes before declaring `NORMALIZED(ts)`.
2. **Minted uuids on legacy-format inputs**: files whose format predates
   stored per-item uuids get fresh random v4 uuids minted on every load
   (parser nondeterminism documented by the agent-4 differential tests).
   The comparator admits positional-uuid normalization (and sorted-line
   multiset compare where item order is uuid-derived) **only** for cases whose
   native double-load probe (`_meta.json: load_stable=false`, written by
   native-ref) proves the input serializes differently across two loads in the
   SAME native process — i.e. the divergence is demonstrably not a wasm/native
   difference.

Any other difference is a real wasm/native divergence and fails the run.
