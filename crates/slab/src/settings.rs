//! What the user chose, kept in one JSON file. Only the player writes it; the interface sends it changes.
use formats::Result;
use formats::json::{self, Map, Value};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub general: General,
    pub colors: Colors,
    pub rules: Rules,
    pub apps: Vec<AppRule>,
    pub layout: Layout,
    /// What each screen shows. `ALL` stands for every screen in the other layouts.
    pub screens: BTreeMap<String, Show>,
    /// Changed properties by wallpaper folder.
    pub wallpapers: BTreeMap<String, Map<String, Value>>,
    pub playlists: Vec<Playlist>,
    pub profiles: Vec<Profile>,
    pub hotkeys: Vec<Hotkey>,
    pub favorites: BTreeSet<String>,
    /// Saved sets of properties: wallpaper folder, name, values.
    pub presets: BTreeMap<String, BTreeMap<String, Map<String, Value>>>,
    pub screensaver: Screensaver,
    /// How the interface was left.
    pub browser: Browser,
}

pub const ALL: &str = "*";

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Layout {
    #[default]
    Separate,
    Same,
    Span,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct General {
    pub fps: u32,
    pub volume: u32,
    pub muted: bool,
    pub autostart: bool,
    /// dark, light or system
    pub theme: String,
    pub motion: bool,
    /// The window changes into another look with particles, and how long that takes.
    pub look_burst: bool,
    pub look_seconds: f32,
    /// Steam's folder; empty to find it.
    pub steam: String,
    pub folders: Vec<String>,
    /// Where the user keeps pictures to use as wallpapers; empty for the standard folder.
    pub pictures: String,
    /// Lets wallpapers see what music is playing.
    pub media: bool,
    pub hide_icons: bool,
    pub lock_screen: bool,
    /// Also use the wallpaper as the still Windows background.
    pub background: bool,
    /// Position in the list of transitions, -1 for a random one, -2 for none.
    pub transition: i32,
    pub transition_seconds: f32,
    /// The interface asks GitHub for a newer version.
    pub updates: bool,
    /// The welcome page was finished.
    pub welcomed: bool,
    /// The version whose changes were shown last.
    pub seen: String,
    /// The search box, which came later than the settings, has got its hotkey.
    pub search_key: bool,
}

impl Default for General {
    fn default() -> Self {
        Self {
            fps: 30,
            volume: 100,
            muted: false,
            autostart: false,
            theme: "dark".into(),
            motion: true,
            look_burst: true,
            look_seconds: 1.4,
            steam: String::new(),
            folders: Vec::new(),
            pictures: String::new(),
            media: true,
            hide_icons: false,
            lock_screen: false,
            background: false,
            transition: 0,
            transition_seconds: 1.2,
            updates: true,
            welcomed: false,
            seen: String::new(),
            search_key: false,
        }
    }
}

/// Which themes are on. Apart from `General`, so a mistake in here costs nothing else.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Colors {
    /// What is on in the standard style. In the file it stands next to the others, because there was only this one at first.
    #[serde(flatten)]
    pub slab: Wear,
    pub rail: Wear,
    pub cover: Wear,
    pub terminal: Wear,
    /// rail, cover or terminal; empty for the standard style.
    pub style: String,
    /// From before 1.8.0, when Terminal had the accent of Slab and was only dark, and Rail had these.
    #[serde(default = "yes")]
    pub together: bool,
    #[serde(skip_serializing)]
    pub rail_dark: Tones,
    #[serde(skip_serializing)]
    pub rail_light: Tones,
    /// The ones the user made.
    pub themes: Vec<Theme>,
}

fn yes() -> bool {
    true
}

/// What is chosen in one style.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Wear {
    /// Names of the themes for dark and light; empty for the standard ones.
    pub dark: String,
    pub light: String,
    /// Replaces the accent of every theme. Empty to leave them alone.
    pub accent: String,
}

/// Colours are written as `#RRGGBB`. All others follow from these three.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Theme {
    pub name: String,
    pub paper: String,
    pub ink: String,
    pub accent: String,
}

/// Written as in a theme. Empty ones are the standard, and the colour of the text follows from them.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tones {
    pub paper: String,
    /// Bars and cards.
    pub surface: String,
    pub accent: String,
}

