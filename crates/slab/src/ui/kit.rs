//! The look of the interface: colours, movement, icons and every control.
use super::look::*;
use super::smooth;
use egui::emath::GuiRounding;
use egui::text::{LayoutJob, TextWrapping};
use egui::*;
use std::cell::Cell;
use std::ops::RangeInclusive;
use std::sync::Arc;

// ---- colours ----

#[derive(Clone, Copy, PartialEq)]
pub struct Palette {
    pub paper: Color32,
    pub surface: Color32,
    pub ink: Color32,
    pub soft: Color32,
    pub accent: Color32,
    /// Accent for small text, which needs more contrast.
    pub deep: Color32,
    /// Text and icons on the accent.
    pub on: Color32,
    /// Only for the Rail and Cover styles: buttons and fields, what is chosen, and the panels on the right.
    pub key: Color32,
    pub tint: Color32,
    pub side: Color32,
}

pub const fn hex(c: u32) -> Color32 {
    Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

pub const DARK: Palette = Palette { paper: hex(0x161616), surface: hex(0x1E1E1E), ink: hex(0xF1EEE8), soft: hex(0xA09C96), accent: hex(0xE5383B), deep: hex(0xFF6466), on: Color32::WHITE, key: hex(0x1E1E1E), tint: hex(0x1E1E1E), side: hex(0x161616) };
pub const LIGHT: Palette = Palette { paper: hex(0xF4F1EA), surface: hex(0xFBF9F4), ink: hex(0x141414), soft: hex(0x5E5A52), accent: hex(0xD7263D), deep: hex(0xA81C2F), on: Color32::WHITE, key: hex(0xFBF9F4), tint: hex(0xFBF9F4), side: hex(0xF4F1EA) };

thread_local! {
    static NOW: Cell<(Palette, bool)> = const { Cell::new((DARK, true)) };
    static LOOK: Cell<Look> = const { Cell::new(Look::Slab) };
}

pub fn look() -> Look {
    LOOK.get()
}

/// The styles with round corners, smooth icons and flat buttons.
pub fn soft() -> bool {
    matches!(look(), Look::Rail | Look::Cover)
}

/// Whether anything may move.
pub fn motion() -> bool {
    NOW.get().1
}

pub fn pal() -> Palette {
    NOW.get().0
}

pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let f = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t.clamp(0.0, 1.0)).round() as u8;
    Color32::from_rgba_premultiplied(f(a.r(), b.r()), f(a.g(), b.g()), f(a.b(), b.b()), f(a.a(), b.a()))
}

