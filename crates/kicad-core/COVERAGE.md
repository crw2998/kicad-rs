# kicad-core coverage

C++ source of truth: `/root/workspace/kicad` (KiCad master).

## C++ → Rust mapping

| C++ source / class | Rust module | Status |
|---|---|---|
| `include/kiid.h` + `common/kiid.cpp` — `KIID` | `src/kiid.rs` (`Kiid`) | **Ported**: default random-v4 ctor, nil ctor, string ctor (legacy 8-hex-digit timestamp path incl. short-string clamping, UUID parse with random fallback), `KIID(timestamp_t)`, `Clone`, `Hash` (via `derive(Hash)`), `IsLegacyTimestamp`, `AsLegacyTimestamp`, `AsString`/`AsStdString`, `AsLegacyTimestampString`, `SniffTest`, `CreateNilUuids`, `SeedGenerator`, `ConvertTimestampToUuid`, `Combine`, `Increment`, all comparison operators, `to_json`/`from_json` (as serde impls) |
| `include/kiid.h` — `KIID_PATH` | `src/kiid.rs` (`KiidPath`) | **Ported**: string ctor (split on `/`, skip empty), `MakeRelativeTo`, `EndsWith`, `AsString`, `==`, `<`/`>` (size-first ordering), `+=`/`+` |
| `include/kiid.h` — `KIID_NIL_SET_RESET` | `src/kiid.rs` (`KiidNilSetReset`) | **Ported** (RAII guard via `Drop`) |
| `include/kiid.h` — `niluuid` / `NilUuid()` | `src/kiid.rs` (`NIL_UUID`) | **Ported** |
| `include/base_units.h` — `EDA_IU_SCALE`, `GERB/PCB/PL/SCH_IU_PER_MM`, `gerbIUScale`/`pcbIUScale`/`drawSheetIUScale`/`schIUScale`/`unityScale`, `ARC_LOW_DEF(_MM)`/`ARC_HIGH_DEF(_MM)` | `src/base_units.rs` | **Ported** (incl. `IUTomm`, `mmToIU`, `MilsToIU`, `IUToMils`, `IUToNm`, `NmToIU`, all `const fn`) |
| `include/eda_units.h` + `common/eda_units.cpp` — `EDA_UNITS`, `EDA_DATA_TYPE`, `IsImperialUnit`, `IsMetricUnit`, `Mm2mils`, `Mils2mm`, `Mils2IU`, `GetScaleForInternalUnitType`, `UI::ToUserUnit`, `UI::FromUserUnit` | `src/eda_units.rs` | **Ported** |
| `include/eda_units.h` — `FetchUnitsFromString`, `GetText`/`GetLabel`, `FormatAngle`, `FormatInternalUnits`, `StringFromValue`, `MessageTextFromValue`, `DoubleValueFromString`, `ValueFromString` | — | **Deliberately omitted**: wx/UI/locale formatting layer, out of scope per task ("ignore wx/UI parts") |
| `libs/kimath/include/math/util.h` + `libs/kimath/src/math/util.cpp` — `KiROUND`, `KiCheckedCast`, `rescale<int>`, `rescale<int64_t>`, `sign`, `equals` | `src/math_util.rs` (`kiround`, `kiround_i64`, `ki_checked_cast`, `rescale_i32`, `rescale_i64`, `sign`, `equals`/`equals_with_epsilon`) | **Ported**. `kimathLogDebug`/`kimathLogOverflow` deliberately omitted: per task, the warning/assert behavior is reduced to the saturating result |
| `libs/core/include/core/minoptmax.h` — `MINOPTMAX<T>` | `src/minoptmax.rs` (`MinOptMax<T>`, default `T = i32`) | **Ported** (instantiable for `i32`, `i64`, `f64` via `MinOptMaxValue`) |
| `common/string_utils.cpp` — `StrNumCmp` | `src/string_utils.rs` (`str_num_cmp`, `str_num_cmp_ordering`) | **Ported** (exact algorithm, not a natord wrapper; see differences below) |
| `common/string_utils.cpp` — `WildCompareString` | `src/string_utils.rs` (`wild_compare_string`) | **Ported** (same backtracking pointer algorithm, per-char `towupper` case folding) |
| `common/string_utils.cpp` — everything else (escaping, `GetTrailingInt`, `ValueStringCompare`, HTML/markup helpers, ...) | — | **Deliberately omitted**: not in task scope (only natural sort + wildcard requested) |
| `libs/core/include/core/version_compare.h` + `src/version_compare.cpp` — `parseVersionString`, `compareVersionStrings` | `src/version_compare.rs` | **Ported** (incl. the `ver1.size() >= ver2.size()` prefix quirk; one terminating-behavior deviation, below) |

## Tests ported

