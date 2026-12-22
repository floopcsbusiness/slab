//! Watches what else happens on the computer and decides whether wallpapers run.
use crate::screens::Screen;
use crate::settings::{Action, AppRule, Do, Rules, When};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, Interface, PWSTR};

/// Another program's window that covers a screen, or is in use.
#[derive(Clone, Debug, PartialEq)]
pub struct Other {
    pub exe: String,
    /// Position in the list of screens.
    pub screen: usize,
    pub focused: bool,
    pub maximized: bool,
    pub fullscreen: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    pub windows: Vec<Other>,
    pub running: HashSet<String>,
    /// Programs that can be heard right now.
    pub loud: HashSet<String>,
    pub battery: bool,
    /// The screens are off, or somebody else's desktop is showing.
    pub asleep: bool,
}

/// What a screen's wallpaper should do, whether anyone can see it, and what a rule wants to show instead.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Verdict {
    pub what: Do,
    pub hidden: bool,
    pub show: Option<Action>,
}

/// Rules for programs come first; the last one that fits wins. Otherwise the strongest general rule counts.
pub fn decide(rules: &Rules, apps: &[AppRule], view: &View, screen: usize) -> Verdict {
    let here = |w: &&Other| w.screen == screen;
    let hidden = view.asleep || view.windows.iter().filter(here).any(|w| w.maximized || w.fullscreen);
    if view.asleep && rules.asleep == Do::Stop {
        return Verdict { what: Do::Stop, hidden, show: None };
    }
    let near = |w: &&Other| !rules.per_screen || w.screen == screen;
    let mut v = Verdict { hidden, ..Default::default() };
    let fits = |r: &&AppRule| {
        let own = || view.windows.iter().filter(near).filter(|w| w.exe.eq_ignore_ascii_case(&r.exe));
        match r.when {
            When::Running => view.running.iter().any(|e| e.eq_ignore_ascii_case(&r.exe)),
            When::Focused => view.windows.iter().any(|w| w.focused && w.exe.eq_ignore_ascii_case(&r.exe)),
            When::Maximized => own().any(|w| w.maximized),
            When::Fullscreen => own().any(|w| w.fullscreen),
            When::Audio => view.loud.iter().any(|e| e.eq_ignore_ascii_case(&r.exe)),
        }
    };
    let mut fixed = None;
    for r in apps.iter().filter(fits) {
        match &r.what {
            Action::Run => fixed = Some(Do::Run),
            Action::Mute => fixed = Some(Do::Mute),
            Action::Pause => fixed = Some(Do::Pause),
            Action::Stop => fixed = Some(Do::Stop),
            a => v.show = Some(a.clone()),
        }
    }
    let general = [
        (view.windows.iter().any(|w| w.focused), rules.focused),
        (view.windows.iter().filter(near).any(|w| w.maximized), rules.maximized),
        (view.windows.iter().filter(near).any(|w| w.fullscreen), rules.fullscreen),
        (!view.loud.is_empty(), rules.audio),
        (view.battery, rules.battery),
        (view.asleep, rules.asleep),
    ];
    v.what = fixed.unwrap_or_else(|| general.iter().filter(|(on, _)| *on).map(|(_, d)| *d).max().unwrap_or_default());
    v
}

#[derive(Default)]
pub struct Watch {
    names: HashMap<u32, String>,
    named: Option<Instant>,
    running: (Option<Instant>, HashSet<String>),
    loud: (Option<Instant>, HashSet<String>),
}

struct Look<'a> {
    names: &'a mut HashMap<u32, String>,
    screens: &'a [Screen],
    front: HWND,
    out: Vec<Other>,
}

fn class(h: HWND) -> String {
    let mut b = [0u16; 64];
    let n = unsafe { GetClassNameW(h, &mut b) } as usize;
    String::from_utf16_lossy(&b[..n])
}

/// File name of a running program.
fn program(id: u32) -> String {
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id) else { return String::new() };
        let mut b = [0u16; 512];
        let mut n = b.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n).is_ok();
        let _ = CloseHandle(h);
        if ok { String::from_utf16_lossy(&b[..n as usize]).rsplit('\\').next().unwrap_or_default().to_owned() } else { String::new() }
    }
}

