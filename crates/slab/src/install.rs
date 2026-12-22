//! Puts the program where Windows expects programs, and takes it away again. Only touches the user's own folders.
use crate::control;
use formats::Result;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoInitializeEx, CoTaskMemFree, COINIT_APARTMENTTHREADED, IPersistFile};
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Shell::{FOLDERID_Programs, IShellLinkW, KF_FLAG_DEFAULT, SHGetKnownFolderPath, ShellLink};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};
use windows::core::{HSTRING, Interface, PCWSTR, w};

const ENTRY: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Slab");
/// Everything that belongs to the program besides itself.
const PARTS: [&str; 2] = ["slab-steam.exe", "steam_api64.dll"];

fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join(r"Programs\Slab")
}

pub fn is_installed(exe: &Path) -> bool {
    exe.parent().is_some_and(|p| p == home())
}

fn shortcut() -> Result<PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(&FOLDERID_Programs, KF_FLAG_DEFAULT, None).map_err(|e| e.to_string())?;
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as _));
        Ok(PathBuf::from(s).join("SLAB.lnk"))
    }
}

/// Asks the running player and interface to end, and waits for them.
fn stop() -> Result<()> {
    let t = Instant::now();
    loop {
        let mut left = false;
        for class in [control::PLAYER_CLASS, control::UI_CLASS, control::SWITCH_CLASS] {
            if let Ok(h) = unsafe { windows::Win32::UI::WindowsAndMessaging::FindWindowW(&HSTRING::from(class), None) } {
                left = true;
                let _ = unsafe { PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)) };
            }
        }
        if !left {
            // The window goes a moment before the program does.
            std::thread::sleep(Duration::from_millis(400));
            return Ok(());
        }
        if t.elapsed() > Duration::from_secs(10) {
            return Err("SLAB is still running and does not close".into());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

pub fn install() -> Result<()> {
    let own = std::env::current_exe().map_err(|e| e.to_string())?;
    let (from, to) = (own.parent().ok_or("no folder")?, home());
    let target = to.join("slab.exe");
    if !is_installed(&own) {
        stop()?;
        std::fs::create_dir_all(&to).map_err(|e| format!("{}: {e}", to.display()))?;
        let copy = |a: &Path, b: &Path| std::fs::copy(a, b).map(|_| ()).map_err(|e| format!("{}: {e}", b.display()));
        copy(&own, &target)?;
        for p in PARTS.iter().filter(|p| from.join(p).is_file()) {
            copy(&from.join(p), &to.join(p))?;
        }
        // Screensavers are ordinary programs with another ending. A second name costs no space.
        let saver = to.join("SLAB.scr");
        let _ = std::fs::remove_file(&saver);
        std::fs::hard_link(&target, &saver).or_else(|_| std::fs::copy(&target, &saver).map(|_| ())).map_err(|e| e.to_string())?;
    }
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let make = || -> windows::core::Result<()> {
            let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_ALL)?;
            l.SetPath(&HSTRING::from(target.as_path()))?;
            l.SetWorkingDirectory(&HSTRING::from(to.as_path()))?;
            l.SetDescription(w!("Live wallpapers"))?;
            l.cast::<IPersistFile>()?.Save(&HSTRING::from(shortcut().unwrap_or_default().as_path()), true)
        };
        make().map_err(|e| format!("Start menu: {e}"))?;
    }
    // The screensaver is a second name for the same file.
    let size = std::fs::read_dir(&to).into_iter().flatten().flatten().filter(|f| f.file_name() != "SLAB.scr").filter_map(|f| f.metadata().ok()).map(|m| m.len()).sum::<u64>() / 1024;
    let quoted = |arg: &str| format!("\"{}\" {arg}", target.display());
    for (name, value) in [
        ("DisplayName", "SLAB".to_owned()),
        ("DisplayVersion", env!("CARGO_PKG_VERSION").into()),
        ("Publisher", "SLAB".into()),
        ("DisplayIcon", target.display().to_string()),
        ("InstallLocation", to.display().to_string()),
        ("UninstallString", quoted("--uninstall")),
        ("QuietUninstallString", quoted("--uninstall")),
    ] {
        let v = HSTRING::from(value);
        let bytes = (v.len() as u32 + 1) * 2;
        unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, ENTRY, &HSTRING::from(name), REG_SZ.0, Some(v.as_ptr().cast()), bytes) }.ok().map_err(|e| e.to_string())?;
    }
    for (name, value) in [(w!("EstimatedSize"), size as u32), (w!("NoModify"), 1), (w!("NoRepair"), 1)] {
        let _ = unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, ENTRY, name, REG_DWORD.0, Some((&raw const value).cast()), 4) };
    }
    Ok(())
}

/// Removes the program. Settings and wallpapers stay, in case it comes back.
pub fn uninstall() -> Result<()> {
    stop()?;
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    crate::desk::restore_background();
    crate::autostart::set(false);
    saver_setting(false);
    if let Ok(s) = shortcut() {
        let _ = std::fs::remove_file(s);
    }
    let _ = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, ENTRY) };
    let _ = std::fs::remove_dir_all(crate::settings::cache());
    let dir = home();
    if is_installed(&std::env::current_exe().unwrap_or_default()) && dir.is_dir() {
        // A program cannot delete itself while it runs, so this waits until it is gone.
        let line = format!("/d /c ping -n 3 127.0.0.1 >nul & rd /s /q \"{}\"", dir.display());
        const NO_WINDOW: u32 = 0x0800_0000;
        let _ = std::process::Command::new("cmd.exe").raw_arg(line).current_dir(std::env::temp_dir()).creation_flags(NO_WINDOW).spawn();
    }
    Ok(())
}

/// Makes SLAB the Windows screensaver, or no longer.
pub fn saver_setting(on: bool) {
    let (key, name) = (w!(r"Control Panel\Desktop"), w!("SCRNSAVE.EXE"));
    let saver = home().join("SLAB.scr");
    unsafe {
        if on {
            let v = HSTRING::from(saver.as_path());
            let _ = RegSetKeyValueW(HKEY_CURRENT_USER, key, name, REG_SZ.0, Some(v.as_ptr().cast()), (v.len() as u32 + 1) * 2);
        } else if saver_active() {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, key, name);
        }
    }
}

/// Whether Windows uses SLAB as its screensaver.
pub fn saver_active() -> bool {
    let mut b = [0u16; 512];
    let mut n = size_of_val(&b) as u32;
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, w!(r"Control Panel\Desktop"), w!("SCRNSAVE.EXE"), RRF_RT_REG_SZ, None, Some(b.as_mut_ptr().cast()), Some(&mut n)) };
    r.is_ok() && String::from_utf16_lossy(&b[..(n as usize / 2).saturating_sub(1)]).to_lowercase().ends_with(r"\slab.scr")
}