| C++ test | Rust location |
|---|---|
| `qa/tests/common/test_kiid.cpp` — `Seeding`, `KiidPathTest`, `LegacyTimestamp`, `CombineDeterministic`, `CombineWithKnownValues`, `CombineUniqueness` (all 6 cases) | `src/kiid.rs::tests` |
| `qa/tests/common/test_kicad_string.cpp` — `NaturalNumberCompare` (all 34 case pairs, both case-sensitive and case-insensitive) | `src/string_utils.rs::tests::natural_number_compare` |
| `qa/tests/libs/kimath/math/test_util.cpp` — `test_rescale_int64` (all 48 cases) | `src/math_util.rs::tests::test_rescale_int64` |
| (no C++ QA suites exist for base_units.h, eda_units conversions, minoptmax.h, version_compare, WildCompareString, KiROUND) | new Rust tests covering the documented semantics in each module |

Property tests (`tests/prop.rs`, proptest): KIID string round-trip (uuid +
legacy timestamp + path), `Combine` self-inverse/commutativity, `StrNumCmp`
reflexivity / antisymmetry / transitivity on refdes-like generated strings,
and agreement with `natord` on plain refdes input.

## Semantic deviations

1. **`KIID::SeedGenerator` RNG** — the C++ seeds a thread-local
   `boost::mt19937`. The exact byte stream is not part of any file-format
   contract, so the RNG itself is not ported; the *semantics* are: after
   `Kiid::seed_generator(seed)` the per-thread KIID sequence is deterministic
   and reproducible (splitmix64-based, version-4/RFC-4122 bits set exactly as
   `boost::uuids::basic_random_generator` does). Seeded KiCad C++ and seeded
   kicad-rs produce *different* (but each internally reproducible) sequences.
2. **`KIID(timestamp_t)` uninitialized bytes** — the C++ constructor leaves
   uuid octets 0..12 uninitialized (UB); we zero them (matches the
   string-parse path, which value-initializes). `// NOTE(kicad parity)` in code.
3. **UUID string parsing** — C++ uses `boost::uuids::string_generator`
   (accepts hyphenated/braced/plain-hex forms, fairly lax about dash
   positions); Rust uses `uuid::Uuid::try_parse` (simple, hyphenated, braced,
   URN). Marginally malformed inputs that boost would accept and `uuid`
   rejects fall into the same fallback as in C++: a fresh random UUID — so no
   panic / error path differs, only which near-miss strings survive parsing.
4. **Float→int casts** — C++ `(int)` casts (in `mmToIU` etc.) and `llround`
   are UB out of range; Rust `as` saturates. This is the task-mandated
   reduction of the C++ warn+clamp behavior (`KiROUND` clamps explicitly in
   C++ anyway; the debug-assert/log side effects are dropped).
5. **`StrNumCmp` digit handling** — `wxIsdigit` is locale-dependent; we use
   ASCII digits (the C-locale behavior). Digit-run accumulation wraps in a C
   `int` in C++ (UB); reproduced with `wrapping_mul`/`wrapping_add`.
   Case-insensitive mode uses a `towupper`-style single-char uppercase
   (multi-char mappings like ß→SS are left unchanged, as `towupper` does).
6. **`parseVersionString` termination** — the C++ loop never advances past a
   character that is neither parseable-as-int nor `'.'` and therefore *hangs
   forever* on input like `"1.2b.3"`. We deviate: such a position contributes
   a `0` component and one character is skipped, so parsing always terminates
   (`"1.2b.3"` → `[1, 2, 0, 3]`). All terminating C++ behaviors (including
   `"1..2"` → `[1, 0, 2]` and out-of-range components → `0`) are identical.
7. **`KIID::Hash()`** — C++ uses `boost::hash_value` over the bytes; Rust
   derives `Hash` (different hash values, same uniqueness/equality
   semantics). Hash values never persist to files.

## StrNumCmp vs natord (why we didn't wrap natord)

Verified by `src/string_utils.rs::tests::differences_from_natord`:

- Leading zeros: KiCad `StrNumCmp("01", "1") == 0`; natord orders them
  (digit-run length tie-break), likewise `"01a"` vs `"1a"`.
- Case-insensitive flag: KiCad uppercases (`wxToupper`), natord's
  `compare_ignore_case` lowercases — symbols between `Z` and `a` (e.g. `_`)
  sort on opposite sides of letters.
- Overflow: KiCad wraps digit runs in a 32-bit `int`
  (`StrNumCmp("4294967296", "0") == 0`); natord compares arbitrary length.
- On plain refdes-style strings (`[A-Z]{1,2}[0-9]+`, no leading zeros) the
  two agree (property-tested).

## wasm32

Compiles for `wasm32-unknown-unknown`. `uuid` v4 needs a randomness source on
wasm; `Cargo.toml` adds a `cfg(target_arch="wasm32")` dependency override
enabling uuid's `js` feature (getrandom web backend via WebCrypto). No src
changes. See docs/wasm-io-audit.md.