fn light(c: Color32) -> f32 {
    let f = |v: u8| {
        let v = v as f32 / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * f(c.r()) + 0.7152 * f(c.g()) + 0.0722 * f(c.b())
}

/// How well two colours can be told apart, from 1 to 21. Small text needs 4.5.
pub fn contrast(a: Color32, b: Color32) -> f32 {
    let (a, b) = (light(a), light(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// White can be read better on it than black.
pub fn is_dark(c: Color32) -> bool {
    contrast(c, Color32::WHITE) > contrast(c, Color32::BLACK)
}

/// Sets colours and measures for this frame. `motion` off makes everything jump to its end.
pub fn dress(ctx: &Context, to: Palette, motion: bool, style: Look) {
    let other = LOOK.replace(style) != style;
    if other {
        super::fonts::set(ctx, style);
    }
    let now = NOW.replace((NOW.get().0, motion)).0;
    let id = Id::unique("theme");
    let (mut from, last) = ctx.data(|d| d.get_temp::<(Palette, Palette)>(id)).unwrap_or((to, to));
    if last != to {
        // While a colour is dragged the window keeps up with the pointer.
        from = if ctx.input(|i| i.pointer.any_down()) { to } else { now };
        kick(ctx, id.with("t"), 0.0, 1.0, 0.3);
    }
    ctx.data_mut(|d| d.insert_temp(id, (from, to)));
    let t = follow(ctx, id.with("t"), 1.0, 0.3, EASE);
    let t = if motion { t } else { 1.0 };
    let f = |g: fn(&Palette) -> Color32| mix(g(&from), g(&to), t);
    let p = Palette { paper: f(|p| p.paper), surface: f(|p| p.surface), ink: f(|p| p.ink), soft: f(|p| p.soft), accent: f(|p| p.accent), deep: f(|p| p.deep), on: f(|p| p.on), key: f(|p| p.key), tint: f(|p| p.tint), side: f(|p| p.side) };
    let first = NOW.replace((p, motion)).0 != p || other || ctx.cumulative_pass_nr() < 2;
    if !first {
        return;
    }
    let mut s = Style { visuals: if is_dark(p.paper) { Visuals::dark() } else { Visuals::light() }, ..Default::default() };
    let v = &mut s.visuals;
    v.override_text_color = Some(p.ink);
    (v.panel_fill, v.window_fill, v.extreme_bg_color, v.faint_bg_color) = (p.paper, p.paper, p.surface, p.surface);
    v.window_stroke = Stroke::new(2.0, p.ink);
    (v.window_corner_radius, v.menu_corner_radius) = (CornerRadius::ZERO, CornerRadius::ZERO);
    (v.window_shadow, v.popup_shadow) = (Shadow::NONE, Shadow::NONE);
    v.selection.bg_fill = p.accent.gamma_multiply(0.45);
    v.selection.stroke = Stroke::new(2.0, p.accent);
    v.text_cursor.stroke = Stroke::new(2.0, p.accent);
    for (w, fill) in [(&mut v.widgets.noninteractive, p.paper), (&mut v.widgets.inactive, p.ink), (&mut v.widgets.hovered, p.accent), (&mut v.widgets.active, p.accent), (&mut v.widgets.open, p.ink)] {
        w.corner_radius = CornerRadius::ZERO;
        w.expansion = 0.0;
        (w.bg_fill, w.weak_bg_fill) = (fill, Color32::TRANSPARENT);
        w.bg_stroke = Stroke::NONE;
        w.fg_stroke = Stroke::new(1.0, p.ink);
    }
    if style != Look::Slab {
        v.window_stroke = edge();
        v.selection.stroke.width = 1.0;
    }
    if soft() {
        let round = CornerRadius::same(ROUND as u8);
        (v.window_corner_radius, v.menu_corner_radius) = (round, round);
        (v.window_fill, v.extreme_bg_color) = (raised(), Color32::TRANSPARENT);
        (v.window_shadow, v.popup_shadow) = (shadow(16.0), shadow(16.0));
        s.spacing.menu_margin = MENU.into();
        for (w, t) in [(&mut v.widgets.inactive, 0.22), (&mut v.widgets.hovered, 0.38), (&mut v.widgets.active, 0.5)] {
            (w.corner_radius, w.bg_fill) = (CornerRadius::same(4), veil(t));
        }
    }
    s.spacing.item_spacing = vec2(8.0, 8.0);
    s.spacing.interact_size = vec2(20.0, 20.0);
    s.spacing.scroll = style::ScrollStyle { bar_width: 8.0, bar_inner_margin: 6.0, bar_outer_margin: 2.0, floating: false, foreground_color: false, ..style::ScrollStyle::solid() };
    if soft() {
        s.spacing.scroll.bar_width = 6.0;
    }
    s.animation_time = if motion { 0.15 } else { 0.0 };
    s.interaction.selectable_labels = false;
    s.interaction.tooltip_delay = 0.4;
    for (_, f) in s.text_styles.iter_mut() {
        *f = font(13.0);
    }
    ctx.all_styles_mut(|o| *o = s.clone());
}

// ---- movement ----

/// A CSS cubic-bezier curve.
#[derive(Clone, Copy)]
pub struct Curve(f32, f32, f32, f32);
pub const LIFT: Curve = Curve(0.2, 0.8, 0.2, 1.0);
pub const SLIDE: Curve = Curve(0.65, 0.0, 0.15, 1.0);
pub const RISE: Curve = Curve(0.22, 0.7, 0.2, 1.0);
pub const SPRING: Curve = Curve(0.34, 1.56, 0.64, 1.0);
pub const EASE: Curve = Curve(0.0, 0.0, 0.58, 1.0);
/// Goes a little too far and comes back.
pub const SOFT: Curve = Curve(0.3, 1.3, 0.5, 1.0);

impl Curve {
    pub fn at(self, x: f32) -> f32 {
        if x <= 0.0 || x >= 1.0 {
            return x.clamp(0.0, 1.0);
        }
        let b = |a: f32, c: f32, t: f32| 3.0 * a * t * (1.0 - t) * (1.0 - t) + 3.0 * c * t * t * (1.0 - t) + t * t * t;
        let (mut low, mut high) = (0.0, 1.0);
        for _ in 0..14 {
            let mid = (low + high) / 2.0;
            if b(self.0, self.2, mid) < x { low = mid } else { high = mid }
        }
        b(self.1, self.3, (low + high) / 2.0)
    }
}

#[derive(Clone, Copy)]
struct Move {
    from: f32,
    to: f32,
    start: f64,
    secs: f32,
}

fn progress(ctx: &Context, m: Move, curve: Curve) -> f32 {
    let x = if m.secs <= 0.0 { 1.0 } else { ((ctx.time() - m.start) as f32 / m.secs).clamp(0.0, 1.0) };
    if x < 1.0 {
        ctx.request_repaint();
    }
    let k = match look() {
        Look::Slab => curve.at(x),
        // Goes past its end only a little.
        Look::Rail | Look::Cover => Curve(curve.0, curve.1.min(1.12), curve.2, curve.3).at(x),
        // In a few jumps, as something made of characters would.
        Look::Terminal => curve.at((x * 5.0).floor() / 5.0),
    };
    m.from + (m.to - m.from) * k
}

/// A value that moves to `to` along a curve whenever `to` changes.
pub fn follow(ctx: &Context, id: Id, to: f32, secs: f32, curve: Curve) -> f32 {
    follow_late(ctx, id, to, secs, 0.0, curve)
}

/// Like `follow`, but sets off some seconds later.
pub fn follow_late(ctx: &Context, id: Id, to: f32, secs: f32, late: f32, curve: Curve) -> f32 {
    let now = ctx.time();
    let mut m = ctx.data(|d| d.get_temp::<Move>(id)).unwrap_or(Move { from: to, to, start: now, secs: 0.0 });
    if m.to != to {
        let from = progress(ctx, m, curve);
        m = if NOW.get().1 { Move { from, to, start: now + late as f64, secs } } else { Move { from: to, to, start: now, secs: 0.0 } };
        ctx.data_mut(|d| d.insert_temp(id, m));
    } else if m.secs == 0.0 {
        ctx.data_mut(|d| d.insert_temp(id, m));
    }
    progress(ctx, m, curve)
}

/// Goes to `from` at once and back to where it was.
pub fn kick(ctx: &Context, id: Id, from: f32, to: f32, secs: f32) {
    if NOW.get().1 {
        let m = Move { from, to, start: ctx.time(), secs };
        ctx.data_mut(|d| d.insert_temp(id, m));
    }
}

/// From 0 to 1 after a moment that is known. At its end right away when nothing should move.
pub fn since(ctx: &Context, start: f64, late: f32, secs: f32, curve: Curve) -> f32 {
    progress(ctx, Move { from: 0.0, to: 1.0, start: start + late as f64, secs: if NOW.get().1 { secs } else { 0.0 } }, curve)
}

/// From 0 to 1 after something appeared. Starts over when it was away for a moment.
pub fn appear(ctx: &Context, id: Id, late: f32, secs: f32, curve: Curve) -> f32 {
    if !NOW.get().1 {
        return 1.0;
    }
    let (now, pass) = (ctx.time(), ctx.cumulative_pass_nr());
    let start = ctx.data_mut(|d| {
        let s = d.get_temp_mut_or(id, (now, pass));
        if pass > s.1 + 1 {
            s.0 = now;
        }
        s.1 = pass;
        s.0
    });
    progress(ctx, Move { from: 0.0, to: 1.0, start: start + late as f64, secs }, curve)
}

/// How far below its place something starts out.
pub fn rise() -> f32 {
    match look() {
        Look::Slab => 16.0,
        Look::Rail | Look::Cover => 8.0,
        Look::Terminal => 0.0,
    }
}

/// Content that rises a little into its place, as on the website.
pub fn rising<R>(ui: &mut Ui, id: Id, late: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    let t = appear(ui.ctx(), id, late, 0.45, RISE);
    let shift = emath::TSTransform::from_translation(vec2(0.0, rise() * (1.0 - t)));
    ui.with_visual_transform(shift, |ui| {
        ui.multiply_opacity(t);
        add(ui)
    })
    .inner
}

// ---- text ----

pub fn font(size: f32) -> FontId {
    FontId::proportional(size)
}

pub fn medium(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("medium".into()))
}

/// Capitals in the style of the website. Ends with … after `rows` lines.
pub fn caps(p: &Painter, text: &str, font: FontId, color: Color32, width: f32, rows: usize) -> Arc<Galley> {
    plain(p, &cased(text), font, color, width, rows)
}

/// How the style writes a name.
pub fn cased(text: &str) -> String {
    match look() {
        Look::Slab => text.to_uppercase(),
        Look::Rail | Look::Cover => text.to_owned(),
        Look::Terminal => text.to_lowercase(),
    }
}

pub fn plain(p: &Painter, text: &str, font: FontId, color: Color32, width: f32, rows: usize) -> Arc<Galley> {
    let format = TextFormat { extra_letter_spacing: if soft() { 0.0 } else { font.size * 0.04 }, line_height: Some(font.size * 1.4), font_id: font, color, ..Default::default() };
    let mut job = LayoutJob::single_section(text.to_owned(), format);
    job.wrap = TextWrapping { max_width: width, max_rows: rows, break_anywhere: rows == 1, overflow_character: Some('…') };
    p.layout_job(job)
}

/// Words written in capitals are only loud in the Slab style.
pub fn recased(text: &str, look: Look) -> std::borrow::Cow<'_, str> {
    let shouted = text.chars().any(char::is_uppercase) && !text.chars().any(char::is_lowercase);
    match look {
        Look::Rail | Look::Cover if shouted => {
            let mut c = text.chars();
            c.next().map(|first| first.to_string() + &c.as_str().to_lowercase().replace("steam", "Steam")).unwrap_or_default().into()
        }
        Look::Terminal => text.to_lowercase().into(),
        _ => text.into(),
    }
}

/// A line or paragraph of text.
pub fn text(ui: &mut Ui, text: &str, size: f32, color: Color32) -> Response {
    let calm = recased(text, look());
    let g = plain(ui.painter(), &calm, font(size), color, ui.available_width(), usize::MAX);
    let (rect, r) = ui.allocate_exact_size(g.size(), Sense::hover());
    r.widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
    ui.painter().galley(rect.min, g, color);
    r
}

pub fn label(ui: &mut Ui, s: &str) -> Response {
    text(ui, &cased(s), 11.5, pal().soft)
}

/// A heading with a line that fills the rest of the row.
pub fn heading(ui: &mut Ui, s: &str) {
    let size = if soft() { 16.0 } else { 13.0 };
    let g = caps(ui.painter(), s, medium(size), pal().ink, ui.available_width(), 1);
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
    r.widget_info(|| WidgetInfo::labeled(Role::Label, true, s));
    let x = rect.min.x + g.size().x + 10.0;
    ui.painter().galley(pos2(rect.min.x, rect.center().y - g.size().y / 2.0), g, pal().ink);
    if x < rect.max.x && !soft() {
        ui.painter().hline(x..=rect.max.x, rect.center().y, edge());
    }
}

// ---- icons, nine by nine ----

pub type Icon = &'static str;
pub const PLAY: Icon = ".........|..#......|..###....|..#####..|..######.|..#####..|..###....|..#......|.........";
pub const PAUSE: Icon = ".........|.##...##.|.##...##.|.##...##.|.##...##.|.##...##.|.##...##.|.##...##.|.........";
pub const STOP: Icon = ".........|.#######.|.#######.|.#######.|.#######.|.#######.|.#######.|.#######.|.........";
pub const NEXT: Icon = ".........|.#.....#.|.###...#.|.#####.#.|.#######.|.#####.#.|.###...#.|.#.....#.|.........";
pub const PREVIOUS: Icon = ".........|.#.....#.|.#...###.|.#.#####.|.#######.|.#.#####.|.#...###.|.#.....#.|.........";
pub const SOUND: Icon = "....#....|...##..#.|####.#..#|####.#..#|####.#..#|####.#..#|...##..#.|....#....|.........";
pub const MUTE: Icon = "....#....|...##....|####.#.#.|####..#..|####..#..|####.#.#.|...##....|....#....|.........";
pub const STAR: Icon = "....#....|....#....|...###...|#########|.#######.|..#####..|..#####..|.##...##.|.#.....#.";
pub const STAR_OFF: Icon = "....#....|....#....|...#.#...|####.####|.#.....#.|..#...#..|..#.#.#..|.##...##.|.#.....#.";
pub const FOLDER: Icon = ".........|.###.....|.#..####.|.#.....#.|.#######.|.#.....#.|.#.....#.|.#######.|.........";
pub const TRASH: Icon = "...###...|#########|#########|.........|.#######.|.#.#.#.#.|.#.#.#.#.|.#.#.#.#.|.#######.";
pub const PLUS: Icon = ".........|...###...|...###...|.#######.|.#######.|.#######.|...###...|...###...|.........";
pub const CLOSE: Icon = ".........|.##...##.|.###.###.|..#####..|...###...|..#####..|.###.###.|.##...##.|.........";
pub const CHECK: Icon = "........#|.......##|......###|#....###.|##..###..|######...|.####....|..##.....|.........";
pub const SEARCH: Icon = "..####...|.##..##..|##....##.|##....##.|.##..##..|..#####..|.....###.|......###|.......##";
pub const DOWN: Icon = ".........|.........|.##...##.|.###.###.|..#####..|...###...|....#....|.........|.........";
pub const UP: Icon = ".........|.........|....#....|...###...|..#####..|.###.###.|.##...##.|.........|.........";
pub const LINK: Icon = "....#####|......###|.###.####|.#...##.#|.#..##..#|.#.##....|.#.....#.|.#.....#.|.#######.";
pub const UNDO: Icon = "...#.....|..##.....|.######..|..##...#.|...#....#|........#|.......#.|..#####..|.........";
pub const REDO: Icon = ".....#...|.....##..|..######.|.#...##..|#....#...|#........|.#.......|..#####..|.........";
pub const PICTURE: Icon = "#########|#.......#|#.##....#|#.##..#.#|#....####|#.#.#####|#########|#########|.........";
pub const PENCIL: Icon = "......##.|.....####|....#####|...#####.|..#####..|.#####...|.####....|.##......|.........";
pub const SCREEN: Icon = ".........|#########|#.......#|#.......#|#.......#|#########|....#....|..#####..|.........";
pub const REFRESH: Icon = "..#####.#|.##...###|##...####|##.......|.........|.......##|####...##|###...##.|#.#####..";
pub const KEYS: Icon = ".........|#########|#.#.#.#.#|#.......#|#.#.#.#.#|#.......#|#..###..#|#########|.........";
pub const LIST: Icon = ".........|##.######|##.######|.........|##.######|##.######|.........|##.######|##.######";
pub const EYE: Icon = ".........|..#####..|.#.....#.|#...#...#|#..###..#|#...#...#|.#.....#.|..#####..|.........";
pub const EYE_OFF: Icon = "#........|.#.####..|.##....#.|#..#....#|#...#...#|#....#..#|.#....##.|..####.#.|........#";
pub const WINDOW: Icon = ".........|#########|#########|#.......#|#.......#|#.......#|#.......#|#########|.........";
pub const CLOCK: Icon = "..#####..|.#..#..#.|#...#...#|#...#...#|#...###.#|#.......#|#.......#|.#.....#.|..#####..";
pub const ENTER: Icon = ".......##|.......##|.......##|..#....##|.##....##|#########|#########|.##......|..#......";
pub const MOON: Icon = "...####..|..####...|.####....|.####....|.####....|.#####..#|..#######|...#####.|.........";
pub const SUN: Icon = "....#....|.#.....#.|...###...|..#####..|#.#####.#|..#####..|...###...|.#.....#.|....#....";
pub const GLOBE: Icon = "..#####..|.#..#..#.|#..#.#..#|#..#.#..#|#########|#..#.#..#|#..#.#..#|.#..#..#.|..#####..";
pub const GEAR: Icon = "...###...|.#.###.#.|..#####..|###...###|###...###|###...###|..#####..|.#.###.#.|...###...";

/// All of them, for the tests.
#[cfg(test)]
pub const ICONS: [Icon; 35] = [
    PLAY, PAUSE, STOP, NEXT, PREVIOUS, SOUND, MUTE, STAR, STAR_OFF, FOLDER, TRASH, PLUS, CLOSE, CHECK, SEARCH, DOWN, UP, LINK, PENCIL, SCREEN, REFRESH, UNDO, REDO, PICTURE, KEYS, LIST, EYE,
    EYE_OFF, WINDOW, CLOCK, ENTER, MOON, SUN, GLOBE, GEAR,
];

/// Smooth icons can be a little larger, their lines are thinner than blocks.
fn smooth_size(size: f32) -> f32 {
    (size * 1.15).max(size + 3.5)
}

/// Where the top left cell of an icon is, and how large a cell is.
fn raster(p: &Painter, center: Pos2, size: f32) -> (Pos2, f32) {
    let px = p.pixels_per_point();
    let cell = (size / 9.0 * px).round().max(1.0) / px;
    (((center - Vec2::splat(cell * 4.5)) * px).round() / px, cell)
}

/// Draws an icon with whole pixels only, so it stays sharp.
pub fn icon(p: &Painter, center: Pos2, size: f32, what: Icon, color: Color32) {
    if soft() {
        return smooth::draw(p, center, smooth_size(size), what, color, false, 0.0);
    }
    pixels(p, center, size, |_| what, color);
}

/// Every row can come from another icon.
fn pixels(p: &Painter, center: Pos2, size: f32, what: impl Fn(usize) -> Icon, color: Color32) {
    let (at, cell) = raster(p, center, size);
    // Plain rectangles would get soft edges, which swallow something this small.
    let mut m = Mesh::default();
    for (y, row) in (0..9).filter_map(|y| Some((y, what(y).split('|').nth(y)?))) {
        for (x, _) in row.bytes().enumerate().filter(|(_, b)| *b == b'#') {
            m.add_colored_rect(Rect::from_min_size(at + vec2(x as f32, y as f32) * cell, Vec2::splat(cell)), color);
        }
    }
    p.add(m);
}

// ---- pixels that fly from one icon to another, as in the theme switch of the website ----

/// Where a pixel is, in cells, and how large.
type Dot = (Vec2, f32);
pub const EMPTY: Icon = "";
/// When the scattered pixels turn towards the new icon.
const TURN: f32 = 0.17;
const LEG: f32 = 0.2;
const FLIGHT: f32 = TURN + 6.0 * 0.012 + LEG;

/// The set cells by their angle around the middle, so each pixel has a short way to its place in another icon.
fn cells(what: Icon) -> Vec<Vec2> {
    let mut all: Vec<Vec2> = what.split('|').zip(0u8..).flat_map(|(row, y)| row.bytes().zip(0u8..).filter(|(b, _)| *b == b'#').map(move |(_, x)| vec2(x.into(), y.into()))).collect();
    all.sort_by(|a, b| (a.y - 4.0).atan2(a.x - 4.0).total_cmp(&(b.y - 4.0).atan2(b.x - 4.0)));
    all
}

/// The pixels `t` seconds after `old` began to turn into `new`. They start at `from`, scatter, and gather again.
fn flight(from: &[Dot], old: Icon, new: Icon, t: f32) -> Vec<Dot> {
    let (a, b) = (cells(old), cells(new));
    // Pixels an icon has no place for wait on its last one. An empty icon has none, so there they stay scattered.
    let home = |own: &[Vec2], other: &[Vec2], i: usize| own.get(i).or(own.last()).or(other.get(i)).or(other.last()).copied().unwrap_or(Vec2::splat(4.0));
    let leg = |from: Dot, to: Dot, t: f32| {
        let k = LIFT.at(t / LEG);
        (lerp(from.0..=to.0, k), lerp(from.1..=to.1, k))
    };
    (0..from.len().max(a.len()).max(b.len()))
        .map(|i| {
            let late = (i % 7) as f32 * 0.012;
            let away = home(&a, &b, i) + vec2((i * 37 % 13) as f32 - 6.0, (i * 53 % 13) as f32 - 6.0);
            let start = from.get(i).copied().unwrap_or((if a.is_empty() { away } else { home(&a, &b, i) }, 0.0));
            let out = leg(start, (away, if i < a.len() || a.is_empty() { 0.6 } else { 0.0 }), t.min(TURN) - late);
            let to = (if b.is_empty() { away } else { home(&b, &a, i) }, (i < b.len()) as u8 as f32);
            leg(out, to, t - TURN - late)
        })
        .collect()
}

/// What was drawn before, what is drawn now, since when, and the last pass.
type Swap = (Icon, Icon, f64, u64);

/// Changes one icon into another the way of the styles without flying pixels: the round styles let the old one shrink and fade
/// while the new one grows, Terminal writes the new one over it row by row.
fn swap(p: &Painter, id: Id, center: Pos2, size: f32, what: Icon, color: Color32, again: bool) {
    let (now, pass) = (p.ctx().time(), p.ctx().cumulative_pass_nr());
    let (old, _, start, _) = p.ctx().data_mut(|d| {
        let m: &mut Swap = d.get_temp_mut_or(id.with("swap"), (what, what, f64::NEG_INFINITY, pass));
        if pass > m.3 + 1 {
            *m = (what, what, f64::NEG_INFINITY, pass);
        } else if m.1 != what || again {
            *m = (m.1, what, now, pass);
        }
        m.3 = pass;
        *m
    });
    if look() == Look::Terminal {
        let t = since(p.ctx(), start, 0.0, 0.2, Curve(0.0, 0.0, 1.0, 1.0));
        return pixels(p, center, size, |y| if (y as f32) < t * 9.0 || t >= 1.0 { what } else { old }, color);
    }
    let size = smooth_size(size);
    if old == what {
        // Only what goes around shows that it was pressed.
        let turn = if what == REFRESH { since(p.ctx(), start, 0.0, 0.7, SLIDE) } else { 1.0 };
        return smooth::draw(p, center, size, what, color, turn < 1.0, if turn < 1.0 { turn } else { 0.0 });
    }
    let (out, into) = (since(p.ctx(), start, 0.0, 0.14, EASE), since(p.ctx(), start, 0.06, 0.26, SPRING));
    if out < 1.0 {
        smooth::draw(p, center, size * (1.0 - 0.4 * out), old, color.gamma_multiply(1.0 - out), true, 0.0);
    }
    smooth::draw(p, center, size * (0.6 + 0.4 * into), what, color.gamma_multiply(into.min(1.0)), into != 1.0, 0.0);
}

#[derive(Clone)]
struct Morph {
    from: Vec<Dot>,
    old: Icon,
    new: Icon,
    start: f64,
    pass: u64,
}

/// Draws an icon whose pixels scatter and gather into the new one when `what` changes, or into the same one on `again`.
/// Has to be called in every pass, with `EMPTY` while there is nothing: what was away for a moment does not fly.
pub fn morph(p: &Painter, id: Id, center: Pos2, size: f32, what: Icon, color: Color32, again: bool) {
    if look() != Look::Slab {
        return swap(p, id, center, size, what, color, again);
    }
    let (now, pass) = (p.ctx().time(), p.ctx().cumulative_pass_nr());
    let dots = p.ctx().data_mut(|d| {
        let rest = Morph { from: Vec::new(), old: what, new: what, start: f64::NEG_INFINITY, pass };
        let m = d.get_temp_mut_or(id, rest.clone());
        if !NOW.get().1 || pass > m.pass + 1 {
            *m = rest;
        } else if m.new != what || again {
            *m = Morph { from: flight(&m.from, m.old, m.new, (now - m.start) as f32), old: m.new, new: what, start: now, pass };
        }
        m.pass = pass;
        let t = (now - m.start) as f32;
        (t < FLIGHT).then(|| flight(&m.from, m.old, m.new, t))
    });
    let Some(dots) = dots else { return icon(p, center, size, what, color) };
    p.ctx().request_repaint();
    let (at, cell) = raster(p, center, size);
    let one = 1.0 / p.pixels_per_point();
    let mut m = Mesh::default();
    for (pos, scale) in dots.into_iter().filter(|d| d.1 > 0.02) {
        // Anything smaller than a pixel of the screen could fall between two and vanish, so it gets fainter instead.
        let side = cell * scale;
        let color = color.gamma_multiply((side / one).min(1.0));
        m.add_colored_rect(Rect::from_center_size(at + (pos + Vec2::splat(0.5)) * cell, Vec2::splat(side.max(one))), color);
    }
    p.add(m);
}

// ---- controls ----

/// A mark around the control the keyboard is on.
pub fn ring(ui: &Ui, rect: Rect, r: &Response) {
    ring_round(ui, rect, bend(rect), r);
}

fn ring_round(ui: &Ui, rect: Rect, round: f32, r: &Response) {
    if !r.has_focus() || r.focused_via().is_none() {
        return;
    }
    match look() {
        Look::Slab => _ = ui.painter().rect_stroke(rect.expand(5.0), 0.0, Stroke::new(2.0, pal().accent), StrokeKind::Inside),
        Look::Rail | Look::Cover => {
            let t = appear(ui.ctx(), r.id.with("ring"), 0.0, 0.2, LIFT);
            halo(ui.painter(), rect, round, 1.0, t);
        }
        Look::Terminal => brackets(ui.painter(), rect.expand(4.0), appear(ui.ctx(), r.id.with("ring"), 0.0, 0.12, EASE), pal().ink),
    }
}

/// A line in the accent colour that runs around something at a distance. It comes from further away.
pub fn halo(p: &Painter, rect: Rect, round: f32, gap: f32, t: f32) {
    if t > 0.0 {
        let far = gap + 2.5 + 4.0 * (1.0 - t);
        let r = rect.expand(far);
        let r = if t < 1.0 { r } else { r.round_to_pixels(p.pixels_per_point()) };
        gliding(p, r, round + far, Color32::TRANSPARENT, Stroke::new(2.5, pal().accent.gamma_multiply(t.min(1.0))));
    }
}

/// How far the pointer is over something, and how far it is pressed, both from 0 to 1.
pub fn touch(ui: &Ui, r: &Response) -> (f32, f32) {
    let ctx = ui.ctx();
    let over = r.enabled() && (r.hovered() || r.has_focus());
    let up = follow(ctx, r.id.with("up"), over as u8 as f32, 0.25, LIFT);
    let down = r.is_pointer_button_down_on() && r.enabled();
    if r.clicked() {
        kick(ctx, r.id.with("down"), 1.0, 0.0, 0.22);
    }
    (up, follow(ctx, r.id.with("down"), down as u8 as f32, if down { 0.06 } else { 0.15 }, EASE))
}

/// Rises under the pointer and drops into its shadow when pressed. Returns where to draw it, and how far it is up.
/// Only in the Slab style; elsewhere it stays where it is.
pub fn lift(ui: &Ui, rect: Rect, r: &Response, height: f32) -> (Rect, f32) {
    let (up, pressed) = touch(ui, r);
    if look() != Look::Slab {
        return (rect, up);
    }
    let high = height * up * (1.0 - pressed);
    if high > 0.05 {
        ui.painter().rect_filled(rect, 0.0, pal().accent);
    }
    (Rect::from_center_size(rect.center() - Vec2::splat(high), rect.size() * (1.0 - 0.03 * pressed)), up)
}

/// Where a picture is drawn that can be chosen. In the round styles it gives way a little while it is pressed.
pub fn grow(ui: &Ui, rect: Rect, r: &Response) -> (Rect, f32) {
    grown(ui, rect, touch(ui, r))
}

pub fn grown(ui: &Ui, rect: Rect, (up, pressed): (f32, f32)) -> (Rect, f32) {
    let rest = rect.round_to_pixels(ui.pixels_per_point());
    (Rect::from_center_size(rest.center(), rest.size() * (1.0 - 0.03 * pressed)), up)
}

/// The line around a picture. `up` is for the pointer, `on` for being chosen.
pub fn rim(p: &Painter, face: Rect, up: f32, on: f32) {
    let c = pal();
    match look() {
        Look::Slab => _ = p.rect_stroke(face, 0.0, Stroke::new(2.0 + 2.0 * on, mix(c.ink, c.accent, up.max(on))), StrokeKind::Inside),
        // Inside of it, so that the picture has an end on a background of its colour.
        Look::Rail | Look::Cover => {
            gliding(p, face, corner(face), Color32::TRANSPARENT, Stroke::new(1.0, c.ink.gamma_multiply(0.1)));
            halo(p, face, corner(face), 2.0, on);
        }
        Look::Terminal => {
            p.rect_stroke(face, 0.0, Stroke::new(1.0, mix(veil(0.45), c.accent, up.max(on))), StrokeKind::Inside);
            brackets(p, face.expand(4.0), on, c.accent);
        }
    }
}

/// The mark in the corner of what was picked.
pub fn picked_mark(p: &Painter, id: Id, face: Rect, on: bool) {
    let c = pal();
    let k = follow(p.ctx(), id.with("mark"), on as u8 as f32, 0.2, LIFT);
    let spot = Rect::from_center_size(face.right_top() + vec2(-18.0, 18.0), Vec2::splat(24.0 * k));
    if k > 0.0 {
        gliding(p, spot, capsule(spot), c.accent, Stroke::NONE);
    }
    morph(&p.with_clip_rect(spot.intersect(p.clip_rect())), id.with("check"), spot.center(), if soft() { 10.0 } else { 13.0 }, if on { CHECK } else { EMPTY }, c.on, false);
}

/// Text that is dark on light in the part of `lit`, as a terminal marks things.
pub fn inverse(p: &Painter, at: Pos2, g: Arc<Galley>, lit: Rect, word: Color32) {
    let c = pal();
    p.galley(at, g.clone(), word);
    if lit.is_positive() {
        p.rect_filled(lit, 0.0, c.accent);
        p.with_clip_rect(lit.intersect(p.clip_rect())).galley(at, g, c.on);
    }
}

/// The left part of something.
pub fn part(r: Rect, share: f32) -> Rect {
    Rect::from_min_size(r.min, vec2(r.width() * share, r.height()))
}

pub struct Push<'a> {
    text: &'a str,
    icon: Option<Icon>,
    strong: bool,
    wide: bool,
    small: bool,
    on: bool,
    morph: Option<Id>,
}

impl<'a> Push<'a> {
    pub fn new(text: &'a str) -> Self {
        Self { text, icon: None, strong: false, wide: false, small: false, on: false, morph: None }
    }
    /// A square button with only an icon. `name` is for tooltips and screen readers.
    pub fn icon(what: Icon) -> Self {
        Self { icon: Some(what), ..Self::new("") }
    }
    pub fn with(self, what: Icon) -> Self {
        Self { icon: Some(what), ..self }
    }
    /// The main thing to do.
    pub fn strong(self) -> Self {
        Self { strong: true, ..self }
    }
    pub fn wide(self) -> Self {
        Self { wide: true, ..self }
    }
    pub fn small(self) -> Self {
        Self { small: true, ..self }
    }
    /// Stays filled, for things that are switched on.
    pub fn on(self, on: bool) -> Self {
        Self { on, ..self }
    }
    /// The icon stands for a state, and its pixels fly when that changes. `salt` says whose state it is, because
    /// another page or wallpaper can have its button in the same place.
    pub fn morph(self, salt: impl std::hash::Hash + std::fmt::Debug) -> Self {
        Self { morph: Some(Id::unique(salt)), ..self }
    }
    pub fn named(self, ui: &mut Ui, name: &str) -> Response {
        let r = ui.add(self);
        r.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
        r.on_hover_ui(|ui| _ = text(ui, name, 12.0, pal().ink))
    }
}

impl Widget for Push<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        let (size, pad, high) = if self.small { (11.5, 10.0, 28.0) } else { (13.0, 15.0, 36.0) };
        let pic = if self.small { 9.0 } else { 14.0 };
        let gap = if self.icon.is_some() && !self.text.is_empty() { 8.0 } else { 0.0 };
        let room = ui.available_width() - pad * 2.0 - gap - if self.icon.is_some() { pic } else { 0.0 };
        let bracketed = (look() == Look::Terminal && !self.text.is_empty()).then(|| format!("[{}]", self.text));
        let g = caps(ui.painter(), bracketed.as_deref().unwrap_or(self.text), medium(size), Color32::PLACEHOLDER, room.max(10.0), 1);
        let inner = g.size().x + gap + if self.icon.is_some() { pic } else { 0.0 };
        let wide = if self.text.is_empty() { high } else if self.wide { ui.available_width() } else { inner + pad * 2.0 };
        let (rect, r) = ui.allocate_exact_size(vec2(wide, high), Sense::click());
        r.widget_info(|| WidgetInfo::labeled(Role::Button, ui.is_enabled(), self.text));
        if ui.is_rect_visible(rect.expand(6.0)) {
            let p = pal();
            let full = follow(ui.ctx(), r.id.with("on"), (self.strong || self.on) as u8 as f32, 0.2, EASE);
            // Other icons scatter and come back when they are clicked.
            let (id, again) = self.icon.map_or((r.id, false), |i| self.morph.map_or((r.id.with(i), r.clicked()), |salt| (r.id.with(salt), false)));
            let inside = |paint: &Painter, center: Pos2, word: Color32| {
                let mut x = center.x - inner / 2.0;
                if let Some(i) = self.icon {
                    morph(paint, id, pos2(x + pic / 2.0, center.y), pic, i, word, again);
                    x += pic + gap;
                }
                paint.galley(pos2(x, center.y - g.size().y / 2.0), g.clone(), word);
            };
            if soft() {
                let (up, pressed) = touch(ui, &r);
                let face = rect.translate(vec2(0.0, pressed)).round_to_pixels(ui.pixels_per_point());
                let word = if ui.is_enabled() && self.strong {
                    // The one thing on a page that is filled with the accent.
                    slip(ui.painter(), face, mix(p.accent, if is_dark(p.on) { Color32::WHITE } else { Color32::BLACK }, 0.12 * up), Stroke::NONE);
                    p.on
                } else if ui.is_enabled() {
                    key(ui.painter(), face, full, up);
                    mix(p.ink, p.deep, full)
                } else {
                    slip(ui.painter(), face, wash(0.03), edge());
                    mix(p.soft, p.paper, 0.45)
                };
                inside(ui.painter(), face.center(), word);
                ring(ui, rect, &r);
                return r.on_hover_cursor(CursorIcon::PointingHand);
            }
            if look() == Look::Terminal {
                // The pointer turns light into dark, from the left, and dark into light.
                let (up, pressed) = touch(ui, &r);
                let lit = if full > 0.5 { 1.0 - up } else { up };
                let line = if ui.is_enabled() { mix(veil(0.45), p.ink, up.max(full)) } else { veil(0.25) };
                ui.painter().rect(rect, 0.0, p.paper, Stroke::new(1.0, line), StrokeKind::Inside);
                let word = if ui.is_enabled() { p.ink } else { veil(0.4) };
                let on = part(rect, if pressed > 0.5 { 1.0 - lit } else { lit });
                inside(&ui.painter().with_clip_rect(Rect::from_min_max(pos2(on.max.x, rect.min.y), rect.max).intersect(ui.clip_rect())), rect.center(), word);
                ui.painter().rect_filled(on, 0.0, p.accent);
                inside(&ui.painter().with_clip_rect(on.intersect(ui.clip_rect())), rect.center(), p.on);
                ring(ui, rect, &r);
                return r.on_hover_cursor(CursorIcon::PointingHand);
            }
            let (face, up) = lift(ui, rect, &r, 3.0);
            let back = mix(mix(p.paper, p.ink, full), p.surface, up * full);
            let (mut line, mut word) = (mix(p.ink, p.accent, up), mix(mix(p.ink, p.paper, full), p.deep, up));
            if !ui.is_enabled() {
                (line, word) = (p.soft, p.soft);
            }
            ui.painter().rect(face, 0.0, if ui.is_enabled() { back } else { p.paper }, Stroke::new(2.0, line), StrokeKind::Inside);
            inside(ui.painter(), face.center(), word);
            ring(ui, rect, &r);
        }
        r.on_hover_cursor(CursorIcon::PointingHand)
    }
}

