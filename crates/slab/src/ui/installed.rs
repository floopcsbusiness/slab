//! The page with all wallpapers.
use super::kit::*;
use super::library::{Entry, Job, Origin};
use super::look::{self, Look};
use super::*;
use egui::emath::GuiRounding;
use crate::settings::Browser;
use formats::project::Kind;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub struct State {
    pub search: String,
    /// The folder that is looked into.
    pub shelf: Option<String>,
    new_shelf: String,
    /// The folders in the user's folder of pictures, with how much is in each.
    folders: BTreeMap<String, usize>,
    pub found: Vec<Rc<Entry>>,
    /// How many cards are next to each other.
    pub columns: usize,
    /// How many the filters leave out.
    hidden: usize,
    /// Every tag as the settings write it and by name, the most used first.
    tags: Vec<(String, String)>,
    /// What the list was made from.
    made_of: Option<(u64, String, Option<String>, Browser, BTreeSet<String>)>,
}

const SORTS: [(&str, &str); 6] = [("updated", "Last updated"), ("added", "Subscribed"), ("name", "Name"), ("size", "File size"), ("type", "Type"), ("favorite", "Favorites")];

/// What a wallpaper can be left out for, as the settings write it.
fn traits(e: &Entry, favorite: bool) -> Vec<String> {
    let origin = match e.origin {
        Origin::Workshop => "workshop",
        Origin::Own => "own",
        Origin::Official => "official",
    };
    let mut t = vec![format!("from:{origin}"), format!("type:{}", if e.p.preset { "preset" } else { e.p.kind.label() }.to_lowercase()), format!("rating:{}", e.p.rating.to_lowercase())];
    if !favorite {
        t.push("not:favorite".into());
    }
    t
}

pub fn matches(e: &Entry, b: &Browser, favorite: bool, words: &[&str]) -> bool {
    // A wallpaper with several tags stays as long as one of them is wanted.
    let tags = || e.p.tags.is_empty() || e.p.tags.iter().any(|t| !b.hidden.contains(&format!("tag:{}", t.to_lowercase())));
    words.iter().all(|w| e.words.contains(w)) && !traits(e, favorite).iter().any(|t| b.hidden.contains(t)) && tags()
}

impl App {
    pub fn installed_page(&mut self, ui: &mut Ui) {
        self.refresh_list();
        let open = self.pick.as_ref().and_then(|k| self.library.get(k)).cloned();
        beside(ui, "where", open.is_some(), |ui| self.where_panel(ui));
        drawer(ui, "details", open.is_some(), |ui| {
            if let Some(e) = open {
                self.details_panel(ui, &e);
            }
        });
        CentralPanel::no_frame().show(ui, |ui| {
            Frame::new().inner_margin(Margin { left: 20, right: 10, top: 18, bottom: 0 }).show(ui, |ui| {
                rising(ui, Id::unique("installed"), 0.0, |ui| {
                    if look() == Look::Cover && self.pick.is_none() {
                        self.hero(ui);
                    }
                    self.toolbar(ui);
                    ui.add_space(6.0);
                    self.grid(ui, None);
                })
            });
        });
    }

    pub fn refresh_list(&mut self) {
        let b = &self.set.browser;
        let now = (self.library.version, self.installed.search.to_lowercase(), self.installed.shelf.clone(), b.clone(), self.set.favorites.clone());
        if self.installed.made_of.as_ref() == Some(&now) {
            return;
        }
        let words: Vec<&str> = now.1.split_whitespace().collect();
        let favorite = |e: &Entry| self.set.favorites.contains(&e.key);
        let mut folders = BTreeMap::new();
        for e in self.library.all.iter().filter(|e| !e.shelf.is_empty()) {
            // Also in every folder around it.
            for end in e.shelf.match_indices('/').map(|m| m.0).chain([e.shelf.len()]) {
                *folders.entry(e.shelf[..end].to_owned()).or_insert(0) += 1;
            }
        }
        let shelf = now.2.as_ref().filter(|s| b.shelves.contains_key(*s) || folders.contains_key(*s));
        let inside = |e: &Entry| shelf.is_none_or(|s| e.is_in(s) || b.shelves.get(s).is_some_and(|own| own.contains(&e.key)));
        let mut found: Vec<Rc<Entry>> = self.library.all.iter().filter(|e| matches(e, b, favorite(e), &words) && inside(e)).cloned().collect();
        let name = |e: &Rc<Entry>| e.p.title.to_lowercase();
        let size = |e: &Rc<Entry>| self.library.sizes.get(&e.key).copied().unwrap_or(0);
        found.sort_by_cached_key(name);
        match b.sort.as_str() {
            "name" => {}
            "added" => found.sort_by_key(|e| e.added),
            "size" => found.sort_by_key(size),
            "type" => found.sort_by_key(|e| (e.p.kind.label(), e.p.preset)),
            "favorite" => found.sort_by_key(|e| favorite(e)),
            _ => found.sort_by_key(|e| e.updated),
        }
        if b.descending {
            found.reverse();
        }
        let all = Browser { hidden: b.hidden.clone(), ..Default::default() };
        self.installed.hidden = self.library.all.iter().filter(|e| !matches(e, &all, favorite(e), &[])).count();
        let mut tags: Vec<(String, usize)> = Vec::new();
        for t in self.library.all.iter().flat_map(|e| &e.p.tags) {
            match tags.iter_mut().find(|x| x.0 == *t) {
                Some(x) => x.1 += 1,
                None => tags.push((t.clone(), 1)),
            }
        }
        tags.sort_by_key(|t| std::cmp::Reverse(t.1));
        self.installed.tags = tags.into_iter().map(|(t, _)| (format!("tag:{}", t.to_lowercase()), t)).collect();
        self.installed.found = found;
        self.installed.folders = folders;
        self.installed.made_of = Some(now);
    }

