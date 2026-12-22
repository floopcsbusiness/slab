//! The player: a small program in the background that keeps every screen's wallpaper going.
use crate::control::{self, Ask, Shown, State};
use crate::music::{self, Listener};
use crate::rules::{Verdict, Watch, decide};
use crate::screens::{self, Screen};
use crate::settings::{self, ALL, Action, Change, Do, Layout, Playlist, Settings, Show};
use crate::tray::{self, Tray};
use crate::wall::{Music, News, Order, Setup, Snapshot, Spot, Wall};
use crate::{autostart, desk};
use engine::stage::TRANSITIONS;
use engine::window::Place;
use formats::Result;
use formats::json::{self, Map, Value};
use formats::project::Project;
use formats::steam::Library;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::Path;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Power::{POWERBROADCAST_SETTING, RegisterPowerSettingNotification};
use windows::Win32::System::RemoteDesktop::{NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification};
use windows::Win32::System::SystemServices::GUID_CONSOLE_DISPLAY_STATE;
use windows::Win32::UI::Input::KeyboardAndMouse::{HOT_KEY_MODIFIERS, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

enum Event {
    Ask(Ask, HWND),
    Tray(u32),
    Command(u32),
    Hotkey(usize),
    Look,
    Save,
    /// Screens were added, removed or changed.
    Screens,
    /// Explorer started again and took everything on the desktop with it.
    Explorer,
    Display(bool),
    Lock(bool),
    End,
}

thread_local! {
    static EVENTS: RefCell<VecDeque<Event>> = const { RefCell::new(VecDeque::new()) };
    static EXPLORER: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

const WAKE: u32 = WM_APP + 1;
pub const TRAY: u32 = WM_APP + 2;
const LOOK: usize = 1;
const SAVE: usize = 2;
const SCREENS: usize = 3;

/// Remembers an event and wakes the main loop, which sleeps through messages that were sent instead of posted.
fn push(h: HWND, e: Event) {
    EVENTS.with_borrow_mut(|q| q.push_back(e));
    let _ = unsafe { PostMessageW(Some(h), WAKE, WPARAM(0), LPARAM(0)) };
}

/// Only takes notes. The work happens in the main loop, because answering here could wait for a program that waits for us.
unsafe extern "system" fn procedure(h: HWND, m: u32, wp: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_COPYDATA => {
            let Some(ask) = control::receive::<Ask>(l) else { return LRESULT(0) };
            push(h, Event::Ask(ask, HWND(wp.0 as _)));
            return LRESULT(1);
        }
        TRAY => push(h, Event::Tray(l.0 as u32 & 0xFFFF)),
        WM_COMMAND => push(h, Event::Command(wp.0 as u32 & 0xFFFF)),
        WM_HOTKEY => push(h, Event::Hotkey(wp.0)),
        WM_TIMER if wp.0 == LOOK => push(h, Event::Look),
        WM_TIMER => {
            let _ = unsafe { KillTimer(Some(h), wp.0) };
            push(h, if wp.0 == SAVE { Event::Save } else { Event::Screens });
        }
        // Several of these arrive at once; wait until things have settled.
        WM_DISPLAYCHANGE => _ = unsafe { SetTimer(Some(h), SCREENS, 700, None) },
        WM_POWERBROADCAST => {
            let p = if wp.0 as u32 == PBT_POWERSETTINGCHANGE { unsafe { (l.0 as *const POWERBROADCAST_SETTING).as_ref() } } else { None };
            if let Some(p) = p.filter(|p| p.PowerSetting == GUID_CONSOLE_DISPLAY_STATE) {
                push(h, Event::Display(p.Data[0] != 0));
            }
            return LRESULT(1);
        }
        WM_WTSSESSION_CHANGE if matches!(wp.0 as u32, WTS_SESSION_LOCK | WTS_SESSION_UNLOCK) => push(h, Event::Lock(wp.0 as u32 == WTS_SESSION_LOCK)),
        WM_ENDSESSION if wp.0 != 0 => push(h, Event::End),
        WM_CLOSE => push(h, Event::End),
        _ if m == EXPLORER.get() && m != 0 => push(h, Event::Explorer),
        _ => return unsafe { DefWindowProcW(h, m, wp, l) },
    }
    LRESULT(0)
}

struct Playing {
    wall: Wall,
    folder: String,
    /// Follows the music, and already heard what is playing.
    music: bool,
    informed: bool,
    /// Last orders, so they are only given when something changes.
    told: Option<(bool, bool)>,
    /// Only shows its last picture, see `News::Asleep`. Holds where a video was.
    asleep: Option<f64>,
    volume: f32,
}

/// A screen, or several that show the same thing.
struct Area {
    key: String,
    screens: Vec<usize>,
    spots: Vec<Spot>,
    shown: Option<Playing>,
    coming: Option<Playing>,
    verdict: Verdict,
    /// When the playlist last moved on, not counting time spent standing still.
    waited: Duration,
    looked: Instant,
    problem: Option<String>,
    /// The folder that failed, so it is not tried over and over, and when to try once more.
    broken: String,
    retry: Option<Instant>,
    tries: u32,
    /// When the wallpaper appeared.
    since: Instant,
}

impl Area {
    fn walls(&self) -> impl Iterator<Item = &Playing> {
        self.shown.iter().chain(&self.coming)
    }

    /// Forgets about earlier failures.
    fn forgive(&mut self) {
        (self.problem, self.retry, self.tries) = (None, None, 0);
        self.broken.clear();
    }
}

struct Client {
    window: HWND,
    /// The settings it knows.
    settings: Option<Settings>,
    state: Option<State>,
}

pub struct Host {
    window: HWND,
    settings: Settings,
    dirty: bool,
    screens: Vec<Screen>,
    areas: Vec<Area>,
    framed: Vec<Playing>,
    library: Library,
    news: Receiver<(u64, News)>,
    tell: Sender<(u64, News)>,
    songs: (Sender<Music>, Receiver<Music>),
    listener: Option<Listener>,
    heard: Vec<Music>,
    watch: Watch,
    dark: bool,
    locked: bool,
    paused: bool,
    stopped: bool,
    clients: Vec<Client>,
    tray: Tray,
    hotkeys: usize,
    count: u64,
    icons_hidden: bool,
    /// How the icons were before, to leave them that way.
    icons_were_hidden: bool,
    quit: bool,
}

/// Runs until told to quit.
pub fn run() -> Result<()> {
    let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED) };
    let window = control::hidden_window(control::PLAYER_CLASS, Some(procedure))?;
    unsafe {
        EXPLORER.set(RegisterWindowMessageW(w!("TaskbarCreated")));
        let _ = RegisterPowerSettingNotification(windows::Win32::Foundation::HANDLE(window.0), &GUID_CONSOLE_DISPLAY_STATE, DEVICE_NOTIFY_WINDOW_HANDLE);
        let _ = WTSRegisterSessionNotification(window, NOTIFY_FOR_THIS_SESSION);
        // Windows starts the player again if it ever crashes.
        let _ = windows::Win32::System::Recovery::RegisterApplicationRestart(w!("--player"), windows::Win32::System::Recovery::RESTART_NO_REBOOT);
        SetTimer(Some(window), LOOK, 500, None);
    }
    let mut h = Host::new(window);
    h.place();
    let mut m = MSG::default();
    while !h.quit && unsafe { GetMessageW(&mut m, None, 0, 0) }.as_bool() {
        unsafe {
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        while let Some(e) = EVENTS.with_borrow_mut(|q| q.pop_front()) {
            h.handle(e);
        }
        while let Ok((id, n)) = h.news.try_recv() {
            h.hear(id, n);
        }
        while let Ok(m) = h.songs.1.try_recv() {
            h.pass_on(m);
        }
        h.report();
    }
    h.end();
    Ok(())
}

