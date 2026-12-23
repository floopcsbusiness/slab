//! The icons of the Rail and Cover styles: lines with round ends instead of nine by nine pixels.
use super::kit::*;
use egui::*;

/// Width of a line, in the same measure as the drawings: they are 24 wide and high.
const PEN: f32 = 2.0;

enum Part {
    /// A line with round ends through these points.
    Line(&'static [[f32; 2]]),
    /// A filled shape with soft corners, and only its outline.
    Solid(&'static [[f32; 2]]),
    Loop(&'static [[f32; 2]]),
    /// Outline of a box from left, top, right, bottom with corners of this radius.
    Frame([f32; 4], f32),
    /// Part of a circle: middle, radius, and from where to where in degrees, clockwise from the right.
    Arc([f32; 2], f32, f32, f32),
    Dot([f32; 2], f32),
    /// The first circle without the second.
    Moon([f32; 3], [f32; 3]),
    /// Takes away a little more than a line would cover.
    Cut(&'static [[f32; 2]]),
}
use Part::*;

const STAR_AT: &[[f32; 2]] = &[[12.0, 3.4], [14.6, 9.0], [20.7, 9.8], [16.2, 14.0], [17.4, 20.0], [12.0, 17.0], [6.6, 20.0], [7.8, 14.0], [3.3, 9.8], [9.4, 9.0]];
const SPEAKER: &[[f32; 2]] = &[[3.6, 9.6], [7.0, 9.6], [11.6, 5.6], [11.6, 18.4], [7.0, 14.4], [3.6, 14.4]];
const SLASH: &[[f32; 2]] = &[[4.5, 4.0], [19.5, 20.0]];

fn drawing(what: Icon) -> &'static [Part] {
    match what {
        PLAY => &[Solid(&[[7.8, 5.2], [18.8, 12.0], [7.8, 18.8]])],
        PAUSE => &[Solid(&[[7.2, 5.6], [8.8, 5.6], [8.8, 18.4], [7.2, 18.4]]), Solid(&[[15.2, 5.6], [16.8, 5.6], [16.8, 18.4], [15.2, 18.4]])],
        STOP => &[Solid(&[[6.8, 6.8], [17.2, 6.8], [17.2, 17.2], [6.8, 17.2]])],
        NEXT => &[Solid(&[[5.8, 6.2], [14.6, 12.0], [5.8, 17.8]]), Line(&[[18.6, 5.6], [18.6, 18.4]])],
        PREVIOUS => &[Solid(&[[18.2, 6.2], [9.4, 12.0], [18.2, 17.8]]), Line(&[[5.4, 5.6], [5.4, 18.4]])],
        SOUND => &[Solid(SPEAKER), Arc([12.2, 12.0], 4.2, -45.0, 45.0), Arc([12.2, 12.0], 8.2, -45.0, 45.0)],
        MUTE => &[Solid(SPEAKER), Line(&[[16.2, 9.4], [21.4, 14.6]]), Line(&[[21.4, 9.4], [16.2, 14.6]])],
        STAR => &[Solid(STAR_AT)],
        STAR_OFF => &[Loop(STAR_AT)],
        FOLDER => &[Loop(&[[4.2, 6.4], [9.4, 6.4], [11.4, 8.6], [19.8, 8.6], [19.8, 18.0], [4.2, 18.0]])],
        TRASH => &[Line(&[[4.4, 6.6], [19.6, 6.6]]), Line(&[[9.2, 6.4], [9.2, 3.8], [14.8, 3.8], [14.8, 6.4]]), Line(&[[6.2, 6.8], [7.1, 20.2], [16.9, 20.2], [17.8, 6.8]]), Line(&[[10.2, 10.6], [10.4, 16.4]]), Line(&[[13.8, 10.6], [13.6, 16.4]])],
        PLUS => &[Line(&[[12.0, 5.0], [12.0, 19.0]]), Line(&[[5.0, 12.0], [19.0, 12.0]])],
        CLOSE => &[Line(&[[6.4, 6.4], [17.6, 17.6]]), Line(&[[17.6, 6.4], [6.4, 17.6]])],
        CHECK => &[Line(&[[4.8, 12.8], [9.8, 17.8], [19.4, 6.8]])],
        SEARCH => &[Arc([10.4, 10.4], 6.6, 0.0, 360.0), Line(&[[15.3, 15.3], [20.4, 20.4]])],
        DOWN => &[Line(&[[5.6, 9.0], [12.0, 15.4], [18.4, 9.0]])],
        UP => &[Line(&[[5.6, 15.2], [12.0, 8.8], [18.4, 15.2]])],
        LINK => &[Line(&[[10.4, 5.4], [5.4, 5.4], [5.4, 18.6], [18.6, 18.6], [18.6, 13.6]]), Line(&[[14.0, 4.4], [19.6, 4.4], [19.6, 10.0]]), Line(&[[19.2, 4.8], [11.4, 12.6]])],
        UNDO => &[Line(&[[8.2, 4.8], [4.0, 9.0], [8.2, 13.2]]), Line(&[[4.4, 9.0], [14.4, 9.0]]), Arc([14.4, 14.0], 5.0, -90.0, 90.0), Line(&[[14.4, 19.0], [9.0, 19.0]])],
        REDO => &[Line(&[[15.8, 4.8], [20.0, 9.0], [15.8, 13.2]]), Line(&[[19.6, 9.0], [9.6, 9.0]]), Arc([9.6, 14.0], 5.0, 90.0, 270.0), Line(&[[9.6, 19.0], [15.0, 19.0]])],
        PICTURE => &[Frame([3.4, 4.8, 20.6, 19.2], 3.0), Dot([8.4, 9.6], 1.6), Line(&[[4.4, 17.0], [9.0, 13.4], [11.8, 15.8], [15.6, 11.4], [19.8, 15.6]])],
        PENCIL => &[Loop(&[[4.6, 19.4], [5.8, 14.8], [15.8, 4.8], [19.2, 8.2], [9.2, 18.2]]), Line(&[[13.4, 7.4], [16.6, 10.6]])],
        SCREEN => &[Frame([3.2, 4.4, 20.8, 16.2], 2.6), Line(&[[12.0, 16.6], [12.0, 20.0]]), Line(&[[8.0, 20.2], [16.0, 20.2]])],
        REFRESH => &[Arc([12.0, 12.0], 7.4, -20.0, 250.0), Line(&[[19.6, 4.6], [19.2, 9.6], [14.4, 8.8]])],
        KEYS => &[Frame([2.6, 6.0, 21.4, 18.0], 2.8), Dot([7.0, 10.2], 1.2), Dot([12.0, 10.2], 1.2), Dot([17.0, 10.2], 1.2), Line(&[[8.4, 14.2], [15.6, 14.2]])],
        LIST => &[Dot([4.8, 6.2], 1.5), Dot([4.8, 12.0], 1.5), Dot([4.8, 17.8], 1.5), Line(&[[9.4, 6.2], [20.2, 6.2]]), Line(&[[9.4, 12.0], [20.2, 12.0]]), Line(&[[9.4, 17.8], [20.2, 17.8]])],
        EYE => &[Arc([12.0, 17.4], 11.2, 209.0, 331.0), Arc([12.0, 6.6], 11.2, 29.0, 151.0), Dot([12.0, 12.0], 3.0)],
        EYE_OFF => &[Arc([12.0, 17.4], 11.2, 209.0, 331.0), Arc([12.0, 6.6], 11.2, 29.0, 151.0), Dot([12.0, 12.0], 3.0), Cut(SLASH), Line(SLASH)],
        WINDOW => &[Frame([3.4, 4.6, 20.6, 19.4], 3.0), Line(&[[3.8, 9.2], [20.2, 9.2]])],
        CLOCK => &[Arc([12.0, 12.0], 8.6, 0.0, 360.0), Line(&[[12.0, 6.8], [12.0, 12.2], [15.6, 14.4]])],
        ENTER => &[Line(&[[19.4, 5.4], [19.4, 13.4], [5.0, 13.4]]), Line(&[[9.6, 8.8], [5.0, 13.4], [9.6, 18.0]])],
        MOON => &[Moon([11.2, 12.8, 8.6], [16.0, 8.4, 7.4])],
        GLOBE => &[Arc([12.0, 12.0], 8.8, 0.0, 360.0), Line(&[[3.6, 12.0], [20.4, 12.0]]), Arc([4.8, 12.0], 11.3, -50.0, 50.0), Arc([19.2, 12.0], 11.3, 130.0, 230.0)],
        GEAR => &[
            Arc([12.0, 12.0], 6.4, 0.0, 360.0), Arc([12.0, 12.0], 2.2, 0.0, 360.0),
            Line(&[[12.0, 2.8], [12.0, 5.0]]), Line(&[[12.0, 19.0], [12.0, 21.2]]), Line(&[[2.8, 12.0], [5.0, 12.0]]), Line(&[[19.0, 12.0], [21.2, 12.0]]),
            Line(&[[5.5, 5.5], [7.0, 7.0]]), Line(&[[17.0, 17.0], [18.5, 18.5]]), Line(&[[5.5, 18.5], [7.0, 17.0]]), Line(&[[17.0, 7.0], [18.5, 5.5]]),
        ],
        SUN => &[
            Dot([12.0, 12.0], 4.2),
            Line(&[[12.0, 2.8], [12.0, 4.4]]), Line(&[[12.0, 19.6], [12.0, 21.2]]), Line(&[[2.8, 12.0], [4.4, 12.0]]), Line(&[[19.6, 12.0], [21.2, 12.0]]),
            Line(&[[5.5, 5.5], [6.6, 6.6]]), Line(&[[17.4, 17.4], [18.5, 18.5]]), Line(&[[5.5, 18.5], [6.6, 17.4]]), Line(&[[17.4, 6.6], [18.5, 5.5]]),
        ],
        _ => &[],
    }
}

fn to_line(p: Vec2, a: Vec2, b: Vec2) -> f32 {
    let (d, e) = (p - a, b - a);
    (d - e * (d.dot(e) / e.length_sq().max(1e-6)).clamp(0.0, 1.0)).length()
}

fn along(p: Vec2, all: &[[f32; 2]]) -> f32 {
    all.windows(2).map(|w| to_line(p, w[0].into(), w[1].into())).fold(f32::MAX, f32::min)
}

/// How far a point is from the edge of a closed shape, less than nothing inside.
fn around(p: Vec2, all: &[[f32; 2]]) -> f32 {
    let (mut near, mut inside) = (f32::MAX, false);
    for (i, a) in all.iter().enumerate() {
        let (a, b): (Vec2, Vec2) = ((*a).into(), all[(i + 1) % all.len()].into());
        near = near.min(to_line(p, a, b));
        if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
            inside = !inside;
        }
    }
    if inside { -near } else { near }
}

fn far(p: Vec2, all: &[Part]) -> f32 {
    let half = PEN / 2.0;
    all.iter().fold(f32::MAX, |d, part| {
        let own = match part {
            Line(l) => along(p, l) - half,
            Solid(l) => around(p, l) - 1.2,
            Loop(l) => (around(p, l) - 0.6).abs() - half,
            Frame([l, t, r, b], round) => {
                let q = (p - vec2(l + r, t + b) / 2.0).abs() - vec2(r - l, b - t) / 2.0 + Vec2::splat(*round);
                (q.max(Vec2::ZERO).length() + q.x.max(q.y).min(0.0) - round).abs() - half
            }
            Arc(at, r, from, to) => {
                let q = p - Vec2::from(*at);
                let turn = (q.y.atan2(q.x).to_degrees() - from).rem_euclid(360.0);
                let end = |a: f32| (q - Vec2::angled(a.to_radians()) * *r).length();
                (if turn <= to - from { (q.length() - r).abs() } else { end(*from).min(end(*to)) }) - half
            }
            Dot(at, r) => (p - Vec2::from(*at)).length() - r,
            Moon([x, y, r], [cx, cy, cr]) => ((p - vec2(*x, *y)).length() - r).max(cr - (p - vec2(*cx, *cy)).length()),
            Cut(l) => return d.max(PEN * 1.4 - along(p, l)),
        };
        d.min(own)
    })
}

/// How much of every pixel an icon covers, `n` pixels wide and high.
fn raster(what: Icon, n: usize) -> Vec<u8> {
    let (all, cell) = (drawing(what), 24.0 / n as f32);
    // Small icons need lines that are at least a good pixel wide.
    let more = ((1.35 * cell - PEN) / 2.0).max(0.0);
    let one = |i: usize| {
        let p = vec2((i % n) as f32 + 0.5, (i / n) as f32 + 0.5) * cell;
        ((0.5 - (far(p, all) - more) / cell).clamp(0.0, 1.0) * 255.0) as u8
    };
    (0..n * n).map(one).collect()
}

/// Draws an icon. One that is on the move is not put on whole pixels, so that it glides. `turn` is in full turns.
pub fn draw(p: &Painter, center: Pos2, size: f32, what: Icon, color: Color32, moving: bool, turn: f32) {
    if what == EMPTY || size < 1.0 {
        return;
    }
    let (ctx, scale) = (p.ctx(), p.pixels_per_point());
    let n = (size * scale).round().max(1.0) as usize;
    let id = Id::unique(("smooth", what, n));
    let tex = ctx.data(|d| d.get_temp::<TextureHandle>(id)).unwrap_or_else(|| {
        let image = ColorImage::new([n, n], raster(what, n).into_iter().map(Color32::from_white_alpha).collect());
        let t = ctx.load_texture("icon", image, TextureOptions::LINEAR);
        ctx.data_mut(|d| d.insert_temp(id, t.clone()));
        t
    });
    let side = if moving { size } else { n as f32 / scale };
    let mut at = center - Vec2::splat(side / 2.0);
    if !moving {
        at = (at * scale).round() / scale;
    }
    let mut m = Mesh::with_texture(tex.id());
    m.add_rect_with_uv(Rect::from_min_size(at, Vec2::splat(side)), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), color);
    if turn != 0.0 {
        m.rotate(emath::Rot2::from_angle(turn * std::f32::consts::TAU), center);
    }
    p.add(m);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_has_a_smooth_one_that_fits() {
        for what in ICONS {
            for n in [13, 24, 48] {
                let r = raster(what, n);
                let edge = (0..n).flat_map(|i| [i, i * n, i * n + n - 1, (n - 1) * n + i]).map(|i| r[i]).max();
                let full = r.iter().map(|v| *v as usize).sum::<usize>() * 100 / (n * n * 255);
                assert!((4..60).contains(&full), "{what} covers {full}%");
                assert!(n < 24 || edge == Some(0), "{what} is cut off at {n}");
                // A small square can lie exactly on the pixels.
                assert!(n < 24 || r.iter().any(|v| (30..220).contains(v)), "{what} has no soft edge");
            }
        }
        assert!(drawing(EMPTY).is_empty());
    }

    #[test]
    fn distances() {
        let square: &[[f32; 2]] = &[[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0]];
        assert_eq!((around(vec2(2.0, 1.0), square), around(vec2(6.0, 2.0), square)), (-1.0, 2.0));
        assert_eq!(far(vec2(5.0, 0.0), &[Dot([0.0, 0.0], 2.0)]), 3.0);
        // A quarter to the lower right: near its line, and near its end from the other side.
        let arc = [Arc([0.0, 0.0], 5.0, 0.0, 90.0)];
        assert!((far(vec2(0.0, 7.0), &arc) - 1.0).abs() < 1e-4 && far(vec2(-5.0, 0.0), &arc) > 5.0);
    }
}
