//! The window with the controls. A program of its own that ends when it is closed, so it costs nothing while you do not look at it.
mod burst;
mod cover;
mod details;
#[cfg(feature = "drive")]
mod drive;
mod editor;
mod fonts;
mod installed;
mod kit;
mod library;
mod look;
mod news;
mod options;
mod paint;
mod playlists;
mod search;
mod smooth;
mod start;
mod steam;
mod switcher;
mod themes;
mod update;
mod web;
mod workshop;

use crate::control::{Ask, Link, SEARCH_CLASS, SWITCH_CLASS, UI_CLASS};
use crate::settings::{self, Action, Do, Layout, Settings};
use egui::*;
use egui_winit::winit;
use egui_winit::accesskit_winit;
use engine::gfx::{Gpu, Target};
use formats::Result;
use kit::*;
use library::{Job, Library, Pictures};
use look::Look;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Graphics::DirectComposition::{DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual};
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, Interface};
use winit::application::ApplicationHandler;
use winit::event::{StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::platform::windows::{IconExtWindows, WindowAttributesExtWindows};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::{Window, WindowId, WindowLevel};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Page {
    Installed,
    Workshop,
    Playlists,
    Editor,
    Settings,
    /// The small window with only the wallpapers.
    Switch,
    /// The box for finding a wallpaper by name.
    Search,
}

impl Page {
    /// A window of its own that goes away when something else is clicked.
    fn small(self) -> bool {
        matches!(self, Self::Switch | Self::Search)
    }
}

const PAGES: [(Page, &str); 5] = [(Page::Installed, "Installed"), (Page::Workshop, "Workshop"), (Page::Playlists, "Playlists"), (Page::Editor, "Editor"), (Page::Settings, "Settings")];

/// Something that came from outside the window.
enum Wake {
    Look,
    Access(accesskit_winit::Event),
}

impl From<accesskit_winit::Event> for Wake {
    fn from(e: accesskit_winit::Event) -> Self {
        Self::Access(e)
    }
}

/// What a file dialog was opened for.
#[derive(Clone, Debug)]
pub enum Chosen {
    /// A property of a wallpaper: folder and name.
    Property(String, String),
    Steam,
    Folder,
    /// The folder with the user's pictures.
    Pictures,
    /// Something to make a new wallpaper from.
    Wallpaper,
    /// A picture or sound for the wallpaper being edited.
    Layer,
    /// A picture for an effect.
    Texture,
    /// What the wallpaper being edited looks like in lists.
    Preview,
}

/// Something to confirm before it happens.
#[derive(Clone)]
pub struct Question {
    pub title: String,
    pub text: String,
    pub yes: &'static str,
    pub what: Sure,
}

#[derive(Clone)]
pub enum Sure {
    Recycle(PathBuf),
    Unsubscribe(u64),
    RemovePlaylist(String),
    RemoveProfile(String),
    RemoveTheme(String),
    Reset,
}

struct Note {
    text: String,
    until: f64,
    bad: bool,
}

pub struct App {
    pub ctx: Context,
    pub link: Link,
    pub set: Settings,
    /// The settings as the player knows them.
    told: Settings,
    pub library: Library,
    pub pictures: Pictures,
    pub page: Page,
    /// The screen that is being set up.
    pub screen: usize,
    /// The wallpaper whose details are open.
    pub pick: Option<String>,
    pub question: Option<Question>,
    notes: Vec<Note>,
    files: (Sender<(Chosen, PathBuf)>, Receiver<(Chosen, PathBuf)>),
    system_dark: bool,
    motion: bool,
    /// The user does not mind Wallpaper Engine running too.
    both_fine: bool,
    window: HWND,
    pub installed: installed::State,
    pub details: details::State,
    pub playlists: playlists::State,
    pub options: options::State,
    pub workshop: workshop::State,
    pub editor: editor::State,
    pub switcher: switcher::State,
    search: search::State,
    update: update::State,
    cover: cover::State,
    gpu: Rc<Gpu>,
}

impl App {
    fn new(ctx: &Context, gpu: Rc<Gpu>, link: Link, window: HWND, page: Page) -> Self {
        let set = link.state.settings.clone().unwrap_or_default();
        make_pictures(&set);
        let pick = link.state.shown.first().map(|s| s.folder.clone()).filter(|f| !f.is_empty());
        let mut on = BOOL(1);
        let _ = unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some((&raw mut on).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) };
        Self {
            library: Library::new(ctx, places(&set)),
            pictures: Pictures::new(ctx),
            ctx: ctx.clone(),
            link,
            told: set.clone(),
            set,
            page,
            screen: 0,
            // Opens with what is on the desktop now.
            pick,
            question: None,
            notes: Vec::new(),
            files: channel(),
            system_dark: true,
            motion: on.as_bool(),
            both_fine: false,
            window,
            installed: Default::default(),
            details: Default::default(),
            playlists: Default::default(),
            options: Default::default(),
            workshop: Default::default(),
            editor: Default::default(),
            switcher: Default::default(),
            search: Default::default(),
            update: Default::default(),
            cover: Default::default(),
            gpu,
        }
    }

    /// Shows a short message long enough to read it.
    pub fn say(&mut self, text: impl Into<String>, bad: bool) {
        let text = text.into();
        let secs = if bad { 8.0 } else { (text.len() as f64 * 0.07).max(3.5) };
        self.notes.retain(|n| n.text != text);
        self.notes.push(Note { text, until: self.ctx.time() + secs, bad });
    }

    pub fn ask(&mut self, a: Ask) {
        if let Err(e) = self.link.ask(&a) {
            self.say(e, true);
        }
    }

    /// The screen new choices are for, as commands name it. `None` when all screens belong together.
    pub fn area(&self) -> Option<String> {
        let s = &self.link.state.screens;
        (self.set.layout == Layout::Separate).then(|| s.get(self.screen).or(s.first()).map(|s| s.id.clone())).flatten()
    }

    pub fn show_there(&mut self, what: Action) {
        let screen = self.area();
        self.ask(Ask::Show { screen, what });
    }

    /// What is on the chosen screen.
    pub fn shown(&self) -> Option<&crate::control::Shown> {
        let area = self.area().unwrap_or(settings::ALL.into());
        self.link.state.shown.iter().find(|s| s.area == area)
    }

    /// Asks for a file or folder without holding up the window.
    pub fn choose_file(&self, what: Chosen, folder: bool, kinds: Option<(&'static str, &'static str)>) {
        let (tell, ctx, owner) = (self.files.0.clone(), self.ctx.clone(), self.window.0 as isize);
        std::thread::spawn(move || {
            if let Some(p) = open_dialog(HWND(owner as _), folder, kinds) {
                let _ = tell.send((what, p));
                ctx.request_repaint();
            }
        });
    }

    fn chosen(&mut self, what: Chosen, p: PathBuf) {
        let text = settings::key(&p);
        match what {
            Chosen::Property(folder, name) => _ = self.set.wallpapers.entry(folder).or_default().insert(name, text.replace('\\', "/").into()),
            Chosen::Steam if p.join("steamapps").is_dir() => {
                self.set.general.steam = text;
                self.library.look(places(&self.set));
            }
            Chosen::Steam => self.say("That folder has no steamapps folder in it", true),
            Chosen::Wallpaper => self.make_from(p),
            Chosen::Layer => self.add_file(&p),
            Chosen::Texture => self.set_texture(&p),
            Chosen::Preview => self.set_preview(&p),
            Chosen::Pictures => {
                self.set.general.pictures = if p == standard_pictures() { String::new() } else { text };
                self.library.look(places(&self.set));
            }
            Chosen::Folder => {
                if !self.set.general.folders.contains(&text) {
                    self.set.general.folders.push(text);
                }
                self.library.look(places(&self.set));
            }
        }
    }

    fn agreed(&mut self, what: Sure) {
        match what {
            Sure::Recycle(p) => match recycle(&p) {
                Ok(()) => {
                    self.pick = None;
                    self.library.look(places(&self.set));
                    self.say("Moved to the Recycle Bin", false);
                }
                Err(e) => self.say(e, true),
            },
            Sure::Unsubscribe(id) => self.unsubscribe(id),
            Sure::RemovePlaylist(n) => self.set.playlists.retain(|p| p.name != n),
            Sure::RemoveProfile(n) => self.set.profiles.retain(|p| p.name != n),
            Sure::RemoveTheme(n) => {
                self.set.colors.themes.retain(|t| t.name != n);
                self.options.making = None;
            }
            Sure::Reset => {
                // The themes someone made are work, not settings.
                let colors = settings::Colors { themes: std::mem::take(&mut self.set.colors.themes), ..Default::default() };
                let new = Settings { screens: self.set.screens.clone(), layout: self.set.layout, colors, ..Default::default() };
                self.set = Settings { general: settings::General { welcomed: true, seen: std::mem::take(&mut self.set.general.seen), search_key: true, ..Default::default() }, hotkeys: Settings::first().hotkeys, ..new };
                self.library.look(places(&self.set));
                self.say("Everything is back to how it was at first", false);
            }
        }
    }

    fn frame(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.follow_wallpaper(&ctx);
        dress(&ctx, self.colors(), self.set.general.motion && self.motion, self.look());
        self.backdrop(ui);
        for f in self.library.take() {
            self.pictures.forget(&f);
            let key = settings::key(&f);
            if self.link.state.shown.iter().any(|s| s.folder == key) {
                self.ask(Ask::Reload(key));
            }
        }
        self.pictures.take(&ctx);
        while let Ok((what, p)) = self.files.1.try_recv() {
            self.chosen(what, p);
        }
        if self.link.listen().1 {
            if let Some(s) = &self.link.state.settings {
                (self.set, self.told) = (s.clone(), s.clone());
            }
        }
        self.hear_steam();
        if !self.page.small() {
            self.header(ui);
            self.both(ui);
            self.update_line(ui);
            self.dropped(&ctx);
        }
        let page = self.page;
        let rest = ui.available_rect_before_wrap();
        CentralPanel::no_frame().show(ui, |ui| match page {
            Page::Workshop => self.workshop_page(ui),
            Page::Playlists => self.playlists_page(ui),
            Page::Settings => self.options_page(ui),
            Page::Editor => self.editor_page(ui),
            Page::Installed => self.installed_page(ui),
            Page::Switch => self.switcher_page(ui),
            Page::Search => self.search_page(ui),
        });
        if !self.page.small() {
            if look() == Look::Rail {
                look::inset(ui.painter(), rest);
            }
            self.news(&ctx);
            self.welcome(&ctx);
        }
        self.questions(&ctx);
        self.show_notes(&ctx);
        if self.set != self.told {
            let v = |s: &Settings| serde_json::to_value(s).unwrap_or_default();
            if let Some(d) = settings::difference(&v(&self.told), &v(&self.set)) {
                self.ask(Ask::Change(d));
            }
            self.told = self.set.clone();
        }
    }

    /// The Rail style has the pages as icons along the left edge, and only says at the top which one is open.
    fn rail(&mut self, ui: &mut Ui) {
        let p = pal();
        let face = |page| match page {
            Page::Workshop => GLOBE,
            Page::Playlists => LIST,
            Page::Editor => PENCIL,
            Page::Settings => GEAR,
            _ => PICTURE,
        };
        Panel::top("bar").exact_size(54.0).resizable(false).show_separator_line(false).frame(Frame::new().fill(look::bar()).inner_margin(Margin { left: 23, right: 16, top: 0, bottom: 0 })).show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                logo(ui);
                ui.add_space(8.0);
                if let Some((page, name)) = PAGES.iter().find(|x| x.0 == self.page) {
                    let (at, _) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
                    icon(ui.painter(), at.center(), 13.0, face(*page), p.soft);
                    let g = plain(ui.painter(), name, medium(14.0), p.ink, 200.0, 1);
                    let (at, _) = ui.allocate_exact_size(g.size(), Sense::hover());
                    ui.painter().galley(at.min, g, p.ink);
                }
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| self.playback(ui));
            });
        });
        Panel::left("rail").exact_size(64.0).resizable(false).show_separator_line(false).frame(Frame::new().fill(look::bar())).show(ui, |ui| {
            let all = ui.max_rect();
            for (i, (page, name)) in PAGES.iter().enumerate() {
                let y = if *page == Page::Settings { all.max.y - 32.0 } else { all.min.y + 28.0 + 52.0 * i as f32 };
                let rect = Rect::from_center_size(pos2(all.center().x, y), Vec2::splat(44.0));
                let r = ui.interact(rect, Id::unique(("rail", name)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
                r.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, self.page == *page, *name));
                if r.clicked() {
                    self.page = *page;
                }
                let on = follow(ui.ctx(), r.id.with("on"), (self.page == *page) as u8 as f32, 0.2, EASE);
                let up = touch(ui, &r).0;
                look::pill(ui.painter(), rect, mix(look::wash(0.09 * up), p.tint, on), Stroke::NONE);
                icon(ui.painter(), rect.center(), 18.0, face(*page), mix(mix(p.soft, p.ink, up), p.deep, on));
                ring(ui, rect.shrink(4.0), &r);
                r.on_hover_ui(|ui| _ = text(ui, name, 12.0, p.ink));
            }
        });
    }

    fn header(&mut self, ui: &mut Ui) {
        if look() == Look::Rail {
            return self.rail(ui);
        }
        let r = Panel::top("header").exact_size(66.0).resizable(false).frame(Frame::new().fill(look::page()).inner_margin(Margin::symmetric(20, 0))).show_separator_line(false).show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                logo(ui);
                ui.add_space(14.0);
                if look() == Look::Cover {
                    self.page_words(ui);
                } else {
                    segments(ui, "pages", &mut self.page, &PAGES, 13.0);
                }
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| self.playback(ui));
            });
        });
        let line = r.response.rect;
        ui.painter().hline(line.x_range(), line.max.y - 1.0, look::seam());
    }

    /// Controls that are always there, from right to left.
    fn playback(&mut self, ui: &mut Ui) {
        let dark = self.dark();
        // It would change nothing that can be seen while a theme is being made.
        // Terminal is only dark.
        if self.look() != Look::Terminal {
            if ui.add_enabled_ui(self.trying().is_none(), |ui| theme_switch(ui, dark)).inner.clicked() {
                self.set.general.theme = if dark { "light" } else { "dark" }.into();
            }
            ui.add_space(6.0);
        }
        let s = &self.link.state;
        let (paused, stopped) = (s.paused, s.stopped);
        let list = self.area().or(Some(settings::ALL.into())).and_then(|a| self.set.screens.get(&a)).is_some_and(|s| !s.playlist.is_empty());
        let g = &mut self.set.general;
        let mut volume = g.volume as f64;
        ui.scope(|ui| {
            ui.set_max_width(170.0);
            ui.allocate_ui_with_layout(vec2(170.0, 24.0), egui::Layout::left_to_right(Align::Center), |ui| {
                if slider(ui, &mut volume, 0.0..=100.0, 1.0, None, "Volume").changed() {
                    g.volume = volume as u32;
                    g.muted = false;
                }
            });
        });
        if Push::icon(if g.muted { MUTE } else { SOUND }).on(g.muted).morph("mute").named(ui, if g.muted { "Unmute" } else { "Mute" }).clicked() {
            g.muted = !g.muted;
        }
        if Push::icon(if stopped { PLAY } else { STOP }).on(stopped).morph("stop").named(ui, if stopped { "Start wallpapers" } else { "Stop wallpapers and free their memory" }).clicked() {
            self.ask(Ask::Stop(None));
        }
        if Push::icon(if paused { PLAY } else { PAUSE }).on(paused).morph("pause").named(ui, if paused { "Go on" } else { "Pause" }).clicked() {
            self.ask(Ask::Pause(None));
        }
        if list {
            if Push::icon(NEXT).named(ui, "Next in the playlist").clicked() {
                self.ask(Ask::Do(Action::Next));
            }
            if Push::icon(PREVIOUS).named(ui, "Previous in the playlist").clicked() {
                self.ask(Ask::Do(Action::Previous));
            }
        }
    }

    fn questions(&mut self, ctx: &Context) {
        let Some(q) = self.question.clone() else { return };
        let mut done = None;
        let open = dialog(ctx, "question", 420.0, |ui| {
            text(ui, &if look() == Look::Slab { q.title.to_uppercase() } else { q.title.clone() }, 18.0, pal().ink);
            ui.add_space(4.0);
            text(ui, &q.text, 13.0, pal().soft);
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 14.0;
                if ui.add(Push::new(q.yes).strong()).clicked() {
                    done = Some(true);
                }
                if ui.add(Push::new("Cancel")).clicked() {
                    done = Some(false);
                }
            });
        });
        if open.is_none() || done.is_some() {
            self.question = None;
        }
        if done == Some(true) {
            self.agreed(q.what);
        }
    }

    fn show_notes(&mut self, ctx: &Context) {
        let now = ctx.time();
        self.notes.retain(|n| n.until > now);
        let (mut y, p) = (-20.0, pal());
        for n in &self.notes {
            let id = Id::unique(("note", &n.text));
            let t = appear(ctx, id, 0.0, 0.4, LIFT) * ((n.until - now) as f32 / 0.25).min(1.0);
            let r = Area::new(id).anchor(Align2::RIGHT_BOTTOM, vec2(-22.0 + if look() == Look::Terminal { 0.0 } else { 40.0 * (1.0 - t) }, y)).order(Order::Tooltip).interactable(false).show(ctx, |ui| {
                ui.multiply_opacity(t);
                let words = if look() == Look::Terminal { format!("{} {}", if n.bad { "!" } else { ">" }, n.text.to_lowercase()) } else { n.text.clone() };
                let left = if soft() { 30.0 } else { 0.0 };
                let g = plain(ui.painter(), &words, font(13.0), p.ink, 380.0, 6);
                let (rect, r) = ui.allocate_exact_size(g.size() + vec2(28.0 + left, 22.0), Sense::hover());
                r.widget_info(|| WidgetInfo::labeled(Role::Label, true, &n.text));
                if soft() {
                    let round = look::ROUND;
                    ui.painter().add(look::shadow(18.0).as_shape(rect, round));
                    ui.painter().rect(rect, round, look::raised(), look::edge(), StrokeKind::Inside);
                    let at = pos2(rect.min.x + 23.0, rect.center().y);
                    ui.painter().circle_filled(at, 9.0, if n.bad { hex(0xE5383B) } else { p.accent });
                    icon(ui.painter(), at, 7.5, if n.bad { CLOSE } else { CHECK }, if n.bad { Color32::WHITE } else { p.on });
                    return ui.painter().galley(rect.min + vec2(14.0 + left - 4.0, 11.0), g, p.ink);
                }
                if look() == Look::Terminal {
                    // Written out from the left.
                    let paint = ui.painter().with_clip_rect(part(rect, t).intersect(ui.clip_rect()));
                    if n.bad {
                        paint.rect_filled(rect, 0.0, p.accent);
                    } else {
                        paint.rect(rect, 0.0, p.paper, Stroke::new(1.0, p.ink), StrokeKind::Inside);
                    }
                    let word = if n.bad { p.on } else { p.ink };
                    return paint.galley_with_override_text_color(rect.min + vec2(14.0, 11.0), g, word);
                }
                ui.painter().rect_filled(rect.translate(Vec2::splat(4.0)), 0.0, if n.bad { p.accent } else { p.ink });
                ui.painter().rect(rect, 0.0, p.paper, Stroke::new(2.0, if n.bad { p.accent } else { p.ink }), StrokeKind::Inside);
                ui.painter().galley(rect.min + vec2(14.0, 11.0), g, p.ink);
            });
            y -= r.response.rect.height() + 14.0;
            ctx.request_repaint_after(Duration::from_secs_f64((n.until - now - 0.25).max(0.0)));
        }
    }
}

