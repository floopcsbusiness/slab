//! The Cover style: the window takes its colours from the wallpaper on the desktop, and has it behind everything, blurred.
use super::installed::kind_of;
use super::kit::*;
use super::library::{self, Entry, Job};
use super::look::{self, Look};
use super::themes::{Three, ends, readable, word};
use super::*;

/// The picture behind the window. So little is enough because it is blurred, and the graphics card makes it large.
const W: usize = 64;
const H: usize = 36;

/// What to make of the wallpaper.
#[derive(Clone, Copy, PartialEq)]
pub struct Wish {
    pub dark: bool,
    /// The colours come from here instead, and the wallpaper only shines through.
    pub theme: Option<Three>,
    pub accent: Option<Color32>,
}

impl Wish {
    const fn plain(dark: bool) -> Self {
        Self { dark, theme: None, accent: None }
    }
}

#[derive(Default)]
pub struct State {
    line: Option<(Sender<Vec<Color32>>, Receiver<Vec<Color32>>)>,
    /// The preview the colours are from, or were asked for.
    file: Option<PathBuf>,
    /// The same, small.
    seen: Option<Vec<Color32>>,
    now: Option<(Palette, TextureHandle, Wish)>,
    /// What the wallpaper alone gives for dark and light, to choose from in the settings.
    pub auto: Option<[Palette; 2]>,
    /// What was there before, while the new one comes in.
    before: Option<TextureHandle>,
}

/// What a see-through colour looks like on another one.
fn over(back: Color32, c: Color32) -> Color32 {
    let k = 1.0 - c.a() as f32 / 255.0;
    let f = |b: u8, c: u8| (c as f32 + b as f32 * k).round().min(255.0) as u8;
    Color32::from_rgb(f(back.r(), c.r()), f(back.g(), c.g()), f(back.b(), c.b()))
}

fn mean(all: impl Iterator<Item = Color32>) -> Color32 {
    let (mut sum, mut n) = ([0u32; 3], 0);
    for c in all {
        (sum, n) = ([sum[0] + c.r() as u32, sum[1] + c.g() as u32, sum[2] + c.b() as u32], n + 1);
    }
    let [r, g, b] = sum.map(|v| (v / n.max(1)) as u8);
    Color32::from_rgb(r, g, b)
}

/// The middle of a picture in the shape of a window, `W` by `H`.
fn small(i: &ColorImage) -> Vec<Color32> {
    let [w, h] = i.resolution();
    if w == 0 || h == 0 {
        return plain_picture();
    }
    let k = (w as f32 / W as f32).min(h as f32 / H as f32);
    let (left, top) = ((w as f32 - k * W as f32) / 2.0, (h as f32 - k * H as f32) / 2.0);
    let part = |from: f32, i: usize, most: usize| {
        let a = ((from + i as f32 * k) as usize).min(most - 1);
        a..((from + (i + 1) as f32 * k) as usize).clamp(a + 1, most)
    };
    (0..W * H).map(|n| mean(part(top, n / W, h).flat_map(|y| part(left, n % W, w).map(move |x| i.pixels()[y * w + x])))).collect()
}

/// For when there is no wallpaper, or none with a picture.
fn plain_picture() -> Vec<Color32> {
    (0..W * H).map(|n| mix(hex(0x2C3A6E), hex(0x7A4C8C), ((n % W) as f32 / W as f32 + (n / W) as f32 / H as f32) / 2.0)).collect()
}

fn blurred(mut p: Vec<Color32>) -> Vec<Color32> {
    const FAR: usize = 5;
    for _ in 0..3 {
        p = (0..W * H).map(|n| mean((0..=2 * FAR).map(|d| p[n / W * W + (n % W + d).saturating_sub(FAR).min(W - 1)]))).collect();
        p = (0..W * H).map(|n| mean((0..=2 * FAR).map(|d| p[(n / W + d).saturating_sub(FAR).min(H - 1) * W + n % W]))).collect();
    }
    p
}

/// The colour that stands out in a picture, or `None` when it is as good as grey.
fn vivid(all: &[Color32]) -> Option<Color32> {
    const PARTS: usize = 12;
    let mut bins = [([0.0f32; 3], 0.0f32); PARTS];
    for c in all {
        let [r, g, b] = [c.r(), c.g(), c.b()].map(|v| v as f32 / 255.0);
        let (most, least) = (r.max(g).max(b), r.min(g).min(b));
        let much = most - least;
        if much < 0.12 {
            continue;
        }
        let hue = if most == r { ((g - b) / much).rem_euclid(6.0) } else if most == g { (b - r) / much + 2.0 } else { (r - g) / much + 4.0 };
        let (sum, n) = &mut bins[(hue * PARTS as f32 / 6.0) as usize % PARTS];
        // Strong colours count for more than large areas.
        let k = much * much;
        (*sum, *n) = ([sum[0] + r * k, sum[1] + g * k, sum[2] + b * k], *n + k);
    }
    let (sum, n) = bins.into_iter().max_by(|a, b| a.1.total_cmp(&b.1))?;
    // Less than a few pixels full of colour is chance.
    (n > 2.0).then(|| {
        let [r, g, b] = sum.map(|v| (v / n * 255.0) as u8);
        Color32::from_rgb(r, g, b)
    })
}