impl Host {
    fn new(window: HWND) -> Self {
        let screens = screens::list();
        let first = Settings::load();
        let fresh = first.is_none();
        let mut settings = first.unwrap_or_else(Settings::first);
        let library = settings.steam().map(|s| Library::locate(&s)).unwrap_or_default();
        if fresh && let Some(e) = &library.engine {
            let ids: Vec<_> = screens.iter().map(|s| s.id.clone()).collect();
            settings = Settings::import(e, &ids).unwrap_or(settings);
        }
        let (tell, news) = channel();
        let mut h = Self {
            window,
            settings,
            dirty: fresh,
            screens,
            areas: Vec::new(),
            framed: Vec::new(),
            library,
            news,
            tell,
            songs: channel(),
            listener: None,
            heard: Vec::new(),
            watch: Watch::default(),
            dark: false,
            locked: false,
            paused: false,
            stopped: false,
            clients: Vec::new(),
            tray: Tray::new(window),
            hotkeys: 0,
            count: 0,
            icons_hidden: desk::icons_hidden(),
            icons_were_hidden: desk::icons_hidden(),
            quit: false,
        };
        h.bind_hotkeys();
        // Also after an update, or when something else removed the entry.
        autostart::set(h.settings.general.autostart);
        if h.settings.general.hide_icons {
            h.icons(true);
        }
        // Playlists that change with every start do so now.
        let moving: Vec<_> = h.settings.playlists.iter().filter(|p| p.change == Change::Start).map(|p| p.name.clone()).collect();
        for s in h.settings.screens.values_mut().filter(|s| moving.contains(&s.playlist)) {
            s.step += 1;
            h.dirty = true;
        }
        h.save_soon();
        h
    }