/// Everywhere wallpapers can be.
pub fn places(set: &Settings) -> library::Places {
    let more = std::iter::once(settings::home().join("wallpapers")).chain(set.general.folders.iter().map(PathBuf::from)).collect();
    library::Places { steam: set.steam(), more, pictures: pictures(set) }
}

/// Not the folder `SLAB`, where the screenshots go.
fn standard_pictures() -> PathBuf {
    crate::desk::pictures().join("SLAB Wallpapers")
}

/// The folder the user puts pictures in.
pub fn pictures(set: &Settings) -> PathBuf {
    match set.general.pictures.as_str() {
        "" => standard_pictures(),
        // `D:` alone would be whatever folder is current on that drive.
        s if s.ends_with(':') => format!("{s}\\").into(),
        s => s.into(),
    }
}

/// Makes the standard folder for pictures. One the user chose is left alone: its drive may only be unplugged.
pub fn make_pictures(set: &Settings) {
    if set.general.pictures.is_empty() {
        let _ = std::fs::create_dir_all(standard_pictures());
    }
}

/// Opens the folder of a wallpaper, or the one a picture lies in.
pub fn open_files(p: &formats::project::Project) {
    open_outside(&if p.is_single() { &p.content } else { &p.dir }.to_string_lossy());
}

/// A block with a hard shadow next to the name. The block jumps when the pointer comes near.
fn logo(ui: &mut Ui) {
    let p = pal();
    let g = plain(ui.painter(), "SLAB", medium(25.0), p.ink, 200.0, 1);
    let (rect, r) = ui.allocate_exact_size(vec2(34.0 + g.size().x, 34.0), Sense::hover());
    let up = follow(ui.ctx(), r.id.with("up"), r.hovered() as u8 as f32, 0.35, SPRING);
    let block = Rect::from_min_size(pos2(rect.min.x, rect.center().y - 9.0), Vec2::splat(18.0));
    if look() != Look::Slab {
        let middle = rect.center().y - g.size().y / 2.0;
        if soft() {
            let block = block.expand(1.0 + 1.5 * up);
            look::gliding(ui.painter(), block, block.width() * 0.3, p.accent, Stroke::NONE);
            let g = plain(ui.painter(), "SLAB", medium(20.0), p.ink, 200.0, 1);
            ui.painter().galley(pos2(rect.min.x + 30.0, rect.center().y - g.size().y / 2.0), g, p.ink);
        } else {
            // A prompt. The cursor behind the name comes with the pointer.
            let sign = plain(ui.painter(), ">", medium(25.0), p.ink, 40.0, 1);
            ui.painter().galley(pos2(rect.min.x, middle), sign, p.ink);
            let end = rect.min.x + 22.0 + g.size().x;
            ui.painter().galley(pos2(rect.min.x + 22.0, middle), g, p.ink);
            if r.hovered() {
                ui.ctx().request_repaint_after(Duration::from_millis(100));
                if ui.ctx().time() % 1.0 < 0.5 {
                    ui.painter().rect_filled(Rect::from_min_size(pos2(end, rect.center().y - 10.0), vec2(12.0, 20.0)), 0.0, p.ink);
                }
            }
        }
        return;
    }
    ui.painter().rect_filled(block.translate(Vec2::splat(4.0)), 0.0, p.accent);
    ui.painter().rect_filled(block.translate(Vec2::splat(-3.0 * up)), 0.0, p.ink);
    ui.painter().galley(pos2(rect.min.x + 34.0, rect.center().y - g.size().y / 2.0), g, p.ink);
}

