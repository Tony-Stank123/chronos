// Compiles assets/chronos.rc (icon + manifest + version info) with the Windows SDK resource compiler.
use std::{env, fs, path::PathBuf, process::Command};

fn find_rc() -> Option<PathBuf> {
    let base = PathBuf::from(env::var("ProgramFiles(x86)").ok()?).join(r"Windows Kits\10\bin");
    let mut versions: Vec<PathBuf> = fs::read_dir(base).ok()?.filter_map(|e| Some(e.ok()?.path())).collect();
    versions.sort();
    versions.into_iter().rev().map(|v| v.join(r"x64\rc.exe")).find(|p| p.exists())
}

fn main() {
    println!("cargo:rerun-if-changed=assets");
    let out = PathBuf::from(env::var("OUT_DIR").unwrap()).join("chronos.res");
    if let Some(rc) = find_rc() {
        let status = Command::new(rc).current_dir("assets").arg("/nologo").arg("/fo").arg(&out).arg("chronos.rc").status();
        if status.map(|s| s.success()).unwrap_or(false) {
            println!("cargo:rustc-link-arg-bins={}", out.display());
            println!("cargo:rustc-link-arg-bins=/MANIFEST:NO");
            return;
        }
    }
    // Fallback without the SDK resource compiler: embed just the manifest.
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap()).join(r"assets\app.manifest");
    println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}", manifest.display());
}
