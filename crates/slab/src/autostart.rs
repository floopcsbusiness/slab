//! Starting together with Windows.
use windows::Win32::System::Registry::*;
use windows::core::{HSTRING, PCWSTR, w};

const RUN: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const NAME: PCWSTR = w!("Slab");

/// Only an installed copy registers itself, so test builds leave Windows alone.
pub fn set(on: bool) {
    let Ok(exe) = std::env::current_exe() else { return };
    if !crate::install::is_installed(&exe) {
        return;
    }
    unsafe {
        if on {
            let line = HSTRING::from(format!("\"{}\" --player", exe.display()));
            let bytes = (line.len() + 1) * 2;
            let _ = RegSetKeyValueW(HKEY_CURRENT_USER, RUN, NAME, REG_SZ.0, Some(line.as_ptr().cast()), bytes as u32);
        } else {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, NAME);
        }
    }
}