/// As light as a colour gets without becoming paler. What is almost black has no colour worth showing.
fn full(c: Color32) -> Color32 {
    let k = 255.0 / c.r().max(c.g()).max(c.b()).max(60) as f32;
    let [r, g, b] = [c.r(), c.g(), c.b()].map(|v| (v as f32 * k).round() as u8);
    Color32::from_rgb(r, g, b)
}

/// The colours that go with a picture, and what it looks like behind the window. Words can be read on all of it, whatever the picture and the wish are.
fn made(seen: &[Color32], wish: &Wish) -> (Palette, Vec<Color32>) {
    let dark = wish.dark;
    let base = wish.theme.map_or(if dark { Color32::BLACK } else { Color32::WHITE }, |t| t[0]);
    let (far, near) = ends(base);
    let words = wish.theme.map_or(far, |t| word(t[1], base));
    let (least, most) = match (wish.theme, dark) {
        (None, true) => (12.0, 0.62),
        (None, false) => (14.0, 0.45),
        // Close to the colour of the theme.
        (Some(_), _) => ((contrast(words, base) * 0.7).clamp(4.5, 12.0), 0.2),
    };
    let quiet = |c: Color32| (0..=40).map(|i| mix(base, if dark { c } else { full(c) }, most * (1.0 - i as f32 / 40.0))).find(|c| contrast(*c, words) >= least).unwrap_or(base);
    let back: Vec<Color32> = blurred(seen.to_vec()).into_iter().map(quiet).collect();
    let paper = mean(back.iter().copied());
    let surface = quiet(mix(paper, Color32::WHITE, if dark { 0.05 } else { 0.5 }));
    let ink = if wish.theme.is_some() { words } else { mix(far, paper, 0.04) };
    // Another pixel can be the hardest to read on once a button lies on it.
    let worst = |c: Color32| back.iter().chain([&paper, &surface]).map(|b| over(*b, c)).min_by(|a, b| contrast(*a, ink).total_cmp(&contrast(*b, ink))).unwrap_or(paper);
    let fits = |c: &Color32| contrast(worst(*c), ink) >= 4.5;
    let own = worst(Color32::TRANSPARENT);
    let auto = || readable(vivid(seen).map_or(mix(far, paper, 0.2), |c| if dark { full(c) } else { c }), far, &[own], 4.5);
    let accent = wish.accent.or(wish.theme.map(|t| t[2])).unwrap_or_else(auto);
    let key = [ink, near].map(|c| c.gamma_multiply(0.1)).into_iter().find(fits).unwrap_or(Color32::TRANSPARENT);
    let tint = [0.18, 0.12, 0.06].map(|t| accent.gamma_multiply(t)).into_iter().find(fits).unwrap_or(Color32::TRANSPARENT);
    let all = [own, worst(key), worst(tint)];
    let on = if contrast(Color32::WHITE, accent) >= 4.5 { Color32::WHITE } else { Color32::BLACK };
    let p = Palette { paper, surface, ink, soft: readable(mix(ink, paper, 0.28), far, &all, 4.5), accent, deep: readable(accent, far, &all, 4.5), on, key, tint, side: paper };
    (p, back)
}

impl State {
    pub fn colors(&self, wish: &Wish) -> Palette {
        self.now.as_ref().filter(|n| n.2 == *wish).map_or_else(|| made(&plain_picture(), wish).0, |n| n.0)
    }
}

impl App {
    /// What is on the chosen screen, or on any other.
    fn playing(&self) -> Option<Rc<Entry>> {
        let all = self.shown().into_iter().chain(&self.link.state.shown);
        all.filter_map(|s| self.library.get(&s.folder)).next().cloned()
    }