/// How far something is. Without a share a block runs through it.
pub fn bar(ui: &mut Ui, share: Option<f32>, words: &str) {
    let p = pal();
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::hover());
    r.widget_info(|| WidgetInfo::labeled(Role::ProgressIndicator, true, words));
    if look() != Look::Slab {
        let line = Rect::from_min_max(pos2(rect.min.x, rect.max.y - if soft() { 8.0 } else { 14.0 }), pos2(rect.max.x, rect.max.y - 2.0));
        let g = caps(ui.painter(), words, medium(12.0), p.ink, rect.width(), 1);
        ui.painter().galley(rect.min, g, p.ink);
        let (from, to) = match share {
            Some(s) => (0.0, follow(ui.ctx(), r.id.with("share"), s.clamp(0.0, 1.0), 0.3, EASE)),
            None => {
                ui.ctx().request_repaint();
                let t = (ui.ctx().time() as f32 / 1.6).fract() * 1.3;
                ((t - 0.3).max(0.0), t.min(1.0))
            }
        };
        if look() == Look::Terminal {
            return meter(ui.painter(), line, from..=to, p.accent);
        }
        let lit = Rect::from_x_y_ranges(line.min.x + line.width() * from..=line.min.x + line.width() * to, line.y_range());
        pill(ui.painter(), line, wash(0.12), Stroke::NONE);
        return gliding(ui.painter(), lit, capsule(lit), p.accent, Stroke::NONE);
    }
    let inner = rect.shrink(2.0);
    let full = match share {
        Some(s) => Rect::from_min_size(inner.min, vec2(inner.width() * follow(ui.ctx(), r.id.with("share"), s.clamp(0.0, 1.0), 0.3, EASE), inner.height())),
        None => {
            ui.ctx().request_repaint();
            let t = (ui.ctx().time() as f32 / 1.4).fract() * 2.0;
            let x = SLIDE.at(if t > 1.0 { 2.0 - t } else { t }) * (inner.width() - 40.0);
            Rect::from_min_size(inner.min + vec2(x, 0.0), vec2(40.0, inner.height()))
        }
    };
    ui.painter().rect_filled(rect, 0.0, p.surface);
    ui.painter().rect_filled(full, 0.0, p.accent);
    ui.painter().rect_stroke(rect, 0.0, Stroke::new(2.0, p.ink), StrokeKind::Inside);
    let g = caps(ui.painter(), words, medium(12.0), Color32::PLACEHOLDER, rect.width() - 20.0, 1);
    let at = rect.center() - g.size() / 2.0;
    ui.painter().galley(at, g.clone(), p.ink);
    ui.painter().with_clip_rect(full.intersect(ui.clip_rect())).galley(at, g, p.on);
}

