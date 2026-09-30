//! Embeds the kicad-rs git revision so `pcbnew.__kicad_rs_revision__` can
//! prove which Rust sources a wheel was built from. `KICAD_RS_GIT_REVISION`
//! overrides it (e.g. for builds from a source tarball).

use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=KICAD_RS_GIT_REVISION");

    let revision = std::env::var("KICAD_RS_GIT_REVISION").ok().unwrap_or_else(|| {
        let rev = Command::new("git")
            .args(["rev-parse", "HEAD"])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
            .unwrap_or_else(|| "unknown".to_owned());

        let dirty = Command::new("git")
            .args(["status", "--porcelain", "--untracked-files=no"])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| !o.stdout.is_empty())
            .unwrap_or(false);

        if dirty {
            format!("{rev}-dirty")
        } else {
            rev
        }
    });

    println!("cargo:rustc-env=KICAD_RS_GIT_REVISION={revision}");

    // Re-run when HEAD moves (branch switch or new commit).
    if let Ok(out) = Command::new("git").args(["rev-parse", "--git-dir"]).output() {
        let git_dir = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        if !git_dir.is_empty() {
            println!("cargo:rerun-if-changed={git_dir}/HEAD");
            println!("cargo:rerun-if-changed={git_dir}/index");
        }
    }
}
