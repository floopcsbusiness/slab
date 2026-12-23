//! The settings page.
use super::details::{link, switch};
use super::kit::*;
use super::*;
use crate::settings::{AppRule, Hotkey, When};
use engine::stage::TRANSITIONS;

#[derive(Default)]
pub struct State {
    /// The action a new key combination is being pressed for.
    recording: Option<Action>,
    /// Part of the page to go to.
    go: Option<usize>,
    here: usize,
    programs: Vec<String>,
    saver: Option<bool>,
    pub making: Option<themes::Making>,
    /// The user wants to read what is new once more.
    pub news: bool,
}

const PARTS: [&str; 10] = ["When you are busy", "Exceptions", "Playback", "Look", "Windows", "Screensaver", "Hotkeys", "Folders", "Help", "Start over"];
const ACTIONS: [(Action, &str); 12] = [
    (Action::Pause, "Pause or go on"),
    (Action::Stop, "Stop or start"),
    (Action::Mute, "Sound on or off"),
    (Action::Next, "Next in the playlist"),
    (Action::Previous, "Previous in the playlist"),
    (Action::Open, "Open this window"),
    (Action::Switcher, "Quick switcher"),
    (Action::Search, "Search box"),
    (Action::Icons, "Hide or show the desktop icons"),
    (Action::Screenshot, "Save a picture of the wallpaper"),
    (Action::Screensaver, "Start the screensaver"),
    (Action::Run, "Go on"),
];

/// Names for `hotkeys::parse`, which differ from the toolkit's for some keys.
fn key_name(k: Key) -> Option<String> {
    let n = match k {
        Key::ArrowLeft => "Left",
        Key::ArrowRight => "Right",
        Key::ArrowUp => "Up",
        Key::ArrowDown => "Down",
        Key::Equals | Key::Plus => "Plus",
        Key::Minus => "Minus",
        Key::Comma => "Comma",
        Key::Period => "Period",
        Key::Semicolon => "Semicolon",
        Key::Slash => "Slash",
        _ => k.name(),
    };
    crate::hotkeys::parse(&format!("Ctrl+{n}")).map(|_| n.to_owned())
}

fn percent(ui: &mut Ui, words: &str, value: &mut u32) {
    let mut v = *value as f64;
    labelled(ui, words, |ui| {
        if slider(ui, &mut v, 0.0..=100.0, 1.0, Some(100.0), words).changed() {
            *value = v as u32;
        }
    });
}

/// Words on the left, a control on the right.
pub fn line<R>(ui: &mut Ui, words: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.horizontal(|ui| {
        let wide = (ui.available_width() * 0.42).min(300.0);
        ui.allocate_ui_with_layout(vec2(wide, 34.0), egui::Layout::left_to_right(Align::Center), |ui| {
            ui.set_min_width(wide);
            text(ui, words, 13.0, pal().ink);
        });
        add(ui)
    })
    .inner
}

/// Choices for how one wallpaper turns into the next.
pub fn transitions() -> Vec<(i32, String)> {
    let mut all = vec![(-2, "None".to_owned()), (-1, "A different one each time".to_owned())];
    all.extend(TRANSITIONS.iter().enumerate().map(|(i, s)| (i as i32, s.to_string())));
    all
}

