//! How the player, the interface and commands talk to each other: small JSON messages between their windows.
use crate::screens::Screen;
use crate::settings::{Action, Do, Settings};
use formats::Result;
use formats::json::Value;
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, w};

/// A test has a player of its own, so that it never reaches the one in use.
pub const PLAYER_CLASS: &str = if cfg!(feature = "drive") { "SlabTestPlayer" } else { "SlabPlayer" };
pub const UI_CLASS: &str = "SlabInterface";
pub const SWITCH_CLASS: &str = "SlabSwitcher";
pub const SEARCH_CLASS: &str = "SlabSearch";
const MARK: usize = 0x5B1A_B001;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ask {
    /// The interface wants to hear about everything from now on.
    Hello,
    /// A change to the settings, as made by `settings::difference`.
    Change(Value),
    /// Shows a wallpaper or playlist on one screen, or everywhere.
    Show { screen: Option<String>, what: Action },
    Clear { screen: Option<String> },
    /// Changes options of the wallpapers now on one screen, or everywhere.
    Options { screen: Option<String>, values: serde_json::Map<String, Value> },
    Do(Action),
    /// Turns something on, off, or around.
    Pause(Option<bool>),
    Stop(Option<bool>),
    Mute(Option<bool>),
    Icons(Option<bool>),
    /// Plays a wallpaper in a window of its own.
    Window { folder: String, title: String, rect: [i32; 4] },
    CloseWindows,
    /// The files of a wallpaper changed.
    Reload(String),
    Quit,
}

/// How things are, for the interface.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct State {
    /// Only when they changed.
    pub settings: Option<Settings>,
    pub screens: Vec<Screen>,
    pub shown: Vec<Shown>,
    pub paused: bool,
    pub stopped: bool,
    pub icons_hidden: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Shown {
    /// Screen, or `*` for all of them.
    pub area: String,
    pub folder: String,
    pub loading: bool,
    pub what: Do,
    pub problem: Option<String>,
}

/// The player's window, if it is running.
pub fn player() -> Option<HWND> {
    unsafe { FindWindowW(&HSTRING::from(PLAYER_CLASS), None) }.ok()
}

/// Sends a message and waits until it was taken.
pub fn send(to: HWND, from: Option<HWND>, m: &impl Serialize) -> bool {
    let Ok(text) = serde_json::to_vec(m) else { return false };
    let c = COPYDATASTRUCT { dwData: MARK, cbData: text.len() as u32, lpData: text.as_ptr() as *mut _ };
    let mut answer = 0;
    let from = WPARAM(from.unwrap_or_default().0 as usize);
    let done = unsafe { SendMessageTimeoutW(to, WM_COPYDATA, from, LPARAM(&raw const c as isize), SMTO_ABORTIFHUNG, 5000, Some(&mut answer)) };
    done.0 != 0 && answer != 0
}

/// Reads a message inside a window procedure.
pub fn receive<T: for<'a> Deserialize<'a>>(l: LPARAM) -> Option<T> {
    let c = unsafe { (l.0 as *const COPYDATASTRUCT).as_ref() }?;
    if c.dwData != MARK || c.lpData.is_null() {
        return None;
    }
    let text = unsafe { std::slice::from_raw_parts(c.lpData.cast::<u8>(), c.cbData as usize) };
    serde_json::from_slice(text).ok()
}

thread_local! {
    static HEARD: RefCell<(Vec<State>, Option<Box<dyn Fn()>>)> = const { RefCell::new((Vec::new(), None)) };
}

unsafe extern "system" fn hear(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if m != WM_COPYDATA {
        return unsafe { DefWindowProcW(h, m, w, l) };
    }
    let Some(s) = receive::<State>(l) else { return LRESULT(0) };
    HEARD.with_borrow_mut(|(all, wake)| {
        all.push(s);
        if let Some(w) = wake {
            w();
        }
    });
    LRESULT(1)
}

/// The interface's end of the line. Belongs to a thread that handles window messages.
pub struct Link {
    window: HWND,
    pub state: State,
}

impl Link {
    /// `wake` is called whenever there is something new.
    pub fn open(wake: impl Fn() + 'static) -> Result<Self> {
        let window = hidden_window("SlabLink", Some(hear))?;
        HEARD.with_borrow_mut(|h| h.1 = Some(Box::new(wake)));
        let l = Self { window, state: State::default() };
        l.ask(&Ask::Hello)?;
        Ok(l)
    }

    /// Takes in what the player said. Returns whether that was anything, and whether the settings changed.
    pub fn listen(&mut self) -> (bool, bool) {
        let news = HEARD.with_borrow_mut(|h| std::mem::take(&mut h.0));
        let (some, mut changed) = (!news.is_empty(), false);
        for mut n in news {
            changed |= n.settings.is_some();
            n.settings = n.settings.or(self.state.settings.take());
            self.state = n;
        }
        (some, changed)
    }

