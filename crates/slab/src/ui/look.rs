//! What tells the styles apart: lines, corners, shadows and marks. Everything here does nothing in styles it is not for.
use super::kit::{Palette, look, mix, pal, soft};
use egui::emath::GuiRounding;
use egui::epaint::ClippedShape;
use egui::*;

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub enum Look {
    #[default]
    Slab,
    /// Icons along the left edge, cards on a dark page, and what is chosen in a wash of the accent.
    Rail,
    /// The wallpaper on the desktop, blurred, behind everything, and its colours.
    Cover,
    Terminal,
}

impl Look {
    pub fn named(s: &str) -> Self {
        match s {
            "rail" => Self::Rail,
            "cover" => Self::Cover,
            "terminal" => Self::Terminal,
            _ => Self::Slab,
        }
    }
}

/// The corners of windows inside the window. Whatever lies in one is rounder by less, so that the lines run side by side.
pub const ROUND: f32 = 14.0;
pub const MENU: i8 = 5;

/// Between the background and the text, for quiet areas and lines.
pub fn veil(t: f32) -> Color32 {
    mix(pal().paper, pal().ink, t)
}

/// A quiet area that shows what is under it, so that it looks the same on a page and on a box above it.
pub fn wash(t: f32) -> Color32 {
    pal().ink.gamma_multiply(t)
}

/// The line around and between things.
pub fn edge() -> Stroke {
    match look() {
        Look::Slab => Stroke::new(2.0, pal().ink),
        Look::Rail | Look::Cover => Stroke::new(1.0, key_colors(pal(), 0.0)[1]),
        Look::Terminal => Stroke::new(1.0, veil(0.45)),
    }
}

/// The corner of a picture or a card.
pub fn corner(r: Rect) -> f32 {
    if soft() { (r.size().min_elem() * 0.22).clamp(0.0, ROUND) } else { 0.0 }
}

/// The corner of a button and of everything that looks like one.
pub fn bend(r: Rect) -> f32 {
    if soft() { (r.size().min_elem() * 0.36).clamp(0.0, 12.0) } else { 0.0 }
}

/// Fully round ends, for knobs and thin lines.
pub fn capsule(r: Rect) -> f32 {
    if soft() { r.size().min_elem().max(0.0) / 2.0 } else { 0.0 }
}

/// A soft shadow, for what floats above the rest.
pub fn shadow(high: f32) -> Shadow {
    let dark = if super::kit::is_dark(pal().paper) { 130.0 } else { 60.0 };
    Shadow { offset: [0, (high * 0.35) as i8], blur: (high * 1.6) as u8, spread: 0, color: Color32::from_black_alpha((dark * (high / 12.0).min(1.0)) as u8) }
}

/// The little that is left of a shadow below a button.
pub fn faint() -> Shadow {
    Shadow { offset: [0, 1], blur: 3, spread: 0, color: Color32::from_black_alpha(if super::kit::is_dark(pal().paper) { 0x44 } else { 0x14 }) }
}

/// A button in the round styles and the line around it, from plain to chosen.
pub fn key_colors(c: Palette, on: f32) -> [Color32; 2] {
    let line = if look() == Look::Cover { c.ink.gamma_multiply(0.12) } else { mix(c.surface, c.ink, if super::kit::is_dark(c.paper) { 0.09 } else { 0.15 }) };
    [mix(c.key, c.tint, on), mix(line, c.tint, on)]
}

/// A button in the round styles. `on` is for being chosen, `up` for the pointer.
pub fn key(p: &Painter, r: Rect, on: f32, up: f32) {
    let c = pal();
    let [fill, line] = key_colors(c, on);
    slip(p, r, mix(fill, c.ink, 0.06 * up), Stroke::new(1.0, line));
}

/// A box that glides and grows by less than a pixel at a time.
pub fn gliding(p: &Painter, r: Rect, round: f32, fill: Color32, line: Stroke) {
    let half = r.size().min_elem() / 2.0;
    p.add(if round > 1.0 && round >= half - 0.5 { round_ends(r, half, fill, line) } else { epaint::RectShape::new(r, round, fill, line, StrokeKind::Inside).with_round_to_pixels(false).into() });
}

/// The same on whole pixels, with fully round ends in the round styles.
pub fn pill(p: &Painter, r: Rect, fill: Color32, line: Stroke) {
    gliding(p, r.round_to_pixels(p.pixels_per_point()), capsule(r), fill, line);
}

/// The same with the corners of a button.
pub fn slip(p: &Painter, r: Rect, fill: Color32, line: Stroke) {
    gliding(p, r.round_to_pixels(p.pixels_per_point()), bend(r), fill, line);
}