    pub fn toolbar(&mut self, ui: &mut Ui) {
        // Two rows when there is not enough room for one.
        let wide = ui.available_width();
        let narrow = wide < 700.0;
        if narrow {
            self.search_field(ui, wide - 12.0);
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            if !narrow {
                self.search_field(ui, (wide - 490.0).min(420.0));
            }
            let sorts: Vec<(String, String)> = SORTS.iter().map(|(k, s)| (k.to_string(), s.to_string())).collect();
            choose(ui, "sort", &mut self.set.browser.sort, &sorts, if narrow { 150.0 } else { 170.0 });
            let down = self.set.browser.descending;
            if Push::icon(if down { DOWN } else { UP }).small().morph("order").named(ui, if down { "Largest or newest first" } else { "Smallest or oldest first" }).clicked() {
                self.set.browser.descending = !down;
            }
            if Push::icon(REFRESH).small().named(ui, "Look for new wallpapers").clicked() {
                self.library.look(places(&self.set));
            }
            let n = self.installed.found.len();
            text(ui, &if n == self.library.all.len() { n.to_string() } else { format!("{n} of {}", self.library.all.len()) }, 12.0, pal().soft);
            if ui.available_width() > 160.0 {
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    ui.add_space(8.0);
                    let mut size = self.set.browser.size as f64;
                    ui.allocate_ui_with_layout(vec2(150.0, 24.0), egui::Layout::left_to_right(Align::Center), |ui| {
                        if slider(ui, &mut size, 120.0..=340.0, 10.0, Some(200.0), "Size of the pictures").changed() {
                            self.set.browser.size = size as f32;
                        }
                    });
                });
            }
        });
    }

    fn search_field(&mut self, ui: &mut Ui, wide: f32) {
        let f = field(ui, &mut self.installed.search, "Search", wide, Some(SEARCH));
        if ui.input(|i| i.modifiers.command && i.key_pressed(Key::F)) || self.page == Page::Switch && ui.memory(|m| m.focused().is_none()) {
            f.request_focus();
        }
    }

    /// `go` is a card to bring into view.
    pub fn grid(&mut self, ui: &mut Ui, go: Option<usize>) {
        let found = self.installed.found.clone();
        if found.is_empty() {
            return self.nothing(ui);
        }
        let on = self.shown().map(|s| s.folder.clone());
        self.installed.columns = columns(ui, self.set.browser.size) as usize;
        cards(ui, "grid", self.set.browser.size, found.len(), go, |i| Id::unique(("card", &found[i].key)), |ui, i, id, rect, late| {
            self.card(ui, id, rect, &found[i], late, on.as_deref() == Some(&found[i].key));
        });
    }

    fn nothing(&mut self, ui: &mut Ui) {
        ui.add_space(60.0);
        ui.vertical_centered(|ui| {
            if !self.library.ready {
                text(ui, "LOOKING FOR WALLPAPERS", 15.0, pal().ink);
                working(ui);
            } else if self.library.all.is_empty() {
                text(ui, "NO WALLPAPERS FOUND", 18.0, pal().ink);
                let about = if self.set.steam().is_none() { "Steam was not found. Choose its folder in the settings." } else { "Subscribe to some in the Steam Workshop, or add a folder in the settings." };
                text(ui, about, 13.0, pal().soft);
            } else {
                text(ui, "NOTHING MATCHES", 18.0, pal().ink);
                ui.add_space(10.0);
                if ui.add(Push::new("Show everything")).clicked() {
                    self.show_everything();
                }
            }
        });
    }

    fn show_everything(&mut self) {
        self.installed.search.clear();
        self.installed.shelf = None;
        self.set.browser.hidden.clear();
    }

    fn card(&mut self, ui: &mut Ui, id: Id, rect: Rect, e: &Rc<Entry>, late: f32, on: bool) {
        let p = pal();
        // In the quick switcher the pointer chooses too, so that there is only ever one highlight.
        let keys = self.page == Page::Switch;
        if keys && ui.rect_contains_pointer(rect) && ui.input(|i| i.pointer.is_moving()) {
            self.pick = Some(e.key.clone());
        }
        let picked = self.pick.as_deref() == Some(&e.key);
        // Without details open, Cover marks what is on.
        let ringed = picked || on && !keys && look() == Look::Cover;
        let t = Tile { id, rect, title: &e.p.title, late, on, picked: ringed, keys };
        let (r, paint, image) = t.show(ui, |ctx, paint, image, over| {
            let moves = over && e.p.preview.as_ref().is_some_and(|f| f.extension().is_some_and(|x| x.eq_ignore_ascii_case("gif")));
            self.picture(ctx, paint, id, image, e, moves);
        });
        if on {
            tag(&paint, image.left_top() + vec2(8.0, 8.0), "On", p.accent, p.on);
        }
        kind_tag(&paint, image, &kind_of(e));
        // The star shows itself when the pointer comes, or when it is set.
        let favorite = self.set.favorites.contains(&e.key);
        let near = ui.rect_contains_pointer(rect);
        let star = follow(ui.ctx(), id.with("star"), (near || favorite) as u8 as f32, 0.2, LIFT);
        if star > 0.01 {
            let spot = Rect::from_min_size(pos2(image.max.x - 34.0, image.min.y + 8.0), Vec2::splat(26.0));
            let s = ui.interact(spot, id.with("star button"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
            s.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, favorite, format!("Favorite: {}", e.p.title)));
            if s.clicked() {
                self.favorite(&e.key);
                kick(ui.ctx(), id.with("star jump"), 1.0, 0.0, 0.5);
            }
            let jump = follow(ui.ctx(), id.with("star jump"), 0.0, 0.5, SPRING);
            let mut top = ui.new_child(UiBuilder::new().max_rect(rect));
            top.multiply_opacity(star * paint.opacity());
            if soft() {
                let over = follow(ui.ctx(), id.with("star over"), s.hovered() as u8 as f32, 0.2, SPRING);
                let spot = spot.expand(jump * 3.0 + over * 1.5);
                look::gliding(top.painter(), spot, look::bend(spot), Color32::from_black_alpha(140), Stroke::NONE);
                let color = if favorite { hex(0xFFD60A) } else { Color32::WHITE };
                morph(top.painter(), id.with(("star icon", &e.key)), spot.center(), 11.0 + jump * 4.0, if favorite { STAR } else { STAR_OFF }, color, false);
            } else {
                top.painter().rect_filled(spot.expand(jump * 5.0), 0.0, p.paper);
                top.painter().rect_stroke(spot.expand(jump * 5.0), 0.0, Stroke::new(2.0, if s.hovered() { p.accent } else { p.ink }), StrokeKind::Inside);
                morph(top.painter(), id.with(("star icon", &e.key)), spot.center(), 13.0 + jump * 9.0, if favorite { STAR } else { STAR_OFF }, if favorite { p.accent } else { p.ink }, false);
            }
        }
        // Cover shows what is on above the list. Its details only come when they are asked for.
        let calm = look() == Look::Cover && !keys && self.pick.is_none();
        if r.clicked() {
            if !calm {
                self.pick = Some(e.key.clone());
            }
            self.use_card(e);
        }
        if r.secondary_clicked() && !calm {
            self.pick = Some(e.key.clone());
        }
        r.context_menu(|ui| self.card_menu(ui, e, favorite));
    }

    /// Puts a wallpaper on the chosen screen, unless it is there already.
    pub fn use_card(&mut self, e: &Entry) {
        if e.p.kind == Kind::Application {
            self.say("Wallpapers that are programs are not supported", true);
        } else if self.shown().is_none_or(|s| s.folder != e.key) {
            self.show_there(Action::Wallpaper(e.key.clone()));
        }
    }

    /// Draws a wallpaper's preview so that it fills `rect`.
    pub fn picture(&mut self, ctx: &Context, paint: &Painter, id: Id, rect: Rect, e: &Entry, moves: bool) {
        let p = pal();
        let Some(file) = &e.p.preview else {
            icon(paint, rect.center(), rect.width() * 0.35, if e.p.kind == Kind::Video { PLAY } else { SCREEN }, p.soft);
            return;
        };
        self.pictures.show(ctx, paint, id, rect, Job::Still(file.clone()), moves.then(|| Job::Film(file.clone())));
    }

    pub fn favorite(&mut self, key: &str) {
        if !self.set.favorites.remove(key) {
            self.set.favorites.insert(key.to_owned());
        }
    }

    fn card_menu(&mut self, ui: &mut Ui, e: &Rc<Entry>, favorite: bool) {
        ui.set_width(230.0);
        ui.spacing_mut().item_spacing.y = 0.0;
        let id = Id::unique("card menu");
        let mut i = 0;
        let mut line = |ui: &mut Ui, s: &str| {
            i += 1;
            let c = row(ui, id.with(i), s, false).clicked();
            if c {
                ui.close();
            }
            c
        };
        let screens = self.link.state.screens.clone();
        if self.set.layout == Layout::Separate && screens.len() > 1 {
            for s in &screens {
                if line(ui, &format!("Show on {}", s.name)) {
                    self.ask(Ask::Show { screen: Some(s.id.clone()), what: Action::Wallpaper(e.key.clone()) });
                }
            }
        }
        if self.pick.is_none() && line(ui, "Options") {
            self.pick = Some(e.key.clone());
        }
        if line(ui, "Play in a window") {
            self.in_window(e);
        }
        if line(ui, if favorite { "No longer a favorite" } else { "Favorite" }) {
            self.favorite(&e.key);
        }
        for list in self.set.playlists.clone() {
            if line(ui, &format!("Add to {}", list.name)) {
                self.add_to(&list.name, &e.key);
            }
        }
        for name in self.set.browser.shelves.keys().cloned().collect::<Vec<_>>() {
            // It is there already because of where its file lies.
            if e.is_in(&name) {
                continue;
            }
            let shelf = self.set.browser.shelves.entry(name.clone()).or_default();
            let inside = shelf.contains(&e.key);
            if line(ui, &format!("{} folder {name}", if inside { "Take out of" } else { "Put in" })) && !shelf.remove(&e.key) {
                shelf.insert(e.key.clone());
            }
        }
        if line(ui, "Open its files") {
            open_files(&e.p);
        }
        if e.origin == Origin::Workshop {
            if line(ui, "Workshop page") {
                workshop_page(&e.p.id);
            }
            if line(ui, "Unsubscribe") {
                self.ask_unsubscribe(e.p.id.parse().unwrap_or(0), &e.p.title);
            }
        }
    }

    pub fn in_window(&mut self, e: &Entry) {
        self.ask(Ask::Window { folder: e.key.clone(), title: e.p.title.clone(), rect: [120, 120, 1280, 720] });
    }

    pub fn add_to(&mut self, list: &str, key: &str) {
        if let Some(l) = self.set.playlists.iter_mut().find(|l| l.name == list) {
            l.items.push(settings::Item { folder: key.to_owned(), at: 0 });
            let n = l.items.len();
            self.say(format!("Added to {list}, which now has {n}"), false);
        }
    }

    fn where_panel(&mut self, ui: &mut Ui) {
        ScrollArea::vertical().auto_shrink(false).id_salt("where").show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 8.0);
            rising(ui, Id::unique("where"), 0.0, |ui| self.screen_map(ui));
            ui.add_space(10.0);
            rising(ui, Id::unique("filters"), 0.06, |ui| self.filters(ui));
            ui.add_space(24.0);
        });
    }

    fn screen_map(&mut self, ui: &mut Ui) {
        let p = pal();
        let screens = self.link.state.screens.clone();
        heading(ui, if screens.len() > 1 { "Screens" } else { "Screen" });
        let wide = ui.available_width();
        let l = screens.iter().map(|s| s.rect[0]).min().unwrap_or(0) as f32;
        let t = screens.iter().map(|s| s.rect[1]).min().unwrap_or(0) as f32;
        let r = screens.iter().map(|s| s.rect[0] + s.rect[2]).max().unwrap_or(1) as f32;
        let b = screens.iter().map(|s| s.rect[1] + s.rect[3]).max().unwrap_or(1) as f32;
        // Room for the line around the chosen one, and for rising.
        let side = if look() == Look::Slab || screens.len() > 1 { 4.0 } else { 0.0 };
        let scale = ((wide - side * 2.0) / (r - l).max(1.0)).min(170.0 / (b - t).max(1.0));
        let (area, _) = ui.allocate_exact_size(vec2(wide, (b - t) * scale + 6.0), Sense::hover());
        let separate = self.set.layout == Layout::Separate;
        for (i, s) in screens.iter().enumerate() {
            let [x, y, w, h] = s.rect.map(|v| v as f32 * scale);
            let rect = Rect::from_min_size(area.min + vec2(x - l * scale + side, y - t * scale + 3.0), vec2(w, h)).shrink(side / 2.0);
            let id = Id::unique(("screen", &s.id));
            let r = ui.interact(rect, id, Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
            let chosen = !separate || i == self.screen.min(screens.len() - 1);
            r.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, chosen, &s.name));
            if r.clicked() {
                self.screen = i;
            }
            let (face, up) = match look() {
                Look::Rail | Look::Cover if screens.len() > 1 => grow(ui, rect, &r),
                Look::Rail | Look::Cover => (rect.round_to_pixels(ui.pixels_per_point()), 0.0),
                _ => lift(ui, rect, &r, if screens.len() > 1 { 3.0 } else { 0.0 }),
            };
            ui.painter().rect_filled(face, look::corner(face), p.surface);
            let area = if separate { s.id.as_str() } else { settings::ALL };
            let shown = self.link.state.shown.iter().find(|x| x.area == area).cloned();
            if let Some(e) = shown.as_ref().and_then(|x| self.library.get(&x.folder)).cloned() {
                let paint = ui.painter().with_clip_rect(face.intersect(ui.clip_rect()));
                self.picture(ui.ctx(), &paint, id.with(&e.key), face, &e, false);
            }
            let line = if chosen { p.accent } else { mix(p.ink, p.accent, up) };
            if look() == Look::Slab {
                ui.painter().rect_stroke(face, 0.0, Stroke::new(if chosen { 3.0 } else { 2.0 }, line), StrokeKind::Inside);
            } else {
                // With a single screen there is nothing to choose.
                rim(ui.painter(), face, up, if screens.len() > 1 { follow(ui.ctx(), id.with("on"), chosen as u8 as f32, 0.25, LIFT) } else { 0.0 });
            }
            tag(ui.painter(), face.left_top() + vec2(8.0, 8.0), &(i + 1).to_string(), if chosen { p.accent } else { p.ink }, if chosen { p.on } else { p.paper });
            if look() == Look::Slab || screens.len() == 1 {
                ring(ui, rect.shrink(4.0), &r);
            }
        }
        let now = self.screen.min(screens.len().saturating_sub(1));
        if let Some(s) = screens.get(now) {
            let name = if separate { s.name.clone() } else { "All screens".into() };
            label(ui, &format!("{name}  {}x{}  {} Hz", s.rect[2], s.rect[3], s.hz));
        }
        let shown = self.shown().cloned().unwrap_or_default();
        let title = self.library.get(&shown.folder).map_or(String::new(), |e| e.p.title.clone());
        let state = match (&shown.problem, shown.loading, shown.what) {
            (Some(e), ..) => (e.clone(), p.deep),
            _ if shown.folder.is_empty() => ("Nothing is shown here yet".into(), p.soft),
            (_, true, _) => ("Loading".into(), p.soft),
            (.., Do::Run) => ("Playing".into(), p.soft),
            (.., Do::Mute) => ("Playing without sound".into(), p.soft),
            (.., Do::Pause) => ("Paused".into(), p.soft),
            (.., Do::Stop) => ("Stopped".into(), p.soft),
        };
        if !title.is_empty() {
            let g = caps(ui.painter(), &title, medium(12.5), p.ink, ui.available_width(), 2);
            let (rect, r) = ui.allocate_exact_size(g.size(), Sense::click());
            r.widget_info(|| WidgetInfo::labeled(Role::Link, true, &title));
            ui.painter().galley(rect.min, g, if r.hovered() { p.deep } else { p.ink });
            if r.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                self.pick = Some(shown.folder.clone());
            }
        }
        text(ui, &state.0, 11.5, state.1);
        if !shown.folder.is_empty() {
            ui.horizontal(|ui| {
                if ui.add(Push::new("Remove").small()).clicked() {
                    let screen = self.area();
                    self.ask(Ask::Clear { screen });
                }
            });
        }
        if screens.len() > 1 {
            segments(ui, "layout", &mut self.set.layout, &[(Layout::Separate, "Each"), (Layout::Same, "Same"), (Layout::Span, "Span")], 11.0);
        }
    }

    fn filters(&mut self, ui: &mut Ui) {
        heading(ui, "Folders");
        let mut gone = None;
        // The user's own ones, and those the pictures are in.
        let mut all = self.installed.folders.clone();
        self.set.browser.shelves.iter().for_each(|(name, inside)| *all.entry(name.clone()).or_insert(0) += inside.len());
        (!all.is_empty()).then(|| ui.horizontal_wrapped(|ui| {
            for (name, n) in &all {
                let on = self.installed.shelf.as_ref() == Some(name);
                let r = chip(ui, &format!("{name} {n}"), on);
                if r.clicked() {
                    self.installed.shelf = (!on).then(|| name.clone());
                }
                // Only the user can take away what lies in their folder of pictures.
                if !self.set.browser.shelves.contains_key(name) {
                    continue;
                }
                r.context_menu(|ui| {
                    ui.set_width(170.0);
                    if row(ui, Id::unique("remove shelf"), "Remove folder", false).clicked() {
                        gone = Some(name.clone());
                        ui.close();
                    }
                });
            }
        }));
        if let Some(g) = gone {
            self.set.browser.shelves.remove(&g);
            self.installed.shelf = self.installed.shelf.take().filter(|s| *s != g);
        }
        ui.horizontal(|ui| {
            let r = field(ui, &mut self.installed.new_shelf, "New folder", 170.0, None);
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if (Push::icon(PLUS).small().named(ui, "Make this folder").clicked() || enter) && !self.installed.new_shelf.trim().is_empty() {
                let n = std::mem::take(&mut self.installed.new_shelf);
                self.set.browser.shelves.entry(n.trim().to_owned()).or_default();
            }
        });
        ui.add_space(8.0);
        heading(ui, "Show");
        let mut set = |ui: &mut Ui, title: &str, items: &[(String, String)]| {
            if items.is_empty() {
                return;
            }
            label(ui, title);
            ui.horizontal_wrapped(|ui| {
                for (key, name) in items {
                    let on = !self.set.browser.hidden.contains(key);
                    let r = filter(ui, name, on);
                    if r.clicked() {
                        if on { self.set.browser.hidden.insert(key.clone()) } else { self.set.browser.hidden.remove(key) };
                    }
                    if r.secondary_clicked() {
                        // Only this one, or everything again.
                        let others: Vec<_> = items.iter().filter(|(k, _)| k != key).map(|(k, _)| k.clone()).collect();
                        let alone = on && others.iter().all(|o| self.set.browser.hidden.contains(o));
                        self.set.browser.hidden.remove(key);
                        others.into_iter().for_each(|o| _ = if alone { self.set.browser.hidden.remove(&o) } else { self.set.browser.hidden.insert(o) });
                    }
                    r.on_hover_ui(|ui| _ = text(ui, "Right-click for only this one", 12.0, pal().ink));
                }
            });
        };
        let pair = |k: &str, n: &str| (k.to_owned(), n.to_owned());
        set(ui, "Type", &[pair("type:scene", "Scene"), pair("type:video", "Video"), pair("type:web", "Web"), pair("type:picture", "Picture"), pair("type:preset", "Preset")]);
        set(ui, "From", &[pair("from:workshop", "Workshop"), pair("from:own", "My own"), pair("from:official", "Official")]);
        set(ui, "Rated", &[pair("rating:everyone", "Everyone"), pair("rating:questionable", "Questionable"), pair("rating:mature", "Mature")]);
        set(ui, "Also", &[pair("not:favorite", "Not a favorite")]);
        set(ui, "Tags", &self.installed.tags);
        let hidden = self.installed.hidden;
        if hidden > 0 {
            ui.add_space(6.0);
            if ui.add(Push::new(&format!("{hidden} hidden, show")).small()).clicked() {
                self.set.browser.hidden.clear();
            }
        }
    }
}

