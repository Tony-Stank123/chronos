//! Per-user installation: copy the program, add shortcuts and register it with
//! Windows' "Installed apps" list. Nothing here needs administrator rights.

use std::fs;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree, IPersistFile};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_DWORD, REG_SZ, RegDeleteTreeW, RegSetKeyValueW};
use windows::Win32::UI::Shell::{FOLDERID_Desktop, FOLDERID_Programs, IShellLinkW, KF_FLAG_DEFAULT, SHGetKnownFolderPath, ShellLink};
use windows::core::{GUID, Interface, PCWSTR};

use crate::{commands::actions, util};

const SHORTCUT: &str = "Chronos Launcher.lnk";
const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\ChronosLauncher";

pub fn dir() -> PathBuf {
    if util::is_sandbox() {
        return util::data_dir().join("Programs");
    }
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(util::user_profile);
    local.join("Programs").join("ChronosLauncher")
}

pub fn exe() -> PathBuf {
    dir().join("chronos.exe")
}

fn same_file(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy())
}

/// Whether the program that is running is the installed copy.
pub fn running_installed() -> bool {
    std::env::current_exe().is_ok_and(|c| same_file(&c, &exe()))
}

pub fn installed() -> bool {
    exe().exists()
}

/// Offer installation to someone who just downloaded the exe and ran it.
pub fn should_offer() -> bool {
    !util::is_sandbox() && !installed() && !running_installed()
}

fn known_folder(id: &GUID, sandbox_name: &str) -> Option<PathBuf> {
    if util::is_sandbox() {
        let d = util::data_dir().join(sandbox_name);
        fs::create_dir_all(&d).ok()?;
        return Some(d);
    }
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s.map(PathBuf::from)
    }
}

/// Writes a .lnk file. The calling thread must have COM initialised.
fn write_shortcut(at: &Path, target: &Path) -> windows::core::Result<()> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        let t = util::wide_path(target);
        link.SetPath(util::pcw(&t))?;
        if let Some(parent) = target.parent() {
            let p = util::wide_path(parent);
            link.SetWorkingDirectory(util::pcw(&p))?;
        }
        link.SetDescription(windows::core::w!("Search files and apps, and arrange windows"))?;
        link.SetIconLocation(util::pcw(&t), 0)?;
        let file: IPersistFile = link.cast()?;
        let a = util::wide_path(at);
        file.Save(PCWSTR(a.as_ptr()), true)
    }
}

/// Puts a shortcut to Chronos on the desktop.
pub fn desktop_shortcut() -> Result<(), String> {
    let desktop = known_folder(&FOLDERID_Desktop, "Desktop").ok_or("The desktop folder wasn't found")?;
    let target = if installed() { exe() } else { std::env::current_exe().map_err(|e| e.to_string())? };
    write_shortcut(&desktop.join(SHORTCUT), &target).map_err(|e| e.message())
}

fn reg_set(name: &str, value: &str) {
    let key = util::wide(UNINSTALL_KEY);
    let name = util::wide(name);
    let data = util::wide(value);
    unsafe {
        let _ = RegSetKeyValueW(
            HKEY_CURRENT_USER,
            util::pcw(&key),
            util::pcw(&name),
            REG_SZ.0,
            Some(data.as_ptr() as *const _),
            (data.len() * 2) as u32,
        );
    }
}

fn reg_set_number(name: &str, value: u32) {
    let key = util::wide(UNINSTALL_KEY);
    let name = util::wide(name);
    unsafe {
        let _ = RegSetKeyValueW(HKEY_CURRENT_USER, util::pcw(&key), util::pcw(&name), REG_DWORD.0, Some(&value as *const _ as *const _), 4);
    }
}

/// Copies this program into place. The caller decides whether to relaunch from there.
pub fn install() -> Result<(), String> {
    let source = std::env::current_exe().map_err(|e| e.to_string())?;
    let target = exe();
    let first_install = !target.exists();
    fs::create_dir_all(dir()).map_err(|e| format!("Couldn't create the folder: {e}"))?;
    if !same_file(&source, &target) {
        fs::copy(&source, &target).map_err(|e| format!("Couldn't copy the program. Quit any running copy first. ({e})"))?;
    }
    let menu = known_folder(&FOLDERID_Programs, "StartMenu").ok_or("The Start menu folder wasn't found")?;
    write_shortcut(&menu.join(SHORTCUT), &target).map_err(|e| e.message())?;
    if !util::is_sandbox() {
        let quoted = format!("\"{}\"", target.display());
        reg_set("DisplayName", "Chronos Launcher");
        reg_set("DisplayVersion", env!("CARGO_PKG_VERSION"));
        reg_set("Publisher", "Chronos contributors");
        reg_set("DisplayIcon", &target.to_string_lossy());
        reg_set("InstallLocation", &dir().to_string_lossy());
        reg_set("UninstallString", &format!("{quoted} --uninstall"));
        reg_set("QuietUninstallString", &format!("{quoted} --uninstall --quiet"));
        reg_set_number("NoModify", 1);
        reg_set_number("NoRepair", 1);
        reg_set_number("EstimatedSize", fs::metadata(&target).map(|m| (m.len() / 1024) as u32).unwrap_or(1500));
    }
    // a launcher only helps if it is running: start with Windows unless turned off later.
    // On an update, keep the choice, and point an existing entry at this copy.
    if first_install || actions::startup_enabled() {
        actions::set_startup_to(&target, true);
    }
    Ok(())
}

/// Removes shortcuts, the start-up entry and the program. `data` also removes
/// settings and indexes.
pub fn uninstall(data: bool) {
    actions::set_startup(false);
    for (id, name) in [(&FOLDERID_Programs, "StartMenu"), (&FOLDERID_Desktop, "Desktop")] {
        if let Some(folder) = known_folder(id, name) {
            let _ = fs::remove_file(folder.join(SHORTCUT));
        }
    }
    if !util::is_sandbox() {
        let key = util::wide(UNINSTALL_KEY);
        unsafe {
            let _ = RegDeleteTreeW(HKEY_CURRENT_USER, util::pcw(&key));
        }
    }
    if data {
        let d = util::data_dir();
        // only ever delete a folder that is unmistakably ours
        if d.file_name().is_some_and(|n| n == "ChronosLauncher") {
            let _ = fs::remove_dir_all(d);
        }
    }
    let program = exe();
    if running_installed() {
        // a running exe can't delete itself, so a short-lived shell does it afterwards
        let script = format!("ping 127.0.0.1 -n 4 >nul & del /q \"{}\" & rmdir \"{}\"", program.display(), dir().display());
        let _ = Command::new("cmd").raw_arg(format!("/d /s /c \"{script}\"")).creation_flags(0x0800_0000).spawn();
    } else {
        let _ = fs::remove_file(&program);
        let _ = fs::remove_dir(dir());
    }
}
