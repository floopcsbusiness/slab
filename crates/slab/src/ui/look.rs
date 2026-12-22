//! Styles change more than colours. Every page draws the Slab way, and this reshapes what was drawn.
use super::kit::{Palette, mix};
use egui::epaint::{ClippedShape, RectShape};
use egui::*;

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub enum Look {
    #[default]
    Slab,
    Minimal,
    Terminal,
}

impl Look {
    pub fn named(s: &str) -> Self {
        match s {
            "minimal" => Self::Minimal,
            "terminal" => Self::Terminal,
            _ => Self::Slab,
        }
    }
}

fn near(a: Color32, b: Color32) -> bool {
    a.a() == 255 && [(a.r(), b.r()), (a.g(), b.g()), (a.b(), b.b())].iter().all(|(a, b)| a.abs_diff(*b) < 24)
}

/// Lines in the colour of the text get quieter. Others, such as the accent, stay.
fn line(s: &mut Stroke, look: Look, p: &Palette) {
    // Thick lines show how much of something there is.
    if s.width <= 0.0 || s.width >= 3.0 {
        return;
    }
    s.width = if near(s.color, p.accent) && look == Look::Minimal { s.width.min(2.0) } else { 1.0 };
    if near(s.color, p.ink) && !near(p.ink, p.accent) {
        s.color = mix(p.paper, p.ink, if look == Look::Minimal { 0.16 } else { 0.45 });
    } else if near(s.color, p.ink) {
        s.color = mix(p.paper, p.ink, 0.45);
    }
}

/// Small things become capsules, large ones get soft corners.
fn radius(r: Rect) -> u8 {
    let low = r.width().min(r.height());
    if low <= 38.0 { (low / 2.0).max(0.0) as u8 } else { 12 }
}

fn shape(s: &mut Shape, look: Look, p: &Palette) {
    match s {
        Shape::Rect(r) => {
            line(&mut r.stroke, look, p);
            if look == Look::Minimal && r.blur_width == 0.0 {
                r.corner_radius = radius(r.rect).into();
            }
        }
        Shape::LineSegment { stroke, .. } => line(stroke, look, p),
        // Pictures, so that their corners are as soft as their frames.
        Shape::Mesh(m) if look == Look::Minimal && m.texture_id != TextureId::default() && m.vertices.len() == 4 => {
            let at = m.calc_bounds();
            let uv = m.vertices.iter().fold(Rect::NOTHING, |mut r, v| {
                r.extend_with(v.uv);
                r
            });
            if at.width() > 20.0 && at.height() > 20.0 {
                *s = RectShape::filled(at, radius(at), m.vertices[0].color).with_texture(m.texture_id, uv).into();
            }
        }
        Shape::Vec(all) => all.iter_mut().for_each(|s| shape(s, look, p)),
        _ => {}
    }
}

/// Faint lines across the whole window, as on an old screen.
fn scanlines(screen: Rect) -> impl Iterator<Item = ClippedShape> {
    let dark = Color32::from_black_alpha(60);
    (0..(screen.height() / 3.0) as usize).map(move |i| {
        let y = screen.min.y + i as f32 * 3.0;
        ClippedShape { clip_rect: screen, shape: Shape::rect_filled(Rect::from_x_y_ranges(screen.x_range(), y..=y + 1.0), 0.0, dark), transform_after_tessellation: Default::default() }
    })
}

/// `solid` is false for a window that one can see through.
pub fn restyle(shapes: &mut Vec<ClippedShape>, look: Look, p: &Palette, screen: Rect, solid: bool) {
    if look == Look::Slab {
        return;
    }
    shapes.iter_mut().for_each(|s| shape(&mut s.shape, look, p));
    if look == Look::Terminal && solid {
        shapes.extend(scanlines(screen));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::kit::{DARK, hex};

    #[test]
    fn frames_are_softened() {
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(100.0, 30.0));
        let drawn = || vec![ClippedShape { clip_rect: rect, shape: Shape::Vec(vec![Shape::rect_stroke(rect, 0.0, Stroke::new(2.0, DARK.ink), StrokeKind::Inside)]), transform_after_tessellation: Default::default() }];
        let after = |look| {
            let mut s = drawn();
            restyle(&mut s, look, &DARK, rect, false);
            let Shape::Vec(v) = s.remove(0).shape else { panic!() };
            let Shape::Rect(r) = v[0].clone() else { panic!() };
            (r.corner_radius.nw, r.stroke.width, r.stroke.color == DARK.ink)
        };
        assert_eq!(after(Look::Slab), (0, 2.0, true));
        assert_eq!(after(Look::Minimal), (15, 1.0, false));
        assert_eq!(after(Look::Terminal), (0, 1.0, false));
        let mut accent = Stroke::new(2.0, hex(0xE5383B));
        line(&mut accent, Look::Minimal, &DARK);
        assert_eq!(accent, Stroke::new(2.0, hex(0xE5383B)));
        assert_eq!(radius(Rect::from_min_size(Pos2::ZERO, vec2(200.0, 200.0))), 12);
    }
}
