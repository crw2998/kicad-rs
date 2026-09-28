# Try it: watch an agent edit a board, live

`pcbui serve` gives a human a **read-only browser view that follows a board file
as an LLM agent mutates it** through `pcbui` / `pcbr`. This is a copy-pasteable
walkthrough: build it, start the viewer, then run a short "agent" script in a
second terminal and watch the browser react to every command.

The viewer is genuinely read-only — it only ever *loads* boards the server
pushes. All mutation happens in the second terminal (the agent's side).

---

## 0. Prerequisites (fresh VM only)

Run the preflight first. It checks everything below and prints the exact fix for
anything missing — rather than letting a build fail minutes in with an error that
reads like a dependency bug:

```bash
scripts/check-env.sh
```

| Needs | Why | Fix |
|---|---|---|
| Rust ≥ 1.96 | apt's `rustc` is too old for this workspace | install rustup, then `export PATH="$HOME/.cargo/bin:$PATH"` |
| a C compiler | without one the build dies ~2 min in with "linker `cc` not found" | `apt-get install gcc libc6-dev` |
| KiCad footprint libraries | `pcbr init` resolves every footprint from them | `apt-get install kicad-footprints kicad-symbols` |
| python3-cairosvg | `pcbr render --out X.png` rasterises through it | `apt-get install python3-cairosvg` |

## 1. Build (once)

```bash
cd /root/workspace/kicad-rs

# (a) the browser app + wasm viewer (writes web/dist + web/pkg)
scripts/build-web.sh

# (b) the native tools (this box: one cargo at a time, no debuginfo)
CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 cargo build -p pcbui -p pcbr -j1

# (c) only for fab output: `pcbr gerbers`, `render-gerber` and `init --sch` shell
#     out to it. The crate lives in crates/kicad-cli/ but the PACKAGE is
#     kicad-cli-rs — `-p kicad-cli` fails, and cargo's similar-name hint points
#     at the unrelated `kicad-core`.
CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 cargo build -p kicad-cli-rs -j1
```

`kicad-cli-rs` lands next to `pcbr` in `target/debug/`, where `pcbr` finds it on
its own — no extra `PATH` step.

The binaries land in `target/debug/pcbui` and `target/debug/pcbr`. Put them on
`PATH` for convenience:

```bash
export PATH="$PWD/target/debug:$PATH"
```

## 2. Start the viewer (terminal 1)

Work on a throwaway copy of a demo board (bring the sibling project too, so DRC
uses its net-class clearances):

```bash
cp /usr/share/kicad/demos/interf_u/interf_u.kicad_pcb /tmp/trycam.kicad_pcb
cp /usr/share/kicad/demos/interf_u/interf_u.kicad_pro /tmp/trycam.kicad_pro

pcbui serve /tmp/trycam.kicad_pcb --port 8321
```

It binds `127.0.0.1:8321` (localhost only). Open <http://127.0.0.1:8321/> in a
browser — the follow viewer loads with `?follow=1` and a green "live" status bar.

**Remote box?** `pcbui serve` never binds a public interface. Forward the port
from your laptop instead:

```bash
ssh -L 8321:127.0.0.1:8321 you@remote-box   # then open http://127.0.0.1:8321/
```

## 3. Drive it like an agent (terminal 2)

Run these one at a time and watch terminal 1's `pushed seq=…` log and the
browser. `BRD=/tmp/trycam.kicad_pcb`; two stable interf_u footprint KIIDs are
used below.

```bash
BRD=/tmp/trycam.kicad_pcb
FP_A=00000000-0000-0000-0000-0000322d32a0   # a footprint on the board
FP_B=00000000-0000-0000-0000-000032307dc0   # another footprint
```

| # | command | what you should see in the browser |
|---|---------|-------------------------------------|
| 1 | `pcbui create $BRD text --at 150,105 --content HELLO --layer F.SilkS --tag` | Board re-renders instantly; the new "HELLO" silk text **flashes green** (added) for ~3 s; the **tag bar** shows a new `adjective-noun-NN` tag and the **History panel** gains a row. |
| 2 | `pcbui create $BRD footprint --lib /usr/share/kicad/footprints/Resistor_SMD.pretty/R_0805_2012Metric.kicad_mod --at 160,105 --ref R99 --value 10k --tag` | A new R_0805 footprint appears at (160,105) and **flashes green**; tag + history grow. |
| 3 | `pcbui act $BRD pcbnew.InteractiveEdit.rotateCw --items $FP_A --tag` | That footprint **rotates 90° CW** and **flashes cyan** (modified); tag + history grow. |
| 4 | `pcbui act $BRD pcbnew.InteractiveEdit.flip --items $FP_B --tag` | That footprint **flips to the back** and flashes cyan; tag + history grow. |
| 5 | Click **DRC** in the status bar (or tick **auto**) | The DRC engine runs; the status bar shows `DRC: N (E err / W warn)`; **marker arrows** appear at each violation and the **DRC side-panel** lists them. Click a row → the view pans to that violation. |
| 6 | `pcbr via --board $BRD --at 150,110 --net GND --via-size 0.8` | A GND via appears at (150,110) and flashes green. With **auto-DRC** on, the DRC count updates on its own. |
| 7 | `pcbr fill --board $BRD` | Copper zones re-pour (visible fill change) and flash; with auto-DRC on the count refreshes (thermal/clearance changes). |
| 8 | `pcbui undo $BRD` | The board steps **back** one history step (the most recent tagged mutation — here the `pcbr fill`, which auto-tags — is reverted); the History panel's highlighted "current" tag moves to the parent. |

## Notes

- **Read-only, always.** The DRC button and auto toggle only *read* the board;
  they never write it. Undo/redo and every mutation are the agent's (terminal 2).
- **Tags = history.** `--tag` on a `pcbui`/`pcbr` mutation mints a shared
  `.history/` state tag (in `/tmp/trycam.kicad_pcb.history/`). `pcbui undo`/`redo`
  walk that chain. The panel is a read-only view of it.
- **Multiple viewers** can follow the same board at once; each gets its own
  DRC/auto state.
- **DRC speed:** a debug build runs DRC unoptimized (seconds on a big board). A
  release `pcbui` (`cargo build --release -p pcbui`) is far faster; the run
  happens on a background thread either way, so the viewer never blocks.
- `interf_u` is a demo board; `pcbr via`/`fill` on it are just to make the view
  move — they are not meant to produce a manufacturable result.

---

# Project mode: follow the schematic too, and *present* it

`pcbui serve` also takes a whole project — a `.kicad_pro`, a project directory,
or a root `.kicad_sch` (siblings are found by stem, so `x.kicad_pro` brings in
`x.kicad_sch` and `x.kicad_pcb`). The browser then gets a **project navigator**
(every schematic page as a hierarchy tree, plus the board), and every sheet of
the hierarchy is watched like the board is:

- each page is rendered to SVG server-side (the same `kicad-sch-plot` path as
  `kicad-cli-rs sch export svg`) and re-rendered when any of its files change;
- torn writes are never shown (the whole hierarchy must load), `touch` and
  no-op rewrites are ignored, and a sheet file the root references but that
  doesn't exist yet is picked up when it appears;
- edited items flash (green added / cyan modified / red removed), edited pages
  get a ● in the tree, and with **jump to edited page** on, the view switches to
  whatever page the agent just changed.

```bash
pcbui serve /path/to/project.kicad_pro --port 8321     # or: pcbui serve /path/to/project/
```

## Presenter commands — same language from the browser and from the agent

What the linked browsers show is one shared view, driven by a small command
language. The agent uses `pcbui show`; the browser's tree, ◀ Prev / ↑ Up /
Next ▶ buttons and command box send the very same commands.

| command | effect |
|---|---|
| `sheet <page\|name\|/path/\|file>` (alias `page`) | show that schematic page |
| `sch` / `board` | switch to the schematic (last page shown) / the board |
| `next` / `prev` / `up` | step pages (then the board) / go to the parent sheet |
| `focus <REF> [sch\|board]` | zoom to a symbol or footprint and ring it (current view searched first) |
| `fit` | zoom the current view to fit |
| `say <text>` | caption banner shown to every viewer (`say` alone clears it) |
| `status` | read-only: what's shown (and who changed it last), pages with their refs, board footprints, viewer count |

```bash
export PCBUI_SERVE=127.0.0.1:8321        # or --port / --host on each call
pcbui show status
pcbui show say "Adding the input filter on the amplifier sheet"
pcbui show sheet /ampli_ht_vertical/
pcbui show focus C204
pcbui show focus R203 board
pcbui show next
```

- **Two-way.** A human clicking around changes the shared view too, and
  `pcbui show status` reports it (`last change by ui`), so an agent can see
  where the person is looking.
- **linked** (status bar, on by default): unticked, a viewer ignores the shared
  view and its clicks only move its own view; ticking it again snaps back.
- Raw API: `POST /api/cmd` with the command line (or `{"cmd": "…"}`) returns
  `{ok, message | error}`; `GET /api/state` is `status`. Keyboard:
  PageUp/PageDown = prev/next, `/` = command box, `f` = fit.
- `node harness/follow-view/ws-probe.mjs ws://127.0.0.1:8321/ws` prints every
  frame the server pushes — handy to see what an agent's edit produced.