/// The panel with the filters: on the left, or at the right edge in Rail, where the details take its place when there is no room for both.
pub fn beside(ui: &mut Ui, salt: &'static str, details: bool, add: impl FnOnce(&mut Ui)) {
    let rail = look() == Look::Rail;
    if rail && details && ui.available_width() < 1150.0 {
        return;
    }
    let side = Frame::new().fill(look::aside()).inner_margin(Margin { left: 20, right: 8, top: 18, bottom: 0 });
    let panel = if rail { Panel::right(salt) } else { Panel::left(salt) };
    let r = panel.exact_size(258.0).resizable(false).show_separator_line(false).frame(side).show(ui, add).response.rect;
    ui.painter().vline(if rail { r.min.x + 1.0 } else { r.max.x - 1.0 }, r.y_range(), look::seam());
}

/// A panel on the right that slides in while something is chosen.
pub fn drawer(ui: &mut Ui, salt: &'static str, open: bool, add: impl FnOnce(&mut Ui)) {
    let wide = follow(ui.ctx(), Id::unique((salt, "wide")), open as u8 as f32, 0.3, RISE) * 372.0;
    if wide <= 1.0 {
        return;
    }
    let r = Panel::right(salt).exact_size(wide).resizable(false).show_separator_line(false).frame(Frame::new().fill(look::aside())).show(ui, |ui| {
        let all = Rect::from_min_size(ui.max_rect().min, vec2(372.0, ui.max_rect().height()));
        ui.shrink_clip_rect(ui.max_rect());
        add(&mut ui.new_child(UiBuilder::new().max_rect(all)));
    });
    let r = r.response.rect;
    ui.painter().vline(r.min.x + 1.0, r.y_range(), look::seam());
}