/// The two kinds of small labels in the other styles. `h` is for the pointer, `t` for being on, `full` what fills it then.
fn small(ui: &Ui, rect: Rect, g: &Arc<Galley>, pad: f32, (h, pressed): (f32, f32), t: f32, full: Color32) -> bool {
    let (p, at) = (pal(), rect.min + vec2(pad, 4.0));
    match look() {
        Look::Slab => return false,
        Look::Rail | Look::Cover => {
            let down = vec2(0.0, pressed);
            key(ui.painter(), rect.translate(down).round_to_pixels(ui.pixels_per_point()), t, h);
            ui.painter().galley(at + down, g.clone(), mix(p.ink, p.deep, t));
        }
        Look::Terminal => {
            ui.painter().rect_stroke(rect, 0.0, Stroke::new(1.0, mix(veil(0.2), veil(0.6), t.max(h))), StrokeKind::Inside);
            let on = if full == p.accent { (t - h).abs() } else { h };
            inverse(ui.painter(), at, g.clone(), part(rect, on), mix(veil(0.5), p.ink, t));
        }
    }
    true
}

/// A small label that can be switched on.
pub fn chip(ui: &mut Ui, s: &str, on: bool) -> Response {
    let g = caps(ui.painter(), s, font(11.0), Color32::PLACEHOLDER, 200.0, 1);
    let pad = if soft() { 10.0 } else { 7.0 };
    let (rect, r) = ui.allocate_exact_size(g.size() + vec2(pad * 2.0, 8.0), Sense::click());
    r.widget_info(|| WidgetInfo::selected(Role::CheckBox, ui.is_enabled(), on, s));
    let p = pal();
    let t = follow(ui.ctx(), r.id.with("on"), on as u8 as f32, 0.2, EASE);
    let h = follow(ui.ctx(), r.id.with("over"), r.hovered() as u8 as f32, 0.15, EASE);
    if small(ui, rect, &g, pad, (h, touch(ui, &r).1), t, p.accent) {
        ring(ui, rect, &r);
        return r.on_hover_cursor(CursorIcon::PointingHand);
    }
    ui.painter().rect(rect, 0.0, mix(p.paper, p.ink, t), Stroke::new(1.0, mix(mix(p.soft, p.ink, t), p.accent, h)), StrokeKind::Inside);
    ui.painter().galley(rect.min + vec2(7.0, 4.0), g, mix(mix(p.ink, p.paper, t), p.deep, h * (1.0 - t)));
    ring(ui, rect.shrink(2.0), &r);
    r.on_hover_cursor(CursorIcon::PointingHand)
}