/// Opens an address or folder with whatever Windows uses for it.
pub fn open_outside(what: &str) {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    unsafe { ShellExecuteW(None, windows::core::w!("open"), &windows::core::HSTRING::from(what), None, None, SW_SHOWNORMAL) };
}

/// Opens a link a wallpaper or a web page gave us. Anything but a web address is refused.
pub fn open_link(url: &str) {
    if url.starts_with("https://") || url.starts_with("http://") {
        open_outside(url);
    }
}

pub fn workshop_page(id: &str) {
    if id.bytes().all(|b| b.is_ascii_digit()) {
        open_outside(&format!("steam://url/CommunityFilePage/{id}"));
    }
}

/// Moves a folder or file to the Recycle Bin.
fn recycle(p: &Path) -> Result<()> {
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::*;
    let e = |e: windows::core::Error| format!("could not be moved to the Recycle Bin: {}", e.message());
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL).map_err(e)?;
        // Refuses rather than deleting for good when there is no Recycle Bin.
        op.SetOperationFlags(FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI | FOFX_RECYCLEONDELETE | FOFX_EARLYFAILURE).map_err(e)?;
        let item: IShellItem = SHCreateItemFromParsingName(&windows::core::HSTRING::from(p), None).map_err(e)?;
        op.DeleteItem(&item, None).map_err(e)?;
        op.PerformOperations().map_err(e)?;
        if op.GetAnyOperationsAborted().is_ok_and(|a| a.as_bool()) || p.exists() { Err("could not be moved to the Recycle Bin".into()) } else { Ok(()) }
    }
}