/// A card with a picture and a name.
pub struct Tile<'a> {
    pub id: Id,
    pub rect: Rect,
    pub title: &'a str,
    /// Seconds to wait before it comes in.
    pub late: f32,
    /// In use, so drawn in the accent colour.
    pub on: bool,
    /// Chosen, so it stays up.
    pub picked: bool,
    /// Being chosen is what lights it up, wherever the pointer rests.
    pub keys: bool,
}

impl Tile<'_> {
    /// `picture` gets where to draw, and whether the pointer is there. Returns the painter and the place for things on top of the picture.
    pub fn show(self, ui: &mut Ui, picture: impl FnOnce(&Context, &Painter, Rect, bool)) -> (Response, Painter, Rect) {
        let (p, id) = (pal(), self.id);
        let r = ui.interact(self.rect, id, Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        r.widget_info(|| WidgetInfo::selected(Role::Button, true, self.on, self.title));
        if r.gained_focus() {
            r.scroll_to_me(None);
        }
        let t = appear(ui.ctx(), id.with("in"), self.late, 0.45, RISE);
        let mut part = ui.new_child(UiBuilder::new().max_rect(self.rect));
        part.multiply_opacity(t);
        let rect = self.rect.translate(vec2(0.0, rise() * (1.0 - t)));
        if look() != Look::Slab {
            return self.bare(ui, r, part, rect, picture);
        }
        let (mut face, up) = if self.keys && !self.picked { (rect, 0.0) } else { lift(&part, rect, &r, 4.0) };
        let held = follow(ui.ctx(), id.with("picked"), self.picked as u8 as f32, 0.25, LIFT);
        let lit = up.max(if self.keys { held } else { 0.0 });
        let paint = part.painter().clone();
        if held > 0.0 && up < 1.0 {
            paint.rect_filled(rect, 0.0, mix(p.ink, p.accent, lit));
            face = face.translate(Vec2::splat(-4.0 * held * (1.0 - up)));
        }
        paint.rect_filled(face, 0.0, p.surface);
        let image = Rect::from_min_max(face.min, pos2(face.max.x, face.max.y - 36.0 * face.height() / rect.height()));
        picture(ui.ctx(), &paint, image, r.hovered());
        let line = mix(p.ink, p.accent, lit.max(self.on as u8 as f32));
        paint.hline(face.x_range(), image.max.y, Stroke::new(2.0, line));
        paint.rect_stroke(face, 0.0, Stroke::new(2.0, line), StrokeKind::Inside);
        let g = caps(&paint, self.title, medium(11.5), p.ink, face.width() - 20.0, 1);
        paint.galley(pos2(face.min.x + 10.0, (image.max.y + face.max.y - g.size().y) / 2.0), g, p.ink);
        ring(ui, rect.shrink(3.0), &r);
        (r, paint, image)
    }

    /// Rail has a card with room around the picture. The others do without one: Cover has the name below the picture, and a line around what is chosen;
    /// Terminal has the name as a line of text that turns over, and corners around what is chosen.
    fn bare(self, ui: &Ui, r: Response, part: Ui, rect: Rect, picture: impl FnOnce(&Context, &Painter, Rect, bool)) -> (Response, Painter, Rect) {
        let (p, id) = (pal(), self.id);
        let paint = part.painter().clone();
        let whole = Rect::from_min_max(rect.min, pos2(rect.max.x, rect.max.y - below()));
        // With the keys there is only one highlight, wherever the pointer rests.
        let quiet = self.keys && !self.picked;
        let held = follow(ui.ctx(), id.with("picked"), self.picked as u8 as f32, 0.25, LIFT);
        if look() == Look::Rail {
            let (up, pressed) = if quiet { (0.0, 0.0) } else { touch(ui, &r) };
            let face = Rect::from_center_size(rect.center(), rect.size() * (1.0 - 0.02 * pressed));
            let held = held.max((r.has_focus() && r.focused_via().is_some()) as u8 as f32);
            look::gliding(&paint, face, look::ROUND, mix(p.surface, p.key, up.max(held)), look::edge());
            look::gliding(&paint, face, look::ROUND, Color32::TRANSPARENT, Stroke::new(2.0, p.accent.gamma_multiply(held)));
            let image = Rect::from_min_size(face.min + Vec2::splat(10.0), Vec2::splat(face.width() - 20.0));
            look::gliding(&paint, image, look::corner(image), look::veil(0.06), Stroke::NONE);
            picture(ui.ctx(), &paint, image, r.hovered());
            rim(&paint, image, 0.0, 0.0);
            let g = caps(&paint, self.title, medium(13.0), p.ink, image.width(), 1);
            paint.galley(image.left_bottom() + vec2(1.0, 7.0), g, p.ink);
            return (r, paint, image);
        }
        if soft() {
            let (face, up) = grown(&part, whole, if quiet { (0.0, 0.0) } else { touch(ui, &r) });
            look::gliding(&paint, face, look::corner(face), look::veil(0.06), Stroke::NONE);
            picture(ui.ctx(), &paint, face, r.hovered());
            rim(&paint, face, up, held.max((r.has_focus() && r.focused_via().is_some()) as u8 as f32));
            let color = if self.on { p.deep } else { mix(p.soft, p.ink, up.max(held)) };
            let g = caps(&paint, self.title, medium(12.0), color, whole.width() - 4.0, 1);
            paint.galley(pos2(whole.min.x + 2.0, whole.max.y + 9.0), g, color);
            return (r, paint, face);
        }
        let up = if quiet { 0.0 } else { touch(ui, &r).0 };
        paint.rect_filled(whole, 0.0, p.surface);
        picture(ui.ctx(), &paint, whole, r.hovered());
        rim(&paint, whole, up.max(self.on as u8 as f32), held);
        let line = Rect::from_min_max(pos2(whole.min.x, whole.max.y + 5.0), pos2(whole.max.x, whole.max.y + 25.0));
        let lit = up.max(held);
        let room = 16.0 * lit;
        let g = caps(&paint, self.title, medium(11.5), Color32::PLACEHOLDER, line.width() - 6.0 - room, 1);
        inverse(&paint, pos2(line.min.x + 4.0 + room, line.center().y - g.size().y / 2.0), g, super::kit::part(line, lit), p.ink);
        if lit > 0.5 {
            let sign = plain(&paint, ">", medium(11.5), p.on, 20.0, 1);
            paint.galley(pos2(line.min.x + 5.0, line.center().y - sign.size().y / 2.0), sign, p.on);
        }
        ring(ui, whole.shrink(3.0), &r);
        (r, paint, whole)
    }
}