    fn handle(&mut self, e: Event) {
        match e {
            Event::Ask(a, from) => self.ask(a, from),
            Event::Look => self.look(),
            Event::Save => self.save(),
            Event::Screens => {
                let now = screens::list();
                if now != self.screens && !now.is_empty() {
                    self.screens = now;
                    self.place();
                }
            }
            Event::Explorer => {
                self.tray.add();
                for a in &mut self.areas {
                    // Unless it already came back by itself.
                    if a.shown.is_none() || a.since.elapsed() > Duration::from_secs(20) {
                        (a.shown, a.coming) = (None, None);
                        a.forgive();
                    }
                }
                self.look();
                if self.icons_hidden {
                    self.icons(true);
                }
            }
            Event::Display(on) => {
                self.dark = !on;
                self.look();
            }
            Event::Lock(on) => {
                self.locked = on;
                self.look();
            }
            Event::Hotkey(i) => {
                if let Some(k) = self.settings.hotkeys.get(i.wrapping_sub(1)) {
                    self.perform(k.what.clone(), None);
                }
            }
            Event::Tray(WM_LBUTTONUP | WM_LBUTTONDBLCLK) => self.perform(Action::Open, None),
            Event::Tray(WM_RBUTTONUP | WM_CONTEXTMENU) => {
                let playlist = self.areas.iter().any(|a| self.playlist(&a.key).is_some());
                self.tray.menu(self.paused, self.stopped, self.settings.general.muted, playlist, self.icons_hidden);
            }
            Event::Tray(_) => {}
            Event::Command(c) => match c {
                tray::OPEN => self.perform(Action::Open, None),
                tray::PAUSE => self.perform(Action::Pause, None),
                tray::STOP => self.perform(Action::Stop, None),
                tray::MUTE => self.perform(Action::Mute, None),
                tray::NEXT => self.perform(Action::Next, None),
                tray::PREVIOUS => self.perform(Action::Previous, None),
                tray::ICONS => self.perform(Action::Icons, None),
                tray::QUIT => self.quit = true,
                _ => {}
            },
            Event::End => self.quit = true,
        }
    }

    fn ask(&mut self, a: Ask, from: HWND) {
        match a {
            Ask::Hello => {
                self.clients.retain(|c| c.window != from);
                self.clients.push(Client { window: from, settings: None, state: None });
            }
            Ask::Change(c) => {
                let Ok(mut v) = serde_json::to_value(&self.settings) else { return };
                settings::merge(&mut v, &c);
                let Ok(new) = serde_json::from_value::<Settings>(v) else { return };
                if let Some(c) = self.clients.iter_mut().find(|c| c.window == from) {
                    c.settings = Some(new.clone());
                }
                self.change(new);
            }
            Ask::Show { screen, what } => self.perform(what, screen),
            Ask::Clear { screen } => {
                let mut s = self.settings.clone();
                match self.area_key(screen.as_deref()) {
                    Some(k) => _ = s.screens.remove(&k),
                    None => s.screens.clear(),
                }
                self.change(s);
            }
            Ask::Options { screen, values } => {
                let key = self.area_key(screen.as_deref());
                let mut s = self.settings.clone();
                for a in self.areas.iter().filter(|a| key.as_ref().is_none_or(|k| *k == a.key)) {
                    if let Some(p) = a.coming.as_ref().or(a.shown.as_ref()) {
                        s.wallpapers.entry(p.folder.clone()).or_default().extend(values.clone());
                    }
                }
                self.change(s);
            }
            Ask::Reload(folder) => self.restart(Some(&folder)),
            Ask::Do(a) => self.perform(a, None),
            Ask::Pause(on) => {
                self.paused = on.unwrap_or(!self.paused);
                if !self.paused {
                    self.stopped = false;
                }
                self.look();
            }
            Ask::Stop(on) => {
                self.stopped = on.unwrap_or(!self.stopped);
                self.look();
            }
            Ask::Mute(on) => {
                let mut s = self.settings.clone();
                s.general.muted = on.unwrap_or(!s.general.muted);
                self.change(s);
            }
            Ask::Icons(on) => self.icons(on.unwrap_or(!desk::icons_hidden())),
            Ask::Window { folder, title, rect } => {
                if let Ok(mut p) = Project::load(Path::new(&folder)) {
                    if !title.is_empty() {
                        p.title = title;
                    }
                    let id = self.number();
                    let spots = vec![Spot::whole(rect)];
                    let setup = self.setup(id, p, &folder, Place::Framed, spots);
                    let playing = self.start(setup, folder);
                    self.framed.push(playing);
                }
            }
            Ask::CloseWindows => self.framed.clear(),
            Ask::Quit => self.quit = true,
        }
    }