/// The box of egui gets stray lines across it when nothing straight is left between two of its corners.
fn round_ends(r: Rect, half: f32, fill: Color32, line: Stroke) -> Shape {
    let way = (r.size() - Vec2::splat(half * 2.0)) / 2.0;
    if half <= 0.0 {
        return Shape::Noop;
    }
    if way.max_elem() < 0.01 {
        return epaint::CircleShape { center: r.center(), radius: half - line.width / 2.0, fill, stroke: line }.into();
    }
    let (n, first) = ((half * 2.0).ceil().clamp(8.0, 48.0) as usize, if way.x > way.y { -0.25 } else { 0.0 });
    let cap = |side: f32, from: f32| (0..=n).map(move |i| r.center() + way * side + Vec2::angled((from + i as f32 / n as f32 / 2.0) * std::f32::consts::TAU) * half);
    let points = cap(1.0, first).chain(cap(-1.0, first + 0.5)).collect();
    epaint::PathShape { points, closed: true, fill, stroke: epaint::PathStroke::new(line.width, line.color).inside() }.into()
}

/// What menus and boxes over the page lie on.
pub fn sheet() -> Frame {
    let f = Frame::new().fill(pal().paper).stroke(edge());
    if soft() { f.fill(raised()).corner_radius(ROUND).shadow(shadow(16.0)) } else { f }
}

pub fn menu() -> Frame {
    if soft() { sheet().inner_margin(MENU) } else { sheet() }
}

/// What the page lies on. In Cover the picture behind it is there already.
pub fn page() -> Color32 {
    if look() == Look::Cover { Color32::TRANSPARENT } else { pal().paper }
}

/// What the bars and the panels on the left lie on, and those on the right. Only Rail has them in another colour than the page.
pub fn bar() -> Color32 {
    if look() == Look::Rail { pal().surface } else { page() }
}

pub fn aside() -> Color32 {
    if look() == Look::Rail { pal().side } else { page() }
}

/// The same for where there is nothing behind it.
pub fn solid() -> Color32 {
    if look() == Look::Cover { pal().paper } else { bar() }
}

/// The line between the parts of the window.
pub fn seam() -> Stroke {
    if look() == Look::Cover { Stroke::NONE } else { edge() }
}

/// The page of the Rail style lies in the bars around it: a line at its top and left, and a round corner between them.
pub fn inset(p: &Painter, r: Rect) {
    const N: u32 = 16;
    let (round, at) = (20.0, r.min + Vec2::splat(0.5));
    let arc = (0..=N).map(|i| at + Vec2::splat(round) - Vec2::angled(i as f32 / N as f32 * std::f32::consts::FRAC_PI_2) * round);
    let mut m = Mesh::default();
    m.colored_vertex(r.min, bar());
    arc.clone().for_each(|a| m.colored_vertex(a, bar()));
    (1..=N).for_each(|i| m.add_triangle(0, i, i + 1));
    p.add(m);
    p.line(std::iter::once(pos2(at.x, r.max.y)).chain(arc).chain([pos2(r.max.x, at.y)]).collect(), edge());
}

/// Lighter than the page, for what lies above it.
pub fn raised() -> Color32 {
    pal().surface
}

/// Four corners around something, as on the screen of a camera. They close in as `t` goes from 0 to 1.
pub fn brackets(p: &Painter, r: Rect, t: f32, color: Color32) {
    if t <= 0.0 {
        return;
    }
    let r = r.expand(4.0 * (1.0 - t));
    let long = (r.size().min_elem() * 0.22).clamp(5.0, 16.0);
    for (at, x, y) in [(r.left_top(), 1.0, 1.0), (r.right_top(), -1.0, 1.0), (r.right_bottom(), -1.0, -1.0), (r.left_bottom(), 1.0, -1.0)] {
        for size in [vec2(long * x, 2.0 * y), vec2(2.0 * x, long * y)] {
            p.rect_filled(Rect::from_two_pos(at, at + size), 0.0, color);
        }
    }
}

/// A row of blocks, of which a share is lit.
pub fn meter(p: &Painter, r: Rect, lit: std::ops::RangeInclusive<f32>, color: Color32) {
    let n = (r.width() / 7.0).floor().max(1.0);
    let step = r.width() / n;
    for i in 0..n as usize {
        let on = lit.contains(&((i as f32 + 0.5) / n));
        let one = Rect::from_min_size(pos2(r.min.x + step * i as f32, r.min.y), vec2(step - 2.0, r.height()));
        p.rect_filled(one, 0.0, if on { color } else { veil(0.18) });
    }
}

/// Faint lines across the whole window, as on an old screen. Not for a window that one can see through.
pub fn scanlines(shapes: &mut Vec<ClippedShape>, screen: Rect) {
    let dark = Color32::from_black_alpha(if super::kit::is_dark(pal().paper) { 60 } else { 14 });
    shapes.extend((0..(screen.height() / 3.0) as usize).map(|i| {
        let y = screen.min.y + i as f32 * 3.0;
        ClippedShape { clip_rect: screen, shape: Shape::rect_filled(Rect::from_x_y_ranges(screen.x_range(), y..=y + 1.0), 0.0, dark), transform_after_tessellation: Default::default() }
    }));
}
