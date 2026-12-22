//! The page for finding wallpapers in the Steam Workshop.
use super::details::{bytes, date, flat_bb, poster, switch};
use super::installed::{Tile, cards, drawer, tag, working};
use super::kit::*;
use super::steam::Steam;
use super::steam::wire::{self, Have, Item, Search, Sort, Tell};
use super::*;
use std::collections::{BTreeSet, HashMap};

const SORTS: [(&str, Sort, u32); 8] = [
    ("Popular today", Sort::Trend, 1),
    ("Popular this week", Sort::Trend, 7),
    ("Popular this month", Sort::Trend, 30),
    ("Popular this year", Sort::Trend, 365),
    ("Best rated", Sort::Votes, 0),
    ("Newest", Sort::New, 0),
    ("Just updated", Sort::Updated, 0),
    ("Most subscribed", Sort::Subscribed, 0),
];
// Tags exactly as the Workshop writes them.
const KINDS: [&str; 3] = ["Scene", "Video", "Web"];
const PRESET: &str = "Preset";
const GENRES: [&str; 25] = [
    "Abstract", "Animal", "Anime", "Cartoon", "CGI", "Cyberpunk", "Fantasy", "Game", "Girls", "Guys", "Landscape", "Medieval", "Memes", "MMD", "Music", "Nature", "Pixel art", "Relaxing", "Retro",
    "Sci-Fi", "Sports", "Technology", "Television", "Vehicle", "Unspecified",
];
const TRAITS: [&str; 6] = ["Approved", "Audio responsive", "Customizable", "Media Integration", "HDR", "3D"];
const SIZES: [&str; 13] = [
    "Any size", "Dynamic resolution", "1920 x 1080", "2560 x 1440", "3840 x 2160", "Ultrawide 2560 x 1080", "Ultrawide 3440 x 1440", "Dual 3840 x 1080", "Dual 5120 x 1440", "Dual 7680 x 2160",
    "Portrait 1080 x 1920", "Portrait 1440 x 2560", "Portrait 2160 x 3840",
];
/// What Steam sends at once.
const PAGE: u32 = 50;

#[derive(Default)]
pub struct State {
    pub steam: Steam,
    text: String,
    /// When something was typed last. Not every letter is worth a search.
    typed: f64,
    sort: Option<usize>,
    chosen: BTreeSet<&'static str>,
    size: usize,
    author: Option<u64>,
    /// The search that was sent last.
    asked: Option<Search>,
    /// Counts lists, so that a new one begins at its top.
    list: u64,
    items: Vec<Rc<Item>>,
    total: u32,
    waiting: bool,
    problem: Option<String>,
    have: HashMap<u64, Have>,
    names: HashMap<u64, String>,
    pick: Option<Rc<Item>>,
}