/// Something that is shown or left out. A line goes through what is left out.
pub fn filter(ui: &mut Ui, s: &str, on: bool) -> Response {
    let g = caps(ui.painter(), s, font(11.0), Color32::PLACEHOLDER, 200.0, 1);
    let pad = if soft() { 10.0 } else { 7.0 };
    let (rect, r) = ui.allocate_exact_size(g.size() + vec2(pad * 2.0, 8.0), Sense::click());
    r.widget_info(|| WidgetInfo::selected(Role::CheckBox, ui.is_enabled(), on, s));
    let p = pal();
    let t = follow(ui.ctx(), r.id.with("on"), on as u8 as f32, 0.25, LIFT);
    let h = follow(ui.ctx(), r.id.with("over"), r.hovered() as u8 as f32, 0.15, EASE);
    let quiet = mix(p.soft, p.paper, 0.35);
    if soft() {
        // Most of these are on, so being on is the quiet state here.
        slip(ui.painter(), rect, mix(p.key.gamma_multiply(t), p.ink, 0.06 * h), edge());
        ui.painter().galley(rect.min + vec2(pad, 4.0), g, mix(p.soft, p.ink, t));
        if t < 1.0 {
            let x = rect.min.x + 6.0;
            ui.painter().hline(x..=x + (rect.width() - 12.0) * (1.0 - t), rect.center().y, Stroke::new(1.0, p.soft));
        }
        ring(ui, rect, &r);
        return r.on_hover_cursor(CursorIcon::PointingHand);
    }
    if small(ui, rect, &g, pad, (h, touch(ui, &r).1), t, wash(0.14)) {
        if t < 1.0 && look() == Look::Terminal {
            ui.painter().hline(rect.min.x + 4.0..=rect.min.x + 4.0 + (rect.width() - 8.0) * (1.0 - t), rect.center().y, Stroke::new(1.0, veil(0.5)));
        }
        ring(ui, rect, &r);
        return r.on_hover_cursor(CursorIcon::PointingHand);
    }
    ui.painter().rect(rect, 0.0, mix(p.paper, p.surface, t), Stroke::new(1.0, mix(mix(quiet, p.ink, t), p.accent, h)), StrokeKind::Inside);
    ui.painter().galley(rect.min + vec2(7.0, 4.0), g, mix(mix(quiet, p.ink, t), p.deep, h));
    if t < 1.0 {
        let x = rect.min.x + 3.0;
        ui.painter().hline(x..=x + (rect.width() - 6.0) * (1.0 - t), rect.center().y, Stroke::new(2.0, mix(quiet, p.accent, h)));
    }
    ring(ui, rect.shrink(2.0), &r);
    r.on_hover_cursor(CursorIcon::PointingHand)
}

/// The part of a control that is moved, in the round styles.
fn knob() -> Color32 {
    if is_dark(pal().paper) { veil(0.26) } else { Color32::WHITE }
}

/// A round knob in a round track. It gets longer while it is held.
fn round_switch(ui: &Ui, rect: Rect, r: &Response, on: bool, full: Color32, face: Color32) -> Rect {
    let c = ui.ctx();
    let at = follow(c, r.id.with("a"), on as u8 as f32, 0.32, SPRING);
    let fill = follow(c, r.id.with("fill"), on as u8 as f32, 0.25, EASE);
    let held = follow(c, r.id.with("held"), r.is_pointer_button_down_on() as u8 as f32, 0.15, EASE);
    let h = follow(c, r.id.with("over"), r.hovered() as u8 as f32, 0.15, EASE);
    pill(ui.painter(), rect, mix(wash(0.2 + 0.05 * h), full, fill), Stroke::NONE);
    let inner = rect.shrink(2.0);
    let long = inner.height() + 5.0 * held;
    let spot = Rect::from_min_size(inner.min + vec2((inner.width() - long) * at, 0.0), vec2(long, inner.height()));
    ui.painter().add(faint().as_shape(spot, capsule(spot)));
    gliding(ui.painter(), spot, capsule(spot), face, Stroke::NONE);
    ring_round(ui, rect, capsule(rect), r);
    spot
}