impl App {
    /// Shows the key combination for something and lets the user press a new one.
    pub fn hotkey(&mut self, ui: &mut Ui, what: &Action) {
        let at = self.set.hotkeys.iter().position(|h| h.what == *what);
        let recording = self.options.recording.as_ref() == Some(what);
        ui.allocate_ui_with_layout(vec2(ui.available_width(), 28.0), egui::Layout::left_to_right(Align::Center), |ui| {
            let words = if recording { "Press the keys".to_owned() } else { at.map_or("None".into(), |i| self.set.hotkeys[i].keys.clone()) };
            if ui.add(Push::new(&words).with(KEYS).small().on(recording)).clicked() {
                self.options.recording = (!recording).then(|| what.clone());
            }
            if let Some(i) = at.filter(|_| !recording) {
                if Push::icon(CLOSE).small().named(ui, "Remove this hotkey").clicked() {
                    self.set.hotkeys.remove(i);
                }
            }
        });
        if !recording {
            return;
        }
        let pressed = ui.input_mut(|i| {
            let found = i.events.iter().find_map(|e| if let Event::Key { key, pressed: true, modifiers, .. } = e { Some((*key, *modifiers)) } else { None });
            i.events.retain(|e| !matches!(e, Event::Key { .. } | Event::Text(_)));
            found
        });
        match pressed {
            Some((Key::Escape, _)) => self.options.recording = None,
            Some((k, m)) => {
                let mods = [(m.ctrl, "Ctrl+"), (m.alt, "Alt+"), (m.shift, "Shift+")].into_iter().filter(|x| x.0).map(|x| x.1).collect::<String>();
                let keys = key_name(k).map(|n| mods + &n).filter(|k| crate::hotkeys::parse(k).is_some());
                match keys {
                    Some(keys) => {
                        self.set.hotkeys.retain(|h| h.what != *what && h.keys != keys);
                        self.set.hotkeys.push(Hotkey { keys, what: what.clone() });
                        self.options.recording = None;
                    }
                    None => self.say("Use Ctrl, Alt or Shift together with another key", true),
                }
            }
            None => {}
        }
    }

    /// A choice of one wallpaper, or none.
    pub fn choose_wallpaper(&mut self, ui: &mut Ui, salt: &str, value: &mut String, none: &str, wide: f32) -> bool {
        let mut all: Vec<(String, String)> = self.library.all.iter().map(|e| (e.key.clone(), e.p.title.clone())).collect();
        all.sort_by_cached_key(|a| a.1.to_lowercase());
        all.insert(0, (String::new(), none.to_owned()));
        choose(ui, salt, value, &all, wide)
    }

