//! The program these wallpapers were made for. Two players on one desktop would draw over each other.
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW, WM_CLOSE};
use windows::core::w;

fn window() -> Option<HWND> {
    unsafe { FindWindowW(w!("WPEEventWindow"), None) }.ok()
}

pub fn runs() -> bool {
    window().is_some()
}

/// Asks it to end, the way Windows does.
pub fn close() {
    if let Some(h) = window() {
        let _ = unsafe { PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)) };
    }
}
