//! Thin binary wrapper around the `kicad_cli_rs` library: mirrors
//! `APP_KICAD_CLI::OnRun` → `PGM_KICAD::OnPgmRun` (`kicad/kicad/kicad_cli.cpp`).

use std::io::Write;

// Native global allocator (mimalloc; root Cargo.toml note). Not on wasm32.
#[cfg(not(target_arch = "wasm32"))]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let output = kicad_cli_rs::run(&args);

    if !output.stdout.is_empty() {
        print!("{}", output.stdout);
        let _ = std::io::stdout().flush();
    }
    if !output.stderr.is_empty() {
        eprint!("{}", output.stderr);
        let _ = std::io::stderr().flush();
    }

    std::process::exit(output.code);
}