/// Choices side by side; a filled block slides to the chosen one and turns the words over as it passes.
pub fn segments<T: PartialEq + Clone>(ui: &mut Ui, salt: &str, value: &mut T, options: &[(T, &str)], size: f32) -> bool {
    let id = ui.make_persistent_id(salt);
    let p = pal();
    let words: Vec<_> = options.iter().map(|(_, s)| caps(ui.painter(), s, medium(size), Color32::PLACEHOLDER, 400.0, 1)).collect();
    let (pad, side) = if soft() { (size, 3.0) } else { (size * 1.1, 2.0) };
    let high = size * 2.5;
    let total: f32 = words.iter().map(|w| w.size().x + pad * 2.0).sum::<f32>();
    let (rect, _) = ui.allocate_exact_size(vec2(total + side * 2.0, high + 4.0), Sense::hover());
    let (mut x, mut changed, mut cells) = (rect.min.x + side, false, Vec::new());
    for (i, ((v, s), w)) in options.iter().zip(&words).enumerate() {
        let cell = Rect::from_min_size(pos2(x, rect.min.y + 2.0), vec2(w.size().x + pad * 2.0, high));
        let r = ui.interact(cell, id.with(i), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        r.widget_info(|| WidgetInfo::selected(Role::RadioButton, ui.is_enabled(), value == v, *s));
        if r.clicked() && value != v {
            *value = v.clone();
            changed = true;
        }
        x = cell.max.x;
        cells.push((cell, r));
    }
    let at = options.iter().position(|(v, _)| v == value);
    let (left, right) = at.map_or((rect.min.x, rect.min.x), |i| (cells[i].0.min.x, cells[i].0.max.x));
    let origin = rect.min.x;
    let left = origin + follow(ui.ctx(), id.with("left"), left - origin, 0.35, SLIDE);
    let right = origin + follow(ui.ctx(), id.with("right"), right - origin, 0.35, SLIDE);
    let thumb = Rect::from_min_max(pos2(left, rect.min.y + 2.0), pos2(right, rect.max.y - 2.0));
    if soft() {
        // A light block that glides to what is chosen, in a box around all of them.
        slip(ui.painter(), rect, if look() == Look::Cover { p.key } else { p.surface }, edge());
        if thumb.width() > 1.0 {
            gliding(ui.painter(), thumb.shrink2(vec2(0.0, 1.0)), bend(rect) - 3.0, p.tint, Stroke::NONE);
        }
        for (i, ((cell, r), w)) in cells.iter().zip(&words).enumerate() {
            let on = follow(ui.ctx(), r.id.with("on"), (at == Some(i)) as u8 as f32, 0.2, EASE);
            ui.painter().galley(cell.center() - w.size() / 2.0, w.clone(), mix(mix(p.soft, p.ink, touch(ui, r).0), p.deep, on));
            ring(ui, cell.shrink(3.0), r);
        }
        return changed;
    }
    if look() == Look::Terminal {
        ui.painter().rect_stroke(rect, 0.0, edge(), StrokeKind::Inside);
        for (i, ((cell, r), w)) in cells.iter().zip(&words).enumerate() {
            let h = follow(ui.ctx(), r.id.with("over"), r.hovered() as u8 as f32, 0.12, EASE);
            let lit = if at == Some(i) { *cell } else { part(*cell, h) };
            inverse(ui.painter(), cell.center() - w.size() / 2.0, w.clone(), lit, p.ink);
            ring(ui, cell.shrink(3.0), r);
        }
        return changed;
    }
    ui.painter().rect(rect, 0.0, p.paper, Stroke::new(2.0, p.ink), StrokeKind::Inside);
    ui.painter().rect_filled(thumb, 0.0, p.ink);
    let inside = ui.painter().with_clip_rect(thumb.intersect(ui.clip_rect()));
    for ((cell, r), w) in cells.iter().zip(&words) {
        let h = follow(ui.ctx(), r.id.with("over"), r.hovered() as u8 as f32, 0.15, EASE);
        let pos = cell.center() - w.size() / 2.0;
        ui.painter().galley(pos, w.clone(), mix(p.ink, p.deep, h));
        inside.rect_filled(cell.intersect(thumb), 0.0, p.ink);
        inside.galley(pos, w.clone(), p.paper);
        ring(ui, cell.shrink(3.0), r);
    }
    changed
}

/// An on/off switch. The knob stretches on its way because its back edge follows a little later.
pub fn toggle(ui: &mut Ui, on: &mut bool, name: &str) -> Response {
    let (rect, mut r) = ui.allocate_exact_size(vec2(46.0, 24.0), Sense::click());
    if r.clicked() {
        *on = !*on;
        r.mark_changed();
    }
    r.widget_info(|| WidgetInfo::selected(Role::CheckBox, ui.is_enabled(), *on, name));
    let (p, c, to) = (pal(), ui.ctx(), *on as u8 as f32);
    if soft() {
        let track = Rect::from_min_max(rect.max - vec2(42.0, 24.0), rect.max);
        let face = match look() {
            Look::Rail | Look::Cover if *on => p.on,
            Look::Rail | Look::Cover => p.soft,
            _ => Color32::WHITE,
        };
        round_switch(ui, track, &r, *on, p.accent, face);
        return r.on_hover_cursor(CursorIcon::PointingHand);
    }
    if look() == Look::Terminal {
        let h = follow(c, r.id.with("over"), r.hovered() as u8 as f32, 0.12, EASE);
        let g = plain(ui.painter(), if *on { "[x]" } else { "[ ]" }, medium(15.0), Color32::PLACEHOLDER, 60.0, 1);
        let at = pos2(rect.max.x - g.size().x, rect.center().y - g.size().y / 2.0);
        let all = Rect::from_min_size(at, g.size()).expand2(vec2(3.0, 0.0));
        inverse(ui.painter(), at, g, part(all, h), if *on { p.ink } else { veil(0.6) });
        ring(ui, all, &r);
        return r.on_hover_cursor(CursorIcon::PointingHand);
    }
    let first = follow(c, r.id.with("a"), to, 0.4, SPRING);
    let second = follow_late(c, r.id.with("b"), to, 0.4, 0.09, SPRING);
    let fill = follow(c, r.id.with("fill"), to, 0.25, EASE);
    let h = follow(c, r.id.with("over"), r.hovered() as u8 as f32, 0.15, EASE);
    let (low, high) = (first.min(second), first.max(second));
    let inner = rect.shrink(4.0);
    let travel = inner.width() - 16.0;
    let knob = Rect::from_min_max(pos2(inner.min.x + travel * low, inner.min.y), pos2(inner.min.x + travel * high + 16.0, inner.max.y));
    ui.painter().rect(rect, 0.0, mix(p.paper, p.accent, fill), Stroke::new(2.0, mix(p.ink, p.accent, h * (1.0 - fill))), StrokeKind::Inside);
    let there = if contrast(p.ink, p.accent) >= 3.0 { p.ink } else { p.on };
    ui.painter().rect_filled(knob.intersect(rect.shrink(2.0)), 0.0, mix(p.ink, there, fill));
    morph(&ui.painter_at(rect.shrink(2.0)), r.id.with("mark"), knob.center(), 9.0, if *on { CHECK } else { CLOSE }, mix(p.paper, p.accent, fill), false);
    ring(ui, rect, &r);
    r.on_hover_cursor(CursorIcon::PointingHand)
}

/// Dark or light, with pixels that turn from moon to sun.
pub fn theme_switch(ui: &mut Ui, dark: bool) -> Response {
    let (rect, r) = ui.allocate_exact_size(vec2(62.0, 32.0), Sense::click());
    r.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, dark, "Dark colors"));
    let (p, c, to) = (pal(), ui.ctx(), dark as u8 as f32);
    if soft() {
        let track = Rect::from_center_size(rect.center(), vec2(54.0, 30.0));
        let spot = round_switch(ui, track, &r, dark, veil(0.12), knob());
        morph(ui.painter(), r.id.with("face"), spot.center(), 14.0, if dark { MOON } else { SUN }, p.ink, false);
        return r.on_hover_cursor(CursorIcon::PointingHand);
    }
    let first = follow(c, r.id.with("a"), to, 0.45, SPRING);
    let second = follow_late(c, r.id.with("b"), to, 0.45, 0.09, SPRING);
    let h = follow(c, r.id.with("over"), r.hovered() as u8 as f32, 0.15, EASE);
    let inner = rect.shrink(4.0);
    let travel = inner.width() - 24.0;
    let knob = Rect::from_min_max(
        pos2(inner.min.x + travel * first.min(second), inner.min.y),
        pos2(inner.min.x + travel * first.max(second) + 24.0, inner.max.y),
    );
    ui.painter().rect(rect, 0.0, p.surface, Stroke::new(2.0, mix(p.ink, p.accent, h)), StrokeKind::Inside);
    ui.painter().rect_filled(knob.intersect(rect.shrink(2.0)), 0.0, p.ink);
    morph(&ui.painter_at(rect.shrink(2.0)), r.id.with("face"), knob.center(), 18.0, if dark { MOON } else { SUN }, p.paper, false);
    ring(ui, rect, &r);
    r.on_hover_cursor(CursorIcon::PointingHand)
}

/// A line with a square handle, and the number next to it, which can be typed.
pub fn slider(ui: &mut Ui, value: &mut f64, range: RangeInclusive<f64>, step: f64, normal: Option<f64>, name: &str) -> Response {
    let (low, high) = (*range.start(), *range.end());
    let span = (high - low).max(1e-9);
    let digits = if step > 0.0 { (-step.log10()).ceil().clamp(0.0, 4.0) as usize } else { 2 };
    let before = *value;
    let wide = ui.available_width();
    let out = ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        let (rect, r) = ui.allocate_exact_size(vec2((wide - if look() == Look::Slab { 66.0 } else { 62.0 }).max(40.0), 24.0), Sense::click_and_drag());
        let line = rect.shrink2(vec2(6.0, 0.0));
        if let Some(at) = r.interact_pointer_pos().filter(|_| r.is_pointer_button_down_on() || r.clicked()) {
            *value = low + ((at.x - line.min.x) / line.width()).clamp(0.0, 1.0) as f64 * span;
        }
        if r.has_focus() {
            ui.memory_mut(|m| m.set_focus_lock_filter(r.id, EventFilter { horizontal_arrows: true, ..Default::default() }));
            let by = ui.input(|i| i.num_presses(Key::ArrowRight) as f64 - i.num_presses(Key::ArrowLeft) as f64);
            *value += by * if step > 0.0 { step } else { span / 100.0 };
        }
        if step > 0.0 && *value != before {
            *value = low + ((*value - low) / step).round() * step;
        }
        if r.double_clicked() {
            *value = normal.unwrap_or(*value);
        }
        *value = value.clamp(low, high);
        r.widget_info(|| WidgetInfo::slider(ui.is_enabled(), *value, name));
        let (p, c) = (pal(), ui.ctx());
        let held = r.is_pointer_button_down_on() || r.dragged();
        let x = follow(c, r.id.with("x"), ((*value - low) / span) as f32, if r.dragged() { 0.0 } else { 0.18 }, LIFT);
        let h = follow(c, r.id.with("over"), (r.hovered() || held) as u8 as f32, 0.2, LIFT);
        let grip = follow(c, r.id.with("held"), held as u8 as f32, 0.12, EASE);
        let at = pos2(line.min.x + line.width() * x, rect.center().y);
        if soft() {
            let track = Rect::from_center_size(rect.center(), vec2(line.width() + 12.0, 4.0));
            pill(ui.painter(), track, wash(0.18), Stroke::NONE);
            let full = Rect::from_min_max(track.min, pos2(at.x, track.max.y));
            gliding(ui.painter(), full, 2.0, p.accent, Stroke::NONE);
            if let Some(n) = normal.filter(|n| range.contains(n) && (*n - *value).abs() > span * 0.02) {
                ui.painter().circle_filled(pos2(line.min.x + line.width() * ((n - low) / span) as f32, at.y + 9.0), 1.5, veil(0.35));
            }
            let spot = Rect::from_center_size(at, Vec2::splat(15.0 + 1.5 * h + 2.0 * grip));
            ui.painter().add(faint().as_shape(spot, capsule(spot)));
            gliding(ui.painter(), spot, capsule(spot), p.accent, Stroke::new(1.0, Color32::from_black_alpha(20)));
        } else if look() == Look::Terminal {
            let all = Rect::from_center_size(rect.center(), vec2(line.width() + 12.0, 8.0));
            meter(ui.painter(), all, 0.0..=x, mix(veil(0.75), p.accent, h));
            let spot = Rect::from_center_size(at, vec2(5.0, 16.0 + 4.0 * h));
            ui.painter().rect(spot.expand(2.0), 0.0, p.ink, Stroke::new(2.0, p.paper), StrokeKind::Inside);
        } else {
            ui.painter().hline(line.min.x..=line.max.x, at.y, Stroke::new(2.0, p.soft));
            ui.painter().hline(line.min.x..=at.x, at.y, Stroke::new(4.0, mix(p.ink, p.accent, h)));
            if let Some(n) = normal.filter(|n| range.contains(n)) {
                let mark = line.min.x + line.width() * ((n - low) / span) as f32;
                ui.painter().vline(mark, at.y + 6.0..=at.y + 10.0, Stroke::new(1.0, p.soft));
            }
            let knob = Rect::from_center_size(at - Vec2::splat(2.0 * h * (1.0 - grip)), vec2(12.0, 18.0) * (1.0 - 0.1 * grip));
            ui.painter().rect_filled(Rect::from_center_size(at + Vec2::splat(h * (1.0 - grip)), vec2(12.0, 18.0)), 0.0, p.accent.gamma_multiply(h));
            ui.painter().rect(knob, 0.0, mix(p.paper, p.accent, grip), Stroke::new(2.0, mix(p.ink, p.accent, h)), StrokeKind::Inside);
        }
        ring(ui, rect.shrink(4.0), &r);
        let r = r.on_hover_cursor(CursorIcon::PointingHand);
        let number = DragValue::new(value).range(low..=high).speed(span / 300.0).fixed_decimals(digits).update_while_editing(false);
        let under = ui.painter().add(Shape::Noop);
        let n = ui.add_sized(vec2(52.0, 22.0), number);
        n.widget_info(|| WidgetInfo::labeled(Role::SpinButton, true, name));
        let lit = n.hovered() || n.has_focus();
        if soft() {
            ui.painter().set(under, well(n.rect, lit as u8 as f32));
        } else {
            ui.painter().hline(n.rect.x_range(), n.rect.max.y, Stroke::new(1.0, if lit { p.accent } else { p.soft }));
        }
        r | n
    });
    let mut r = out.inner;
    if *value != before {
        r.mark_changed();
    }
    r
}