impl State {
    fn wanted(&self, mature: bool) -> Search {
        let (_, sort, days) = SORTS[self.sort.unwrap_or(1)];
        let on = |all: &[&'static str]| all.iter().copied().filter(|t| self.chosen.contains(t)).collect::<Vec<_>>();
        let (mut with, mut without) = (on(&TRAITS), vec!["Asset", "Application"]);
        let (kinds, presets) = (on(&KINDS), self.chosen.contains(PRESET));
        match (&kinds[..], presets) {
            ([], false) => {}
            ([], true) => with.push(PRESET),
            ([one], false) => {
                with.push(one);
                without.push(PRESET);
            }
            _ => {
                without.extend(KINDS.iter().filter(|k| !kinds.contains(k)));
                without.extend((!presets).then_some(PRESET));
            }
        }
        // Steam can only ask for all of several tags, so the other genres are left out instead.
        match &on(&GENRES)[..] {
            [] => {}
            [one] => with.push(one),
            some => without.extend(GENRES.iter().filter(|g| !some.contains(g))),
        }
        with.extend((self.size > 0).then(|| SIZES[self.size]));
        if !mature {
            without.extend(["Questionable", "Mature"]);
        }
        let own = |v: Vec<&str>| v.into_iter().map(str::to_owned).collect();
        Search { n: 0, text: self.text.trim().to_owned(), sort, days, with: own(with), without: own(without), author: self.author, page: 1 }
    }

    /// Whether Steam still has something to do for us.
    fn busy(&self) -> bool {
        self.steam.open > 0 || self.have.values().any(|h| matches!(h, Have::Waiting | Have::Loading(..)))
    }

    fn title(&self, id: u64) -> Option<String> {
        self.items.iter().chain(&self.pick).find(|i| i.id == id).map(|i| i.title.clone())
    }
}

/// `1234567` as `1,234,567`
fn commas(n: u64) -> String {
    let s = n.to_string();
    let first = (s.len() - 1) % 3 + 1;
    s.as_bytes()[first..].chunks(3).fold(s[..first].to_owned(), |t, c| t + "," + &String::from_utf8_lossy(c))
}

impl App {
    /// Takes in what Steam said, and lets go of it when it is not needed.
    pub fn hear_steam(&mut self) {
        for t in self.workshop.steam.take() {
            let w = &mut self.workshop;
            match t {
                Tell::Ready => {}
                Tell::Failed(why) => {
                    (w.problem, w.waiting, w.asked) = (Some(why), false, None);
                    w.have.retain(|_, h| *h == Have::Yes);
                    self.library.show_again();
                }
                Tell::Found { n, total, items } => {
                    let Some(asked) = w.asked.as_ref().filter(|a| a.n == n) else { continue };
                    if asked.page == 1 {
                        w.items.clear();
                        w.list = n;
                    }
                    (w.total, w.waiting) = (total, false);
                    for i in items {
                        w.have.insert(i.id, i.have);
                        // The order may change between two pages.
                        if !w.items.iter().any(|x| x.id == i.id) {
                            w.items.push(Rc::new(i));
                        }
                    }
                }
                Tell::Missed { n, why } if w.asked.as_ref().is_some_and(|a| a.n == n) => (w.problem, w.waiting) = (Some(why), false),
                Tell::Missed { .. } => {}
                Tell::Name { id, name } => _ = w.names.insert(id, name),
                Tell::Have { id, have } => {
                    let before = w.have.insert(id, have);
                    if have == Have::Yes && before != Some(Have::Yes) {
                        let title = w.title(id).unwrap_or("The wallpaper".into());
                        self.say(format!("{title} is here"), false);
                    }
                }
                Tell::Wrong { id, why } => {
                    w.have.remove(&id);
                    // Searches again, because only Steam knows how it is now.
                    w.asked = None;
                    self.library.show_again();
                    self.library.look(self.set.steam(), places(&self.set));
                    self.say(why, true);
                }
            }
        }
        if self.page != Page::Workshop && self.workshop.steam.is_open() && !self.workshop.busy() {
            self.workshop.steam.end();
        }
    }

    pub fn ask_steam(&mut self, a: wire::Ask) {
        if let Err(e) = self.workshop.steam.ask(&self.ctx, &a) {
            self.workshop.problem = Some(e.clone());
            self.say(e, true);
        }
    }

    /// Removes something that was subscribed to, from the screens first.
    pub fn unsubscribe(&mut self, id: u64) {
        if let Some(e) = self.library.from_workshop(id).cloned() {
            let on: Vec<String> = self.link.state.shown.iter().filter(|s| s.folder == e.key).map(|s| s.area.clone()).collect();
            for area in on {
                self.ask(Ask::Clear { screen: Some(area).filter(|a| a != settings::ALL) });
            }
            self.pick = self.pick.take().filter(|p| *p != e.key);
            self.library.hide(&e.key);
        }
        self.workshop.have.insert(id, Have::No);
        self.ask_steam(wire::Ask::Unsubscribe(id));
    }

