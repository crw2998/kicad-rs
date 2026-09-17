#!/usr/bin/env bash
# Preflight: check this box has what `pcbr` / `kicad-cli-rs` need, BEFORE a
# multi-minute build fails with a misleading error.
#
# Every check runs (it does not stop at the first failure) and prints either
# `ok` or a MISSING line naming the exact fix; the script exits 1 if anything
# is missing. Run it first on a fresh VM.
#
# Why each item is here — each one was hit on a clean VM (see TRYIT.md §0):
#   cargo/rustc  rustup installs to ~/.cargo/bin, which a non-login shell may
#                not have on PATH; apt's rustc is too old for this workspace.
#   cc           with no C toolchain the build dies ~2 min in with
#                "linker `cc` not found" inside a proc-macro build script —
#                which reads like a dependency bug, not a missing compiler.
#   footprints   `pcbr init` resolves every footprint from the KiCad library.
#   cairosvg     `pcbr render --out X.png` rasterises through python3-cairosvg.
#
# Usage: scripts/check-env.sh
set -euo pipefail

MIN_RUST_MINOR=96   # the workspace needs Rust >= 1.96 (STATUS.md)
FP_DIR=/usr/share/kicad/footprints

missing=0
ok()   { printf '  ok       %s\n' "$1"; }
miss() { printf '  MISSING  %s\n           -> %s\n' "$1" "$2"; missing=$((missing + 1)); }

echo "kicad-rs environment preflight"

# --- Rust toolchain ---------------------------------------------------------
if command -v cargo >/dev/null 2>&1; then
    ok "cargo ($(cargo --version))"
elif [ -x "$HOME/.cargo/bin/cargo" ]; then
    miss "cargo is installed but not on PATH" \
         "export PATH=\"\$HOME/.cargo/bin:\$PATH\"   (and add it to your shell profile)"
else
    miss "cargo (Rust toolchain)" \
         "install rustup from https://rustup.rs   (apt's rustc is too old for this workspace)"
fi

if command -v rustc >/dev/null 2>&1; then
    ver=$(rustc --version | awk '{print $2}')   # e.g. 1.98.1 or 1.99.0-nightly
    major=${ver%%.*}
    rest=${ver#*.}
    minor=${rest%%.*}
    case "$major$minor" in
        ''|*[!0-9]*)
            miss "could not parse rustc version '$ver'" "check: rustc --version" ;;
        *)
            if [ "$major" -gt 1 ] || { [ "$major" -eq 1 ] && [ "$minor" -ge "$MIN_RUST_MINOR" ]; }; then
                ok "rustc $ver (>= 1.$MIN_RUST_MINOR)"
            else
                miss "rustc $ver is older than 1.$MIN_RUST_MINOR" "rustup update stable"
            fi ;;
    esac
fi

# --- C toolchain ------------------------------------------------------------
if command -v cc >/dev/null 2>&1; then
    ok "C compiler (cc)"
else
    miss "C compiler (cc) — the build otherwise fails with \"linker 'cc' not found\"" \
         "apt-get install gcc libc6-dev"
fi

# --- KiCad footprint library (pcbr init) ------------------------------------
if [ -d "$FP_DIR" ] && compgen -G "$FP_DIR/*.pretty" >/dev/null; then
    ok "KiCad footprint library ($FP_DIR)"
else
    miss "KiCad footprint library — \`pcbr init\` cannot resolve any footprint" \
         "apt-get install kicad-footprints kicad-symbols   (or point pcbr init --fp-dir at a library)"
fi

# --- python3-cairosvg (pcbr render PNG) -------------------------------------
if command -v python3 >/dev/null 2>&1 && python3 -c 'import cairosvg' >/dev/null 2>&1; then
    ok "python3-cairosvg (PNG rendering)"
else
    miss "python3-cairosvg — \`pcbr render --out X.png\` fails without it" \
         "apt-get install python3-cairosvg"
fi

echo
if [ "$missing" -eq 0 ]; then
    echo "all prerequisites present. Build the CLI tools with:"
    echo "  CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 cargo build -p pcbr -p kicad-cli-rs -j1"
    exit 0
fi
echo "$missing prerequisite(s) missing — fix the above before building."
exit 1