    pub fn options_page(&mut self, ui: &mut Ui) {
        let side = Frame::new().fill(look::bar()).inner_margin(Margin { left: 20, right: 12, top: 18, bottom: 0 });
        let left = Panel::left("parts").exact_size(238.0).resizable(false).show_separator_line(false).frame(side).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for (i, name) in PARTS.iter().enumerate() {
                if part_name(ui, i, name, self.options.here == i).clicked() {
                    self.options.go = Some(i);
                }
            }
        });
        let r = left.response.rect;
        ui.painter().vline(r.max.x - 1.0, r.y_range(), look::seam());
        CentralPanel::no_frame().show(ui, |ui| {
            let view = ui.max_rect();
            ScrollArea::vertical().auto_shrink(false).id_salt("options").show(ui, |ui| {
                Frame::new().inner_margin(Margin { left: 30, right: 30, top: 18, bottom: 0 }).show(ui, |ui| {
                    ui.set_max_width(ui.available_width().min(780.0));
                    ui.spacing_mut().item_spacing.y = 10.0;
                    let mut here = 0;
                    for (i, name) in PARTS.iter().enumerate() {
                        let top = ui.cursor().min.y;
                        if self.options.go == Some(i) {
                            self.options.go = None;
                            ui.scroll_to_rect(Rect::from_min_size(pos2(view.min.x, top - 18.0), vec2(10.0, view.height())), Some(Align::TOP));
                        }
                        if top < view.min.y + 60.0 {
                            here = i;
                        }
                        rising(ui, Id::unique(("part", i)), i as f32 * 0.04, |ui| {
                            heading(ui, name);
                            self.part(ui, i);
                        });
                        ui.add_space(26.0);
                        if look() == look::Look::Rail && i + 1 < PARTS.len() {
                            ui.painter().hline(ui.max_rect().x_range(), ui.cursor().min.y - 14.0, look::edge());
                        }
                    }
                    self.options.here = here;
                    ui.add_space((view.height() - 160.0).max(0.0));
                });
            });
        });
    }

    fn part(&mut self, ui: &mut Ui, i: usize) {
        match i {
            0 => self.rules(ui),
            1 => self.exceptions(ui),
            2 => self.playback_options(ui),
            3 => self.look_options(ui),
            4 => self.windows_options(ui),
            5 => self.saver_options(ui),
            6 => {
                for (a, words) in ACTIONS {
                    line(ui, words, |ui| self.hotkey(ui, &a));
                }
                let more: Vec<Action> = self.set.hotkeys.iter().map(|h| h.what.clone()).filter(|w| matches!(w, Action::Wallpaper(_) | Action::Playlist(_) | Action::Profile(_))).collect();
                for a in more {
                    let words = match &a {
                        Action::Wallpaper(k) => self.library.get(k).map_or(k.clone(), |e| e.p.title.clone()),
                        Action::Playlist(n) => format!("Playlist {n}"),
                        Action::Profile(n) => format!("Profile {n}"),
                        _ => String::new(),
                    };
                    line(ui, &words, |ui| self.hotkey(ui, &a));
                }
            }
            7 => self.folder_options(ui),
            8 => {
                text(ui, &format!("SLAB {}", env!("CARGO_PKG_VERSION")), 13.0, pal().ink);
                text(ui, "Plays the wallpapers you have in Wallpaper Engine. It is a separate program and does not belong to Wallpaper Engine or Valve.", 12.0, pal().soft);
                switch(ui, &mut self.set.general.updates, "Look for a new version on GitHub when this window opens");
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 14.0;
                    if ui.add(Push::new("What is new").small()).clicked() {
                        self.options.news = true;
                    }
                    if ui.add(Push::new("Problems").small()).on_hover_text("Opens the list of what went wrong").clicked() {
                        let f = settings::cache().join("log.txt");
                        if f.is_file() { open_outside(&f.to_string_lossy()) } else { self.say("Nothing went wrong so far", false) }
                    }
                    if ui.add(Push::new("Its files").small()).clicked() {
                        open_outside(&settings::home().to_string_lossy());
                    }
                    if ui.add(Push::new("Quit SLAB").small()).on_hover_text("Ends the wallpapers too").clicked() {
                        let _ = self.link.ask(&Ask::Quit);
                        self.ctx.send_viewport_cmd(ViewportCommand::Close);
                    }
                });
                link(ui, "Source code", update::SOURCE);
                text(ui, "The typeface is DM Mono by Colophon Foundry, under the SIL Open Font License.", 11.5, pal().soft);
                link(ui, "The license", "https://openfontlicense.org");
            }
            _ => {
                text(ui, "Puts every setting on this page back. Wallpapers, playlists and favorites are part of that, files are not touched.", 12.0, pal().soft);
                if ui.add(Push::new("Reset settings").small()).clicked() {
                    self.question = Some(Question {
                        title: "Reset everything?".into(),
                        text: "All settings, playlists, profiles, favorites and changed wallpapers go back to how they were at first. The themes you made stay in the list. This cannot be undone.".into(),
                        yes: "Reset",
                        what: Sure::Reset,
                    });
                }
            }
        }
    }

    fn rules(&mut self, ui: &mut Ui) {
        let r = &mut self.set.rules;
        let all = [(Do::Run, "Run"), (Do::Mute, "Mute"), (Do::Pause, "Pause"), (Do::Stop, "Stop")];
        for (words, v) in [
            ("Another program is in use", &mut r.focused),
            ("A window is maximized", &mut r.maximized),
            ("Something runs in full screen", &mut r.fullscreen),
            ("Another program plays sound", &mut r.audio),
            ("The computer runs on battery", &mut r.battery),
            ("The screen is off", &mut r.asleep),
        ] {
            line(ui, words, |ui| segments(ui, words, v, &all, 11.5));
        }
        switch(ui, &mut r.per_screen, "Only on the screen where it happens");
        text(ui, "Stopped wallpapers free their memory and take a moment to come back. Paused ones stay in memory and use almost no processor time.", 12.0, pal().soft);
    }

    fn exceptions(&mut self, ui: &mut Ui) {
        text(ui, "What to do while a certain program is there. This comes before the rules above.", 12.0, pal().soft);
        let when = [(When::Running, "is running"), (When::Focused, "is in use"), (When::Maximized, "is maximized"), (When::Fullscreen, "is full screen"), (When::Audio, "plays sound")].map(|(v, s)| (v, s.to_owned()));
        let mut what: Vec<(Action, String)> = [(Action::Run, "Run"), (Action::Mute, "Mute"), (Action::Pause, "Pause"), (Action::Stop, "Stop")].map(|(v, s)| (v, s.to_owned())).into();
        what.extend(self.set.playlists.iter().map(|l| (Action::Playlist(l.name.clone()), format!("Playlist {}", l.name))));
        what.extend(self.set.profiles.iter().map(|l| (Action::Profile(l.name.clone()), format!("Profile {}", l.name))));
        let mut gone = None;
        for (i, r) in self.set.apps.iter_mut().enumerate() {
            if let Action::Wallpaper(k) = &r.what {
                let name = self.library.get(k).map_or("Wallpaper".into(), |e| e.p.title.clone());
                what.push((r.what.clone(), name));
            }
            ui.push_id(("rule", i), |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    field(ui, &mut r.exe, "game.exe", 210.0, None);
                    choose(ui, "when", &mut r.when, &when, 160.0);
                    choose(ui, "what", &mut r.what, &what, 170.0);
                    if Push::icon(TRASH).small().named(ui, "Remove this exception").clicked() {
                        gone = Some(i);
                    }
                })
            });
        }
        if let Some(i) = gone {
            self.set.apps.remove(i);
        }
        let b = ui.add(Push::new("Add a program").with(PLUS).small());
        if b.clicked() {
            self.options.programs = crate::rules::open_programs();
        }
        Popup::from_toggle_button_response(&b).frame(look::menu()).gap(4.0).width(250.0).show(|ui| {
            ui.set_width(250.0);
            ui.spacing_mut().item_spacing.y = 0.0;
            ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                let mut names: Vec<&str> = self.options.programs.iter().map(String::as_str).collect();
                names.push("Another one");
                for (i, n) in names.iter().enumerate() {
                    if row(ui, Id::unique(("program", i)), n, false).clicked() {
                        self.set.apps.push(AppRule { exe: if i + 1 == names.len() { String::new() } else { n.to_string() }, ..Default::default() });
                        ui.close();
                    }
                }
            });
        });
    }

    fn playback_options(&mut self, ui: &mut Ui) {
        let most = self.link.state.screens.iter().map(|s| s.hz).max().unwrap_or(60).max(60);
        let g = &mut self.set.general;
        let mut fps = g.fps as f64;
        labelled(ui, "Pictures per second", |ui| {
            if slider(ui, &mut fps, 10.0..=most as f64, 1.0, Some(30.0), "Pictures per second").changed() {
                g.fps = fps as u32;
            }
        });
        text(ui, "Fewer pictures need less power. 30 looks smooth for most wallpapers.", 12.0, pal().soft);
        percent(ui, "Volume", &mut g.volume);
        switch(ui, &mut g.muted, "No sound at all");
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            labelled(ui, "Change of wallpaper", |ui| choose(ui, "transition", &mut g.transition, &transitions(), 260.0));
            let mut s = g.transition_seconds as f64;
            labelled(ui, "Seconds it takes", |ui| {
                ui.set_max_width(260.0);
                if slider(ui, &mut s, 0.2..=6.0, 0.1, Some(1.2), "Seconds it takes").changed() {
                    g.transition_seconds = s as f32;
                }
            });
        });
        switch(ui, &mut g.media, "Wallpapers may know which song is playing");
    }

    fn look_options(&mut self, ui: &mut Ui) {
        if self.options.making.is_none() {
            let style = &mut self.set.colors.style;
            line(ui, "Style", |ui| segments(ui, "style", style, &[(String::new(), "Slab"), ("rail".to_owned(), "Rail"), ("cover".to_owned(), "Cover"), ("terminal".to_owned(), "Terminal")], 11.5));
        }
        let terminal = self.look() == super::look::Look::Terminal;
        let g = &mut self.set.general;
        if self.options.making.is_none() && !terminal {
            line(ui, "Colors", |ui| segments(ui, "theme", &mut g.theme, &[("dark".to_owned(), "Dark"), ("light".to_owned(), "Light"), ("system".to_owned(), "Like Windows")], 11.5));
        }
        self.theme_options(ui);
        ui.add_space(6.0);
        let g = &mut self.set.general;
        switch(ui, &mut g.motion, "Movement in this window");
        if g.motion && self.motion {
            switch(ui, &mut g.look_burst, "Particles when the look changes");
        }
        if g.motion && self.motion && g.look_burst {
            labelled(ui, "Seconds a new look takes", |ui| {
                ui.set_max_width(260.0);
                let mut s = g.look_seconds as f64;
                if slider(ui, &mut s, burst::SECONDS, 0.1, Some(1.4), "Seconds a new look takes").changed() {
                    g.look_seconds = s as f32;
                }
            });
        }
        if !self.motion {
            text(ui, "Windows is set to show no animations, so nothing moves here either.", 12.0, pal().soft);
        }
    }

    fn windows_options(&mut self, ui: &mut Ui) {
        let g = &mut self.set.general;
        switch(ui, &mut g.autostart, "Start together with Windows");
        switch(ui, &mut g.hide_icons, "Hide the desktop icons");
        switch(ui, &mut g.background, "Also set the wallpaper as the still background, for when SLAB is not running");
        switch(ui, &mut g.lock_screen, "Also show it on the lock screen");
        if g.lock_screen {
            text(ui, "The picture that is on the lock screen now is replaced. Windows does not tell which one it was, so choose it again in the Windows settings if you want it back.", 12.0, pal().deep);
        }
    }

    fn saver_options(&mut self, ui: &mut Ui) {
        let mut on = *self.options.saver.get_or_insert_with(crate::install::saver_active);
        let installed = std::env::current_exe().is_ok_and(|e| crate::install::is_installed(&e));
        if installed && switch(ui, &mut on, "Use SLAB as the screensaver") {
            crate::install::saver_setting(on);
            self.options.saver = Some(crate::install::saver_active());
        }
        let mut w = self.set.screensaver.wallpaper.clone();
        labelled(ui, "Shows", |ui| {
            if self.choose_wallpaper(ui, "saver", &mut w, "The same as the desktop", 420.0) {
                self.set.screensaver.wallpaper = w;
            }
        });
        switch(ui, &mut self.set.screensaver.sound, "With sound");
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 14.0;
            if ui.add(Push::new("Try it").with(PLAY).small()).clicked() {
                self.ask(Ask::Do(Action::Screensaver));
            }
            if ui.add(Push::new("When it starts").small()).on_hover_text("Opens the screensaver settings of Windows").clicked() {
                let _ = std::process::Command::new("control.exe").args(["desk.cpl,,1"]).spawn();
            }
        });
    }

    fn folder_options(&mut self, ui: &mut Ui) {
        // The way Windows writes it, not the way Steam noted it.
        let steam = self.set.steam().map(|s| s.canonicalize().map_or(s, formats::steam::plain));
        labelled(ui, "Steam", |ui| {
            ui.horizontal(|ui| {
                if ui.add(Push::new("Change").with(FOLDER).small()).clicked() {
                    self.choose_file(Chosen::Steam, true, None);
                }
                text(ui, &steam.as_ref().map_or("Not found".into(), |s| s.display().to_string()), 13.0, if steam.is_some() { pal().ink } else { pal().deep });
            });
        });
        let pictures = pictures(&self.set);
        let there = pictures.is_dir();
        labelled(ui, "Your pictures", |ui| {
            ui.horizontal(|ui| {
                if ui.add(Push::new("Open").with(FOLDER).small()).on_hover_text("Opens the folder for your pictures").clicked() {
                    make_pictures(&self.set);
                    open_outside(&pictures.to_string_lossy());
                }
                if ui.add(Push::new("Another folder").small()).clicked() {
                    self.choose_file(Chosen::Pictures, true, None);
                }
                if !self.set.general.pictures.is_empty() && Push::icon(CLOSE).small().named(ui, "Back to the standard folder").clicked() {
                    self.set.general.pictures.clear();
                    make_pictures(&self.set);
                    self.library.look(places(&self.set));
                }
                text(ui, &pictures.display().to_string(), 13.0, if there { pal().ink } else { pal().deep });
            });
        });
        let about = if there { "PNG and JPEG files in here are wallpapers too, as soon as you put them in. Folders in here become folders in the list." } else { "This folder is not there right now. Its pictures come back together with it." };
        text(ui, about, 12.0, pal().soft);
        label(ui, "Further folders with wallpapers in them");
        let mut gone = None;
        for (i, f) in self.set.general.folders.iter().enumerate() {
            ui.horizontal(|ui| {
                if Push::icon(CLOSE).small().named(ui, "Leave this folder out").clicked() {
                    gone = Some(i);
                }
                text(ui, f, 13.0, pal().ink);
            });
        }
        if let Some(i) = gone {
            self.set.general.folders.remove(i);
            self.library.look(places(&self.set));
        }
        if ui.add(Push::new("Add a folder").with(PLUS).small()).clicked() {
            self.choose_file(Chosen::Folder, true, None);
        }
        if !self.library.bad.is_empty() {
            label(ui, "Could not be read");
            for (dir, why) in &self.library.bad {
                text(ui, &format!("{}: {why}", dir.file_name().unwrap_or_default().to_string_lossy()), 12.0, pal().soft);
            }
        }
    }
}