const GAP: f32 = 18.0;

/// What a card has below its picture. Rail and Cover have a second line there.
fn below() -> f32 {
    if soft() { 44.0 } else { 36.0 }
}

/// Next to the cards: the bar, and in the Slab style room to rise.
fn side() -> f32 {
    if look() == Look::Slab { 24.0 } else { 18.0 }
}

/// How many cards fit next to each other. Leaves room for the bar, and for cards that rise under the pointer.
fn columns(ui: &Ui, size: f32) -> f32 {
    ((ui.available_width() - side() + GAP) / (size + GAP)).floor().max(1.0)
}

/// Puts cards in rows and draws the ones in view, and scrolls to the card `go`. They walk to their new place when the list changes. Returns whether the end is near.
pub fn cards(ui: &mut Ui, salt: &str, size: f32, count: usize, go: Option<usize>, id: impl Fn(usize) -> Id, mut one: impl FnMut(&mut Ui, usize, Id, Rect, f32)) -> bool {
    let gap = GAP;
    let wide = ui.available_width() - side();
    let n = columns(ui, size);
    let cell = (wide - gap * (n - 1.0)) / n;
    let high = cell + below();
    let rows = (count as f32 / n).ceil();
    let r = ScrollArea::vertical().auto_shrink(false).id_salt(salt).show_viewport(ui, |ui, view| {
        ui.set_height(rows * (high + gap) + 20.0);
        let top = ui.max_rect().min + vec2(if look() == Look::Slab { 6.0 } else { 0.0 }, 8.0);
        if let Some(i) = go {
            let row = (i as f32 / n).floor();
            ui.scroll_to_rect(Rect::from_min_size(top + vec2(0.0, row * (high + gap)), vec2(cell, high)).expand(8.0), None);
        }
        let first = ((view.min.y / (high + gap)).floor().max(0.0) * n) as usize;
        let last = (((view.max.y / (high + gap)).ceil() + 1.0) * n) as usize;
        for i in first..last.min(count) {
            let id = id(i);
            let (col, row) = (i as f32 % n, (i as f32 / n).floor());
            let x = follow(ui.ctx(), id.with("x"), col * (cell + gap), 0.35, LIFT);
            let y = follow(ui.ctx(), id.with("y"), row * (high + gap), 0.35, LIFT);
            one(ui, i, id, Rect::from_min_size(top + vec2(x, y), vec2(cell, high)), ((i - first) as f32 * 0.02).min(0.4));
        }
        view.max.y > ui.max_rect().height() - 2.0 * view.height()
    });
    r.inner
}