fn open_dialog(owner: HWND, folder: bool, kinds: Option<(&str, &str)>) -> Option<PathBuf> {
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::*;
    use windows::core::{HSTRING, PCWSTR, w};
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL).ok()?;
        d.SetOptions(d.GetOptions().ok()? | FOS_FORCEFILESYSTEM | if folder { FOS_PICKFOLDERS } else { FOS_FILEMUSTEXIST }).ok()?;
        if let Some((name, spec)) = kinds {
            let (name, spec) = (HSTRING::from(name), HSTRING::from(spec));
            let all = [COMDLG_FILTERSPEC { pszName: PCWSTR(name.as_ptr()), pszSpec: PCWSTR(spec.as_ptr()) }, COMDLG_FILTERSPEC { pszName: w!("Everything"), pszSpec: w!("*.*") }];
            d.SetFileTypes(&all).ok()?;
        }
        d.Show(Some(owner)).ok()?;
        let s = d.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let p = s.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(s.0 as _));
        p
    }
}

/// The window with everything needed to draw in it.
struct Shell {
    window: Arc<Window>,
    gpu: Rc<Gpu>,
    chain: IDXGISwapChain1,
    /// Puts a see-through window on the screen.
    glass: Option<(IDCompositionDevice, IDCompositionTarget, IDCompositionVisual)>,
    back: Option<Target>,
    painter: paint::Painter,
    input: egui_winit::State,
    app: App,
    painted: Option<Palette>,
    /// The change to another look, while it lasts.
    burst: Option<burst::Burst>,
}

