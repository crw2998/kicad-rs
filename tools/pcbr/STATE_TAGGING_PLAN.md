# pcbr state tagging & restore — design plan

Status: proposal (not implemented). Authored after the rvE routing run exposed
that pcbr's `undo` is untrustworthy by design.

## 1. Motivation — the bug we hit

During the rvE route, the agent re-routed two camera nets, hit 36 conflicts, and
tried to `undo` back to a known-good state. It couldn't:

- `undo --count N` pops **raw file snapshots**, and one agent action emits many
  (a single chained command produced 7). There is no way to address a *logical*
  state — only to guess a count — so the agent over-undid, made GND worse, and
  fell back to manual `cp _allsignals.bak.kicad_pcb` file backups.
- **Fill state is inconsistent across snapshots.** `fill` rewrites the board but
  doesn't snapshot; the *next* structural op then snapshots the *filled* board.
  So whether a snapshot carries pour copper depends on history (provable on disk:
  `0126-via` 562 KB filled vs `0127-freeze` 240 KB unfilled). A restored state
  doesn't reproduce its old `conflicts`/`status` numbers without a manual re-fill
  — i.e. no trustworthy "did the undo land where I wanted?" signal.
- Secondary: `next_snapshot_index = max(existing)+1` regresses and **reuses**
  numbers after undo, contradicting the "monotonic, never reused" comment
  (`route.rs:401`) and making snapshot names useless as references.

The agent's own workaround — explicit, named `cp` checkpoints — is the tell:
**it wants addressable, named, restorable states.** This plan gives it that.

## 2. Goals

1. After any write, the agent can **revert to the result of that write by name** —
   especially the *last good* write, which it often only discovers was good (or
   bad) one write later, after a check.
2. The history is **quality-annotated**: each state carries the metrics that were
   measured against it (routed/101, conflicts, drc breakdown).
3. **Deterministic restore**: restoring a tag reproduces the exact board and its
   numbers — no fill-state ambiguity.
4. References are **memorable and collision-free** (no index reuse).
5. Additive — the existing `undo`/`undo --count` path keeps working.

## 3. Design

### 3.1 Every write mints one result tag  *(the core addition)*

Every mutating `pcbr` command — `route`, `route-net`, `autoroute`, `rip`, `via`,
`remove-via`, `freeze`/`--thaw`, `fill`, `place`, `init`, `zone`, plus `restore`
and `undo` themselves — on success mints **exactly one tag** naming the board
state *after that write completes*.

- **One tag per write invocation = the committed overall result**, NOT the
  intermediate snapshots a single command may take internally (e.g. PNS
  shove/walk steps inside one `route`). Those stay internal/transient.
- The tag's snapshot is the **exact board bytes** after the write. Because the
  filled state is captured verbatim per tag, restoring is deterministic and the
  ±320 KB fill oscillation disappears (see §3.5).
- Emitted in the command's output: a human line `tagged: brave-otter-42` and, in
  `--json`, `"tag": "brave-otter-42"` plus `"parent": "<prev tag>"`.

So a chained 7-write action produces 7 tags (one per write). To revert the whole
experiment the agent restores the tag from *before* it started — which it already
holds, as the result tag of the previous write. The L803 scenario becomes:
`route → fill → drc (good, current tag = X) → [experiment: 7 writes] → drc (bad)
→ restore X`. No counting.

### 3.2 Tag names — random `<adjective>-<noun>-<NN>`

e.g. `brave-otter-42`, `lucky-anvil-07`, `amber-finch-91`. Drawn from curated
adjective/noun wordlists + a two-digit suffix (collision-resistant: adj × noun ×
100). Memorable for the agent to reference, and **random names structurally fix
the index-reuse bug** — no sequence to regress. (Use Rust `rand`; the suffix
keeps names unique if the same adj-noun pair recurs.)

### 3.3 Checks annotate the current tag (quality metadata)

Read-only verifications — `drc`, `conflicts`, `status`, `netcheck` — do **not**
mint a new tag (no new state). They report the **current** tag and write their
metrics into that tag's sidecar:

```
current: brave-otter-42  routed 71/101  conflicts 0  drc 2e/63w
  (track_dangling 0  annular 0  starved_thermal 0)
```

So a tag accrues quality as it's checked, and the history list can show "the last
state where dangling was 0."

### 3.4 New / changed commands

- `pcbr restore <tag>` — restore that state's exact bytes. Deterministic; no
  re-fill needed (the snapshot is already in its checked fill state). New writes
  continue from there (their `parent` = `<tag>`); abandoned tags remain
  addressable (history is a DAG, but the UX is just "restore any tag").
- `pcbr tags` / `pcbr history [--json]` — list, newest first: `tag, op,
  parent, routed, conflicts, drc(e/w + key categories), pinned?, timestamp`.
- `pcbr checkpoint <name>` *(optional sugar)* — human alias for the current tag +
  pin it (a named milestone like the old `_allsignals.bak`).
- `pcbr undo` — convenience = `restore <parent of current>`. Kept; `--count N`
  kept for back-compat but de-emphasised in favour of `restore <tag>`.

### 3.5 Fill consistency — resolves root cause #2

Once restore is **tag-based** rather than count-based, the §8.1 special-case
("`fill` doesn't snapshot, so undo skips it") is no longer needed and can be
retired: `fill` mints a tag like any other write, and every tag captures exact
bytes. Restoring any tag reproduces its measured numbers. (Trade-off: filled
snapshots are ~560 KB; see §3.6.)

### 3.6 Pinning & cap

- Cap *auto* tags at N (e.g. 60), evicting oldest first.
- **Never evict**: checkpointed (named) tags, and the last K *verified-clean*
  tags (e.g. conflicts==0). So states worth returning to survive the cap — the
  failure mode where the cap silently drops the snapshot you were counting on.
- `pcbr history --prune` to GC abandoned/unpinned tags on demand.

### 3.7 JSON-first

All of the above in `--json`, since the agent drives pcbr programmatically and
must parse tags/metrics reliably (it currently scrapes text).

## 4. What it fixes (mapped to the diagnosis)

| diagnosis root cause | fix |
|---|---|
| `undo --count` addresses file snapshots, not logical states | per-write tags + `restore <tag>` |
| one action = many snapshots → guess N | one tag per write; revert by name |
| fill-state inconsistency → numbers don't reproduce | exact-bytes-per-tag; retire §8.1 hack |
| index reuse / false "monotonic" comment | random names; delete the comment |
| cap can evict the state you wanted | pin verified-clean + named tags |

## 5. Implementation sketch

- New module `tools/pcbr/src/state_tag.rs`: wordlist + `mint_tag()`, the
  `.history/<tag>.kicad_pcb` + `.history/<tag>.json` sidecar (`{op, args, parent,
  ts, metrics}`), and a small `.history/tags.json` index (ordered tag list + HEAD
  + pins).
- Snapshot call site already exists (`route.rs:384` area) — have it return the
  minted tag and write the sidecar; replace `next_snapshot_index` (`route.rs:422`).
- `main.rs`: `restore`, `tags`/`history`, `checkpoint`; thread the tag into each
  write command's success output (text + JSON).
- Checks (`metrics.rs` drc/status/conflicts; netcheck) annotate the HEAD tag's
  sidecar with measured metrics.
- Tests: a `route → checkpoint → bad writes → restore` reproduces exact bytes +
  metrics; cap evicts auto but not pinned/verified; random-name uniqueness.

## 6. Open decisions

- Should `autoroute` (which lays many nets in one call) mint one tag or one per
  net? Proposal: **one** (it's one logical write/result), consistent with §3.1.
- Keep `undo --count`, or deprecate once `restore` lands? Proposal: keep for one
  release, document `restore` as preferred.
- Sidecar metrics: store the full drc JSON, or just the category counts?
  Proposal: counts + the headline (cheap, enough to choose a restore target).
- History DAG: expose branches/`forward`, or keep it implicit? Proposal: implicit
  — `tags` lists everything; no branch UX needed.