/// What sort of wallpaper it is, in words.
pub fn kind_of(e: &Entry) -> String {
    recased(if e.p.preset { "PRESET" } else { e.p.kind.label() }, look()).into_owned()
}

/// What sort of wallpaper it is: on the picture, or below the name in Rail and Cover.
pub fn kind_tag(p: &Painter, image: Rect, kind: &str) {
    if soft() {
        let g = caps(p, kind, font(11.5), pal().soft, image.width(), 1);
        p.galley(image.left_bottom() + vec2(1.0, 27.0), g, pal().soft);
        return;
    }
    tag(p, pos2(image.min.x + 8.0, image.max.y - 27.0), kind, pal().ink, pal().paper);
}

/// A filled word on a picture.
pub fn tag(p: &Painter, at: Pos2, s: &str, back: Color32, word: Color32) {
    if soft() {
        // On a picture of any colour, so not in the colours of the page.
        let accent = back == pal().accent;
        let (back, word) = if accent { (back, word) } else { (Color32::from_black_alpha(140), Color32::WHITE) };
        let g = caps(p, s, medium(10.0), word, 200.0, 1);
        let r = Rect::from_min_size(at, vec2((g.size().x + 14.0).max(19.0), 19.0));
        look::slip(p, r, back, Stroke::NONE);
        return p.galley(r.center() - g.size() / 2.0, g, word);
    }
    let g = caps(p, s, medium(10.0), word, 200.0, 1);
    p.rect_filled(Rect::from_min_size(at, g.size() + vec2(10.0, 5.0)), 0.0, back);
    p.galley(at + vec2(5.0, 2.5), g, word);
}

