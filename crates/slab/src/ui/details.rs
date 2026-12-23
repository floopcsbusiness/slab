//! What is known about one wallpaper, and everything that can be changed about it.
use super::kit::*;
use super::library::{Entry, Origin};
use super::*;
use formats::json::{self, Map, Value};
use formats::project::{Kind, condition};
use std::collections::HashMap;

#[derive(Default)]
pub struct State {
    /// The wallpaper everything below was read for.
    of: String,
    properties: Vec<(String, Value)>,
    /// Words the wallpaper brings along for its labels.
    texts: Map<String, Value>,
    /// The original's words for common labels.
    known: Option<HashMap<String, String>>,
    new_set: String,
    new_list: String,
}

/// A piece of the simple HTML that authors write in labels.
#[derive(Debug, PartialEq)]
enum Piece {
    Text(String),
    Link(String, String),
    Line,
}

fn entity(s: &str) -> Option<char> {
    Some(match s {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        _ => {
            let n = s.strip_prefix('#')?;
            char::from_u32(n.strip_prefix(['x', 'X']).map_or_else(|| n.parse().ok(), |h| u32::from_str_radix(h, 16).ok())?)?
        }
    })
}

/// Reads labels: tags are dropped, except links, line breaks and rules.
fn pieces(html: &str) -> Vec<Piece> {
    let (mut out, mut now, mut link) = (Vec::new(), String::new(), None::<String>);
    let flush = |now: &mut String, link: &Option<String>, out: &mut Vec<Piece>| {
        let t = now.split_whitespace().collect::<Vec<_>>().join(" ");
        if !t.is_empty() {
            out.push(link.clone().map_or_else(|| Piece::Text(t.clone()), |l| Piece::Link(t.clone(), l)));
        }
        now.clear();
    };
    let mut rest = html;
    while let Some(c) = rest.chars().next() {
        let opens = c == '<' && rest[1..].starts_with(|c: char| c == '/' || c.is_ascii_alphabetic());
        let end = if opens { rest.find('>') } else { None };
        if let Some(end) = end {
            let inside = &rest[1..end];
            let name = inside.trim_start_matches('/').split(|c: char| !c.is_ascii_alphanumeric()).next().unwrap_or_default().to_lowercase();
            match (name.as_str(), inside.starts_with('/')) {
                ("br" | "p" | "div" | "li" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6", _) => flush(&mut now, &link, &mut out),
                ("hr", _) => {
                    flush(&mut now, &link, &mut out);
                    out.push(Piece::Line);
                }
                ("a", closes) => {
                    flush(&mut now, &link, &mut out);
                    let address = || {
                        let at = inside.to_lowercase().find("href=")? + 5;
                        let q = inside.get(at..)?.chars().next()?;
                        let body = &inside[at + 1..];
                        Some(if q == '"' || q == '\'' { body.split(q).next()?.to_owned() } else { inside[at..].split_whitespace().next()?.to_owned() })
                    };
                    link = if closes { None } else { address() };
                }
                // A picture that links somewhere: say where.
                ("img", _) if now.trim().is_empty() => now.extend(link.as_ref().and_then(|l| direct(l).split('/').nth(2)).map(|h| format!("{} ", h.trim_start_matches("www.")))),
                _ => {}
            }
            rest = &rest[end + 1..];
        } else if let Some((ch, n)) = rest.strip_prefix('&').and_then(|r| r.find(';').filter(|n| *n < 8).and_then(|n| Some((entity(&r[..n])?, n + 2)))) {
            now.push(ch);
            rest = &rest[n..];
        } else {
            now.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    flush(&mut now, &link, &mut out);
    out
}

/// Links in the Workshop go through a page of Steam's that warns about strangers.
fn direct(url: &str) -> &str {
    url.trim().split("linkfilter/?url=").last().unwrap_or(url)
}

pub fn flat(html: &str) -> String {
    pieces(html).into_iter().filter_map(|p| match p { Piece::Text(t) | Piece::Link(t, _) => Some(t), Piece::Line => None }).collect::<Vec<_>>().join(" ")
}

fn same(a: &Value, b: &Value) -> bool {
    a == b || a.is_number() && b.is_number() && a.as_f64() == b.as_f64()
}

/// Whole numbers are written without a point, as the original does.
fn number(v: f64) -> Value {
    if v.fract() == 0.0 && v.abs() < 1e15 { (v as i64).into() } else { ((v * 1e6).round() / 1e6).into() }
}

/// `2024-05-12`
pub fn date(seconds: i64) -> String {
    let days = seconds.div_euclid(86400) + 719_468;
    let era = days.div_euclid(146_097);
    let d = days.rem_euclid(146_097);
    let y = (d - d / 1460 + d / 36524 - d / 146_096) / 365;
    let n = d - (365 * y + y / 4 - y / 100);
    let m = (5 * n + 2) / 153;
    format!("{}-{:02}-{:02}", y + era * 400 + (m >= 10) as i64, if m < 10 { m + 3 } else { m - 9 }, n - (153 * m + 2) / 5 + 1)
}

pub fn bytes(n: u64) -> String {
    match n {
        0..1_048_576 => format!("{} KB", n.div_ceil(1024)),
        1_048_576..1_073_741_824 => format!("{:.1} MB", n as f64 / 1_048_576.0),
        _ => format!("{:.2} GB", n as f64 / 1_073_741_824.0),
    }
}

impl App {
    /// Reads the words the original has for things, once.
    pub fn read_words(&mut self) {
        if self.details.known.is_none() {
            // Labels every wallpaper may use; the original is installed, so its own words are at hand.
            let file = self.set.steam().map(|s| formats::steam::Library::locate(&s)).and_then(|l| l.assets()).map(|a| a.with_file_name("locale").join("ui_en-us.json"));
            let all = file.and_then(|f| std::fs::read(f).ok()).and_then(|b| json::parse(&b).ok()).unwrap_or_default();
            let all = all.as_object().into_iter().flatten().filter(|(k, _)| k.starts_with("ui_browse_prop") || k.starts_with("ui_editor_"));
            self.details.known = Some(all.filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned()))).collect());
        }
    }

    fn read_details(&mut self, e: &Entry) {
        self.read_words();
        if self.details.of == e.key {
            return;
        }
        let d = &mut self.details;
        d.of = e.key.clone();
        d.new_set.clear();
        d.properties = e.p.properties.iter().filter(|(_, p)| p["type"] != "hidden").map(|(k, p)| (k.clone(), p.clone())).collect();
        let order = |p: &Value, k: &str| json::num(&p[k]).unwrap_or(0.0);
        d.properties.sort_by(|a, b| order(&a.1, "order").total_cmp(&order(&b.1, "order")).then(order(&a.1, "index").total_cmp(&order(&b.1, "index"))));
        let texts = std::fs::read(e.p.content.join("project.json")).ok().and_then(|b| json::parse(&b).ok()).unwrap_or_default();
        let l = &texts["general"]["localization"];
        d.texts = l["en-us"].as_object().or_else(|| l.as_object()?.values().next()?.as_object()).cloned().unwrap_or_default();
    }

    /// What a label says, whether it is written out or only named.
    pub fn words(&self, raw: &str) -> String {
        let d = &self.details;
        let named = d.texts.get(raw).and_then(Value::as_str).or_else(|| d.known.as_ref()?.get(raw).map(String::as_str));
        named.map_or_else(|| raw.strip_prefix("ui_").map_or(raw.to_owned(), |r| r.replace('_', " ")), str::to_owned)
    }

    fn value(&self, e: &Entry, name: &str, default: &Value) -> Value {
        self.set.wallpapers.get(&e.key).and_then(|m| m.get(name)).unwrap_or(default).clone()
    }

    fn put(&mut self, e: &Entry, name: &str, v: Value, default: &Value) {
        let m = self.set.wallpapers.entry(e.key.clone()).or_default();
        if same(&v, default) {
            m.shift_remove(name);
        } else {
            m.insert(name.to_owned(), v);
        }
        if m.is_empty() {
            self.set.wallpapers.remove(&e.key);
        }
    }

    pub fn details_panel(&mut self, ui: &mut Ui, e: &Rc<Entry>) {
        self.read_details(e);
        let p = pal();
        ScrollArea::vertical().auto_shrink(false).id_salt(("details", &e.key)).show(ui, |ui| {
            Frame::new().inner_margin(Margin { left: 22, right: 10, top: 18, bottom: 30 }).show(ui, |ui| {
                ui.set_width(372.0 - 22.0 - 10.0 - 16.0);
                rising(ui, Id::unique(("details", &e.key)), 0.0, |ui| {
                    ui.spacing_mut().item_spacing = vec2(8.0, 9.0);
                    let id = Id::unique(("poster", &e.key));
                    let moves = e.p.preview.as_ref().is_some_and(|f| f.extension().is_some_and(|x| x.eq_ignore_ascii_case("gif")));
                    if poster(ui, &e.p.title, |ctx, paint, rect| self.picture(ctx, paint, id, rect, e, moves)) {
                        self.pick = None;
                    }
                    let size = self.library.sizes.get(&e.key).map_or("...".into(), |s| bytes(*s));
                    let kind = recased(if e.p.preset { "PRESET" } else { e.p.kind.label() }, look());
                    text(ui, &format!("{kind}  /  {size}  /  {}", date(e.updated)), 11.5, p.soft);
                    if !e.p.tags.is_empty() || e.p.rating != "Everyone" {
                        let mut t = e.p.tags.clone();
                        t.extend((e.p.rating != "Everyone").then(|| e.p.rating.clone()));
                        text(ui, &t.join(", ").to_uppercase(), 11.5, p.soft);
                    }
                    ui.add_space(2.0);
                    self.actions(ui, e);
                    ui.add_space(8.0);
                    if e.p.kind != Kind::Application {
                        self.common(ui, e);
                        self.own_options(ui, e);
                        self.saved_sets(ui, e);
                        heading(ui, "Hotkey");
                        self.hotkey(ui, &Action::Wallpaper(e.key.clone()));
                    }
                    let about = flat_bb(&e.p.description);
                    if !about.is_empty() {
                        heading(ui, "About");
                        text(ui, &about, 12.0, p.soft);
                    }
                });
            });
        });
    }

    fn actions(&mut self, ui: &mut Ui, e: &Rc<Entry>) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            let favorite = self.set.favorites.contains(&e.key);
            if Push::icon(if favorite { STAR } else { STAR_OFF }).on(favorite).morph(&e.key).named(ui, if favorite { "No longer a favorite" } else { "Favorite" }).clicked() {
                self.favorite(&e.key);
            }
            let lists = Push::icon(LIST).named(ui, "Add to a playlist");
            self.playlist_menu(&lists, e);
            if Push::icon(WINDOW).named(ui, "Play in a window").clicked() {
                self.in_window(e);
            }
            if Push::icon(FOLDER).named(ui, "Open its files").clicked() {
                open_files(&e.p);
            }
            if e.origin == Origin::Workshop {
                if Push::icon(LINK).named(ui, "Workshop page").clicked() {
                    workshop_page(&e.p.id);
                }
                if Push::icon(TRASH).named(ui, "Unsubscribe").clicked() {
                    self.ask_unsubscribe(e.p.id.parse().unwrap_or(0), &e.p.title);
                }
            }
            if e.origin == Origin::Own && Push::icon(PENCIL).named(ui, "Edit").clicked() {
                self.edit(&e.p.dir);
            }
            if e.origin == Origin::Own && Push::icon(TRASH).named(ui, "Delete").clicked() {
                self.question = Some(Question {
                    title: if e.p.is_single() { "Delete this picture?" } else { "Delete this wallpaper?" }.into(),
                    text: if e.p.is_single() { format!("The file {} goes to the Recycle Bin.", e.p.dir.display()) } else { format!("{} and its folder go to the Recycle Bin.", e.p.title) },
                    yes: "Delete",
                    what: Sure::Recycle(e.p.dir.clone()),
                });
            }
            if e.origin == Origin::Own && e.p.dir.iter().any(|c| c == "wallpaper_engine") && ui.add(Push::new("Edit in Wallpaper Engine").small()).clicked() {
                // Its editor can only be started from its own window.
                open_outside("steam://rungameid/431960");
                self.say("Press Wallpaper Editor at the bottom left of Wallpaper Engine's window. Close it again when you are done.", false);
            }
        });
    }

    fn playlist_menu(&mut self, r: &Response, e: &Entry) {
        let frame = look::menu();
        Popup::from_toggle_button_response(r).frame(frame).gap(4.0).width(230.0).close_behavior(PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
            ui.set_width(230.0);
            ui.spacing_mut().item_spacing.y = 0.0;
            for (i, l) in self.set.playlists.clone().iter().enumerate() {
                if row(ui, r.id.with(i), &l.name, false).clicked() {
                    self.add_to(&l.name, &e.key);
                    ui.close();
                }
            }
            Frame::new().inner_margin(8.0).show(ui, |ui| {
                let f = field(ui, &mut self.details.new_list, "New playlist", 214.0, None);
                if f.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) && !self.details.new_list.trim().is_empty() {
                    let name = std::mem::take(&mut self.details.new_list);
                    let name = self.make_playlist(name.trim());
                    self.add_to(&name, &e.key);
                    ui.close();
                }
            });
        });
    }

    /// A slider for one of the settings every wallpaper has.
    fn common_slider(&mut self, ui: &mut Ui, e: &Entry, (name, words, default, most): (&str, &str, i64, f64)) {
        let d = Value::from(default);
        let mut v = json::num(&self.value(e, name, &d)).unwrap_or(default as f64);
        labelled(ui, words, |ui| {
            if slider(ui, &mut v, 0.0..=most, 1.0, Some(default as f64), words).changed() {
                self.put(e, name, number(v), &d);
            }
        });
    }

    fn common_switch(&mut self, ui: &mut Ui, e: &Entry, name: &str, words: &str) -> bool {
        let d = Value::from(false);
        let mut on = json::boolean(&self.value(e, name, &d)).unwrap_or(false);
        if switch(ui, &mut on, words) {
            self.put(e, name, on.into(), &d);
        }
        on
    }

    fn common(&mut self, ui: &mut Ui, e: &Entry) {
        // A still picture has nothing to play.
        if e.p.kind != Kind::Picture {
            heading(ui, "Playback");
            self.common_slider(ui, e, ("volume", "Volume", 100, 100.0));
            if e.p.kind == Kind::Web {
                return;
            }
            self.common_slider(ui, e, ("rate", "Speed", 100, 200.0));
        }
        heading(ui, "Picture");
        let d = Value::from(0);
        let mut mode = json::num(&self.value(e, "alignment", &d)).unwrap_or(0.0) as i64;
        let modes = [(0, "Fill the screen"), (1, "Show all of it"), (2, "Stretch"), (3, "Original size"), (4, "Free")].map(|(n, s)| (n, s.to_owned()));
        labelled(ui, "Placement", |ui| {
            if choose(ui, "alignment", &mut mode, &modes, ui.available_width()) {
                self.put(e, "alignment", mode.into(), &d);
            }
        });
        match mode {
            0 | 1 => self.common_slider(ui, e, ("alignmentposition", "Position", 50, 100.0)),
            3 | 4 => {
                self.common_slider(ui, e, ("alignmentx", "Horizontal", 50, 100.0));
                self.common_slider(ui, e, ("alignmenty", "Vertical", 50, 100.0));
                if mode == 4 {
                    self.common_slider(ui, e, ("alignmentz", "Zoom", 100, 190.0));
                }
            }
            _ => {}
        }
        self.common_switch(ui, e, "alignmentfliph", "Mirrored");
        if self.common_switch(ui, e, "wec_e", "Change the colors") {
            for (name, words) in [("wec_brs", "Brightness"), ("wec_con", "Contrast"), ("wec_sa", "Saturation"), ("wec_hue", "Hue")] {
                self.common_slider(ui, e, (name, words, 50, 100.0));
            }
        }
    }

    fn own_options(&mut self, ui: &mut Ui, e: &Entry) {
        let all = std::mem::take(&mut self.details.properties);
        let now: HashMap<&str, Value> = all.iter().map(|(k, p)| (k.as_str(), self.value(e, k, &p["value"]))).collect();
        let get = |k: &str| now.get(k).cloned();
        if all.iter().any(|(_, p)| p["type"].is_string()) {
            ui.add_space(6.0);
            heading(ui, "Options");
        }
        for (name, p) in &all {
            if !condition(p["condition"].as_str().unwrap_or_default(), &get) {
                continue;
            }
            let words = self.words(p["text"].as_str().unwrap_or(name));
            ui.push_id(name, |ui| self.option(ui, e, name, p, &words));
        }
        self.details.properties = all;
        if self.set.wallpapers.contains_key(&e.key) {
            ui.add_space(4.0);
            if ui.add(Push::new("Reset all of this").with(REFRESH).small()).clicked() {
                self.set.wallpapers.remove(&e.key);
            }
        }
    }

    fn option(&mut self, ui: &mut Ui, e: &Entry, name: &str, p: &Value, words: &str) {
        let default = &p["value"];
        let now = self.value(e, name, default);
        let title = flat(words);
        match p["type"].as_str().unwrap_or_default().to_lowercase().as_str() {
            "bool" => {
                let mut on = json::boolean(&now).unwrap_or(false);
                if switch(ui, &mut on, &title) {
                    self.put(e, name, on.into(), default);
                }
            }
            "slider" => {
                let n = |k: &str, d: f64| json::num(&p[k]).unwrap_or(d);
                let (low, high) = (n("min", 0.0), n("max", 100.0));
                let fine = p["fraction"] == true;
                let step = if fine { n("step", 0.0).max(0.0) } else { n("step", 1.0).max(1.0).round() };
                let mut v = json::num(&now).unwrap_or(low);
                let normal = json::num(default);
                labelled(ui, &title, |ui| {
                    if slider(ui, &mut v, low..=high.max(low + 1e-6), step, normal, &title).changed() {
                        self.put(e, name, number(v), default);
                    }
                });
            }
            "color" => {
                let v = json::floats(&now).unwrap_or_default();
                let mut c = [0, 1, 2].map(|i| v.get(i).copied().unwrap_or(1.0));
                ui.horizontal(|ui| {
                    ui.allocate_ui_with_layout(vec2(ui.available_width() - 90.0, 28.0), egui::Layout::left_to_right(Align::Center).with_main_wrap(true), |ui| text(ui, &title, 13.0, pal().ink));
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        if colour(ui, &mut c, &title) {
                            let t = c.map(|v| format!("{}", (v * 1e5).round() / 1e5)).join(" ");
                            self.put(e, name, t.into(), default);
                        }
                    });
                });
            }
            "combo" => {
                let list = p["options"].as_array().into_iter().flatten();
                let mut options: Vec<(Value, String)> = list.map(|o| (o["value"].clone(), flat(&self.words(o["label"].as_str().unwrap_or_default())))).collect();
                // The settings may hold a number where the author wrote text.
                let mut v = options.iter().find(|(v, _)| *v == now || text_of(v) == text_of(&now)).map_or(now.clone(), |o| o.0.clone());
                options.iter_mut().filter(|o| o.1.is_empty()).for_each(|o| o.1 = text_of(&o.0));
                labelled(ui, &title, |ui| {
                    if choose(ui, "combo", &mut v, &options, ui.available_width()) {
                        self.put(e, name, v.clone(), default);
                    }
                });
            }
            "textinput" => {
                let mut t = text_of(&now);
                labelled(ui, &title, |ui| {
                    if field(ui, &mut t, "Text", ui.available_width(), None).changed() {
                        self.put(e, name, t.clone().into(), default);
                    }
                });
            }
            kind @ ("file" | "directory" | "scenetexture" | "usershortcut") => labelled(ui, &title, |ui| {
                let t = text_of(&now);
                let short = Path::new(&t).file_name().map_or(String::new(), |f| f.to_string_lossy().into_owned());
                ui.horizontal(|ui| {
                    let b = Push::new(if short.is_empty() { "Choose" } else { &short }).with(FOLDER).small();
                    if ui.add(b).clicked() {
                        let kinds = match (kind, p["fileType"].as_str()) {
                            ("file", Some("video")) => Some(("Videos", "*.webm;*.mp4;*.ogv;*.ogg")),
                            ("file" | "scenetexture", _) => Some(("Pictures and videos", "*.png;*.jpg;*.jpeg;*.gif;*.bmp;*.webp;*.mp4;*.webm")),
                            _ => None,
                        };
                        self.choose_file(Chosen::Property(e.key.clone(), name.to_owned()), kind == "directory", kinds);
                    }
                    if !same(&now, default) && Push::icon(CLOSE).small().named(ui, "Back to the original").clicked() {
                        self.put(e, name, default.clone(), default);
                    }
                });
            }),
            "group" => {
                ui.add_space(6.0);
                heading(ui, &title);
            }
            _ => {
                for piece in pieces(words) {
                    match piece {
                        Piece::Line => {
                            let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 9.0), Sense::hover());
                            ui.painter().hline(line.x_range(), line.center().y, if look() == look::Look::Slab { Stroke::new(1.0, pal().soft) } else { look::edge() });
                        }
                        Piece::Text(t) => _ = text(ui, &t, 12.0, pal().soft),
                        Piece::Link(t, url) => link(ui, &t, &url),
                    }
                }
            }
        }
    }

    fn saved_sets(&mut self, ui: &mut Ui, e: &Entry) {
        ui.add_space(6.0);
        heading(ui, "Saved versions");
        let sets = self.set.presets.get(&e.key).cloned().unwrap_or_default();
        let mut gone = None;
        ui.horizontal_wrapped(|ui| {
            for (name, values) in &sets {
                let on = self.set.wallpapers.get(&e.key).unwrap_or(&Map::new()) == values;
                let r = chip(ui, name, on);
                if r.clicked() {
                    if values.is_empty() { self.set.wallpapers.remove(&e.key) } else { self.set.wallpapers.insert(e.key.clone(), values.clone()) };
                }
                r.context_menu(|ui| {
                    ui.set_width(150.0);
                    if row(ui, Id::unique("remove set"), "Remove", false).clicked() {
                        gone = Some(name.clone());
                        ui.close();
                    }
                });
            }
        });
        if let (Some(g), Some(m)) = (gone, self.set.presets.get_mut(&e.key)) {
            m.remove(&g);
        }
        ui.horizontal(|ui| {
            let f = field(ui, &mut self.details.new_set, "Name for how it is now", ui.available_width() - 40.0, None);
            let enter = f.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if (Push::icon(PLUS).small().named(ui, "Save how it is now").clicked() || enter) && !self.details.new_set.trim().is_empty() {
                let name = std::mem::take(&mut self.details.new_set).trim().to_owned();
                let now = self.set.wallpapers.get(&e.key).cloned().unwrap_or_default();
                self.set.presets.entry(e.key.clone()).or_default().insert(name, now);
            }
        });
        ui.add_space(6.0);
    }
}