    /// Keeps the colours up with the wallpaper. Has to come before they are used.
    pub fn follow_wallpaper(&mut self, ctx: &Context) {
        if self.look() != Look::Cover {
            // Starts over the next time.
            self.cover = Default::default();
            return;
        }
        let (wish, playing) = (self.wish(), self.playing());
        let c = &mut self.cover;
        let first = c.line.is_none();
        if first && !self.page.small() {
            // What is on is at the top of the page already.
            self.pick = None;
        }
        let (tell, told) = c.line.get_or_insert_with(channel);
        let file = playing.and_then(|e| e.p.preview.clone());
        // Until the library is there, nothing is known about the wallpaper.
        let mut new = c.now.as_ref().is_none_or(|n| n.2 != wish);
        if self.library.ready && (file != c.file || c.seen.is_none() && file.is_none()) {
            c.file = file.clone();
            match file {
                None => (c.seen, c.auto, new) = (Some(plain_picture()), None, true),
                Some(f) => {
                    let (tell, ctx) = (tell.clone(), ctx.clone());
                    std::thread::spawn(move || {
                        let seen = library::load(&Job::Still(f)).and_then(|f| f.first().map(|f| small(&f.0)));
                        let _ = tell.send(seen.unwrap_or_else(plain_picture));
                        ctx.request_repaint();
                    });
                }
            }
        }
        while let Ok(s) = told.try_recv() {
            (c.seen, c.auto, new) = (Some(s), None, true);
        }
        if let Some(seen) = c.seen.as_ref().filter(|_| new) {
            let (p, back) = made(seen, &wish);
            c.auto.get_or_insert_with(|| [true, false].map(|d| made(seen, &Wish::plain(d)).0));
            let t = ctx.load_texture("backdrop", ColorImage::new([W, H], back), TextureOptions::LINEAR);
            c.before = c.now.replace((p, t, wish)).map(|n| n.1);
            kick(ctx, Id::unique("backdrop"), 0.0, 1.0, 0.6);
        }
    }

    pub fn backdrop(&mut self, ui: &Ui) {
        let c = &mut self.cover;
        let (Some((_, now, _)), Look::Cover, true) = (&c.now, look(), self.page != Page::Search) else { return };
        let t = follow(ui.ctx(), Id::unique("backdrop"), 1.0, 0.6, EASE);
        if t >= 1.0 {
            c.before = None;
        }
        let all = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        let whole = ui.ctx().content_rect();
        if let Some(b) = &c.before {
            ui.painter().image(b.id(), whole, all, Color32::WHITE);
        }
        ui.painter().image(now.id(), whole, all, Color32::WHITE.gamma_multiply(t));
    }