    pub fn perform(&mut self, a: Action, screen: Option<String>) {
        match a {
            Action::Run => self.ask(Ask::Pause(Some(false)), HWND::default()),
            Action::Pause => self.ask(Ask::Pause(None), HWND::default()),
            Action::Stop => self.ask(Ask::Stop(None), HWND::default()),
            Action::Mute => self.ask(Ask::Mute(None), HWND::default()),
            Action::Icons => self.icons(!desk::icons_hidden()),
            Action::Next | Action::Previous => {
                let key = self.area_key(screen.as_deref());
                let mut s = self.settings.clone();
                for (_, show) in s.screens.iter_mut().filter(|(k, v)| !v.playlist.is_empty() && key.as_ref().is_none_or(|key| key == *k)) {
                    show.step = if a == Action::Next { show.step + 1 } else { show.step.saturating_sub(1) };
                }
                self.change(s);
            }
            Action::Open => crate::open_interface(),
            Action::Switcher => crate::toggle(control::SWITCH_CLASS, "--switch"),
            Action::Search => crate::toggle(control::SEARCH_CLASS, "--search"),
            Action::Screensaver => crate::spawn(&["/s"]),
            Action::Screenshot => self.screenshot(),
            Action::Wallpaper(folder) => self.assign(screen, Show { wallpaper: folder, ..Default::default() }),
            Action::Playlist(name) => {
                let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64 >> 8 & 0xFFFF_FFFF);
                self.assign(screen, Show { playlist: name, seed, ..Default::default() });
            }
            Action::Profile(name) => {
                let mut s = self.settings.clone();
                if let Some(p) = s.profiles.iter().find(|p| p.name == name).cloned() {
                    (s.layout, s.screens) = (p.layout, p.screens);
                    self.change(s);
                }
            }
        }
    }

    fn assign(&mut self, screen: Option<String>, show: Show) {
        let mut s = self.settings.clone();
        let keys: Vec<String> = match self.area_key(screen.as_deref()) {
            Some(k) => vec![k],
            None => self.areas.iter().map(|a| a.key.clone()).collect(),
        };
        for k in &keys {
            s.screens.insert(k.clone(), show.clone());
        }
        // Asking for something again tries it again.
        for a in self.areas.iter_mut().filter(|a| keys.contains(&a.key)) {
            a.waited = Duration::ZERO;
            a.forgive();
        }
        self.stopped = false;
        self.change(s);
    }

    /// The area for a screen's id, or its number for commands.
    fn area_key(&self, screen: Option<&str>) -> Option<String> {
        let s = screen?;
        if self.areas.iter().any(|a| a.key == s) {
            return Some(s.into());
        }
        let i = self.screens.iter().position(|x| x.id == s).or_else(|| s.parse().ok())?;
        self.areas.iter().find(|a| a.screens.contains(&i)).map(|a| a.key.clone())
    }

    /// Takes over new settings and does what follows from them.
    fn change(&mut self, new: Settings) {
        if new == self.settings {
            return;
        }
        let old = std::mem::replace(&mut self.settings, new);
        let (was, now) = (old.general.clone(), self.settings.general.clone());
        let folders: std::collections::BTreeSet<_> = self.settings.wallpapers.keys().chain(old.wallpapers.keys()).cloned().collect();
        for folder in folders {
            let (a, b) = (old.wallpapers.get(&folder), self.settings.wallpapers.get(&folder));
            if a == b || !self.walls().any(|p| p.folder == folder) {
                continue;
            }
            let changes = self.changes(&folder, a, b);
            for p in self.walls().filter(|p| p.folder == folder) {
                p.wall.tell(Order::User(changes.clone()));
            }
            for i in 0..self.areas.len() {
                // One that is on its way has just been told.
                let a = &self.areas[i];
                if a.coming.is_none() && a.shown.as_ref().is_some_and(|p| p.asleep.is_some() && p.folder == folder) {
                    self.load(i, folder.clone());
                }
            }
        }
        if was.fps != now.fps {
            self.walls().for_each(|p| p.wall.tell(Order::Fps(now.fps as f32)));
        }
        if (was.volume, was.muted) != (now.volume, now.muted) {
            let v = self.volume(Do::Run);
            self.framed.iter().for_each(|p| p.wall.tell(Order::Volume(v)));
        }
        if was.steam != now.steam {
            self.library = self.settings.steam().map(|s| Library::locate(&s)).unwrap_or_default();
        }
        if was.autostart != now.autostart {
            autostart::set(now.autostart);
        }
        if was.hide_icons != now.hide_icons {
            self.icons(now.hide_icons);
        }
        if was.background && !now.background {
            desk::restore_background();
        }
        if (now.background, now.lock_screen) != (was.background, was.lock_screen) {
            (0..self.areas.len()).for_each(|i| desk::changed(self, i));
        }
        if was.media != now.media {
            // Wallpapers learn about this when they start.
            self.restart(None);
        }
        if old.hotkeys != self.settings.hotkeys {
            self.bind_hotkeys();
        }
        if old.layout != self.settings.layout {
            self.place();
        }
        self.dirty = true;
        self.save_soon();
        self.look();
    }

    fn walls(&self) -> impl Iterator<Item = &Playing> {
        self.areas.iter().flat_map(Area::walls).chain(&self.framed)
    }

    /// Loads a wallpaper again, or all of them. The old one stays until the new one is there.
    fn restart(&mut self, folder: Option<&str>) {
        for a in &mut self.areas {
            a.coming = None;
            if let Some(p) = a.shown.as_mut().filter(|p| folder.is_none_or(|f| f == p.folder)) {
                p.folder.clear();
            }
            if folder.is_none_or(|f| f == a.broken) {
                a.forgive();
            }
        }
    }

    /// Values of a wallpaper that differ; what was reset gets its default back.
    fn changes(&self, folder: &str, a: Option<&Map<String, Value>>, b: Option<&Map<String, Value>>) -> Map<String, Value> {
        let empty = Map::new();
        let (a, b) = (a.unwrap_or(&empty), b.unwrap_or(&empty));
        let mut out: Map<String, Value> = b.iter().filter(|(k, v)| a.get(*k) != Some(v)).map(|(k, v)| (k.clone(), v.clone())).collect();
        let gone: Vec<_> = a.keys().filter(|k| !b.contains_key(*k)).collect();
        if !gone.is_empty() {
            let project = Project::load(Path::new(folder)).ok();
            let common = json::parse(engine::scene::COMMON).unwrap_or_default();
            for k in gone {
                let own = project.as_ref().and_then(|p| p.properties.get(k)).map(|p| p["value"].clone());
                let v = own.or_else(|| common.get(k).cloned()).unwrap_or(if k == "volume" { 100.into() } else { Value::Null });
                out.insert(k.clone(), v);
            }
        }
        out
    }

    /// Sorts the screens into areas for the chosen layout. Areas that stay the same keep playing.
    fn place(&mut self) {
        let mut old = std::mem::take(&mut self.areas);
        for (key, screens, spots) in areas(self.settings.layout, &self.screens) {
            if let Some(i) = old.iter().position(|a| a.key == key && a.spots == spots) {
                let mut a = old.swap_remove(i);
                a.screens = screens;
                self.areas.push(a);
                continue;
            }
            self.areas.push(Area {
                key,
                screens,
                spots,
                shown: None,
                coming: None,
                verdict: Verdict::default(),
                waited: Duration::ZERO,
                looked: Instant::now(),
                problem: None,
                broken: String::new(),
                retry: None,
                tries: 0,
                since: Instant::now(),
            });
        }
        // Something to begin with after switching the layout.
        let any = self.settings.screens.values().next().cloned();
        for a in &self.areas {
            if !self.settings.screens.contains_key(&a.key)
                && let Some(s) = self.settings.screens.get(self.screens.first().map_or("", |s| &s.id)).cloned().or_else(|| any.clone())
            {
                self.settings.screens.insert(a.key.clone(), s);
                self.dirty = true;
            }
        }
        drop(old);
        self.look();
    }

    fn show(&self, key: &str) -> Option<&Show> {
        self.settings.screens.get(key)
    }

    /// The playlist an area goes through.
    fn playlist(&self, key: &str) -> Option<&Playlist> {
        self.show(key).and_then(|s| self.settings.playlist(&s.playlist))
    }

    /// The folder an area should show, and how to change to it.
    fn wanted(&self, a: &Area) -> Option<(String, i32, f32)> {
        let own = self.show(&a.key);
        let ruled = match &a.verdict.show {
            Some(Action::Wallpaper(f)) => Some(Show { wallpaper: f.clone(), ..Default::default() }),
            Some(Action::Playlist(n)) => Some(Show { playlist: n.clone(), step: own.map_or(0, |s| s.step), ..Default::default() }),
            Some(Action::Profile(n)) => self.settings.profiles.iter().find(|p| p.name == *n).and_then(|p| p.screens.get(&a.key)).cloned(),
            _ => None,
        };
        self.settings.current(ruled.as_ref().or(own)?)
    }

    /// Looks at the computer and brings every area in line with the rules and settings.
    fn look(&mut self) {
        let asleep = self.dark || self.locked || saver_running();
        let view = self.watch.look(&self.screens, &self.settings.rules, &self.settings.apps, asleep);
        for i in 0..self.areas.len() {
            let a = &self.areas[i];
            let all: Vec<Verdict> = a.screens.iter().map(|s| decide(&self.settings.rules, &self.settings.apps, &view, *s)).collect();
            // A picture across several screens keeps going while any of them can be seen.
            let mut v = all.iter().min_by_key(|v| v.what).cloned().unwrap_or_default();
            v.hidden = all.iter().all(|v| v.hidden);
            if self.stopped {
                v.what = Do::Stop;
            } else if self.paused {
                v.what = v.what.max(Do::Pause);
            }
            let a = &mut self.areas[i];
            a.verdict = v;
            let past = a.looked.elapsed();
            a.looked = Instant::now();
            if a.verdict.what < Do::Pause {
                a.waited += past;
            }
            if a.retry.is_some_and(|t| t <= Instant::now()) {
                a.retry = None;
                a.broken.clear();
            }
            self.advance(i);
            self.settle(i);
        }
        self.listen();
    }

    /// Moves a playlist on when it is time.
    fn advance(&mut self, i: usize) {
        let a = &self.areas[i];
        let Some(p) = self.playlist(&a.key) else { return };
        if p.change == Change::Timer && p.items.len() > 1 && a.waited.as_secs_f32() >= p.minutes.max(0.05) * 60.0 && a.coming.is_none() {
            let key = a.key.clone();
            self.areas[i].waited = Duration::ZERO;
            if let Some(s) = self.settings.screens.get_mut(&key) {
                s.step += 1;
                self.dirty = true;
                self.save_soon();
            }
        }
    }

    fn settle(&mut self, i: usize) {
        let a = &self.areas[i];
        let wanted = if a.verdict.what == Do::Stop { None } else { self.wanted(a) };
        let Some((folder, ..)) = wanted else {
            let a = &mut self.areas[i];
            (a.shown, a.coming) = (None, None);
            return;
        };
        let current = a.coming.as_ref().or(a.shown.as_ref()).map(|p| p.folder.as_str());
        // A sleeping wallpaper starts anew behind its last picture.
        let wakes = a.coming.is_none() && a.verdict.what < Do::Pause && a.shown.as_ref().is_some_and(|p| p.asleep.is_some());
        if (current != Some(&folder) || wakes) && a.broken != folder {
            self.load(i, folder);
        }
        let volume = self.volume(self.areas[i].verdict.what);
        let a = &mut self.areas[i];
        let orders = (a.verdict.what < Do::Pause, a.verdict.hidden);
        if let Some(p) = a.shown.as_mut().filter(|p| p.told != Some(orders)) {
            p.told = Some(orders);
            p.wall.tell(Order::Run { on: orders.0, hidden: orders.1 });
        }
        for p in a.shown.iter_mut().chain(&mut a.coming).filter(|p| p.volume != volume) {
            p.volume = volume;
            p.wall.tell(Order::Volume(volume));
        }
    }

    fn volume(&self, what: Do) -> f32 {
        let g = &self.settings.general;
        if g.muted || what == Do::Mute { 0.0 } else { (g.volume as f32 / 100.0).clamp(0.0, 1.0) }
    }

    fn number(&mut self) -> u64 {
        self.count += 1;
        self.count
    }

    fn setup(&self, id: u64, project: Project, folder: &str, place: Place, spots: Vec<Spot>) -> Setup {
        Setup {
            id,
            project,
            assets: self.library.assets().unwrap_or_default(),
            place,
            spots,
            user: self.settings.wallpapers.get(folder).cloned().unwrap_or_default(),
            fps: self.settings.general.fps as f32,
            volume: self.volume(Do::Run),
            media: self.settings.general.media,
            screensaver: false,
            from: 0.0,
            cache: settings::cache(),
            storage: settings::home().join("storage"),
        }
    }

    fn start(&self, setup: Setup, folder: String) -> Playing {
        let (tell, window) = (self.tell.clone(), self.window.0 as isize);
        let volume = setup.volume;
        let wall = Wall::start(setup, move |id, n| {
            let _ = tell.send((id, n));
            let _ = unsafe { PostMessageW(Some(HWND(window as _)), WAKE, WPARAM(0), LPARAM(0)) };
        });
        Playing { wall, folder, music: false, informed: false, told: None, asleep: None, volume }
    }

    /// Starts loading a wallpaper while the old one keeps playing.
    fn load(&mut self, i: usize, folder: String) {
        let loaded = Project::load(Path::new(&folder));
        let id = self.number();
        let a = &mut self.areas[i];
        a.coming = None;
        // Changing back before the new one was there.
        if a.shown.as_ref().is_some_and(|p| p.folder == folder && p.asleep.is_none()) {
            return;
        }
        match loaded {
            Ok(project) => {
                let spots = a.spots.clone();
                let from = a.shown.as_ref().filter(|p| p.folder == folder).and_then(|p| p.asleep).unwrap_or(0.0);
                let setup = Setup { from, ..self.setup(id, project, &folder, Place::Desktop, spots) };
                let playing = self.start(setup, folder);
                self.areas[i].coming = Some(playing);
            }
            Err(e) => self.fail(i, folder, e),
        }
    }

    /// Tries again soon, and less often the longer it does not work.
    fn fail(&mut self, i: usize, folder: String, e: String) {
        crate::log(&format!("{folder}: {e}"));
        let a = &mut self.areas[i];
        a.tries += 1;
        a.retry = Some(Instant::now() + Duration::from_millis(500 << (2 * a.tries.min(6) - 2)));
        let own = !e.starts_with("the desktop");
        (a.broken, a.problem) = (folder, Some(e));
        let (key, tries) = (a.key.clone(), a.tries as usize);
        let n = self.playlist(&key).map_or(0, |p| p.items.len());
        // A playlist simply goes on, unless nothing in it works.
        if own && tries < n.min(20) {
            if let Some(s) = self.settings.screens.get_mut(&key) {
                s.step += 1;
            }
            self.settle(i);
        }
    }

    fn hear(&mut self, id: u64, n: News) {
        if let News::Open(what) = &n {
            return crate::ui::open_outside(what);
        }
        if let Some(k) = self.framed.iter().position(|p| p.wall.id == id) {
            match n {
                News::Ready { music } => {
                    self.framed[k].music = music;
                    self.framed[k].wall.tell(Order::Show { old: None, way: 0, seconds: 0.0 });
                    self.listen();
                }
                News::Closed | News::Failed(_) => _ = self.framed.swap_remove(k),
                _ => {}
            }
            return;
        }
        let Some(i) = self.areas.iter().position(|a| a.walls().any(|p| p.wall.id == id)) else { return };
        let coming = self.areas[i].coming.as_ref().is_some_and(|p| p.wall.id == id);
        match n {
            News::Ready { music } if coming => {
                let (mut way, mut seconds) = self.wanted(&self.areas[i]).map_or((-2, 0.0), |(_, w, s)| (w, s));
                if way == -1 {
                    way = (self.count.wrapping_mul(0x9E37_79B9) >> 7) as i32 % TRANSITIONS.len() as i32;
                }
                let a = &mut self.areas[i];
                let same = a.shown.as_ref().map(|p| &p.folder) == a.coming.as_ref().map(|p| &p.folder);
                let old = a.shown.as_ref().filter(|_| way >= 0 && seconds > 0.0 && !a.verdict.hidden && !same).and_then(|p| picture(&p.wall));
                if old.is_none() {
                    seconds = 0.0;
                }
                let p = a.coming.as_mut().unwrap();
                p.music = music;
                p.wall.tell(Order::Show { old, way: way.max(0) as usize, seconds });
                self.listen();
            }
            News::Shown if coming => {
                let a = &mut self.areas[i];
                (a.shown, a.since) = (a.coming.take(), Instant::now());
                a.broken.clear();
                (a.problem, a.retry) = (None, None);
                self.settle(i);
                desk::changed(self, i);
            }
            News::Asleep { at } => {
                if let Some(p) = self.areas[i].shown.as_mut().filter(|p| p.wall.id == id) {
                    p.asleep = Some(at);
                }
                // The pause may have ended in this very moment.
                self.settle(i);
            }
            News::Failed(e) if coming => {
                let folder = self.areas[i].coming.take().map(|p| p.folder).unwrap_or_default();
                self.fail(i, folder, e);
            }
            News::Failed(e) => {
                let a = &mut self.areas[i];
                if a.since.elapsed() > Duration::from_secs(60) {
                    // It ran fine for a while: the graphics driver or the desktop restarted.
                    a.tries = 0;
                }
                let folder = a.shown.take().map(|p| p.folder).unwrap_or_default();
                self.fail(i, folder, e);
            }
            News::Problem(text) => {
                let p = self.areas[i].walls().find(|p| p.wall.id == id);
                crate::log(&format!("{}: {text}", p.map_or("", |p| &p.folder)));
            }
            _ => {}
        }
    }

    /// Follows the music only while a wallpaper cares.
    fn listen(&mut self) {
        if !self.settings.general.media || !self.walls().any(|p| p.music) {
            self.listener = None;
            self.heard.clear();
            return;
        }
        if self.listener.is_none() {
            let (tell, window) = (self.songs.0.clone(), self.window.0 as isize);
            self.listener = Some(music::listen(move |m| {
                let _ = tell.send(m);
                let _ = unsafe { PostMessageW(Some(HWND(window as _)), WAKE, WPARAM(0), LPARAM(0)) };
            }));
        }
        let heard = &self.heard;
        for p in self.areas.iter_mut().flat_map(|a| a.shown.iter_mut().chain(&mut a.coming)).chain(&mut self.framed) {
            if p.music && !std::mem::replace(&mut p.informed, true) {
                heard.iter().for_each(|m| p.wall.tell(Order::Music(m.clone())));
            }
        }
    }

    fn pass_on(&mut self, m: Music) {
        self.walls().filter(|p| p.informed).for_each(|p| p.wall.tell(Order::Music(m.clone())));
        self.heard.retain(|h| h.event != m.event);
        self.heard.push(m);
    }

    fn bind_hotkeys(&mut self) {
        unsafe {
            for i in 1..=self.hotkeys {
                let _ = UnregisterHotKey(Some(self.window), i as i32);
            }
            self.hotkeys = self.settings.hotkeys.len();
            for (i, k) in self.settings.hotkeys.iter().enumerate() {
                if let Some((mods, key)) = crate::hotkeys::parse(&k.keys) {
                    if RegisterHotKey(Some(self.window), i as i32 + 1, HOT_KEY_MODIFIERS(mods) | MOD_NOREPEAT, key).is_err() {
                        crate::log(&format!("the hotkey {} is already used by another program", k.keys));
                    }
                }
            }
        }
    }

    fn icons(&mut self, hide: bool) {
        self.icons_hidden = hide;
        desk::show_icons(!hide);
    }

    fn screenshot(&mut self) {
        let mut n = 0;
        for p in self.areas.iter().filter_map(|a| a.shown.as_ref()) {
            let name = Project::load(Path::new(&p.folder)).map(|p| p.title).unwrap_or_default();
            for s in picture(&p.wall).unwrap_or_default() {
                n += 1;
                desk::save_screenshot(&name, n, s);
            }
        }
    }

    /// The picture an area shows right now.
    pub fn picture(&self, area: usize) -> Option<Snapshot> {
        self.areas.get(area)?.shown.as_ref().and_then(|p| picture(&p.wall))
    }

    pub fn general(&self) -> &settings::General {
        &self.settings.general
    }

    /// Screen ids an area covers.
    pub fn ids(&self, area: usize) -> Vec<String> {
        self.areas[area].screens.iter().map(|s| self.screens[*s].id.clone()).collect()
    }

    fn save_soon(&self) {
        if self.dirty {
            unsafe { SetTimer(Some(self.window), SAVE, 1500, None) };
        }
    }

    fn save(&mut self) {
        let _ = unsafe { KillTimer(Some(self.window), SAVE) };
        if std::mem::take(&mut self.dirty)
            && let Err(e) = self.settings.save()
        {
            crate::log(&format!("settings could not be saved: {e}"));
        }
    }

    /// Tells every open interface what changed.
    fn report(&mut self) {
        if self.clients.is_empty() {
            return;
        }
        let shown = self.areas.iter().map(|a| {
            let p = a.coming.as_ref().or(a.shown.as_ref());
            Shown {
                area: a.key.clone(),
                folder: p.map(|p| p.folder.clone()).or_else(|| self.wanted(a).map(|w| w.0)).unwrap_or_default(),
                loading: a.coming.is_some(),
                what: a.verdict.what,
                problem: a.problem.clone(),
            }
        });
        let state = State { settings: None, screens: self.screens.clone(), shown: shown.collect(), paused: self.paused, stopped: self.stopped, icons_hidden: self.icons_hidden };
        let settings = &self.settings;
        self.clients.retain_mut(|c| {
            let news = c.settings.as_ref() != Some(settings);
            if !news && c.state.as_ref() == Some(&state) {
                return true;
            }
            c.settings = Some(settings.clone());
            c.state = Some(state.clone());
            let full = State { settings: news.then(|| settings.clone()), ..state.clone() };
            control::send(c.window, None, &full)
        });
    }

    fn end(&mut self) {
        self.save();
        self.areas.clear();
        self.framed.clear();
        if self.icons_hidden != self.icons_were_hidden {
            desk::show_icons(!self.icons_were_hidden);
        }
        self.tray.remove();
        // Gives scripts a moment to store what they remember.
        Wall::wait(Duration::from_millis(1500));
    }
}