/// What one types in, in the round styles.
fn well(r: Rect, up: f32) -> Shape {
    let [back, line] = key_colors(pal(), 0.0);
    epaint::RectShape::new(r, bend(r), back, Stroke::new(1.0, mix(line, pal().ink, 0.2 * up)), StrokeKind::Inside).into()
}

/// The box of a control one can press. `up` is for the pointer or the keyboard.
fn control(p: &Painter, face: Rect, up: f32) {
    let c = pal();
    match look() {
        Look::Slab => _ = p.rect(face, 0.0, c.paper, Stroke::new(2.0, mix(c.ink, c.accent, up)), StrokeKind::Inside),
        Look::Rail | Look::Cover => key(p, face.round_to_pixels(p.pixels_per_point()), 0.0, up),
        Look::Terminal => _ = p.rect(face, 0.0, c.paper, Stroke::new(1.0, veil(0.45 + 0.55 * up)), StrokeKind::Inside),
    }
}

/// A list that opens below a button.
pub fn choose<T: PartialEq + Clone>(ui: &mut Ui, salt: &str, value: &mut T, options: &[(T, String)], wide: f32) -> bool {
    let p = pal();
    let id = ui.make_persistent_id(salt);
    let (_, rect) = ui.allocate_space(vec2(wide.min(ui.available_width()), 30.0));
    let r = ui.interact(rect, id, Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
    let now = options.iter().find(|(v, _)| v == value).map_or("?", |(_, s)| s);
    r.widget_info(|| WidgetInfo::labeled(Role::ComboBox, ui.is_enabled(), now));
    let open = Popup::is_id_open(ui.ctx(), Popup::default_response_id(&r));
    let (face, up) = lift(ui, rect, &r, if open { 0.0 } else { 3.0 });
    let up = if open && look() != Look::Slab { 1.0 } else { up };
    let pressed = if soft() { touch(ui, &r).1 } else { 0.0 };
    let face = face.translate(vec2(0.0, pressed));
    control(ui.painter(), face, up);
    let g = caps(ui.painter(), now, font(12.0), p.ink, face.width() - 38.0, 1);
    let left = if soft() { 14.0 } else { 10.0 };
    ui.painter().galley(pos2(face.min.x + left, face.center().y - g.size().y / 2.0), g, p.ink);
    morph(ui.painter(), id.with("open"), pos2(face.max.x - 16.0, face.center().y), 9.0, if open { UP } else { DOWN }, if soft() { p.soft } else { mix(p.ink, p.accent, up) }, false);
    ring(ui, rect, &r);
    let mut changed = false;
    let long = options.len() > 14;
    Popup::from_toggle_button_response(&r).close_behavior(PopupCloseBehavior::CloseOnClickOutside).frame(menu()).gap(if soft() { 6.0 } else { 4.0 }).width(rect.width()).show(|ui| {
        let t = appear(ui.ctx(), id.with("list"), 0.0, 0.2, LIFT);
        ui.multiply_opacity(t);
        ui.spacing_mut().item_spacing.y = 0.0;
        let (find, mut enter) = if long { finder(ui, id) } else { Default::default() };
        ScrollArea::vertical().max_height(330.0).show(ui, |ui| {
            for (i, (v, s)) in options.iter().enumerate().filter(|(_, o)| o.1.to_lowercase().contains(&find)) {
                if row(ui, id.with(i), s, v == value).clicked() || std::mem::take(&mut enter) {
                    *value = v.clone();
                    changed = true;
                    ui.close();
                }
            }
        });
    });
    changed
}

/// A line above a long menu to look for something in it, and whether Enter was pressed to take the first match.
/// Empty again whenever the menu opens.
pub fn finder(ui: &mut Ui, id: Id) -> (String, bool) {
    let key = id.with("find");
    let pass = ui.ctx().cumulative_pass_nr();
    let (mut s, last) = ui.data(|d| d.get_temp::<(String, u64)>(key)).filter(|(_, last)| last + 2 >= pass).unwrap_or_default();
    let r = field(ui, &mut s, "Search", ui.available_width(), Some(SEARCH));
    if last == 0 {
        r.request_focus();
    }
    let find = s.to_lowercase();
    ui.data_mut(|d| d.insert_temp(key, (s, pass)));
    (find, r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)))
}

/// What lies under a line of a list in the round styles, chosen or under the pointer.
pub fn backing(p: &Painter, r: Rect, on: f32, h: f32) {
    slip(p, r, wash(0.07 * h * (1.0 - on)), Stroke::NONE);
    if on > 0.0 {
        let mut p = p.clone();
        p.multiply_opacity(on);
        key(&p, r.round_to_pixels(p.pixels_per_point()), 1.0, h);
    }
}

/// One line of a menu.
pub fn row(ui: &mut Ui, id: Id, s: &str, on: bool) -> Response {
    let p = pal();
    let g = caps(ui.painter(), s, font(12.0), Color32::PLACEHOLDER, (ui.available_width() - 20.0).max(80.0), 1);
    let (_, rect) = ui.allocate_space(vec2(ui.available_width().max(g.size().x + 20.0), 28.0));
    let r = ui.interact(rect, id, Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
    r.widget_info(|| WidgetInfo::selected(Role::Button, ui.is_enabled(), on, s));
    let h = follow(ui.ctx(), id.with("over"), (r.hovered() || r.has_focus()) as u8 as f32, 0.12, EASE);
    if soft() {
        backing(ui.painter(), rect, on as u8 as f32, h);
        let word = if on { p.deep } else { p.ink };
        ui.painter().galley(pos2(rect.min.x + 10.0, rect.center().y - g.size().y / 2.0), g, word);
        return r;
    }
    if look() == Look::Terminal {
        let at = pos2(rect.min.x + 20.0, rect.center().y - g.size().y / 2.0);
        inverse(ui.painter(), at, g, if on { rect } else { part(rect, h) }, p.ink);
        if on || h > 0.0 {
            let sign = plain(ui.painter(), ">", medium(12.0), p.on, 20.0, 1);
            ui.painter().galley(pos2(rect.min.x + 7.0, rect.center().y - sign.size().y / 2.0), sign, p.on);
        }
        return r;
    }
    let back = if on { p.ink } else { mix(p.paper, p.accent, h) };
    ui.painter().rect_filled(rect, 0.0, back);
    let word = if on { p.paper } else { mix(p.ink, p.on, h) };
    ui.painter().galley(pos2(rect.min.x + 10.0 + 4.0 * h, rect.center().y - g.size().y / 2.0), g, word);
    r
}

/// A line to type in.
pub fn field(ui: &mut Ui, value: &mut String, hint: &str, wide: f32, lead: Option<Icon>) -> Response {
    let p = pal();
    let (_, rect) = ui.allocate_space(vec2(wide.min(ui.available_width()), 32.0));
    let left = match (lead.is_some(), look()) {
        (true, _) => 32.0,
        (_, Look::Slab) => 10.0,
        (_, Look::Rail | Look::Cover) => 14.0,
        (_, Look::Terminal) => 24.0,
    };
    // The letters of the other two typefaces sit higher in their line.
    let down = if look() == Look::Slab { 0.0 } else { 1.5 };
    let inner = Rect::from_min_max(rect.min + vec2(left, down), rect.max - vec2(8.0, -down));
    let at = ui.painter().add(Shape::Noop);
    let mut child = ui.new_child(UiBuilder::new().max_rect(inner).layout(Layout::left_to_right(Align::Center)));
    if look() == Look::Terminal {
        // A block, as wide as a letter.
        child.visuals_mut().text_cursor.stroke = Stroke::new(7.0, p.accent.gamma_multiply(0.7));
    }
    let edit = TextEdit::singleline(value).frame(Frame::NONE).font(font(13.0)).desired_width(inner.width()).hint_text(RichText::new(&*recased(hint, look())).color(p.soft));
    let r = child.add(edit);
    r.clone().accessible_name(hint);
    let f = follow(ui.ctx(), r.id.with("focus"), r.has_focus() as u8 as f32, 0.2, LIFT);
    let h = follow(ui.ctx(), r.id.with("over"), r.hovered() as u8 as f32, 0.15, EASE);
    if look() != Look::Slab {
        let paint = ui.painter();
        if soft() {
            let round = bend(rect);
            let glow = Shape::rect_stroke(rect, round, Stroke::new(3.0 * f, p.accent.gamma_multiply(0.35)), StrokeKind::Outside);
            let line = Shape::rect_stroke(rect, round, Stroke::new(1.5, p.accent.gamma_multiply(f)), StrokeKind::Inside);
            paint.set(at, Shape::Vec(vec![glow, well(rect, h), line]));
        } else {
            paint.set(at, Shape::Vec(vec![Shape::rect_stroke(rect, 0.0, Stroke::new(1.0, veil(0.45 + 0.55 * f.max(h))), StrokeKind::Inside)]));
        }
        let quiet = if soft() { mix(p.soft, p.ink, f) } else { veil(0.6 + 0.4 * f) };
        match lead {
            Some(i) => icon(paint, rect.min + vec2(17.0, 16.0), if soft() { 11.0 } else { 13.0 }, i, quiet),
            None if look() == Look::Terminal => {
                let g = plain(paint, ">", medium(13.0), quiet, 20.0, 1);
                paint.galley(pos2(rect.min.x + 10.0, rect.center().y - g.size().y / 2.0), g, quiet);
            }
            None => {}
        }
        return r;
    }
    let line = mix(p.ink, p.accent, f.max(h));
    let face = rect.translate(Vec2::splat(-2.0 * f));
    let under = if f > 0.02 { Shape::rect_filled(rect.translate(Vec2::splat(1.0)), 0.0, p.accent) } else { Shape::Noop };
    ui.painter().set(at, Shape::Vec(vec![under, Shape::rect_filled(face, 0.0, p.surface), Shape::rect_stroke(face, 0.0, Stroke::new(2.0, line), StrokeKind::Inside)]));
    if let Some(i) = lead {
        icon(ui.painter(), face.min + vec2(17.0, 16.0), 13.0, i, line);
    }
    r
}

/// Text above a control, or beside it when there is room.
pub fn labelled<R>(ui: &mut Ui, name: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        label(ui, name);
        add(ui)
    })
    .inner
}