/// Parts of Windows itself that never count as another program.
fn furniture(class: &str) -> bool {
    matches!(
        class,
        "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "XamlExplorerHostIslandWindow" | "ForegroundStaging" | "MultitaskingViewFrame" | "TaskSwitcherWnd"
            | "Windows.UI.Core.CoreWindow" | "SlabPlayer" | "SlabWallpaper" | "#32768"
    )
}

unsafe extern "system" fn look(h: HWND, p: LPARAM) -> BOOL {
    let l = unsafe { &mut *(p.0 as *mut Look) };
    unsafe {
        if !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() {
            return true.into();
        }
        let focused = h == l.front;
        let zoomed = IsZoomed(h).as_bool();
        let mut r = RECT::default();
        let _ = GetWindowRect(h, &mut r);
        let mid = [(r.left + r.right) / 2, (r.top + r.bottom) / 2];
        let on = |s: &Screen| (s.rect[0]..s.rect[0] + s.rect[2]).contains(&mid[0]) && (s.rect[1]..s.rect[1] + s.rect[3]).contains(&mid[1]);
        let Some(i) = l.screens.iter().position(on) else { return true.into() };
        let s = l.screens[i].rect;
        let full = r.left <= s[0] && r.top <= s[1] && r.right >= s[0] + s[2] && r.bottom >= s[1] + s[3];
        if !focused && !zoomed && !full {
            return true.into();
        }
        // Overlays that let clicks through cover the screen without hiding it.
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
        let ghost = ex & (WS_EX_TRANSPARENT.0 | WS_EX_NOACTIVATE.0) != 0 || ex & WS_EX_TOOLWINDOW.0 != 0 && ex & WS_EX_LAYERED.0 != 0;
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4);
        if ghost || cloaked != 0 || furniture(&class(h)) {
            return true.into();
        }
        let mut id = 0;
        GetWindowThreadProcessId(h, Some(&mut id));
        // Our own interface does not stop what it is meant to control.
        let own = id == GetCurrentProcessId() || matches!(class(h).as_str(), crate::control::UI_CLASS | crate::control::SWITCH_CLASS | crate::control::SEARCH_CLASS);
        let exe = l.names.entry(id).or_insert_with(|| program(id)).clone();
        let maximized = zoomed && !full || zoomed && GetWindowLongPtrW(h, GWL_STYLE) as u32 & WS_CAPTION.0 == WS_CAPTION.0;
        l.out.push(Other { exe, screen: i, focused: focused && !own, maximized, fullscreen: full && !maximized });
    }
    true.into()
}

/// Programs with a window, for choosing one.
pub fn open_programs() -> Vec<String> {
    unsafe extern "system" fn add(h: HWND, p: LPARAM) -> BOOL {
        let out = unsafe { &mut *(p.0 as *mut std::collections::BTreeSet<String>) };
        unsafe {
            let (mut cloaked, mut id) = (0u32, 0);
            let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4);
            let tool = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0;
            if IsWindowVisible(h).as_bool() && cloaked == 0 && !tool && GetWindowTextLengthW(h) > 0 && !furniture(&class(h)) {
                GetWindowThreadProcessId(h, Some(&mut id));
                out.insert(program(id).to_lowercase());
            }
        }
        true.into()
    }
    let mut out = std::collections::BTreeSet::<String>::new();
    let _ = unsafe { EnumWindows(Some(add), LPARAM(&raw mut out as isize)) };
    out.into_iter().filter(|n| !n.is_empty() && n != "slab.exe").collect()
}

/// All running programs: id, parent's id, file name.
fn processes() -> Vec<(u32, u32, String)> {
    let mut out = Vec::new();
    unsafe {
        let Ok(s) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return out };
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(s, &mut e).is_ok();
        while more {
            let n = e.szExeFile.iter().position(|c| *c == 0).unwrap_or(0);
            out.push((e.th32ProcessID, e.th32ParentProcessID, String::from_utf16_lossy(&e.szExeFile[..n])));
            more = Process32NextW(s, &mut e).is_ok();
        }
        let _ = CloseHandle(s);
    }
    out
}