    /// Starts the player again if it is gone.
    pub fn ask(&self, a: &Ask) -> Result<()> {
        let gone = player().is_none();
        let to = crate::player_window()?;
        if gone && *a != Ask::Hello {
            send(to, Some(self.window), &Ask::Hello);
        }
        if send(to, Some(self.window), a) { Ok(()) } else { Err("the player does not answer".into()) }
    }
}

/// Makes a window that is never seen and only gets messages.
pub fn hidden_window(class: &str, procedure: WNDPROC) -> Result<HWND> {
    let name = HSTRING::from(class);
    unsafe {
        let c = WNDCLASSW { lpfnWndProc: procedure, lpszClassName: windows::core::PCWSTR(name.as_ptr()), ..Default::default() };
        RegisterClassW(&c);
        CreateWindowExW(WS_EX_TOOLWINDOW, &name, w!("SLAB"), WS_POPUP, 0, 0, 0, 0, None, None, None, None).map_err(|e| e.to_string())
    }
}

/// Understands `slab -control <command> ...` with the names the original uses, so existing shortcuts keep working.
pub fn command(a: &[String]) -> Option<Ask> {
    let value = |k: &str| a.iter().position(|x| x.eq_ignore_ascii_case(k)).and_then(|i| a.get(i + 1)).cloned();
    let number = |k: &str| value(k).and_then(|v| v.parse::<i32>().ok());
    let screen = value("-monitor").or(value("-screen"));
    Some(match a.first()?.to_lowercase().as_str() {
        "pause" => Ask::Pause(Some(true)),
        "play" => Ask::Pause(Some(false)),
        "stop" => Ask::Stop(Some(true)),
        "mute" => Ask::Mute(Some(true)),
        "unmute" => Ask::Mute(Some(false)),
        "hideicons" => Ask::Icons(Some(true)),
        "showicons" => Ask::Icons(Some(false)),
        "nextwallpaper" | "next" => Ask::Do(Action::Next),
        "previouswallpaper" | "previous" => Ask::Do(Action::Previous),
        "screenshot" => Ask::Do(Action::Screenshot),
        "openswitcher" => Ask::Do(Action::Switcher),
        "opensearch" => Ask::Do(Action::Search),
        "openplaylist" => Ask::Show { screen, what: Action::Playlist(value("-playlist")?) },
        "openprofile" => Ask::Do(Action::Profile(value("-profile")?)),
        "closewallpaper" if value("-location").is_some() => Ask::CloseWindows,
        "closewallpaper" => Ask::Clear { screen },
        "openwallpaper" => {
            let folder = crate::settings::key(&crate::wall::folder(&std::path::absolute(value("-file")?).ok()?));
            match value("-playInWindow") {
                Some(title) => {
                    Ask::Window { folder, title, rect: [number("-x").unwrap_or(100), number("-y").unwrap_or(100), number("-width").unwrap_or(1280), number("-height").unwrap_or(720)] }
                }
                None => Ask::Show { screen, what: Action::Wallpaper(folder) },
            }
        }
        "applyproperties" => {
            // The original wraps the JSON as `RAW~(...)~END`.
            let text = value("-properties")?;
            let text = text.trim().strip_prefix("RAW~(").and_then(|t| t.strip_suffix(")~END")).unwrap_or(&text);
            Ask::Options { screen, values: serde_json::from_str(text).ok()? }
        }
        "quit" => Ask::Quit,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands() {
        let c = |s: &str| command(&s.split(' ').map(str::to_owned).collect::<Vec<_>>());
        assert_eq!(c("pause"), Some(Ask::Pause(Some(true))));
        assert_eq!(c("openPlaylist -playlist Night -monitor 1"), Some(Ask::Show { screen: Some("1".into()), what: Action::Playlist("Night".into()) }));
        assert_eq!(c("openSwitcher"), Some(Ask::Do(Action::Switcher)));
        assert_eq!(c("openSearch"), Some(Ask::Do(Action::Search)));
        assert_eq!(c("openWallpaper"), None);
        assert_eq!(c("nonsense"), None);
        let values = serde_json::from_str(r#"{"rate":2}"#).unwrap();
        assert_eq!(c(r#"applyProperties -properties RAW~({"rate":2})~END"#), Some(Ask::Options { screen: None, values }));
        assert_eq!(c("applyProperties -properties {broken"), None);
        let Some(Ask::Window { folder, rect, .. }) = c(r"openWallpaper -file C:\none\x\scene.pkg -playInWindow t -width 640") else { panic!() };
        assert_eq!((folder.as_str(), rect), (r"C:\none\x", [100, 100, 640, 720]));
    }
}
