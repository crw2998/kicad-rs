# parity-compare — coverage & provenance

M0 image-comparison tool for the GUI-parity rig. Spec: `docs/gui-plan.md` §1
("Parity metric tiers"). This is a tool crate, not a KiCad port, so this file
tracks algorithm provenance and spec deviations instead of C++ file coverage.

## What it implements

| Piece | Source / provenance | Status |
|---|---|---|
| `t1` strict tier (per-channel exact diff, reference edge mask + dilation, interior-mismatch veto, worst-cluster boxes) | gui-plan §1 T1 definition | done |
| `t2` hybrid RGB similarity | `image-compare` 0.5 `rgb_hybrid_compare` (MSSIM on structure + RMS color; MIT) | done (dependency) |
| `t2` AA-aware mismatch ratio | Hand-port of Mapbox `pixelmatch` `index.js` @ v5.3.0 (ISC) in `src/pixelmatch.rs`: YIQ color metric (Kotsarenko & Ramos 2010), AA detector (Vysniauskas 2009). Control flow kept 1:1 incl. the `else if` min/max chain and the image-border zero-sibling bonus. | done (ported) |
| `t2` luma delta mean/max | pixelmatch `rgb2y` on white-blended RGBA (0..255 scale) | done |
| `batch` runner + markdown table + failure heatmaps | this crate | done |
| Heatmap triptych `ref \| test \| overlay` (red = fatal, orange = excused, dim-gray base) | this crate | done |

## Dependency decisions

- `image` 0.25 with `default-features = false, features = ["png"]` (PNG only).
- `image-compare` 0.5 (validated: depends on `image` without default
  features, `itertools`, `rayon`, `thiserror` — no heavy codecs).
- `dify` REJECTED as a dependency: it exposes `dify::diff::get_results`, but
  its library target drags in its CLI deps (`anyhow`, `colored`, `getopts`),
  so the underlying pixelmatch algorithm was hand-ported instead (~180 lines
  incl. comments).
- `dssim` REJECTED: AGPL (per PLAN.md library map).

## Semantic notes / deviations

1. **Alpha is ignored in t1** (mismatch = any RGB channel delta >
   `--channel-tol`); canvas screenshots are opaque. The pixelmatch path (t2)
   handles alpha exactly like upstream (blend onto white).
2. **Edge-mask halo**: the spec'd mask ("3×3 neighborhood not uniform")
   inherently marks a 1-px halo around every color boundary, so a 1-px-shifted
   edge is excused even at `--edge-dilate 0`. Additionally, for diagonal
   edges an axis shift of k px is only ceil(k/2) chebyshev steps from the
   edge. The task sheet's illustrative test ("1-px-shifted diagonal fails at
   dilate 0") is therefore geometrically impossible under the spec'd mask;
   the in-repo test (`tests/synthetic.rs::t1_shifted_diagonal_edge_dilate_discrimination`)
   pins the actual semantics and exercises the dilate parameter with a 3-px
   shift (distance 2). Both mask and dilation use 8-neighbor (chebyshev)
   structuring elements.
3. **Dimension mismatch is a comparison FAILURE (exit 1), not a tool error**:
   a wrong-size render is a parity failure the rig must count; the report
   carries a `note` field. No heatmap is produced in that case.
4. **t2 without `--thresholds`/`--class` is report-only** (pass = `null`,
   exit 0); thresholds are supposed to come from the M0 noise-floor study.
5. **Batch statuses**: `info` (t2 report-only) never fails the run; `error`
   (unreadable image, unknown class) fails the run (exit 1) but manifest-level
   problems (bad pairs.json / thresholds file) are exit 2. Relative paths in
   pairs.json resolve against the manifest's directory. Failure heatmaps only
   (gui-plan: failure artifacts are for agent inspection).
6. **Worst clusters**: 8-connected components of ALL mismatched pixels
   (excused or not), top 10 by pixel count, ties broken by top-left position.

## Verification

- `tests/synthetic.rs` — generated fixtures: t1 identity/reflexivity, shifted
  diagonal vs dilate (with the chebyshev math pinned), interior-block veto
  regardless of ratio, channel tolerance, ratio gate, t2 blur monotonicity,
  threshold evaluation, pixelmatch AA-halo classification, heatmap geometry +
  colors, plus proptest reflexivity/dilation-monotonicity properties.
- `tests/cli.rs` — binary end-to-end: exit-code contract (0 pass / 1 fail /
  2 usage-or-IO), report JSON shapes, batch statuses/markdown/failure
  heatmaps, dimension-mismatch behavior.