fn part_name(ui: &mut Ui, i: usize, name: &str, on: bool) -> Response {
    let p = pal();
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::click());
    r.widget_info(|| WidgetInfo::selected(Role::Link, true, on, name));
    let t = follow(ui.ctx(), Id::unique(("part name", i)), on as u8 as f32, 0.3, LIFT);
    let h = follow(ui.ctx(), r.id.with("over"), r.hovered() as u8 as f32, 0.15, EASE);
    if soft() {
        // Left of the words as far as the headings on the other pages.
        backing(ui.painter(), rect, t, h);
        let g = caps(ui.painter(), name, medium(13.0), Color32::PLACEHOLDER, rect.width() - 20.0, 1);
        ui.painter().galley(pos2(rect.min.x + 10.0, rect.center().y - g.size().y / 2.0), g, mix(p.ink, p.deep, t));
        ring(ui, rect, &r);
        return r.on_hover_cursor(CursorIcon::PointingHand);
    }
    if look() == look::Look::Terminal {
        let g = caps(ui.painter(), &format!("{} {name}", if on { ">" } else { " " }), medium(12.0), Color32::PLACEHOLDER, rect.width() - 14.0, 1);
        inverse(ui.painter(), pos2(rect.min.x + 7.0, rect.center().y - g.size().y / 2.0), g, if on { rect } else { super::kit::part(rect, h) }, p.ink);
        ring(ui, rect.shrink(4.0), &r);
        return r.on_hover_cursor(CursorIcon::PointingHand);
    }
    ui.painter().rect_filled(Rect::from_min_size(rect.min, vec2(rect.width() * t, rect.height())), 0.0, p.ink);
    let g = caps(ui.painter(), name, medium(12.0), Color32::PLACEHOLDER, rect.width() - 20.0, 1);
    let at = pos2(rect.min.x + 8.0 * t + 4.0 * h, rect.center().y - g.size().y / 2.0);
    ui.painter().galley(at, g, mix(mix(p.ink, p.deep, h), p.paper, t));
    ring(ui, rect.shrink(3.0), &r);
    r.on_hover_cursor(CursorIcon::PointingHand)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_that_can_be_pressed_can_be_registered() {
        for (k, want) in [(Key::ArrowUp, "Up"), (Key::A, "A"), (Key::Num7, "7"), (Key::F11, "F11"), (Key::PageDown, "PageDown"), (Key::Space, "Space"), (Key::Equals, "Plus")] {
            assert_eq!(key_name(k).as_deref(), Some(want));
        }
        assert_eq!(key_name(Key::Copy), None);
    }
}