fn text_of(v: &Value) -> String {
    v.as_str().map_or_else(|| if v.is_null() { String::new() } else { v.to_string() }, str::to_owned)
}

/// Descriptions use the forum codes of Steam, such as `[b]` and `[url=...]`.
pub fn flat_bb(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(c) = rest.chars().next() {
        let tag = rest.strip_prefix('[').and_then(|r| r.find(']').filter(|n| *n < 200)).filter(|n| rest[1..=*n].trim_start_matches('/').starts_with(|c: char| c.is_ascii_alphabetic() || c == '*'));
        match tag {
            Some(n) => rest = &rest[n + 2..],
            None => {
                out.push(c);
                rest = &rest[c.len_utf8()..];
            }
        }
    }
    out.trim().to_owned()
}

/// A switch with words next to it. The words can be clicked too.
pub fn switch(ui: &mut Ui, on: &mut bool, words: &str) -> bool {
    let p = pal();
    let g = plain(ui.painter(), &recased(words, look()), font(13.0), p.ink, ui.available_width() - 62.0, usize::MAX);
    let high = g.size().y.max(24.0);
    let before = *on;
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), high), Sense::click());
    ui.painter().galley(pos2(rect.min.x, rect.center().y - g.size().y / 2.0), g, p.ink);
    if r.clicked() {
        *on = !*on;
    }
    let spot = Rect::from_center_size(pos2(rect.max.x - if look() == look::Look::Slab { 24.0 } else { 23.0 }, rect.center().y), vec2(46.0, 24.0));
    ui.scope_builder(UiBuilder::new().max_rect(spot), |ui| toggle(ui, on, words));
    r.on_hover_cursor(CursorIcon::PointingHand);
    *on != before
}