struct Main {
    ctx: Context,
    proxy: EventLoopProxy<Wake>,
    page: Page,
    shell: Option<Shell>,
    failed: Option<String>,
    #[cfg(feature = "drive")]
    drive: Option<drive::Drive>,
}

fn hwnd(w: &Window) -> HWND {
    match w.window_handle().map(|h| h.as_raw()) {
        Ok(RawWindowHandle::Win32(h)) => HWND(h.hwnd.get() as _),
        _ => HWND::default(),
    }
}

impl Main {
    fn open(&self, el: &ActiveEventLoop) -> Result<Shell> {
        let wake = self.proxy.clone();
        let mut link = Link::open(move || _ = wake.send_event(Wake::Look))?;
        let t = Instant::now();
        while link.state.settings.is_none() && t.elapsed() < Duration::from_secs(5) {
            engine::window::pump();
            link.listen();
            std::thread::sleep(Duration::from_millis(2));
        }
        let set = link.state.settings.clone().ok_or("the player does not answer")?;
        let b = &set.browser;
        let mut a = Window::default_attributes()
            .with_title("SLAB")
            .with_visible(false)
            .with_min_inner_size(winit::dpi::LogicalSize::new(980.0, 620.0))
            .with_inner_size(winit::dpi::LogicalSize::new(1360.0, 860.0))
            .with_class_name(UI_CLASS)
            .with_window_icon(winit::window::Icon::from_resource(1, None).ok())
            .with_taskbar_icon(winit::window::Icon::from_resource(1, Some(winit::dpi::PhysicalSize::new(48, 48))).ok())
            .with_maximized(b.maximized);
        let [x, y, w, h] = b.window;
        let visible = |s: &crate::screens::Screen| x + w - 100 > s.rect[0] && x + 100 < s.rect[0] + s.rect[2] && y >= s.rect[1] && y + 60 < s.rect[1] + s.rect[3];
        if w > 0 && h > 0 && link.state.screens.iter().any(visible) {
            a = a.with_position(winit::dpi::PhysicalPosition::new(x, y)).with_inner_size(winit::dpi::PhysicalSize::new(w, h));
        }
        let here = if self.page.small() { pointer_screen(&link.state.screens) } else { 0 };
        let glass = self.page == Page::Search;
        if self.page.small() {
            let ([w, h], class) = if glass { (search::SIZE, SEARCH_CLASS) } else { (switcher::SIZE, SWITCH_CLASS) };
            a = a.with_no_redirection_bitmap(glass).with_class_name(class).with_decorations(false).with_resizable(false).with_maximized(false).with_skip_taskbar(true).with_window_level(WindowLevel::AlwaysOnTop);
            a = a.with_min_inner_size(winit::dpi::LogicalSize::new(400.0, 300.0)).with_inner_size(winit::dpi::LogicalSize::new(w, h));
            if let Some([x, y, sw, sh]) = link.state.screens.get(here).map(|s| s.rect) {
                let at = |m: &winit::monitor::MonitorHandle| (m.position().x, m.position().y) == (x, y);
                let scale = el.available_monitors().find(at).map_or(1.0, |m| m.scale_factor()) as f32;
                let (w, h) = ((w * scale).min(sw as f32 * 0.9) as i32, (h * scale).min(sh as f32 * 0.9) as i32);
                a = a.with_position(winit::dpi::PhysicalPosition::new(x + (sw - w) / 2, y + if glass { (sh / 5).min(sh - h) } else { (sh - h) / 2 })).with_inner_size(winit::dpi::PhysicalSize::new(w, h));
            }
        }
        #[cfg(feature = "drive")]
        if let Some(d) = &self.drive {
            a = d.window(a);
        }
        let window = Arc::new(el.create_window(a).map_err(|e| e.to_string())?);
        let handle = hwnd(&window);
        let gpu = Gpu::new()?;
        let size = window.inner_size();
        let e = |e: windows::core::Error| format!("window: {}", e.message());
        let (chain, over) = unsafe {
            let adapter = gpu.dev.cast::<IDXGIDevice1>().and_then(|d| d.GetAdapter()).map_err(e)?;
            let factory: IDXGIFactory2 = adapter.GetParent().map_err(e)?;
            let d = DXGI_SWAP_CHAIN_DESC1 {
                Width: size.width.max(1),
                Height: size.height.max(1),
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT | DXGI_USAGE_SHADER_INPUT,
                BufferCount: 2,
                Scaling: if glass { DXGI_SCALING_STRETCH } else { DXGI_SCALING_NONE },
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                AlphaMode: if glass { DXGI_ALPHA_MODE_PREMULTIPLIED } else { DXGI_ALPHA_MODE_IGNORE },
                ..Default::default()
            };
            let (c, over) = if glass {
                let c = factory.CreateSwapChainForComposition(&gpu.dev, &d, None).map_err(e)?;
                let show = || {
                    let comp: IDCompositionDevice = DCompositionCreateDevice(&gpu.dev.cast::<IDXGIDevice>()?)?;
                    let (target, visual) = (comp.CreateTargetForHwnd(handle, true)?, comp.CreateVisual()?);
                    visual.SetContent(&c)?;
                    target.SetRoot(&visual)?;
                    comp.Commit()?;
                    windows::core::Result::Ok((comp, target, visual))
                };
                let over = show().map_err(e)?;
                (c, Some(over))
            } else {
                (factory.CreateSwapChainForHwnd(&gpu.dev, handle, &d, None, None).map_err(e)?, None)
            };
            let _ = factory.MakeWindowAssociation(handle, DXGI_MWA_NO_ALT_ENTER);
            if let Ok(d) = gpu.dev.cast::<IDXGIDevice1>() {
                let _ = d.SetMaximumFrameLatency(1);
            }
            (c, over)
        };
        let shaders = settings::cache().join("shaders");
        let _ = std::fs::create_dir_all(&shaders);
        let painter = paint::Painter::new(&gpu, &engine::shader::Cache { dir: Some(shaders) })?;
        let mut input = egui_winit::State::new(self.ctx.clone(), ViewportId::ROOT, el, Some(window.scale_factor() as f32), window.theme(), Some(16384));
        input.init_accesskit(el, &window, self.proxy.clone());
        let mut app = App::new(&self.ctx, gpu.clone(), link, handle, self.page);
        app.screen = here;
        if let Some(s) = app.shown() {
            app.pick = Some(s.folder.clone()).filter(|f| !f.is_empty());
        }
        app.system_dark = window.theme() != Some(winit::window::Theme::Light);
        if glass {
            // Windows would draw a line and a shadow around the see-through part.
            attribute(handle, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND.0 as u32);
            attribute(handle, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE);
        }
        Ok(Shell { window, gpu, chain, glass: over, back: None, painter, input, app, painted: None, burst: None })
    }
}