/// What happens to wallpapers, from least to most.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Do {
    #[default]
    Run,
    Mute,
    Pause,
    Stop,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rules {
    pub focused: Do,
    pub maximized: Do,
    pub fullscreen: Do,
    pub audio: Do,
    pub battery: Do,
    pub asleep: Do,
    /// Only the screen a window is on is affected.
    pub per_screen: bool,
}

impl Default for Rules {
    fn default() -> Self {
        Self { focused: Do::Run, maximized: Do::Pause, fullscreen: Do::Pause, audio: Do::Run, battery: Do::Run, asleep: Do::Stop, per_screen: true }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum When {
    #[default]
    Running,
    Focused,
    Maximized,
    Fullscreen,
    Audio,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppRule {
    /// File name of the program, such as `game.exe`.
    pub exe: String,
    pub when: When,
    pub what: Action,
}

/// Something a rule or a hotkey can do.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    /// Overrides the general rules.
    Run,
    Mute,
    Pause,
    Stop,
    Next,
    Previous,
    /// Opens the interface.
    Open,
    /// Opens the small window for changing the wallpaper, or closes it.
    Switcher,
    /// Opens the box for finding a wallpaper by name, or closes it.
    Search,
    Icons,
    Screenshot,
    Screensaver,
    Wallpaper(String),
    Playlist(String),
    Profile(String),
}

impl Default for Action {
    fn default() -> Self {
        Self::Pause
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hotkey {
    /// Such as `Ctrl+Alt+N`.
    pub keys: String,
    pub what: Action,
}

/// Either one wallpaper or a playlist.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Show {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub wallpaper: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub playlist: String,
    /// How far the playlist has come.
    #[serde(skip_serializing_if = "none")]
    pub step: u64,
    /// Decides the random order.
    #[serde(skip_serializing_if = "none")]
    pub seed: u64,
}

fn none(n: &u64) -> bool {
    *n == 0
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Change {
    #[default]
    Timer,
    /// Each item has a time it starts at.
    Daytime,
    Weekday,
    /// Whenever the player starts.
    Start,
    /// Only by hand.
    Never,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Playlist {
    pub name: String,
    pub items: Vec<Item>,
    pub change: Change,
    pub minutes: f32,
    pub random: bool,
    pub transition: i32,
    pub transition_seconds: f32,
}

impl Default for Playlist {
    fn default() -> Self {
        Self { name: String::new(), items: Vec::new(), change: Change::Timer, minutes: 30.0, random: false, transition: 0, transition_seconds: 1.2 }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Item {
    pub folder: String,
    /// Minutes after midnight.
    pub at: u32,
}

impl Playlist {
    /// The item to show after `step` changes. In random order everything comes up once before anything repeats.
    pub fn pick(&self, step: u64, seed: u64) -> usize {
        let n = self.items.len() as u64;
        if n < 2 || !self.random {
            return (step % n.max(1)) as usize;
        }
        let round = |r: u64| {
            let mut order: Vec<usize> = (0..n as usize).collect();
            let mut x = (seed ^ 0x9E37_79B9_7F4A_7C15).wrapping_add(r.wrapping_mul(0xBF58_476D_1CE4_E5B9)) | 1;
            for i in (1..order.len()).rev() {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                order.swap(i, (x % (i as u64 + 1)) as usize);
            }
            order
        };
        let (r, i) = (step / n, (step % n) as usize);
        let mut order = round(r);
        // Not the same one twice in a row when a new round begins.
        if r > 0 && round(r - 1).last() == order.first() {
            order.swap(0, 1);
        }
        order[i]
    }

    /// The item for a time of day, in minutes.
    pub fn at_time(&self, now: u32) -> usize {
        let started = self.items.iter().enumerate().filter(|(_, i)| i.at <= now).max_by_key(|(_, i)| i.at);
        // Before the first one starts, the last one of yesterday is still on.
        started.or_else(|| self.items.iter().enumerate().max_by_key(|(_, i)| i.at)).map_or(0, |(i, _)| i)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub name: String,
    pub layout: Layout,
    pub screens: BTreeMap<String, Show>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Screensaver {
    /// Empty to show what is on the desktop.
    pub wallpaper: String,
    pub sound: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Browser {
    pub sort: String,
    pub descending: bool,
    pub size: f32,
    /// Filters that are switched off.
    pub hidden: BTreeSet<String>,
    pub mature: bool,
    pub blocked: BTreeSet<String>,
    /// The user's own folders with the wallpapers in them.
    pub shelves: BTreeMap<String, BTreeSet<String>>,
    pub window: [i32; 4],
    pub maximized: bool,
}

impl Default for Browser {
    fn default() -> Self {
        Self {
            sort: "updated".into(),
            descending: true,
            size: 200.0,
            hidden: BTreeSet::new(),
            mature: false,
            blocked: BTreeSet::new(),
            shelves: BTreeMap::new(),
            window: [0; 4],
            maximized: false,
        }
    }
}

/// `%APPDATA%\Slab`
pub fn home() -> PathBuf {
    if let Some(p) = std::env::var_os("SLAB_HOME") {
        return p.into();
    }
    PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join("Slab")
}

/// `%LOCALAPPDATA%\Slab`, for things that can be made again.
pub fn cache() -> PathBuf {
    if let Some(p) = std::env::var_os("SLAB_HOME") {
        return PathBuf::from(p).join("cache");
    }
    PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join("Slab")
}

fn file() -> PathBuf {
    home().join("settings.json")
}

impl Settings {
    /// How everything is at first.
    pub fn first() -> Self {
        Self { hotkeys: vec![Hotkey { keys: "Ctrl+Alt+S".into(), what: Action::Switcher }], ..Self::default() }.with_search()
    }

    /// Gives the search box its hotkey once. Whoever removes or changes it afterwards keeps it that way.
    fn with_search(mut self) -> Self {
        let keys = "Ctrl+Alt+F";
        if !std::mem::replace(&mut self.general.search_key, true) && !self.hotkeys.iter().any(|h| h.what == Action::Search || h.keys == keys) {
            self.hotkeys.push(Hotkey { keys: keys.into(), what: Action::Search });
        }
        self
    }

    /// That style went with 1.7.0. Rail is the closest to it.
    fn without_minimal(mut self) -> Self {
        if self.colors.style == "minimal" {
            self.colors.style = "rail".into();
        }
        self
    }

    /// Every style has its own colours since 1.8.0. Whatever was there before looks the same afterwards.
    fn apart(mut self) -> Self {
        let c = &mut self.colors;
        if !std::mem::take(&mut c.together) {
            return self;
        }
        c.terminal.accent = c.slab.accent.clone();
        if c.style == "terminal" {
            self.general.theme = "dark".into();
        }
        for (old, dark, name) in [(std::mem::take(&mut c.rail_dark), true, "Rail dark"), (std::mem::take(&mut c.rail_light), false, "Rail light")] {
            if old == Tones::default() {
                continue;
            }
            let mut theme = crate::ui::themes::from_tones(&old, dark, name);
            while c.themes.iter().any(|t| t.name == theme.name) {
                theme.name.push('+');
            }
            *(if dark { &mut c.rail.dark } else { &mut c.rail.light }) = theme.name.clone();
            c.themes.push(theme);
        }
        self
    }

    /// `None` when there are none yet. A damaged file is kept aside instead of being overwritten.
    pub fn load() -> Option<Self> {
        let bytes = std::fs::read(file()).ok()?;
        match serde_json::from_slice(&bytes) {
            Ok(s) => Some(Self::with_search(s).without_minimal().apart()),
            Err(_) => {
                let _ = std::fs::copy(file(), file().with_extension("damaged.json"));
                // Keeps every part that is still readable.
                let v: Value = json::parse(&bytes).ok()?;
                let mut good = serde_json::to_value(Self::default()).ok()?;
                for (k, part) in v.as_object()? {
                    let mut trial = good.clone();
                    trial[k] = part.clone();
                    if serde_json::from_value::<Self>(trial.clone()).is_ok() {
                        good = trial;
                    }
                }
                serde_json::from_value(good).ok().map(|s: Self| s.with_search().without_minimal().apart())
            }
        }
    }

    pub fn save(&self) -> Result<()> {
        write(&file(), &serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?)
    }

    pub fn playlist(&self, name: &str) -> Option<&Playlist> {
        self.playlists.iter().find(|p| p.name == name && !p.items.is_empty())
    }

    /// The folder that is on right now, with the transition to it.
    pub fn current(&self, s: &Show) -> Option<(String, i32, f32)> {
        let Some(p) = self.playlist(&s.playlist) else {
            let g = &self.general;
            return (!s.wallpaper.is_empty()).then(|| (s.wallpaper.clone(), g.transition, g.transition_seconds));
        };
        let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
        let i = match p.change {
            Change::Daytime => p.at_time(t.wHour as u32 * 60 + t.wMinute as u32),
            // Monday first.
            Change::Weekday => (t.wDayOfWeek as usize + 6) % 7 % p.items.len(),
            _ => p.pick(s.step, s.seed),
        };
        Some((p.items[i].folder.clone(), p.transition, p.transition_seconds))
    }

    pub fn steam(&self) -> Option<PathBuf> {
        let given = Some(PathBuf::from(&self.general.steam)).filter(|p| p.join("steamapps").is_dir());
        given.or_else(find_steam)
    }

    /// First settings on a computer that has the original: how the user had it set up.
    pub fn import(original: &Path, screens: &[String]) -> Option<Self> {
        let config = json::parse(&std::fs::read(original.join("config.json")).ok()?).ok()?;
        let user = config.as_object()?.values().find(|v| v["general"].is_object())?;
        let (general, options) = (&user["general"], &user["general"]["user"]);
        let mut s = Self::first();
        if let Some(f) = json::num(&options["fps"]) {
            s.general.fps = (f as u32).clamp(5, 360);
        }
        if let Some(b) = json::boolean(&options["mediaintegration"]) {
            s.general.media = b;
        }
        let r = &mut s.rules;
        for (key, rule) in [
            ("playbackfocus", &mut r.focused),
            ("playbackmaximized", &mut r.maximized),
            ("playbackfullscreen", &mut r.fullscreen),
            ("playbackaudio", &mut r.audio),
            ("playbackonbattery", &mut r.battery),
            ("playbacksleep", &mut r.asleep),
        ] {
            *rule = match options[key].as_str() {
                Some("run") => Do::Run,
                Some("mute") => Do::Mute,
                Some(v) if v.starts_with("pause") => Do::Pause,
                Some(v) if v.starts_with("stop") => Do::Stop,
                _ => *rule,
            };
        }
        let folder = |file: &str| Path::new(file).parent().map(|p| key(p));
        for (i, id) in screens.iter().enumerate() {
            if let Some(f) = general["wallpaperconfig"]["selectedwallpapers"][format!("Monitor{i}")]["file"].as_str().and_then(folder) {
                s.screens.insert(id.clone(), Show { wallpaper: f, ..Default::default() });
            }
        }
        for (file, per_screen) in user["wproperties"].as_object().into_iter().flatten() {
            let changed = per_screen.as_object().and_then(|o| o.get("Monitor0").or_else(|| o.values().next())).and_then(Value::as_object);
            if let (Some(f), Some(changed)) = (folder(file), changed.filter(|c| !c.is_empty())) {
                s.wallpapers.insert(f, changed.clone());
            }
        }
        for p in general["playlists"].as_array().into_iter().flatten() {
            let o = &p["settings"];
            let items: Vec<Item> = p["items"].as_array().into_iter().flatten().filter_map(|i| Some(Item { folder: folder(i.as_str()?)?, at: 0 })).collect();
            if items.is_empty() {
                continue;
            }
            s.playlists.push(Playlist {
                name: p["name"].as_str().filter(|n| !n.is_empty()).unwrap_or("Playlist").into(),
                items,
                change: if o["mode"] == "never" { Change::Never } else { Change::Timer },
                minutes: json::num(&o["delay"]).unwrap_or(30.0).clamp(0.1, 100_000.0) as f32,
                random: o["order"] == "random",
                ..Default::default()
            });
        }
        for f in general["browser"]["favorites"].as_array().into_iter().flatten().filter_map(|f| folder(f.as_str()?)) {
            s.favorites.insert(f);
        }
        Some(s)
    }
}

/// How a wallpaper folder is written in the settings, so that the same folder always looks the same.
pub fn key(p: &Path) -> String {
    p.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_owned()
}

/// Where Steam is, from what its installer left behind.
pub fn find_steam() -> Option<PathBuf> {
    use windows::Win32::System::Registry::*;
    use windows::core::{HSTRING, w};
    let read = |root, path: &str, name| {
        let mut buf = [0u16; 512];
        let mut n = size_of_val(&buf) as u32;
        unsafe { RegGetValueW(root, &HSTRING::from(path), name, RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr().cast()), Some(&mut n)) }.ok().ok()?;
        Some(PathBuf::from(String::from_utf16_lossy(&buf[..(n as usize / 2).saturating_sub(1)])))
    };
    let known = [
        read(HKEY_CURRENT_USER, r"Software\Valve\Steam", w!("SteamPath")),
        read(HKEY_LOCAL_MACHINE, r"SOFTWARE\WOW6432Node\Valve\Steam", w!("InstallPath")),
        Some(r"C:\Program Files (x86)\Steam".into()),
    ];
    known.into_iter().flatten().find(|p| p.join("steamapps").is_dir())
}

/// The change that turns `a` into `b`: only what differs, with `null` for what is gone.
pub fn difference(a: &Value, b: &Value) -> Option<Value> {
    match (a, b) {
        _ if a == b => None,
        (Value::Object(x), Value::Object(y)) => {
            let mut out = Map::new();
            for k in x.keys().filter(|k| !y.contains_key(*k)) {
                out.insert(k.clone(), Value::Null);
            }
            for (k, v) in y {
                if let Some(d) = x.get(k).map_or(Some(v.clone()), |old| difference(old, v)) {
                    out.insert(k.clone(), d);
                }
            }
            Some(Value::Object(out))
        }
        _ => Some(b.clone()),
    }
}

/// Applies such a change.
pub fn merge(into: &mut Value, change: &Value) {
    let Value::Object(change) = change else {
        *into = change.clone();
        return;
    };
    if !into.is_object() {
        *into = Value::Object(Map::new());
    }
    let into = into.as_object_mut().unwrap();
    for (k, v) in change {
        if v.is_null() {
            into.shift_remove(k);
        } else {
            merge(into.entry(k.clone()).or_insert(Value::Null), v);
        }
    }
}

/// Replaces a file in one go, so a crash or power cut never leaves half of it.
pub fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    let e = |e: std::io::Error| format!("{}: {e}", path.display());
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).map_err(e)?;
    }
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut f = std::fs::File::create(&tmp).map_err(e)?;
    f.write_all(bytes).and_then(|_| f.sync_all()).map_err(e)?;
    drop(f);
    std::fs::rename(&tmp, path).map_err(e)
}

pub fn base64(b: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            s.push(if i <= c.len() { LETTERS[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn base64() {
        for (a, b) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foobar", "Zm9vYmFy")] {
            assert_eq!(super::base64(a.as_bytes()), b);
        }
    }

    #[test]
    fn changes_travel() {
        let a = json!({ "x": 1, "list": [1, 2], "in": { "a": 1, "b": 2 } });
        let b = json!({ "x": 1, "list": [2], "in": { "b": 3, "c": { "d": true } } });
        let d = difference(&a, &b).unwrap();
        assert_eq!(d, json!({ "list": [2], "in": { "a": null, "b": 3, "c": { "d": true } } }));
        let mut c = a.clone();
        merge(&mut c, &d);
        assert_eq!(c, b);
        assert_eq!(difference(&b, &b), None);
    }

    #[test]
    fn playlists_play_everything() {
        let item = |at| Item { folder: String::new(), at };
        let mut p = Playlist { items: vec![item(420), item(1140), item(720)], random: true, ..Default::default() };
        for seed in 0..50 {
            let order: Vec<_> = (0..30).map(|s| p.pick(s, seed)).collect();
            for round in order.chunks(3) {
                let mut r = round.to_vec();
                r.sort();
                assert_eq!(r, [0, 1, 2], "seed {seed}");
            }
            assert!(order.windows(2).all(|w| w[0] != w[1]), "seed {seed}: {order:?}");
        }
        assert_eq!([0, 419, 420, 719, 720, 1139, 1140, 1439].map(|t| p.at_time(t)), [1, 1, 0, 0, 2, 2, 1, 1]);
        p.random = false;
        assert_eq!((0..4).map(|s| p.pick(s, 9)).collect::<Vec<_>>(), [0, 1, 2, 0]);
        assert_eq!(Playlist::default().pick(5, 1), 0);
    }

    #[test]
    fn search_gets_its_key_once() {
        let keys = |s: &Settings| s.hotkeys.iter().map(|h| h.keys.clone()).collect::<Vec<_>>();
        let mut s = Settings::default().with_search();
        assert_eq!(keys(&s), ["Ctrl+Alt+F"]);
        s.hotkeys.clear();
        assert!(s.with_search().hotkeys.is_empty(), "removed for good");
        assert_eq!(keys(&Settings::first()), ["Ctrl+Alt+S", "Ctrl+Alt+F"]);
        let taken = Settings { hotkeys: vec![Hotkey { keys: "Ctrl+Alt+F".into(), what: Action::Mute }], ..Default::default() };
        assert_eq!(taken.with_search().hotkeys.len(), 1);
    }

    #[test]
    fn every_style_gets_its_own_colours() {
        let old = r##"{ "general": { "theme": "light" }, "colors": { "dark": "Midnight", "accent": "#112233", "style": "terminal", "rail_dark": { "accent": "#00FF84" }, "themes": [{ "name": "Rail dark" }] } }"##;
        let s = serde_json::from_str::<Settings>(old).unwrap().apart();
        let c = &s.colors;
        assert_eq!((c.slab.dark.as_str(), c.slab.accent.as_str(), c.terminal.accent.as_str(), s.general.theme.as_str()), ("Midnight", "#112233", "#112233", "dark"));
        assert_eq!((c.rail.dark.as_str(), c.rail.light.as_str(), c.themes.len()), ("Rail dark+", "", 2));
        assert_eq!((c.themes[1].paper.as_str(), c.themes[1].accent.as_str()), ("#15181C", "#00FF84"));
        // Only once, and new settings have nothing to change.
        let v = serde_json::to_value(&s).unwrap();
        assert_eq!(v["colors"]["dark"], "Midnight");
        assert_eq!(serde_json::from_value::<Settings>(v).unwrap().apart(), s);
        assert_eq!(Settings::default().apart(), Settings::default());
    }

    #[test]
    fn minimal_becomes_rail() {
        for (was, is) in [("minimal", "rail"), ("terminal", "terminal"), ("", "")] {
            let s = Settings { colors: Colors { style: was.into(), ..Default::default() }, ..Default::default() };
            assert_eq!(s.without_minimal().colors.style, is);
        }
    }

    #[test]
    fn old_and_new_files_load() {
        let s: Settings = serde_json::from_str(r#"{ "general": { "fps": 60 }, "future": 1 }"#).unwrap();
        assert_eq!((s.general.fps, s.general.volume), (60, 100));
        let v = serde_json::to_value(&s).unwrap();
        assert_eq!(serde_json::from_value::<Settings>(v).unwrap(), s);
    }

    #[test]
    fn imports_the_original() {
        let d = std::env::temp_dir().join(format!("slab-import-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let config = r#"{ "version": 2, "someone": { "general": { "user": { "fps": 48, "playbackfocus": "pause", "playbacksleep": "stop", "playbackmaximized": "run" },
            "wallpaperconfig": { "selectedwallpapers": { "Monitor0": { "file": "C:/w/1/scene.pkg" } } },
            "playlists": [ { "name": "P", "items": ["C:/w/1/scene.pkg", "C:/w/2/a.mp4"], "settings": { "delay": 5, "mode": "timer", "order": "random" } } ] },
            "wproperties": { "C:/w/2/a.mp4": { "Monitor1": { "alignment": 4 } } } } }"#;
        std::fs::write(d.join("config.json"), config).unwrap();
        let s = Settings::import(&d, &["left".into(), "right".into()]).unwrap();
        std::fs::remove_dir_all(&d).unwrap();
        assert_eq!((s.general.fps, s.rules.focused, s.rules.maximized, s.rules.asleep), (48, Do::Pause, Do::Run, Do::Stop));
        assert_eq!(s.screens["left"].wallpaper, r"C:\w\1");
        assert_eq!(s.wallpapers[r"C:\w\2"]["alignment"], 4);
        assert_eq!((s.playlists[0].items.len(), s.playlists[0].minutes, s.playlists[0].random), (2, 5.0, true));
    }
}