/// Underlined words that open a web page.
pub fn link(ui: &mut Ui, words: &str, url: &str) {
    let p = pal();
    let g = plain(ui.painter(), &recased(words, look()), font(12.0), Color32::PLACEHOLDER, ui.available_width(), 3);
    let (rect, r) = ui.allocate_exact_size(g.size(), Sense::click());
    r.widget_info(|| WidgetInfo::labeled(Role::Link, true, words));
    let h = follow(ui.ctx(), r.id.with("over"), r.hovered() as u8 as f32, 0.2, EASE);
    if look() == look::Look::Minimal {
        ui.painter().galley(rect.min, g, p.deep);
        ui.painter().hline(rect.x_range(), rect.max.y - 1.0, Stroke::new(1.0, p.deep.gamma_multiply(h)));
        ring(ui, rect, &r);
        if r.clicked() {
            open_link(direct(url));
        }
        r.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(url);
        return;
    }
    ui.painter().galley(rect.min, g, mix(p.ink, p.deep, h));
    ui.painter().hline(rect.x_range(), rect.max.y, Stroke::new(1.0, p.soft));
    if h > 0.0 {
        ui.painter().hline(rect.min.x..=rect.min.x + rect.width() * h, rect.max.y, Stroke::new(2.0, p.accent));
    }
    ring(ui, rect, &r);
    if r.clicked() {
        open_link(direct(url));
    }
    r.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(url);
}