/// Blocks that jump one after the other while something loads.
pub fn working(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(90.0, 40.0), Sense::hover());
    let time = ui.ctx().time() as f32;
    match look() {
        Look::Slab => {}
        Look::Rail | Look::Cover => {
            // A ring with a gap that goes around.
            let points = (0..=40).map(|i| rect.center() + Vec2::angled(time.fract() * std::f32::consts::TAU + i as f32 / 40.0 * 4.6) * 10.0).collect::<Vec<_>>();
            for end in [points[0], points[40]] {
                ui.painter().circle_filled(end, 1.25, pal().soft);
            }
            ui.painter().line(points, Stroke::new(2.5, pal().soft));
            return ui.ctx().request_repaint();
        }
        Look::Terminal => {
            let g = plain(ui.painter(), ["|", "/", "-", "\\"][(time * 8.0) as usize % 4], medium(20.0), pal().ink, 40.0, 1);
            ui.painter().galley(rect.center() - g.size() / 2.0, g, pal().ink);
            return ui.ctx().request_repaint();
        }
    }
    for i in 0..5 {
        let t = (ui.ctx().time() as f32 * 1.6 - i as f32 * 0.14).rem_euclid(1.6).min(1.0);
        let up = (t * std::f32::consts::PI).sin() * 14.0;
        let at = pos2(rect.min.x + 9.0 + i as f32 * 18.0, rect.max.y - 10.0 - up);
        ui.painter().rect_filled(Rect::from_center_size(at, Vec2::splat(11.0)), 0.0, if i == 2 { pal().accent } else { pal().ink });
    }
    ui.ctx().request_repaint();
}
