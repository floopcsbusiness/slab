//! Things around the wallpaper: icons, screenshots, and the still pictures Windows itself shows.
use crate::host::Host;
use crate::wall::Picture;
use std::path::PathBuf;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree};
use windows::Win32::UI::Shell::{DESKTOP_WALLPAPER_POSITION, DWPOS_FILL, DesktopWallpaper, FOLDERID_Pictures, IDesktopWallpaper, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, w};

fn icon_list() -> Option<windows::Win32::Foundation::HWND> {
    let mut found = None;
    let _ = unsafe { EnumWindows(Some(icons), windows::Win32::Foundation::LPARAM(&raw mut found as isize)) };
    found
}

/// Whether the desktop icons are hidden, by us or in Windows itself.
pub fn icons_hidden() -> bool {
    icon_list().is_some_and(|h| unsafe { GetWindowLongPtrW(h, GWL_STYLE) } as u32 & WS_VISIBLE.0 == 0)
}

/// Shows or hides the icons on the desktop.
pub fn show_icons(on: bool) {
    if let Some(h) = icon_list() {
        let _ = unsafe { ShowWindow(h, if on { SW_SHOW } else { SW_HIDE }) };
    }
}

unsafe extern "system" fn icons(h: windows::Win32::Foundation::HWND, out: windows::Win32::Foundation::LPARAM) -> windows::core::BOOL {
    unsafe {
        let list = FindWindowExW(Some(h), None, w!("SHELLDLL_DefView"), None).and_then(|v| FindWindowExW(Some(v), None, w!("SysListView32"), None));
        if let Ok(l) = list {
            *(out.0 as *mut Option<windows::Win32::Foundation::HWND>) = Some(l);
            return false.into();
        }
        true.into()
    }
}

/// The user's own picture folder.
pub fn pictures() -> PathBuf {
    if std::env::var_os("SLAB_HOME").is_some() {
        return crate::settings::home();
    }
    unsafe {
        SHGetKnownFolderPath(&FOLDERID_Pictures, KF_FLAG_DEFAULT, None).map_or_else(
            |_| crate::settings::home(),
            |p| {
                let s = p.to_string().unwrap_or_default();
                CoTaskMemFree(Some(p.0 as _));
                PathBuf::from(s)
            },
        )
    }
}

/// Saves a picture to the user's picture folder, in the background.
pub fn save_screenshot(title: &str, number: u32, p: Picture) {
    let clean: String = title.chars().map(|c| if c.is_control() || r#"\/:*?"<>|"#.contains(c) { ' ' } else { c }).take(60).collect();
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    let screen = if number > 1 { format!(" ({number})") } else { String::new() };
    let name = format!("{} {:04}-{:02}-{:02} {:02}.{:02}.{:02}{screen}.png", clean.trim(), t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond);
    std::thread::spawn(move || {
        if let Ok(png) = engine::gfx::encode_png(p.w, p.h, &p.rgba) {
            let _ = crate::settings::write(&pictures().join("SLAB").join(name), &png);
        }
    });
}

/// A new wallpaper is showing; Windows' own pictures follow if the user wants that.
pub fn changed(host: &Host, area: usize) {
    let g = host.general();
    if !g.background && !g.lock_screen {
        return;
    }
    let (background, lock) = (g.background, g.lock_screen && area == 0);
    let Some(p) = host.picture(area).and_then(|p| p.into_iter().next()) else { return };
    let ids = host.ids(area);
    std::thread::spawn(move || {
        let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED) };
        let Ok(png) = engine::gfx::encode_png(p.w, p.h, &p.rgba) else { return };
        // Windows ignores a changed file with the same name.
        let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let dir = crate::settings::home().join("still");
        let file = dir.join(format!("{area}-{n}.png"));
        if crate::settings::write(&file, &png).is_err() {
            return;
        }
        if background {
            let _ = set_background(&ids, &file);
        }
        if lock {
            let _ = set_lock_screen(&file);
        }
        for f in std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|f| f.path()) {
            let old = f.file_name().is_some_and(|f| f.to_string_lossy().starts_with(&format!("{area}-"))) && f != file;
            if old {
                let _ = std::fs::remove_file(f);
            }
        }
    });
}

fn text(p: windows::core::PWSTR) -> String {
    let s = unsafe { p.to_string() }.unwrap_or_default();
    unsafe { CoTaskMemFree(Some(p.0 as _)) };
    s
}

fn set_background(screens: &[String], file: &std::path::Path) -> windows::core::Result<()> {
    unsafe {
        let d: IDesktopWallpaper = CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL)?;
        // Remember the user's own pictures the first time: how they are placed, then screen and file by turns.
        let kept = crate::settings::home().join("own-background.txt");
        if !kept.exists() {
            let mut own = vec![d.GetPosition().map_or(DWPOS_FILL.0, |p| p.0).to_string()];
            for id in (0..d.GetMonitorDevicePathCount()?).filter_map(|i| d.GetMonitorDevicePathAt(i).ok()).map(text) {
                if let Ok(p) = d.GetWallpaper(&HSTRING::from(&id)) {
                    own.extend([id, text(p)]);
                }
            }
            crate::settings::write(&kept, own.join("\n").as_bytes()).map_err(|e| windows::core::Error::new(windows::Win32::Foundation::E_FAIL, e))?;
        }
        d.SetPosition(DWPOS_FILL)?;
        for s in screens {
            d.SetWallpaper(&HSTRING::from(s.as_str()), &HSTRING::from(file))?;
        }
        Ok(())
    }
}

/// Puts the user's own pictures back.
pub fn restore_background() {
    let kept = crate::settings::home().join("own-background.txt");
    let Ok(own) = std::fs::read_to_string(&kept) else { return };
    let (place, rest) = own.split_once('\n').unwrap_or((&own, ""));
    let back = || unsafe {
        let d: IDesktopWallpaper = CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL)?;
        d.SetPosition(DESKTOP_WALLPAPER_POSITION(place.parse().unwrap_or(DWPOS_FILL.0)))?;
        let lines: Vec<&str> = rest.split('\n').collect();
        for s in lines.chunks_exact(2) {
            // A screen may be gone by now.
            let _ = d.SetWallpaper(&HSTRING::from(s[0]), &HSTRING::from(s[1]));
        }
        windows::core::Result::Ok(())
    };
    if back().is_ok() {
        let _ = std::fs::remove_file(kept);
    }
}

fn set_lock_screen(file: &std::path::Path) -> windows::core::Result<()> {
    use windows::Storage::StorageFile;
    use windows::System::UserProfile::LockScreen;
    let f = StorageFile::GetFileFromPathAsync(&HSTRING::from(file))?.join()?;
    LockScreen::SetImageFileAsync(&f)?.join()
}