/// Programs that can be heard, except wallpapers.
fn loud() -> windows::core::Result<HashSet<String>> {
    let mut out = HashSet::new();
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let manager: IAudioSessionManager2 = devices.GetDefaultAudioEndpoint(eRender, eMultimedia)?.Activate(CLSCTX_ALL, None)?;
        let list = manager.GetSessionEnumerator()?;
        let mut all = None;
        for i in 0..list.GetCount()? {
            let s: IAudioSessionControl2 = list.GetSession(i)?.cast()?;
            let id = s.GetProcessId().unwrap_or(0);
            if s.GetState()? != AudioSessionStateActive || id == 0 || s.cast::<IAudioMeterInformation>()?.GetPeakValue()? < 1e-4 {
                continue;
            }
            let all = all.get_or_insert_with(processes);
            // Web wallpapers play sound from helpers of this program.
            let (mut at, mut ours) = (id, false);
            for _ in 0..6 {
                ours |= at == GetCurrentProcessId();
                match all.iter().find(|p| p.0 == at) {
                    Some(p) => at = p.1,
                    None => break,
                }
            }
            if !ours {
                out.extend(all.iter().find(|p| p.0 == id).map(|p| p.2.clone()));
            }
        }
    }
    Ok(out)
}

impl Watch {
    pub fn look(&mut self, screens: &[Screen], rules: &Rules, apps: &[AppRule], asleep: bool) -> View {
        let old = |t: Option<Instant>, s| t.is_none_or(|t| t.elapsed() > Duration::from_secs(s));
        if old(self.named, 60) {
            // Windows gives numbers of closed programs to new ones.
            self.names.clear();
            self.named = Some(Instant::now());
        }
        let mut l = Look { names: &mut self.names, screens, front: unsafe { GetForegroundWindow() }, out: Vec::new() };
        let _ = unsafe { EnumWindows(Some(look), LPARAM(&raw mut l as isize)) };
        let windows = l.out;
        if apps.iter().any(|a| a.when == When::Running) && old(self.running.0, 2) {
            self.running = (Some(Instant::now()), processes().into_iter().map(|p| p.2).collect());
        }
        if (rules.audio != Do::Run || apps.iter().any(|a| a.when == When::Audio)) && old(self.loud.0, 1) {
            self.loud = (Some(Instant::now()), loud().unwrap_or_default());
        }
        let mut p = SYSTEM_POWER_STATUS::default();
        let battery = rules.battery != Do::Run && unsafe { GetSystemPowerStatus(&mut p) }.is_ok() && p.ACLineStatus == 0;
        let loud = if rules.audio != Do::Run || apps.iter().any(|a| a.when == When::Audio) { self.loud.1.clone() } else { HashSet::new() };
        View { windows, running: self.running.1.clone(), loud, battery, asleep }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn other(exe: &str, screen: usize, how: &str) -> Other {
        Other { exe: exe.into(), screen, focused: how.contains('f'), maximized: how.contains('m'), fullscreen: how.contains('s') }
    }

    #[test]
    fn decisions() {
        let mut r = Rules::default();
        let mut v = View { windows: vec![other("a.exe", 0, "fm")], ..Default::default() };
        assert_eq!(decide(&r, &[], &v, 0), Verdict { what: Do::Pause, hidden: true, show: None });
        assert_eq!(decide(&r, &[], &v, 1).what, Do::Run);
        r.per_screen = false;
        assert_eq!(decide(&r, &[], &v, 1), Verdict { what: Do::Pause, hidden: false, show: None });
        r.focused = Do::Stop;
        assert_eq!(decide(&r, &[], &v, 1).what, Do::Stop);

        let rule = |exe: &str, when, what| AppRule { exe: exe.into(), when, what };
        let keep = [rule("A.EXE", When::Focused, Action::Run)];
        assert_eq!(decide(&r, &keep, &v, 0).what, Do::Run);
        let show = [rule("a.exe", When::Maximized, Action::Playlist("x".into())), rule("b.exe", When::Running, Action::Mute)];
        assert_eq!(decide(&r, &show, &v, 0).show, Some(Action::Playlist("x".into())));
        v.running.insert("B.exe".into());
        assert_eq!(decide(&r, &show, &v, 0).what, Do::Mute);
        v.asleep = true;
        assert_eq!(decide(&r, &keep, &v, 0).what, Do::Stop);
        assert!(decide(&r, &keep, &v, 1).hidden);
    }

    #[test]
    fn sees_this_computer() {
        let v = Watch::default().look(&crate::screens::list(), &Rules::default(), &[], false);
        assert!(v.windows.iter().filter(|w| w.focused).count() <= 1);
        assert!(processes().iter().any(|p| p.0 == std::process::id()));
        assert!(!program(std::process::id()).is_empty());
    }
}