fn picture(w: &Wall) -> Option<Snapshot> {
    let (send, picture) = channel();
    w.tell(Order::Snapshot(send));
    picture.recv_timeout(Duration::from_millis(1500)).ok().filter(|p| !p.is_empty())
}

/// Screens that show something together: a key for the settings, their numbers, and which part of the picture each shows.
pub fn areas(layout: Layout, screens: &[Screen]) -> Vec<(String, Vec<usize>, Vec<Spot>)> {
    if layout == Layout::Separate {
        return screens.iter().enumerate().map(|(i, s)| (s.id.clone(), vec![i], vec![Spot::whole(s.rect)])).collect();
    }
    let edge = |f: fn(&[i32; 4]) -> i32| screens.iter().map(move |s| f(&s.rect));
    let (left, top) = (edge(|r| r[0]).min().unwrap_or(0), edge(|r| r[1]).min().unwrap_or(0));
    let (right, bottom) = (edge(|r| r[0] + r[2]).max().unwrap_or(1), edge(|r| r[1] + r[3]).max().unwrap_or(1));
    let spot = |s: &Screen| match layout {
        Layout::Span => Spot { rect: s.rect, origin: [s.rect[0] - left, s.rect[1] - top], canvas: [(right - left) as u32, (bottom - top) as u32] },
        _ => Spot::whole(s.rect),
    };
    vec![(ALL.into(), (0..screens.len()).collect(), screens.iter().map(spot).collect())]
}

fn saver_running() -> bool {
    let mut on = windows::core::BOOL(0);
    let _ = unsafe { SystemParametersInfoW(SPI_GETSCREENSAVERRUNNING, 0, Some((&raw mut on).cast()), Default::default()) };
    on.as_bool()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screens_share_a_picture() {
        let screens = [[0, 0, 2560, 1440], [-1920, 200, 1920, 1080]].map(|rect| Screen { id: format!("{}", rect[0]), rect, ..Default::default() });
        let s = &areas(Layout::Span, &screens)[0].2;
        assert_eq!((s[0].origin, s[0].canvas), ([1920, 0], [4480, 1440]));
        assert_eq!((s[1].origin, s[1].rect), ([0, 200], screens[1].rect));
        let s = areas(Layout::Same, &screens);
        assert_eq!((s.len(), s[0].2[1]), (1, Spot::whole(screens[1].rect)));
        let s = areas(Layout::Separate, &screens);
        assert_eq!((s[1].0.as_str(), &s[1].1), ("-1920", &vec![1]));
    }
}
