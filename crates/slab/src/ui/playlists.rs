//! Playlists, and profiles that remember what all screens show.
use super::installed::working;
use super::kit::*;
use super::options::transitions;
use super::look::{self, Look};
use super::*;
use crate::settings::{Change, Item, Playlist, Profile};

#[derive(Default)]
pub struct State {
    chosen: Option<String>,
    name: String,
    new_list: String,
    new_profile: String,
    adding: bool,
    search: String,
    /// The item that is being dragged, and where the pointer holds it.
    held: Option<(usize, Vec2)>,
}

const DAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

/// `21:30`, as minutes after midnight.
fn clock(s: &str) -> Option<u32> {
    let (h, m) = s.trim().split_once([':', '.']).unwrap_or((s.trim(), "0"));
    let (h, m) = (h.parse::<u32>().ok()?, m.parse::<u32>().ok()?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}

impl App {
    /// Makes an empty playlist. A name that is taken gets a number.
    pub fn make_playlist(&mut self, name: &str) -> String {
        let free = |n: &String| !self.set.playlists.iter().any(|l| l.name == *n);
        let name = std::iter::once(name.to_owned()).chain((2..).map(|i| format!("{name} {i}"))).find(free).unwrap_or_default();
        self.set.playlists.push(Playlist { name: name.clone(), transition: self.set.general.transition, transition_seconds: self.set.general.transition_seconds, ..Default::default() });
        self.playlists.chosen = Some(name.clone());
        name
    }

    pub fn playlists_page(&mut self, ui: &mut Ui) {
        let p = pal();
        let side = Frame::new().fill(p.paper).inner_margin(Margin { left: 20, right: 12, top: 18, bottom: 0 });
        let left = Panel::left("lists").exact_size(278.0).resizable(false).show_separator_line(false).frame(side).show(ui, |ui| {
            ScrollArea::vertical().auto_shrink(false).id_salt("lists").show(ui, |ui| self.lists(ui));
        });
        let r = left.response.rect;
        ui.painter().vline(r.max.x - 1.0, r.y_range(), look::edge());
        let at = self.playlists.chosen.as_ref().and_then(|n| self.set.playlists.iter().position(|l| l.name == *n));
        CentralPanel::no_frame().show(ui, |ui| {
            Frame::new().inner_margin(Margin { left: 26, right: 12, top: 18, bottom: 0 }).show(ui, |ui| match at {
                Some(i) => rising(ui, Id::unique(("list", i)), 0.0, |ui| self.playlist(ui, i)),
                None => {
                    ui.add_space(60.0);
                    ui.vertical_centered(|ui| {
                        text(ui, "CHANGE WALLPAPERS BY THEMSELVES", 18.0, p.ink);
                        text(ui, "Make a playlist on the left, then fill it with wallpapers.", 13.0, p.soft);
                    });
                }
            });
        });
        self.add_dialog(ui.ctx());
    }

    fn lists(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 8.0;
        heading(ui, "Playlists");
        let on = self.area().or(Some(settings::ALL.into())).and_then(|a| self.set.screens.get(&a)).map(|s| s.playlist.clone()).unwrap_or_default();
        for l in self.set.playlists.clone() {
            let chosen = self.playlists.chosen.as_ref() == Some(&l.name);
            let words = format!("{}{}", l.name, if on == l.name { "  (on)" } else { "" });
            if ui.add(Push::new(&words).wide().small().on(chosen)).clicked() {
                self.playlists.chosen = Some(l.name.clone());
                self.playlists.name = l.name;
            }
        }
        ui.horizontal(|ui| {
            let f = field(ui, &mut self.playlists.new_list, "New playlist", ui.available_width() - 40.0, None);
            let enter = f.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if (Push::icon(PLUS).small().named(ui, "Make this playlist").clicked() || enter) && !self.playlists.new_list.trim().is_empty() {
                let n = std::mem::take(&mut self.playlists.new_list);
                self.playlists.name = self.make_playlist(n.trim());
            }
        });
        ui.add_space(20.0);
        heading(ui, "Profiles");
        text(ui, "A profile remembers what every screen shows right now.", 12.0, pal().soft);
        for f in self.set.profiles.clone() {
            ui.push_id(("profile", &f.name), |ui| {
                ui.horizontal(|ui| {
                    let same = f.layout == self.set.layout && f.screens == self.set.screens;
                    ui.scope(|ui| {
                        ui.set_max_width(ui.available_width() - 40.0);
                        if ui.add(Push::new(&f.name).wide().small().on(same)).clicked() {
                            self.ask(Ask::Do(Action::Profile(f.name.clone())));
                        }
                    });
                    if Push::icon(TRASH).small().named(ui, "Remove this profile").clicked() {
                        self.question = Some(Question { title: "Remove this profile?".into(), text: format!("{} is forgotten. The wallpapers stay as they are.", f.name), yes: "Remove", what: Sure::RemoveProfile(f.name.clone()) });
                    }
                });
                self.hotkey(ui, &Action::Profile(f.name.clone()));
            });
        }
        ui.horizontal(|ui| {
            let f = field(ui, &mut self.playlists.new_profile, "New profile", ui.available_width() - 40.0, None);
            let enter = f.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if (Push::icon(PLUS).small().named(ui, "Remember how it is now").clicked() || enter) && !self.playlists.new_profile.trim().is_empty() {
                let name = std::mem::take(&mut self.playlists.new_profile).trim().to_owned();
                self.set.profiles.retain(|p| p.name != name);
                self.set.profiles.push(Profile { name, layout: self.set.layout, screens: self.set.screens.clone() });
            }
        });
        ui.add_space(20.0);
    }

    /// Everything that refers to a playlist by name follows when it is renamed.
    fn rename(&mut self, i: usize, to: &str) {
        let from = std::mem::replace(&mut self.set.playlists[i].name, to.to_owned());
        let shows = self.set.screens.values_mut().chain(self.set.profiles.iter_mut().flat_map(|p| p.screens.values_mut()));
        shows.filter(|s| s.playlist == from).for_each(|s| s.playlist = to.to_owned());
        let actions = self.set.hotkeys.iter_mut().map(|h| &mut h.what).chain(self.set.apps.iter_mut().map(|a| &mut a.what));
        actions.filter(|a| **a == Action::Playlist(from.clone())).for_each(|a| *a = Action::Playlist(to.to_owned()));
        self.playlists.chosen = Some(to.to_owned());
    }

    fn playlist(&mut self, ui: &mut Ui, i: usize) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 14.0;
            if self.playlists.name.is_empty() {
                self.playlists.name = self.set.playlists[i].name.clone();
            }
            let f = field(ui, &mut self.playlists.name, "Name", 300.0, None);
            let name = self.playlists.name.trim().to_owned();
            let taken = self.set.playlists.iter().enumerate().any(|(j, l)| j != i && l.name == name);
            if f.changed() && !name.is_empty() && !taken {
                self.rename(i, &name);
            }
            let list = self.set.playlists[i].clone();
            if ui.add_enabled(!list.items.is_empty(), Push::new("Play").with(PLAY).strong()).clicked() {
                self.show_there(Action::Playlist(list.name.clone()));
            }
            if ui.add(Push::new("Add wallpapers").with(PLUS)).clicked() {
                self.playlists.adding = true;
            }
            if Push::icon(TRASH).named(ui, "Remove this playlist").clicked() {
                self.question = Some(Question { title: "Remove this playlist?".into(), text: format!("{} with {} wallpapers. The wallpapers themselves stay.", list.name, list.items.len()), yes: "Remove", what: Sure::RemovePlaylist(list.name) });
            }
        });
        ui.add_space(10.0);
        let l = &mut self.set.playlists[i];
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 20.0;
            labelled(ui, "Changes", |ui| {
                segments(ui, "change", &mut l.change, &[(Change::Timer, "After a while"), (Change::Daytime, "Time of day"), (Change::Weekday, "Weekday"), (Change::Start, "At each start"), (Change::Never, "By hand")], 11.0)
            });
            if !matches!(l.change, Change::Daytime | Change::Weekday) {
                labelled(ui, "Order", |ui| segments(ui, "order", &mut l.random, &[(false, "In order"), (true, "Random")], 11.0));
            }
        });
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 20.0;
            if l.change == Change::Timer {
                let mut m = (l.minutes as f64).max(0.5);
                labelled(ui, "Minutes for each", |ui| {
                    ui.set_max_width(260.0);
                    if slider(ui, &mut m, 0.5..=240.0, 0.5, Some(30.0), "Minutes for each").changed() {
                        l.minutes = m as f32;
                    }
                });
            }
            labelled(ui, "Change of wallpaper", |ui| choose(ui, "list transition", &mut l.transition, &transitions(), 230.0));
            let mut s = l.transition_seconds as f64;
            labelled(ui, "Seconds it takes", |ui| {
                ui.set_max_width(200.0);
                if slider(ui, &mut s, 0.2..=6.0, 0.1, Some(1.2), "Seconds it takes").changed() {
                    l.transition_seconds = s as f32;
                }
            });
        });
        ui.horizontal(|ui| {
            label(ui, "Hotkey");
            let name = self.set.playlists[i].name.clone();
            self.hotkey(ui, &Action::Playlist(name));
        });
        ui.add_space(8.0);
        self.items(ui, i);
    }

    /// The wallpapers of a playlist, in rows. They can be dragged to another place.
    fn items(&mut self, ui: &mut Ui, i: usize) {
        let list = self.set.playlists[i].clone();
        if list.items.is_empty() {
            ui.add_space(40.0);
            ui.vertical_centered(|ui| text(ui, "NOTHING IN HERE YET", 15.0, pal().soft));
            return;
        }
        let p = pal();
        let timed = list.change == Change::Daytime;
        let (gap, cell) = (16.0, 150.0);
        let high = cell + if timed || list.change == Change::Weekday { 64.0 } else { 30.0 };
        let wide = ui.available_width() - 24.0;
        let n = ((wide + gap) / (cell + gap)).floor().max(1.0);
        let spot = |i: usize| vec2(i as f32 % n * (cell + gap), (i as f32 / n).floor() * (high + gap));
        let (mut gone, mut moved) = (None, None);
        ScrollArea::vertical().auto_shrink(false).id_salt(("items", i)).show(ui, |ui| {
            ui.set_height((list.items.len() as f32 / n).ceil() * (high + gap) + 20.0);
            let top = ui.max_rect().min + vec2(if look() == Look::Slab { 6.0 } else { 0.0 }, 8.0);
            let mut order: Vec<usize> = (0..list.items.len()).collect();
            // The dragged one is drawn last, above the others.
            order.sort_by_key(|k| self.playlists.held.is_some_and(|h| h.0 == *k));
            for k in order {
                let item = &list.items[k];
                // Several items may be the same wallpaper, so they are told apart by how often it came before.
                let nth = list.items[..k].iter().filter(|x| x.folder == item.folder).count();
                let id = Id::unique(("item", i, &item.folder, nth));
                let held = self.playlists.held.filter(|h| h.0 == k);
                let to = spot(k);
                let x = follow(ui.ctx(), id.with("x"), to.x, 0.3, LIFT);
                let y = follow(ui.ctx(), id.with("y"), to.y, 0.3, LIFT);
                let home = Rect::from_min_size(top + vec2(x, y), vec2(cell, high));
                let r = ui.interact(home, id, Sense::click_and_drag()).on_hover_and_drag_cursor(CursorIcon::Grab);
                let e = self.library.get(&item.folder).cloned();
                let title = e.as_ref().map_or("Not installed any more".to_owned(), |e| e.p.title.clone());
                r.widget_info(|| WidgetInfo::labeled(Role::Button, true, &title));
                let pointer = r.interact_pointer_pos();
                if let (true, Some(at)) = (r.drag_started(), pointer) {
                    self.playlists.held = Some((k, at - home.min));
                }
                let mut rect = home;
                if let Some((_, grip)) = held {
                    rect = pointer.map_or(home, |at| Rect::from_min_size(at - grip, home.size()));
                    let c = rect.center() - top;
                    let (col, line) = ((c.x / (cell + gap)).floor().clamp(0.0, n - 1.0), (c.y / (high + gap)).floor().max(0.0));
                    moved = Some((k, ((line * n + col) as usize).min(list.items.len() - 1), r.drag_stopped()));
                }
                let held = held.is_some();
                let slab = look() == Look::Slab;
                let (face, up) = match look() {
                    Look::Minimal => grow(ui, Rect::from_min_size(rect.min, Vec2::splat(rect.width())), &r),
                    _ => lift(ui, rect, &r, if held { 0.0 } else { 4.0 }),
                };
                let paint = ui.painter().clone();
                let image = Rect::from_min_size(face.min, vec2(face.width(), face.width()));
                if slab {
                    paint.rect_filled(face, 0.0, p.surface);
                } else {
                    paint.rect_filled(image, look::corner(image), p.surface);
                }
                match &e {
                    Some(e) => self.picture(ui.ctx(), &paint, id, image, e, false),
                    None => icon(&paint, image.center(), 40.0, EYE_OFF, p.soft),
                }
                let line = mix(p.ink, p.accent, up.max(held as u8 as f32));
                let side = if slab { 8.0 } else { 2.0 };
                if slab {
                    paint.hline(face.x_range(), image.max.y, Stroke::new(2.0, line));
                    paint.rect_stroke(face, 0.0, Stroke::new(2.0, line), StrokeKind::Inside);
                } else {
                    rim(&paint, image, up, held as u8 as f32);
                }
                let g = caps(&paint, &title, font(11.0), p.ink, rect.width() - side * 2.0, 1);
                paint.galley(pos2(if slab { face.min.x } else { rect.min.x } + side, if slab { image.max.y } else { rect.min.y + rect.width() } + 7.0), g, p.ink);
                super::installed::tag(&paint, image.min + vec2(7.0, 7.0), &(k + 1).to_string(), p.ink, p.paper);
                let under = if slab { Rect::from_min_size(pos2(face.min.x + 8.0, image.max.y + 27.0), vec2(face.width() - 16.0, 32.0)) } else { Rect::from_min_size(rect.min + vec2(0.0, rect.width() + 27.0), vec2(rect.width(), 32.0)) };
                if timed {
                    let key = id.with("time");
                    let now = format!("{:02}:{:02}", item.at / 60, item.at % 60);
                    let mut t = ui.data(|d| d.get_temp::<String>(key)).unwrap_or(now);
                    let f = ui.scope_builder(UiBuilder::new().max_rect(under), |ui| field(ui, &mut t, "21:30", under.width(), Some(CLOCK))).inner;
                    if f.has_focus() {
                        if let Some(at) = clock(&t) {
                            self.set.playlists[i].items[k].at = at;
                        }
                        ui.data_mut(|d| d.insert_temp(key, t));
                    } else {
                        ui.data_mut(|d| d.remove::<String>(key));
                    }
                } else if list.change == Change::Weekday && k < 7 {
                    let g = caps(&paint, DAYS[k], medium(11.0), p.deep, under.width(), 1);
                    paint.galley(under.min + vec2(0.0, 6.0), g, p.deep);
                }
                if ui.rect_contains_pointer(rect) && !held {
                    let x = Rect::from_min_size(image.right_top() + vec2(-34.0, 6.0), Vec2::splat(28.0));
                    if ui.place(x, Push::icon(CLOSE).small()).on_hover_text("Take out").clicked() {
                        gone = Some(k);
                    }
                }
            }
        });
        if let Some(k) = gone {
            self.set.playlists[i].items.remove(k);
        }
        if let Some((from, to, done)) = moved {
            if from != to {
                let item = self.set.playlists[i].items.remove(from);
                self.set.playlists[i].items.insert(to, item);
                self.playlists.held = self.playlists.held.map(|h| (to, h.1));
            }
            if done {
                self.playlists.held = None;
            }
        }
    }

    fn add_dialog(&mut self, ctx: &Context) {
        let at = self.playlists.chosen.as_ref().and_then(|n| self.set.playlists.iter().position(|l| l.name == *n));
        let Some(i) = at.filter(|_| self.playlists.adding) else {
            self.playlists.adding = false;
            return;
        };
        let p = pal();
        let mut done = false;
        let wide = (ctx.content_rect().width() - 200.0).clamp(500.0, 940.0);
        let high = (ctx.content_rect().height() - 280.0).max(240.0);
        let open = dialog(ctx, "add wallpapers", wide, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 14.0;
                field(ui, &mut self.playlists.search, "Search", wide - 130.0, Some(SEARCH));
                done = ui.add(Push::new("Done").strong()).clicked();
            });
            ui.add_space(8.0);
            let search = self.playlists.search.to_lowercase();
            let words: Vec<&str> = search.split_whitespace().collect();
            let mut found: Vec<_> = self.library.all.iter().filter(|e| words.iter().all(|w| e.words.contains(w))).cloned().collect();
            found.sort_by_key(|e| std::cmp::Reverse(e.updated));
            if !self.library.ready {
                working(ui);
            }
            let (gap, cell) = (12.0, 118.0);
            let n = ((wide - 20.0 + gap) / (cell + gap)).floor();
            ScrollArea::vertical().max_height(high).auto_shrink(false).show_viewport(ui, |ui, view| {
                ui.set_height((found.len() as f32 / n).ceil() * (cell + gap) + 8.0);
                let top = ui.max_rect().min + vec2(5.0, 5.0);
                for (k, e) in found.iter().enumerate() {
                    let at = vec2(k as f32 % n * (cell + gap), (k as f32 / n).floor() * (cell + gap));
                    if at.y + cell < view.min.y || at.y > view.max.y {
                        continue;
                    }
                    let rect = Rect::from_min_size(top + at, Vec2::splat(cell));
                    let id = Id::unique(("add", &e.key));
                    let r = ui.interact(rect, id, Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
                    let count = self.set.playlists[i].items.iter().filter(|x| x.folder == e.key).count();
                    r.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, count > 0, &e.p.title));
                    let (face, up) = if look() == Look::Minimal { grow(ui, rect, &r) } else { lift(ui, rect, &r, 3.0) };
                    let paint = ui.painter().clone();
                    paint.rect_filled(face, look::corner(face), p.surface);
                    self.picture(ui.ctx(), &paint, id, face, e, false);
                    let on = follow(ui.ctx(), id.with("on"), (count > 0) as u8 as f32, 0.2, LIFT);
                    rim(&paint, face, up, on);
                    picked_mark(&paint, id, face, count > 0);
                    if r.clicked() {
                        let items = &mut self.set.playlists[i].items;
                        if count > 0 { items.retain(|x| x.folder != e.key) } else { items.push(Item { folder: e.key.clone(), at: 0 }) }
                    }
                    r.on_hover_text(&e.p.title);
                }
            });
        });
        if open.is_none() || done {
            self.playlists.adding = false;
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn times() {
        assert_eq!(["21:30", "0:05", "7", " 23.59 ", "24:00", "x", "12:60"].map(super::clock), [Some(1290), Some(5), Some(420), Some(1439), None, None, None]);
    }
}