impl Shell {
    fn resize(&mut self, w: u32, h: u32) {
        (self.back, self.burst) = (None, None);
        self.gpu.unbind_textures();
        unsafe {
            self.gpu.ctx.OMSetRenderTargets(None, None);
            self.gpu.forget();
            if let Err(e) = self.chain.ResizeBuffers(0, w, h, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0)) {
                crate::log(&format!("interface: {}", e.message()));
            }
        }
    }

    /// Draws one picture. Returns how long until the next one is due.
    fn draw(&mut self, el: &ActiveEventLoop, mut raw: RawInput) -> Result<Duration> {
        let ctx = self.app.ctx.clone();
        let app = &mut self.app;
        if self.burst.is_some() {
            // Nobody can see yet what they would click.
            raw.events.retain(|e| !matches!(e, Event::PointerButton { pressed: true, .. } | Event::Key { pressed: true, .. } | Event::Text(_) | Event::MouseWheel { .. }));
        }
        let (worn, making) = (app.worn(), app.trying().is_some());
        let out = ctx.run_ui(raw, |ui| app.frame(ui));
        #[cfg(feature = "drive")]
        out.platform_output.accesskit_update.iter().for_each(drive::see);
        self.input.handle_platform_output_with_event_loop(&self.window, el, out.platform_output);
        let mut drawn = out.shapes;
        if look() == Look::Terminal && self.glass.is_none() {
            look::scanlines(&mut drawn, ctx.content_rect());
        }
        let shapes = ctx.tessellate(drawn, out.pixels_per_point);
        if self.back.is_none() {
            let t: ID3D11Texture2D = unsafe { self.chain.GetBuffer(0) }.map_err(|e| e.to_string())?;
            self.back = Some(self.gpu.wrap_target(t, false)?);
        }
        let back = self.back.as_ref().ok_or("interface")?;
        if let Some(srv) = app.editor.seen.take() {
            self.painter.put(editor::VIEW, srv);
        }
        let p = pal();
        let step = self.burst.as_mut().and_then(|b| b.at(ctx.time()));
        if step.is_none() {
            self.burst = None;
        }
        let onto = self.burst.as_ref().map_or(back, |b| &b.after);
        let c = if self.glass.is_some() { [0.0; 4] } else { p.paper.to_array().map(|v| v as f32 / 255.0) };
        unsafe { self.gpu.ctx.ClearRenderTargetView(&onto.rtv, &c) };
        self.painter.draw(onto, &shapes, out.textures_delta, out.pixels_per_point)?;
        if let (Some(b), Some(t)) = (&self.burst, step) {
            b.draw(&self.gpu, &self.painter.blend, back, t, out.pixels_per_point, p.paper, p.accent);
        } else if app.worn() != worn && !making && motion() && app.set.general.look_burst && self.glass.is_none() {
            // This picture still has the old look.
            let click = ctx.input(|i| i.pointer.latest_pos()).unwrap_or(ctx.content_rect().center());
            let cache = engine::shader::Cache { dir: Some(settings::cache().join("shaders")) };
            match burst::Burst::new(&self.gpu, &cache, back, p.paper, p.accent, click, app.set.general.look_seconds) {
                Ok(b) => self.burst = Some(b),
                Err(e) => crate::log(&format!("interface: {e}")),
            }
        }
        // The title bar changes when the rest does.
        if self.painted != Some(p) && !step.is_some_and(burst::Burst::old) {
            self.painted = Some(p);
            if self.glass.is_none() {
                title_bar(hwnd(&self.window));
            }
        }
        if self.burst.is_some() {
            return Ok(Duration::ZERO);
        }
        Ok(out.viewport_output.get(&ViewportId::ROOT).map_or(Duration::MAX, |v| v.repaint_delay))
    }

    fn present(&self) -> Result<()> {
        let r = unsafe { self.chain.Present(1, DXGI_PRESENT(0)) };
        if r == DXGI_ERROR_DEVICE_REMOVED || r == DXGI_ERROR_DEVICE_RESET { Err("the graphics driver restarted".into()) } else { Ok(()) }
    }

    /// Remembers where the window was.
    fn leave(&mut self) {
        self.app.save_work();
        let small = self.app.page.small();
        let b = &mut self.app.set.browser;
        if !small {
            b.maximized = self.window.is_maximized();
        }
        if !small && !b.maximized && !self.window.is_minimized().unwrap_or(false) {
            let (p, s) = (self.window.outer_position().unwrap_or_default(), self.window.inner_size());
            b.window = [p.x, p.y, s.width as i32, s.height as i32];
        }
        let v = |s: &Settings| serde_json::to_value(s).unwrap_or_default();
        if let Some(d) = settings::difference(&v(&self.app.told), &v(&self.app.set)) {
            let _ = self.app.link.ask(&Ask::Change(d));
        }
    }
}

