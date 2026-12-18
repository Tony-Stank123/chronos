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
    println!("cargo:rerun-if-changed=Cargo.toml");
    let dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let out = dir.join("chronos.res");
    // the version shown in the file's Properties comes from Cargo.toml, so it can't fall behind
    let v = env::var("CARGO_PKG_VERSION").unwrap();
    let n = |k: &str| env::var(k).unwrap_or_else(|_| "0".into());
    let numbers = format!("{},{},{},0", n("CARGO_PKG_VERSION_MAJOR"), n("CARGO_PKG_VERSION_MINOR"), n("CARGO_PKG_VERSION_PATCH"));
    fs::write(dir.join("version.h"), format!("#define VER_NUM {numbers}\n#define VER_STR \"{v}\"\n")).unwrap();
    if let Some(rc) = find_rc() {
        let status =
            Command::new(rc).current_dir("assets").arg("/nologo").arg("/i").arg(&dir).arg("/fo").arg(&out).arg("chronos.rc").status();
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