    fn search_workshop(&mut self, page: u32) {
        let n = self.workshop.asked.as_ref().map_or(self.workshop.list, |a| a.n) + 1;
        let s = Search { n, page, ..self.workshop.wanted(self.set.browser.mature) };
        (self.workshop.asked, self.workshop.waiting, self.workshop.problem) = (Some(s.clone()), true, None);
        self.ask_steam(wire::Ask::Search(s));
    }

    pub fn workshop_page(&mut self, ui: &mut Ui) {
        let p = pal();
        let now = ui.ctx().time();
        let want = self.workshop.wanted(self.set.browser.mature);
        let same = self.workshop.asked.as_ref().is_some_and(|a| Search { n: a.n, page: a.page, ..want.clone() } == *a);
        if !same && self.workshop.problem.is_none() {
            let left = self.workshop.typed + 0.35 - now;
            if left > 0.0 { ui.ctx().request_repaint_after(Duration::from_secs_f64(left)) } else { self.search_workshop(1) }
        }
        let side = Frame::new().fill(p.paper).inner_margin(Margin { left: 20, right: 8, top: 18, bottom: 0 });
        let left = Panel::left("what").exact_size(258.0).resizable(false).show_separator_line(false).frame(side).show(ui, |ui| {
            ScrollArea::vertical().auto_shrink(false).id_salt("what").show(ui, |ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 8.0);
                rising(ui, Id::unique("what"), 0.0, |ui| self.workshop_filters(ui));
                ui.add_space(24.0);
            });
        });
        let r = left.response.rect;
        ui.painter().vline(r.max.x - 1.0, r.y_range(), look::edge());
        let open = self.workshop.pick.clone();
        drawer(ui, "item", open.is_some(), |ui| {
            if let Some(i) = open {
                self.item_panel(ui, &i);
            }
        });
        CentralPanel::no_frame().show(ui, |ui| {
            Frame::new().inner_margin(Margin { left: 20, right: 10, top: 18, bottom: 0 }).show(ui, |ui| {
                rising(ui, Id::unique("workshop"), 0.0, |ui| {
                    self.workshop_bar(ui);
                    ui.add_space(6.0);
                    self.workshop_grid(ui);
                })
            });
        });
    }

    fn workshop_bar(&mut self, ui: &mut Ui) {
        let wide = ui.available_width();
        let narrow = wide < 640.0;
        let mut find = |ui: &mut Ui, wide: f32| {
            let f = field(ui, &mut self.workshop.text, "Search the Workshop", wide, Some(SEARCH));
            if f.changed() {
                self.workshop.typed = ui.ctx().time();
            }
            if f.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                self.workshop.typed = 0.0;
            }
            if ui.input(|i| i.modifiers.command && i.key_pressed(Key::F)) {
                f.request_focus();
            }
        };
        if narrow {
            find(ui, wide - 12.0);
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            if !narrow {
                find(ui, (wide - 420.0).min(420.0));
            }
            let mut sort = self.workshop.sort.unwrap_or(1);
            let sorts: Vec<(usize, String)> = SORTS.iter().enumerate().map(|(i, s)| (i, s.0.to_owned())).collect();
            if choose(ui, "workshop sort", &mut sort, &sorts, 200.0) {
                self.workshop.sort = Some(sort);
            }
            if let Some(a) = self.workshop.author {
                let name = self.workshop.names.get(&a).cloned().unwrap_or("this person".into());
                if ui.add(Push::new(&format!("By {name}")).with(CLOSE).small().on(true)).on_hover_text("Show everyone's again").clicked() {
                    self.workshop.author = None;
                }
            }
            if self.workshop.waiting {
                text(ui, "Searching", 12.0, pal().soft);
            } else if self.workshop.problem.is_none() {
                text(ui, &commas(self.workshop.total as u64), 12.0, pal().soft);
            }
        });
    }

    fn workshop_filters(&mut self, ui: &mut Ui) {
        let w = &mut self.workshop;
        heading(ui, "Only");
        let mut set = |ui: &mut Ui, title: &str, items: &[&'static str]| {
            label(ui, title);
            ui.horizontal_wrapped(|ui| {
                for t in items {
                    let on = w.chosen.contains(t);
                    if chip(ui, t, on).clicked() && !w.chosen.remove(t) {
                        w.chosen.insert(t);
                    }
                }
            });
        };
        set(ui, "Type", &[KINDS[0], KINDS[1], KINDS[2], PRESET]);
        set(ui, "Genre", &GENRES);
        set(ui, "With", &TRAITS);
        labelled(ui, "Made for", |ui| {
            let sizes: Vec<(usize, String)> = SIZES.iter().enumerate().map(|(i, s)| (i, s.to_string())).collect();
            choose(ui, "made for", &mut w.size, &sizes, ui.available_width() - 6.0);
        });
        if !w.chosen.is_empty() || w.size > 0 {
            if ui.add(Push::new("Show everything").small()).clicked() {
                w.chosen.clear();
                w.size = 0;
            }
        }
        ui.add_space(8.0);
        heading(ui, "Not for everyone");
        ui.scope(|ui| {
            ui.set_max_width(ui.available_width() - 6.0);
            switch(ui, &mut self.set.browser.mature, "Also questionable and mature ones");
        });
        if !self.set.browser.blocked.is_empty() {
            ui.add_space(8.0);
            heading(ui, "Blocked");
            let mut free = None;
            ui.horizontal_wrapped(|ui| {
                for b in &self.set.browser.blocked {
                    let name = b.split_once(' ').map_or(b.as_str(), |x| x.1);
                    if ui.add(Push::new(name).with(CLOSE).small()).on_hover_text("Show their wallpapers again").clicked() {
                        free = Some(b.clone());
                    }
                }
            });
            free.map(|f| self.set.browser.blocked.remove(&f));
        }
    }

    fn workshop_grid(&mut self, ui: &mut Ui) {
        if let Some(why) = self.workshop.problem.clone() {
            ui.add_space(60.0);
            ui.vertical_centered(|ui| {
                let gone = why.contains("not running");
                text(ui, if gone { "STEAM IS NOT RUNNING" } else { "NO ANSWER FROM STEAM" }, 18.0, pal().ink);
                text(ui, if gone { "The Workshop is a part of Steam. Your own wallpapers work without it." } else { &why }, 13.0, pal().soft);
                ui.add_space(10.0);
                if gone && ui.add(Push::new("Start Steam").strong()).clicked() {
                    open_outside("steam://open/main");
                }
                ui.add_space(4.0);
                if ui.add(Push::new("Try again").with(REFRESH)).clicked() {
                    (self.workshop.problem, self.workshop.asked) = (None, None);
                }
            });
            return;
        }
        let blocked: BTreeSet<u64> = self.set.browser.blocked.iter().filter_map(|b| b.split(' ').next()?.parse().ok()).collect();
        let items: Vec<Rc<Item>> = self.workshop.items.iter().filter(|i| !blocked.contains(&i.author)).cloned().collect();
        if items.is_empty() {
            ui.add_space(60.0);
            ui.vertical_centered(|ui| {
                if self.workshop.waiting || self.workshop.asked.is_none() {
                    text(ui, "ASKING STEAM", 15.0, pal().ink);
                    working(ui);
                } else {
                    text(ui, "NOTHING FOUND", 18.0, pal().ink);
                    text(ui, "Try fewer or other words, or choose less on the left.", 13.0, pal().soft);
                }
            });
            return;
        }
        let salt = format!("workshop {}", self.workshop.list);
        let near = cards(ui, &salt, self.set.browser.size, items.len(), None, |i| Id::unique(("item", items[i].id)), |ui, i, id, rect, late| self.item_card(ui, id, rect, &items[i], late));
        let page = self.workshop.asked.as_ref().map_or(1, |a| a.page);
        if near && !self.workshop.waiting && page * PAGE < self.workshop.total {
            self.search_workshop(page + 1);
        }
    }

    fn have(&self, i: &Item) -> Have {
        self.workshop.have.get(&i.id).copied().unwrap_or(i.have)
    }

    /// The preview of something in the Workshop.
    fn web_picture(&mut self, ctx: &Context, paint: &Painter, id: Id, rect: Rect, url: &str, moves: bool) {
        self.pictures.show(ctx, paint, id, rect, Job::Web(url.to_owned()), moves.then(|| Job::WebFilm(url.to_owned())));
    }

    fn item_card(&mut self, ui: &mut Ui, id: Id, rect: Rect, i: &Rc<Item>, late: f32) {
        let p = pal();
        let have = self.have(i);
        let t = Tile { id, rect, title: &i.title, late, on: have == Have::Yes, picked: self.workshop.pick.as_ref().is_some_and(|x| x.id == i.id), keys: false };
        let (r, paint, image) = t.show(ui, |ctx, paint, image, over| self.web_picture(ctx, paint, id, image, &i.preview, over));
        if let Some(k) = KINDS.iter().chain(&[PRESET]).rev().find(|k| i.tags.iter().any(|t| t == *k)) {
            tag(&paint, pos2(image.min.x + 8.0, image.max.y - 27.0), k, p.ink, p.paper);
        }
        match have {
            Have::No => {}
            Have::Yes => _ = tag(&paint, image.left_top() + vec2(8.0, 8.0), "Installed", p.accent, p.on),
            Have::Waiting => _ = tag(&paint, image.left_top() + vec2(8.0, 8.0), "Waiting", p.ink, p.paper),
            Have::Loading(done, all) => {
                let share = done as f32 / all.max(1) as f32;
                tag(&paint, image.left_top() + vec2(8.0, 8.0), &format!("{:.0}%", share * 100.0), p.accent, p.on);
                let bar = Rect::from_min_max(pos2(image.min.x, image.max.y - 6.0), pos2(image.min.x + image.width() * share, image.max.y));
                if look() == look::Look::Minimal {
                    // Inside of the round corners.
                    let track = Rect::from_min_max(pos2(image.min.x + 10.0, image.max.y - 9.0), pos2(image.max.x - 10.0, image.max.y - 5.0));
                    look::pill(&paint, track, Color32::from_black_alpha(140), Stroke::NONE);
                    look::pill(&paint, super::kit::part(track, share), p.accent, Stroke::NONE);
                } else {
                    paint.rect_filled(bar, 0.0, p.accent);
                }
            }
        }
        if r.clicked() {
            self.workshop.pick = Some(i.clone());
        }
    }

    fn item_panel(&mut self, ui: &mut Ui, i: &Rc<Item>) {
        let p = pal();
        ScrollArea::vertical().auto_shrink(false).id_salt(("item", i.id)).show(ui, |ui| {
            Frame::new().inner_margin(Margin { left: 22, right: 10, top: 18, bottom: 30 }).show(ui, |ui| {
                ui.set_width(372.0 - 22.0 - 10.0 - 16.0);
                rising(ui, Id::unique(("item panel", i.id)), 0.0, |ui| {
                    ui.spacing_mut().item_spacing = vec2(8.0, 9.0);
                    let id = Id::unique(("item poster", i.id));
                    if poster(ui, &i.title, |ctx, paint, rect| self.web_picture(ctx, paint, id, rect, &i.preview, true)) {
                        self.workshop.pick = None;
                    }
                    let kind = KINDS.iter().chain(&[PRESET]).rev().find(|k| i.tags.iter().any(|t| t == *k)).unwrap_or(&"Wallpaper");
                    let size = if i.size > 0 { format!("  /  {}", bytes(i.size)) } else { String::new() };
                    text(ui, &format!("{}{size}  /  {}", cased(kind), date(i.updated)), 11.5, p.soft);
                    text(ui, &format!("{} SUBSCRIBERS  /  {:.0}% OF {} LIKE IT", commas(i.subscribers), i.score * 100.0, commas(i.votes as u64)), 11.5, p.soft);
                    let name = self.workshop.names.get(&i.author).cloned();
                    ui.horizontal(|ui| {
                        if let Some(n) = &name {
                            if ui.add(Push::new(&format!("By {n}")).small()).on_hover_text("Show everything from them").clicked() {
                                self.workshop.author = Some(i.author);
                            }
                        }
                        if Push::icon(EYE_OFF).small().named(ui, "Never show anything from them").clicked() {
                            self.set.browser.blocked.insert(format!("{} {}", i.author, name.as_deref().unwrap_or("Somebody")));
                            self.workshop.pick = None;
                        }
                    });
                    ui.add_space(6.0);
                    self.item_actions(ui, i);
                    ui.add_space(6.0);
                    let tags = i.tags.iter().filter(|t| !matches!(t.as_str(), "Wallpaper" | "Everyone")).cloned().collect::<Vec<_>>().join(", ");
                    text(ui, &tags.to_uppercase(), 11.5, p.soft);
                    let about = flat_bb(&i.about);
                    if !about.is_empty() {
                        heading(ui, "About");
                        text(ui, &about, 12.0, p.soft);
                    }
                });
            });
        });
    }

    fn item_actions(&mut self, ui: &mut Ui, i: &Rc<Item>) {
        match self.have(i) {
            Have::No => {
                if ui.add(Push::new("Subscribe").with(PLUS).strong().wide()).clicked() {
                    self.workshop.have.insert(i.id, Have::Waiting);
                    self.ask_steam(wire::Ask::Subscribe(i.id));
                }
            }
            Have::Waiting => bar(ui, None, "Waiting for Steam"),
            Have::Loading(done, all) => {
                let share = done as f32 / all.max(1) as f32;
                bar(ui, Some(share), &format!("{} of {}", bytes(done), bytes(all)));
            }
            Have::Yes => match self.library.from_workshop(i.id).cloned() {
                Some(e) => {
                    let on = self.shown().is_some_and(|s| s.folder == e.key);
                    if ui.add(Push::new(if on { "On your desktop" } else { "Show it" }).with(if on { CHECK } else { PLAY }).strong().wide().morph(i.id)).clicked() && !on {
                        self.show_there(Action::Wallpaper(e.key.clone()));
                        self.pick = Some(e.key.clone());
                    }
                }
                None => bar(ui, None, "Being unpacked"),
            },
        }
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            if ui.add(Push::new("In Steam").with(LINK).small()).on_hover_text("Its page, with comments and votes").clicked() {
                workshop_page(&i.id.to_string());
            }
            if self.have(i) != Have::No && ui.add(Push::new("Unsubscribe").with(TRASH).small()).clicked() {
                self.ask_unsubscribe(i.id, &i.title);
            }
        });
    }

    pub fn ask_unsubscribe(&mut self, id: u64, title: &str) {
        self.question = Some(Question {
            title: "Unsubscribe?".into(),
            text: format!("Steam deletes the files of {title}. You can subscribe again at any time."),
            yes: "Unsubscribe",
            what: Sure::Unsubscribe(id),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_become_tags() {
        let mut s = State::default();
        let w = s.wanted(false);
        assert_eq!((w.with.len(), w.without, w.days), (0, ["Asset", "Application", "Questionable", "Mature"].map(String::from).to_vec(), 7));
        s.chosen.extend(["Scene", "Anime", "Approved"]);
        let w = s.wanted(true);
        assert_eq!((w.with, w.without), (["Approved", "Scene", "Anime"].map(String::from).to_vec(), ["Asset", "Application", "Preset"].map(String::from).to_vec()));
        s.chosen = ["Scene", "Preset", "Anime", "Game"].into();
        let w = s.wanted(true);
        assert!(w.with.is_empty() && w.without.len() == 2 + 2 + GENRES.len() - 2 && !w.without.contains(&"Anime".to_owned()));
        s.chosen = ["Preset"].into();
        assert_eq!(s.wanted(true).with, ["Preset"]);
    }

    #[test]
    fn thousands() {
        assert_eq!([0, 12, 999, 1000, 1_423_372].map(commas), ["0", "12", "999", "1,000", "1,423,372"]);
    }
}