/// The screen the mouse is on, by its place in the list.
fn pointer_screen(all: &[crate::screens::Screen]) -> usize {
    let mut p = POINT::default();
    let _ = unsafe { GetCursorPos(&mut p) };
    all.iter().position(|s| (s.rect[0]..s.rect[0] + s.rect[2]).contains(&p.x) && (s.rect[1]..s.rect[1] + s.rect[3]).contains(&p.y)).unwrap_or(0)
}

/// Whether another window hides all of this one.
/// shortcut: only sees a single window that hides everything, add up several when they often do it together
fn covered(own: HWND) -> bool {
    unsafe {
        let place = |h| {
            let mut r = RECT::default();
            DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, (&raw mut r).cast(), size_of::<RECT>() as u32).ok().map(|_| r)
        };
        let Some(r) = place(own).filter(|_| GetForegroundWindow() != own) else { return false };
        // Any of these can be see-through.
        let ghost = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP;
        let hides = |h: HWND| {
            let mut cloaked = 0u32;
            IsWindowVisible(h).as_bool()
                && !IsIconic(h).as_bool()
                && GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 & ghost.0 == 0
                && place(h).is_some_and(|o| o.left <= r.left && o.top <= r.top && o.right >= r.right && o.bottom >= r.bottom)
                && DwmGetWindowAttribute(h, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4).is_ok()
                && cloaked == 0
        };
        // The order of windows can change on the way, which must not go on forever.
        std::iter::successors(GetWindow(own, GW_HWNDPREV).ok(), |h| GetWindow(*h, GW_HWNDPREV).ok()).take(1000).any(hides)
    }
}

fn attribute(h: HWND, what: DWMWINDOWATTRIBUTE, v: u32) {
    let _ = unsafe { DwmSetWindowAttribute(h, what, (&raw const v).cast(), 4) };
}

