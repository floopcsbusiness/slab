//! The icon next to the clock.
use crate::host::TRAY;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

pub const OPEN: u32 = 1;
pub const PAUSE: u32 = 2;
pub const STOP: u32 = 3;
pub const MUTE: u32 = 4;
pub const NEXT: u32 = 5;
pub const PREVIOUS: u32 = 6;
pub const ICONS: u32 = 7;
pub const QUIT: u32 = 8;

pub struct Tray {
    window: HWND,
}

/// The program's own icon.
pub fn icon() -> HICON {
    unsafe {
        let own = GetModuleHandleW(None).ok().and_then(|m| LoadIconW(Some(m.into()), PCWSTR(1 as _)).ok());
        own.or_else(|| LoadIconW(None, IDI_APPLICATION).ok()).unwrap_or_default()
    }
}

impl Tray {
    pub fn new(window: HWND) -> Self {
        let t = Self { window };
        t.add();
        t
    }

    fn data(&self) -> NOTIFYICONDATAW {
        let mut d = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.window,
            uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: TRAY,
            hIcon: icon(),
            ..Default::default()
        };
        "SLAB".encode_utf16().enumerate().for_each(|(i, c)| d.szTip[i] = c);
        d
    }

    /// Do this again when Explorer restarts.
    pub fn add(&self) {
        let _ = unsafe { Shell_NotifyIconW(NIM_ADD, &self.data()) };
    }

    pub fn remove(&self) {
        let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &self.data()) };
    }

    /// Shows the menu; the choice arrives as `WM_COMMAND`.
    pub fn menu(&self, paused: bool, stopped: bool, muted: bool, playlist: bool, icons_hidden: bool) {
        unsafe {
            let Ok(m) = CreatePopupMenu() else { return };
            let add = |id: u32, text: PCWSTR| _ = AppendMenuW(m, if id == 0 { MF_SEPARATOR } else { MF_STRING }, id as usize, text);
            add(OPEN, w!("Open SLAB"));
            add(0, w!(""));
            if playlist {
                add(NEXT, w!("Next wallpaper"));
                add(PREVIOUS, w!("Previous wallpaper"));
            }
            add(PAUSE, if paused { w!("Resume") } else { w!("Pause") });
            add(STOP, if stopped { w!("Start") } else { w!("Stop") });
            add(MUTE, if muted { w!("Unmute") } else { w!("Mute") });
            add(ICONS, if icons_hidden { w!("Show desktop icons") } else { w!("Hide desktop icons") });
            add(0, w!(""));
            add(QUIT, w!("Quit"));
            let _ = SetMenuDefaultItem(m, OPEN, 0);
            let mut p = POINT::default();
            let _ = GetCursorPos(&mut p);
            // Otherwise the menu would stay open when something else is clicked.
            let _ = SetForegroundWindow(self.window);
            let _ = TrackPopupMenu(m, TPM_RIGHTBUTTON, p.x, p.y, None, self.window, None);
            let _ = PostMessageW(Some(self.window), WM_NULL, Default::default(), Default::default());
            let _ = DestroyMenu(m);
        }
    }
}