    /// The pages as plain words, the open one in the accent.
    pub fn page_words(&mut self, ui: &mut Ui) {
        let p = pal();
        for (page, name) in PAGES {
            let g = plain(ui.painter(), name, medium(14.0), Color32::PLACEHOLDER, 200.0, 1);
            let (rect, r) = ui.allocate_exact_size(g.size() + vec2(12.0, 12.0), Sense::click());
            r.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, self.page == page, name));
            if r.clicked() {
                self.page = page;
            }
            let on = follow(ui.ctx(), r.id.with("on"), (self.page == page) as u8 as f32, 0.2, EASE);
            ui.painter().galley(rect.min + vec2(6.0, 6.0), g, mix(mix(p.soft, p.ink, touch(ui, &r).0), p.deep, on));
            ring(ui, rect, &r);
            r.on_hover_cursor(CursorIcon::PointingHand);
        }
    }

    /// The wallpaper that is on, large, above all the others.
    pub fn hero(&mut self, ui: &mut Ui) {
        let Some(e) = self.playing() else { return };
        let p = pal();
        let tall = ui.available_height() >= 640.0;
        let high = if tall { 156.0 } else { 92.0 };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = if tall { 22.0 } else { 16.0 };
            let (rect, _) = ui.allocate_exact_size(vec2(high * 1.5, high), Sense::hover());
            look::gliding(ui.painter(), rect, look::corner(rect), look::wash(0.06), Stroke::NONE);
            self.picture(ui.ctx(), &ui.painter().clone(), Id::unique(("hero", &e.key)), rect, &e, false);
            rim(ui.painter(), rect, 0.0, 0.0);
            ui.vertical(|ui| {
                ui.set_height(high);
                ui.spacing_mut().item_spacing.y = 4.0;
                ui.add_space(if tall { 10.0 } else { 0.0 });
                let s = &self.link.state;
                let (paused, stopped) = (s.paused, s.stopped);
                if tall {
                    text(ui, if stopped { "Stopped" } else if paused { "Paused" } else { "On your desktop" }, 12.5, p.deep);
                }
                let g = plain(ui.painter(), &e.p.title, medium(if tall { 27.0 } else { 19.0 }), p.ink, ui.available_width() - 20.0, 1);
                let (at, r) = ui.allocate_exact_size(g.size(), Sense::hover());
                r.widget_info(|| WidgetInfo::labeled(Role::Label, true, &e.p.title));
                ui.painter().galley(at.min, g, p.ink);
                let size = self.library.sizes.get(&e.key).map(|s| format!("  /  {}", details::bytes(*s))).unwrap_or_default();
                text(ui, &format!("{}{size}", kind_of(&e)), 12.5, p.soft);
                ui.add_space(if tall { 8.0 } else { 2.0 });
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let small = |b: Push<'static>| if tall { b } else { b.small() };
                    let (words, i) = if stopped { ("Start", PLAY) } else if paused { ("Go on", PLAY) } else { ("Pause", PAUSE) };
                    if ui.add(small(Push::new(words).with(i).strong())).clicked() {
                        self.ask(if stopped { Ask::Stop(None) } else { Ask::Pause(None) });
                    }
                    if ui.add(small(Push::new("Options"))).clicked() {
                        self.pick = Some(e.key.clone());
                    }
                    let favorite = self.set.favorites.contains(&e.key);
                    if small(Push::icon(if favorite { STAR } else { STAR_OFF }).on(favorite).morph(&e.key)).named(ui, if favorite { "No longer a favorite" } else { "Favorite" }).clicked() {
                        self.favorite(&e.key);
                    }
                });
            });
        });
        ui.add_space(if tall { 14.0 } else { 6.0 });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Words have to be readable on every pixel, also on buttons and on what is chosen there.
    fn check(seen: &[Color32], what: &str) {
        for dark in [true, false] {
            let (p, back) = made(seen, &Wish::plain(dark));
            assert_eq!(is_dark(p.paper), dark, "{what}");
            for b in back.into_iter().chain([p.paper, p.surface]) {
                for b in [b, over(b, p.key), over(b, p.tint)] {
                    assert!([p.ink, p.soft, p.deep].iter().all(|c| contrast(*c, b) >= 4.45), "{what} {dark} {b:?}");
                }
                assert!(contrast(p.accent, b) >= 4.45, "{what} {dark}");
            }
            assert!(contrast(p.on, p.accent) >= 4.5, "{what} {dark}");
        }
    }

    #[test]
    fn cover_can_be_read_on_any_picture() {
        check(&plain_picture(), "plain");
        let steps = &[0u8, 90, 180, 255];
        for c in steps.iter().flat_map(|r| steps.iter().flat_map(move |g| steps.iter().map(move |b| Color32::from_rgb(*r, *g, *b)))) {
            check(&vec![c; W * H], &format!("{c:?}"));
            // Half of it in the opposite colour, so that there are light and dark parts.
            let other = Color32::from_rgb(255 - c.r(), 255 - c.g(), 255 - c.b());
            check(&(0..W * H).map(|n| if n % W < W / 2 { c } else { other }).collect::<Vec<_>>(), &format!("{c:?} and {other:?}"));
        }
    }

    #[test]
    fn cover_can_be_read_with_any_theme() {
        let steps = [0u8, 64, 118, 128, 190, 255];
        let some: Vec<Color32> = (0..216).map(|i| Color32::from_rgb(steps[i / 36], steps[i / 6 % 6], steps[i % 6])).collect();
        for (i, paper) in some.iter().enumerate() {
            let pick = |k: usize| some[(i * 31 + k) % some.len()];
            let theme = [*paper, pick(5), pick(97)];
            let seen: Vec<_> = (0..W * H).map(|n| if n % W < W / 2 { pick(41) } else { pick(150) }).collect();
            let (p, back) = made(&seen, &Wish { dark: is_dark(*paper), theme: Some(theme), accent: None });
            for b in back.into_iter().chain([p.paper, p.surface]) {
                for b in [b, over(b, p.key), over(b, p.tint)] {
                    assert!([p.ink, p.soft, p.deep].iter().all(|c| contrast(*c, b) >= 4.45), "{theme:?} {b:?}");
                }
            }
            assert!(p.accent == theme[2] && contrast(p.on, p.accent) >= 4.5);
        }
    }

    #[test]
    fn takes_the_colour_that_stands_out() {
        // A little red in a lot of grey.
        let some: Vec<Color32> = (0..W * H).map(|n| if n % 20 == 0 { hex(0xE02020) } else { hex(0x707070) }).collect();
        assert_eq!(vivid(&some).map(|c| c.r() > 200 && c.g() < 60), Some(true));
        assert_eq!(vivid(&vec![hex(0x707070); W * H]), None);
    }

    #[test]
    fn any_size_becomes_small() {
        for size in [[1, 1], [3, 200], [200, 3], [64, 36], [288, 288]] {
            let i = ColorImage::new(size, vec![hex(0x336699); size[0] * size[1]]);
            let s = small(&i);
            assert!(s.len() == W * H && s.iter().all(|c| *c == hex(0x336699)), "{size:?}");
        }
        assert_eq!(small(&ColorImage::new([0, 0], vec![])).len(), W * H);
    }
}