/// The title bar gets the colours of the rest, and the window the corners of the style.
fn title_bar(h: HWND) {
    let p = pal();
    let rgb = |c: Color32| u32::from_le_bytes([c.r(), c.g(), c.b(), 0]);
    let corners = if soft() { DWMWCP_ROUND } else { DWMWCP_DONOTROUND };
    attribute(h, DWMWA_WINDOW_CORNER_PREFERENCE, corners.0 as u32);
    attribute(h, DWMWA_CAPTION_COLOR, rgb(look::solid()));
    attribute(h, DWMWA_TEXT_COLOR, rgb(p.ink));
    attribute(h, DWMWA_BORDER_COLOR, rgb(look::edge().color));
    attribute(h, DWMWA_USE_IMMERSIVE_DARK_MODE, is_dark(p.paper) as u32);
}

impl ApplicationHandler<Wake> for Main {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.shell.is_some() {
            return;
        }
        match self.open(el) {
            Ok(mut s) => {
                // The first picture is drawn before anything is visible, so there is no white flash.
                let raw = s.input.take_egui_input(&s.window);
                let _ = s.draw(el, raw).and_then(|_| s.present());
                #[cfg(feature = "drive")]
                let quiet = self.drive.is_some();
                #[cfg(not(feature = "drive"))]
                let quiet = false;
                s.window.set_visible(true);
                if !quiet {
                    s.window.focus_window();
                }
                s.window.request_redraw();
                self.shell = Some(s);
            }
            Err(e) => {
                self.failed = Some(e);
                el.exit();
            }
        }
    }

    fn new_events(&mut self, el: &ActiveEventLoop, cause: StartCause) {
        if let (StartCause::ResumeTimeReached { .. }, Some(s)) = (cause, &self.shell) {
            // A minimised window is never asked to draw, and a time that has passed would keep waking us.
            el.set_control_flow(ControlFlow::Wait);
            s.window.request_redraw();
        }
    }

    fn user_event(&mut self, _: &ActiveEventLoop, e: Wake) {
        let Some(s) = &mut self.shell else { return };
        if let Wake::Access(e) = e {
            match e.window_event {
                accesskit_winit::WindowEvent::InitialTreeRequested => self.ctx.enable_accesskit(),
                accesskit_winit::WindowEvent::ActionRequested(r) => s.input.on_accesskit_action_request(r),
                accesskit_winit::WindowEvent::AccessibilityDeactivated => self.ctx.disable_accesskit(),
            }
        }
        s.window.request_redraw();
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, e: WindowEvent) {
        let Some(s) = &mut self.shell else { return };
        // Drawing is itself an event that egui answers with "draw again", which would never end.
        if s.input.on_window_event(&s.window, &e).repaint && !matches!(e, WindowEvent::RedrawRequested) {
            s.window.request_redraw();
        }
        match e {
            // It folds up first.
            WindowEvent::CloseRequested | WindowEvent::Focused(false) if s.app.page == Page::Search => {
                s.app.search.leave(self.ctx.time());
                s.window.request_redraw();
            }
            WindowEvent::CloseRequested => {
                s.leave();
                el.exit();
            }
            // Clicking anywhere else puts it away.
            WindowEvent::Focused(false) if s.app.page == Page::Switch => {
                s.leave();
                el.exit();
            }
            WindowEvent::Resized(size) if size.width > 0 && size.height > 0 => s.resize(size.width, size.height),
            WindowEvent::ThemeChanged(t) => s.app.system_dark = t == winit::window::Theme::Dark,
            WindowEvent::RedrawRequested => {
                let size = s.window.inner_size();
                if size.width == 0 || size.height == 0 || s.window.is_minimized().unwrap_or(false) {
                    el.set_control_flow(ControlFlow::Wait);
                    return;
                }
                if covered(hwnd(&s.window)) {
                    // Nobody says when it can be seen again, so it looks now and then.
                    el.set_control_flow(ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(250)));
                    return;
                }
                #[allow(unused_mut)]
                let mut raw = s.input.take_egui_input(&s.window);
                #[cfg(feature = "drive")]
                if let Some(d) = &mut self.drive {
                    if !d.step(&mut raw) {
                        return el.exit();
                    }
                }
                let done = s.draw(el, raw).and_then(|wait| {
                    #[cfg(feature = "drive")]
                    if let (Some(d), Some(b)) = (&mut self.drive, &s.back) {
                        d.drawn(&s.gpu, b, &self.ctx);
                        s.window.request_redraw();
                    }
                    s.present().map(|_| wait)
                });
                if s.app.switcher.close {
                    s.leave();
                    return el.exit();
                }
                match done {
                    Ok(Duration::ZERO) => s.window.request_redraw(),
                    Ok(wait) => el.set_control_flow(Instant::now().checked_add(wait).map_or(ControlFlow::Wait, ControlFlow::WaitUntil)),
                    Err(e) => {
                        // shortcut: starts over after the graphics driver restarted, keep the window when that turns out to happen often
                        crate::log(&format!("interface: {e}"));
                        s.leave();
                        if s.gpu.lost() {
                            crate::spawn(&[]);
                        }
                        el.exit();
                    }
                }
            }
            _ => {}
        }
    }
}

pub fn run(page: Page) -> Result<()> {
    let el = EventLoop::<Wake>::with_user_event().build().map_err(|e| e.to_string())?;
    el.set_control_flow(ControlFlow::Wait);
    let ctx = Context::default();
    fonts::set(&ctx, look::Look::Slab);
    ctx.add_font_provider(Arc::new(fonts::find));
    let proxy = el.create_proxy();
    let wake = proxy.clone();
    ctx.set_request_repaint_callback(move |i| {
        if i.delay.is_zero() {
            let _ = wake.send_event(Wake::Look);
        }
    });
    let mut m = Main {
        ctx,
        proxy,
        page,
        shell: None,
        failed: None,
        #[cfg(feature = "drive")]
        drive: drive::Drive::new(),
    };
    el.run_app(&mut m).map_err(|e| e.to_string())?;
    m.failed.map_or(Ok(()), Err)
}