/// Colour as red, green and blue from 0 to 1.
pub fn colour(ui: &mut Ui, value: &mut [f32; 3], name: &str) -> bool {
    let p = pal();
    let before = *value;
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width().min(120.0), 28.0), Sense::click());
    r.widget_info(|| WidgetInfo::labeled(Role::ColorWell, ui.is_enabled(), name));
    let (face, up) = lift(ui, rect, &r, 3.0);
    let rgb = |c: [f32; 3]| Color32::from_rgb((c[0] * 255.0).round() as u8, (c[1] * 255.0).round() as u8, (c[2] * 255.0).round() as u8);
    let line = if look() == Look::Slab { Stroke::new(2.0, mix(p.ink, p.accent, up)) } else { Stroke::new(1.0, mix(edge().color, p.ink, up)) };
    slip(ui.painter(), face, rgb(*value), line);
    ring(ui, rect, &r);
    let frame = sheet().inner_margin(if soft() { 14.0 } else { 10.0 });
    let bent = soft();
    // Cuts the corners of the areas of colour, which cannot be round themselves.
    let cut = move |ui: &Ui, r: Rect, round: f32| {
        if bent {
            ui.painter().rect_stroke(r, round, Stroke::new(round * 0.5, raised()), StrokeKind::Outside);
        }
    };
    Popup::from_toggle_button_response(&r).frame(frame).gap(4.0).close_behavior(PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
        let id = r.id.with("hsv");
        // Grey has no hue, so the last one is remembered.
        let known = ui.data(|d| d.get_temp::<([f32; 3], ecolor::Hsva)>(id)).filter(|(v, _)| v == value).map(|k| k.1);
        let mut c = known.unwrap_or_else(|| ecolor::Hsva::from_srgb(rgb(*value).to_srgba_unmultiplied()[..3].try_into().unwrap()));
        let (sq, s) = ui.allocate_exact_size(vec2(190.0, 130.0), Sense::click_and_drag());
        if let Some(at) = s.interact_pointer_pos() {
            c.s = ((at.x - sq.min.x) / sq.width()).clamp(0.0, 1.0);
            c.v = 1.0 - ((at.y - sq.min.y) / sq.height()).clamp(0.0, 1.0);
        }
        let full = |h: f32| rgb(ecolor::Hsva::new(h, 1.0, 1.0, 1.0).to_srgb().map(|v| v as f32 / 255.0));
        let quad = |ui: &Ui, r: Rect, k: [Color32; 4]| {
            let mut m = Mesh::default();
            for (at, c) in [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()].into_iter().zip(k) {
                m.colored_vertex(at, c);
            }
            m.add_triangle(0, 1, 2);
            m.add_triangle(0, 2, 3);
            ui.painter().add(m);
        };
        quad(ui, sq, [Color32::WHITE, full(c.h), full(c.h), Color32::WHITE]);
        quad(ui, sq, [Color32::TRANSPARENT, Color32::TRANSPARENT, Color32::BLACK, Color32::BLACK]);
        let at = pos2(sq.min.x + c.s * sq.width(), sq.max.y - c.v * sq.height());
        cut(ui, sq, 9.0);
        let round = if bent { 7.0 } else { 0.0 };
        ui.painter().rect_stroke(Rect::from_center_size(at, Vec2::splat(12.0)), round, Stroke::new(2.0, Color32::WHITE), StrokeKind::Inside);
        ui.painter().rect_stroke(Rect::from_center_size(at, Vec2::splat(14.0)), round, Stroke::new(1.0, Color32::BLACK), StrokeKind::Inside);
        let (bar, b) = ui.allocate_exact_size(vec2(190.0, 18.0), Sense::click_and_drag());
        if let Some(at) = b.interact_pointer_pos() {
            c.h = ((at.x - bar.min.x) / bar.width()).clamp(0.0, 0.9999);
        }
        for i in 0..6 {
            let part = Rect::from_min_size(bar.min + vec2(bar.width() / 6.0 * i as f32, 0.0), vec2(bar.width() / 6.0, bar.height()));
            let (a, z) = (full(i as f32 / 6.0), full(((i + 1) % 6) as f32 / 6.0));
            quad(ui, part, [a, z, z, a]);
        }
        let x = bar.min.x + c.h * bar.width();
        cut(ui, bar, 9.0);
        if bent {
            let at = pos2(x.clamp(bar.min.x + 9.0, bar.max.x - 9.0), bar.center().y);
            ui.painter().circle(at, 9.0, full(c.h), Stroke::new(2.5, Color32::WHITE));
        } else {
            ui.painter().rect_stroke(Rect::from_center_size(pos2(x, bar.center().y), vec2(6.0, 24.0)), 0.0, Stroke::new(2.0, p.ink), StrokeKind::Inside);
        }
        if s.interact_pointer_pos().is_some() || b.interact_pointer_pos().is_some() {
            *value = c.to_srgb().map(|v| v as f32 / 255.0);
        }
        let typed = id.with("typed");
        let shown = value.map(|v| format!("{:02X}", (v * 255.0).round() as u8)).concat();
        let mut t = ui.data(|d| d.get_temp::<String>(typed)).unwrap_or(shown.clone());
        let f = field(ui, &mut t, "hex", 190.0, None);
        if f.has_focus() {
            if let Some(n) = super::themes::parse(&t) {
                *value = [n.r(), n.g(), n.b()].map(|v| v as f32 / 255.0);
            }
            ui.data_mut(|d| d.insert_temp(typed, t));
        } else {
            ui.data_mut(|d| d.remove::<String>(typed));
        }
        ui.data_mut(|d| d.insert_temp(id, (*value, c)));
    });
    *value != before
}

/// A box over everything else. Returns `None` once it was closed by clicking next to it or with Escape.
pub fn dialog<R>(ctx: &Context, salt: &str, wide: f32, add: impl FnOnce(&mut Ui) -> R) -> Option<R> {
    let id = Id::unique(salt);
    let p = pal();
    let t = appear(ctx, id.with("in"), 0.0, 0.3, LIFT);
    let hard = Shadow { offset: [(6.0 * t) as i8; 2], blur: 0, spread: 0, color: p.accent.gamma_multiply(t) };
    let frame = sheet().inner_margin(22.0);
    let frame = match look() {
        Look::Slab => frame.shadow(hard),
        Look::Rail | Look::Cover => frame.shadow(shadow(30.0)).multiply_with_opacity(t),
        Look::Terminal => frame.stroke(Stroke::new(1.0, p.ink)),
    };
    let behind = if look() == Look::Rail { mix(Color32::BLACK, p.accent, 0.08).gamma_multiply(0.7 * t) } else { Color32::from_black_alpha((150.0 * t) as u8) };
    let m = Modal::new(id).frame(frame).backdrop_color(behind).show(ctx, |ui| {
        ui.multiply_opacity(t);
        ui.set_width(wide);
        if look() == Look::Terminal {
            // A second line inside the first, as boxes in text mode have.
            let all = Rect::from_min_size(ui.max_rect().min, vec2(wide, 0.0));
            let line = ui.painter().add(Shape::Noop);
            let r = add(ui);
            let all = all.union(ui.min_rect()).expand(18.0);
            ui.painter().set(line, Shape::rect_stroke(all, 0.0, edge(), StrokeKind::Inside));
            return r;
        }
        add(ui)
    });
    if soft() {
        // The box comes a little closer.
        let layer = m.response.layer_id;
        let (mid, k) = (m.response.rect.center().to_vec2(), 0.96 + 0.04 * t);
        ctx.set_transform_layer(layer, if t < 1.0 { emath::TSTransform::new(mid * (1.0 - k), k) } else { emath::TSTransform::IDENTITY });
    }
    if m.should_close() { None } else { Some(m.inner) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capitals_only_shout_in_slab() {
        for (look, want) in [(Look::Slab, "NOTHING FOUND"), (Look::Rail, "Nothing found"), (Look::Cover, "Nothing found"), (Look::Terminal, "nothing found")] {
            assert_eq!(recased("NOTHING FOUND", look), want);
            assert_eq!(recased("2560x1440", look), "2560x1440");
            assert_eq!(recased("Paused", look), if look == Look::Terminal { "paused" } else { "Paused" });
        }
    }

    #[test]
    fn curves() {
        for c in [LIFT, SLIDE, RISE, SPRING, EASE] {
            assert_eq!((c.at(-1.0), c.at(0.0), c.at(1.0), c.at(2.0)), (0.0, 0.0, 1.0, 1.0));
        }
        // Known points of CSS `ease-out`.
        assert!((EASE.at(0.5) - 0.6846).abs() < 0.001, "{}", EASE.at(0.5));
        assert!((0..100).any(|i| SPRING.at(i as f32 / 100.0) > 1.05));
    }

    #[test]
    fn pixels_fly() {
        let still = |i: Icon| flight(&[], i, i, f32::INFINITY);
        let seen = |d: Vec<Dot>| d.into_iter().filter(|d| d.1 > 0.0).collect::<Vec<_>>();
        let shape = |i: Icon| cells(i).into_iter().map(|c| (c, 1.0)).collect::<Vec<Dot>>();
        for (a, b) in [(MOON, SUN), (STAR, STAR_OFF), (PLAY, STOP), (STOP, PLAY), (EMPTY, CHECK), (CHECK, EMPTY), (REFRESH, REFRESH), (EMPTY, EMPTY)] {
            let from = still(a);
            assert_eq!(seen(from.clone()), shape(a));
            assert_eq!(seen(flight(&from, a, b, 0.0)), shape(a));
            assert_eq!(seen(flight(&from, a, b, FLIGHT)), shape(b));
            // No jump where they turn around, nor when something else is wanted on the way.
            let near = |x: &[Dot], y: &[Dot]| x.iter().zip(y).all(|(x, y)| (x.0 - y.0).length() < 0.1 && (x.1 - y.1).abs() < 0.05);
            assert!(near(&flight(&from, a, b, TURN - 0.0001), &flight(&from, a, b, TURN + 0.0001)));
            let mid = flight(&from, a, b, 0.1);
            assert!(near(&mid, &flight(&mid, b, WINDOW, 0.0)));
            assert_eq!(seen(flight(&mid, b, WINDOW, FLIGHT)), shape(WINDOW));
        }
    }

    #[test]
    fn icons_are_nine_by_nine() {
        for i in ICONS {
            assert!(i.split('|').count() == 9 && i.split('|').all(|r| r.len() == 9 && r.bytes().all(|b| b == b'.' || b == b'#')), "{i}");
        }
    }
}