/// What a large picture stands on, in the Slab style with a block behind it.
pub fn stand(ui: &Ui, rect: Rect, block: f32, back: Color32) {
    if look() == look::Look::Slab {
        ui.painter().rect_filled(rect.translate(Vec2::splat(block)), 0.0, pal().accent);
    }
    ui.painter().rect_filled(rect, look::corner(rect), back);
}

/// The picture and the name at the top of a panel. Returns whether the panel was closed.
pub fn poster(ui: &mut Ui, title: &str, picture: impl FnOnce(&Context, &Painter, Rect)) -> bool {
    let p = pal();
    let wide = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(wide, wide * 0.75), Sense::hover());
    stand(ui, rect, 5.0, p.surface);
    picture(ui.ctx(), ui.painter(), rect);
    rim(ui.painter(), rect, 0.0, 0.0);
    let spot = Rect::from_min_size(rect.right_top() + vec2(-38.0, 8.0), Vec2::splat(28.0));
    let close = ui.place(spot, Push::icon(CLOSE).small());
    close.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Close"));
    ui.add_space(6.0);
    let g = caps(ui.painter(), title, medium(16.0), p.ink, wide, 4);
    let (at, t) = ui.allocate_exact_size(g.size(), Sense::hover());
    t.widget_info(|| WidgetInfo::labeled(Role::Label, true, title));
    ui.painter().galley(at.min, g, p.ink);
    close.on_hover_text("Close").clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels() {
        let t = |s: &str| Piece::Text(s.into());
        assert_eq!(pieces("<hr><a href='https://a.b/?x=1'>Buy &amp; be<br>happy<img src='c'></a>"), [
            Piece::Line,
            Piece::Link("Buy & be".into(), "https://a.b/?x=1".into()),
            Piece::Link("happy".into(), "https://a.b/?x=1".into())
        ]);
        assert_eq!(pieces("Size < 3 & <b>more</b> &#9749; &bogus; <"), [t("Size < 3 & more ☕ &bogus; <")]);
        assert_eq!(flat("<br></br><u><h4>Colour Settings:</h4></u></h5>"), "Colour Settings:");
        assert_eq!(flat("💐 <a href=http://x>日本</a>"), "💐 日本");
        assert_eq!(flat("<a href='https://steamcommunity.com/linkfilter/?url=https://www.a.pro/x'><img src='y'/> by A</a>"), "a.pro by A");
        assert_eq!(flat_bb("[h1]A[/h1] [url=https://x.y]b[/url] [1] c [*]d"), "A b [1] c d");
    }

    #[test]
    fn numbers_and_dates() {
        assert_eq!((number(3.0).to_string(), number(0.1 + 0.2).to_string()), ("3".into(), "0.3".into()));
        assert!(same(&1.into(), &1.0.into()) && !same(&"1".into(), &1.into()));
        assert_eq!([0, 951_782_400, 1_709_164_800, 1_735_603_200].map(date), ["1970-01-01", "2000-02-29", "2024-02-29", "2024-12-31"]);
        assert_eq!([bytes(10), bytes(3 << 20), bytes(5 << 30)], ["1 KB", "3.0 MB", "5.00 GB"]);
    }
}
