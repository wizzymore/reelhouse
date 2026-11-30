//! Build the web UI at compile time and place it in `web/` next to the
//! server binary (`target/<profile>/web`), where the server serves it from.
//!
//! Debug builds (`cargo build`, `cargo run`) include the TanStack Query
//! devtools in the UI; release builds don't.
//!
//! Set `REELHOUSE_SKIP_WEB_BUILD=1` to skip this (e.g. CI jobs without Node);
//! pass `--web-dir` at runtime to serve a UI from elsewhere.

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    // Two levels up from crates/server. (Not canonicalize(): on Windows that
    // yields `\\?\C:\…` paths, which Node tools reject.)
    let root = manifest
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf();
    let web = root.join("web");

    println!("cargo::rerun-if-env-changed=REELHOUSE_SKIP_WEB_BUILD");
    for p in [
        "web/src",
        "web/index.html",
        "web/package.json",
        "web/vite.config.js",
        "vite.config.ts",
        "pnpm-lock.yaml",
    ] {
        println!("cargo::rerun-if-changed={}", root.join(p).display());
    }
    if env::var_os("REELHOUSE_SKIP_WEB_BUILD").is_some_and(|v| v != "0") {
        return;
    }

    let out = profile_dir().join("web");
    // Re-run if someone deletes the built UI from target/.
    println!(
        "cargo::rerun-if-changed={}",
        out.join("index.html").display()
    );

    if !web.join("node_modules").is_dir() {
        run(
            pnpm()
                .args(["install", "--frozen-lockfile"])
                .current_dir(&root),
            "pnpm install",
        );
    }
    run(
        pnpm()
            .args([
                "exec",
                "vp",
                "build",
                "--emptyOutDir",
                "--logLevel",
                "warn",
                "--outDir",
            ])
            .arg(&out)
            .env("VITE_DEVTOOLS", if debug_build() { "1" } else { "0" })
            .current_dir(&web),
        "vp build",
    );
}

/// A debug profile build (`cargo build` without `--release`).
fn debug_build() -> bool {
    env::var("PROFILE").is_ok_and(|p| p == "debug")
}

/// `pnpm`. On Windows it is a `pnpm.cmd` script, which `Command` only finds
/// through the shell.
fn pnpm() -> Command {
    if cfg!(windows) {
        let mut c = Command::new("cmd");
        c.args(["/C", "pnpm"]);
        c
    } else {
        Command::new("pnpm")
    }
}

/// `target/<profile>` (or `target/<triple>/<profile>`): the directory the
/// binary lands in. OUT_DIR is inside its `build/` folder, as
/// `build/<pkg>-<hash>/out` (Cargo < 1.98) or `build/<pkg>/<hash>/out`
/// (newer), so look for that folder rather than counting levels.
fn profile_dir() -> PathBuf {
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    out.ancestors()
        .find(|p| p.file_name().is_some_and(|n| n == "build"))
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .unwrap_or_else(|| panic!("unexpected OUT_DIR layout: {}", out.display()))
}

fn run(cmd: &mut Command, what: &str) {
    match cmd.status() {
        Ok(s) if s.success() => {}
        Ok(s) => panic!(
            "{what} failed ({s}). Set REELHOUSE_SKIP_WEB_BUILD=1 to build without the web UI."
        ),
        Err(e) => panic!(
            "could not run {what}: {e}. Install Node and pnpm, or set REELHOUSE_SKIP_WEB_BUILD=1 to build without the web UI."
        ),
    }
}
