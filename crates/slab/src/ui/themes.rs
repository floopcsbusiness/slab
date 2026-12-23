//! Themes: the ones that come along, and making your own.
use super::kit::*;
use super::look::Look;
use super::*;
use crate::settings::{Colors, Theme, Tones, Wear};

/// Background, text and accent. All other colours follow from these.
pub type Three = [Color32; 3];

/// Name, background, text and accent. The first of each kind is the standard one.
const BUILT: [(&str, u32, u32, u32); 10] = [
    ("Coal", 0x161616, 0xF1EEE8, 0xE5383B),
    ("Midnight", 0x0F1424, 0xE4E9F6, 0x5C8DFF),
    ("Forest", 0x101A14, 0xE6EFE2, 0x57C274),
    ("Ember", 0x1C120C, 0xF7E8DA, 0xFF8A24),
    ("Black", 0x000000, 0xFFFFFF, 0xFFD21F),
    ("Paper", 0xF4F1EA, 0x141414, 0xD7263D),
    ("Snow", 0xFFFFFF, 0x101216, 0x1F5BFF),
    ("Sand", 0xEBDDC3, 0x2B2117, 0xB04A16),
    ("Mint", 0xDFF0E5, 0x10261A, 0x0E7A50),
    ("Lilac", 0xE9E2F5, 0x21183A, 0x6A3BD1),
];

/// A colour as `#RRGGBB`, with or without the sign.
pub fn parse(s: &str) -> Option<Color32> {
    let s = s.trim().trim_start_matches('#');
    if s.len() != 6 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(s, 16).ok().map(hex)
}

fn written(c: Color32) -> String {
    format!("#{:02X}{:02X}{:02X}", c.r(), c.g(), c.b())
}

/// Moves `c` towards `to` until it stands out enough from everything it is drawn on.
pub fn readable(c: Color32, to: Color32, on: &[Color32], least: f32) -> Color32 {
    (0..=20).map(|i| mix(c, to, i as f32 / 20.0)).find(|c| on.iter().all(|b| contrast(*c, *b) >= least)).unwrap_or(to)
}

/// All colours that follow from the three of a theme.
fn palette(paper: Color32, ink: Color32, accent: Color32) -> Palette {
    let dark = is_dark(paper);
    let far = if dark { Color32::WHITE } else { Color32::BLACK };
    // Without this, text in the colour of the background would leave no way to undo it.
    let ink = readable(ink, far, &[paper], 3.0);
    // The two standard themes were made by hand.
    let known = [DARK, LIGHT].into_iter().find(|k| (k.paper, k.ink) == (paper, ink));
    if let Some(k) = known.filter(|k| k.accent == accent) {
        return k;
    }
    let (surface, soft) = known.map_or_else(
        || {
            let surface = match dark {
                // Lighter would leave too little room for readable text on middling colours.
                true if contrast(paper, Color32::BLACK) > 2.5 => mix(paper, Color32::BLACK, 0.06),
                true => mix(paper, Color32::WHITE, 0.035),
                false => mix(paper, Color32::WHITE, 0.55),
            };
            (surface, readable(mix(ink, paper, 0.36), ink, &[paper, surface], 4.5))
        },
        |k| (k.surface, k.soft),
    );
    let on = if contrast(Color32::WHITE, accent) >= 4.0 { Color32::WHITE } else { Color32::BLACK };
    Palette { paper, surface, ink, soft, accent, deep: readable(accent, far, &[paper, surface], 4.5), on, key: surface, tint: surface, side: paper }
}

/// Background, bars and cards, and accent of the Rail style, for dark and light.
const RAIL: [[u32; 3]; 2] = [[0x15181C, 0x25282E, 0x1FD470], [0xECEDEF, 0xFFFFFF, 0x0AA85C]];

/// The lightest and the darkest there is, or the other way round: where words go to stand out, and where the background goes.
pub fn ends(paper: Color32) -> (Color32, Color32) {
    if is_dark(paper) { (Color32::WHITE, Color32::BLACK) } else { (Color32::BLACK, Color32::WHITE) }
}

/// The colour of words, moved until they can be read. Never on the wrong side of a middling background.
pub fn word(ink: Color32, paper: Color32) -> Color32 {
    let (far, near) = ends(paper);
    readable(if contrast(ink, near) < contrast(paper, near) { far } else { ink }, far, &[paper], 4.5)
}

/// The Rail style in any colours. Whatever they are, words can be read on everything they are on.
fn rail([paper, ink, accent]: Three) -> Palette {
    let ((far, near), ink) = (ends(paper), word(ink, paper));
    let fits = |c: Color32| contrast(ink, c) >= 4.5;
    let key = |s: Color32| Some(mix(s, ink, 0.08)).filter(|c| fits(*c)).unwrap_or(mix(s, near, 0.08));
    let wish = RAIL.iter().find(|r| hex(r[0]) == paper).map_or_else(|| mix(paper, Color32::WHITE, if is_dark(paper) { 0.07 } else { 0.7 }), |r| hex(r[1]));
    // There is one colour for words, so cards on the other side of it come closer to the page.
    let surface = (0..=20).map(|i| mix(wish, paper, i as f32 / 20.0)).find(|s| fits(*s) && fits(key(*s))).unwrap_or(paper);
    let wash = |on: Color32, most: f32| (0..=8).map(|i| mix(on, accent, most * (1.0 - i as f32 / 8.0))).find(|c| fits(*c)).unwrap_or(on);
    let (key, tint, side) = (key(surface), wash(surface, 0.26), wash(paper, 0.05));
    let all = [paper, surface, key, tint, side];
    let on = if contrast(Color32::WHITE, accent) >= 4.0 { Color32::WHITE } else { Color32::BLACK };
    Palette { paper, surface, ink, soft: readable(mix(ink, paper, 0.3), far, &all, 4.5), accent, deep: readable(accent, far, &all, 4.5), on, key, tint, side }
}

/// The colours a style starts with. Those of Cover come from the wallpaper, so these only stand in for them.
fn stock(look: Look, dark: bool) -> Three {
    match look {
        Look::Slab => {
            let p = if dark { DARK } else { LIGHT };
            [p.paper, p.ink, p.accent]
        }
        Look::Rail => {
            let [paper, _, accent] = RAIL[!dark as usize].map(hex);
            [paper, mix(ends(paper).0, paper, 0.05), accent]
        }
        Look::Cover => if dark { [0x1A1730, 0xF5F5F7, 0xA98BFF] } else { [0xEFEAF7, 0x15131C, 0x5A3DB0] }.map(hex),
        Look::Terminal => if dark { [0x050805, 0x63F28A, 0x63F28A] } else { [0xEDF4E8, 0x0F4A26, 0x0F6B34] }.map(hex),
    }
}

/// What a style makes of three colours. Cover also needs the wallpaper, and does it itself.
fn dressed(look: Look, t: Three) -> Palette {
    if look == Look::Rail { rail(t) } else { palette(t[0], t[1], t[2]) }
}

/// Anything unreadable in the file becomes the standard colour.
fn read(t: &Theme) -> Three {
    let paper = parse(&t.paper).unwrap_or(DARK.paper);
    let [_, ink, accent] = stock(Look::Slab, is_dark(paper));
    [paper, parse(&t.ink).unwrap_or(ink), parse(&t.accent).unwrap_or(accent)]
}

fn theme(name: String, [paper, ink, accent]: Three) -> Theme {
    Theme { name, paper: written(paper), ink: written(ink), accent: written(accent) }
}

/// What someone had chosen for Rail before it had themes. The cards follow from the background now.
pub fn from_tones(t: &Tones, dark: bool, name: &str) -> Theme {
    let [paper, ink, accent] = stock(Look::Rail, dark);
    let own = parse(&t.paper);
    theme(name.into(), [own.unwrap_or(paper), own.map_or(ink, |p| mix(ends(p).0, p, 0.05)), parse(&t.accent).unwrap_or(accent)])
}

fn wear(c: &Colors, look: Look) -> &Wear {
    match look {
        Look::Slab => &c.slab,
        Look::Rail => &c.rail,
        Look::Cover => &c.cover,
        Look::Terminal => &c.terminal,
    }
}

fn wear_mut(c: &mut Colors, look: Look) -> &mut Wear {
    match look {
        Look::Slab => &mut c.slab,
        Look::Rail => &mut c.rail,
        Look::Cover => &mut c.cover,
        Look::Terminal => &mut c.terminal,
    }
}

/// All themes of a style: its own two, which have no name, then the ones that come along, then the user's. The first two of Slab are among the ones that come along.
fn all(c: &Colors, look: Look) -> impl Iterator<Item = (&str, Three)> {
    let first = [true, false].into_iter().filter(move |_| look != Look::Slab).map(move |d| ("", stock(look, d)));
    first.chain(BUILT.iter().map(|b| (b.0, [b.1, b.2, b.3].map(hex)))).chain(c.themes.iter().map(|t| (t.name.as_str(), read(t))))
}

/// The theme for dark or light, by name. The standard one when the chosen one is gone or has changed sides.
fn chosen(c: &Colors, look: Look, dark: bool) -> (&str, Three) {
    let w = wear(c, look);
    let name = if dark { &w.dark } else { &w.light };
    let first = if look != Look::Slab { "" } else if dark { "Coal" } else { "Paper" };
    all(c, look).find(|(n, t)| n == name && is_dark(t[0]) == dark).unwrap_or((first, stock(look, dark)))
}

/// The same with the user's accent, if there is one.
fn tinted([paper, ink, accent]: Three, w: &Wear) -> Three {
    [paper, ink, parse(&w.accent).unwrap_or(accent)]
}

/// What is wrong with a choice of colours.
fn weak(p: &Palette) -> Option<&'static str> {
    if contrast(p.ink, p.paper) < 4.5 {
        Some("The text is hard to read on this background. Choose a color that is much lighter or darker.")
    } else if contrast(p.accent, p.paper) < 2.0 {
        Some("The accent hardly stands out from the background.")
    } else {
        None
    }
}

fn picked(ui: &mut Ui, value: &mut String, name: &str) -> bool {
    let c = parse(value).unwrap_or_default();
    let mut v = [c.r(), c.g(), c.b()].map(|v| v as f32 / 255.0);
    let changed = colour(ui, &mut v, name);
    if changed {
        let [r, g, b] = v.map(|v| (v * 255.0).round() as u8);
        *value = written(Color32::from_rgb(r, g, b));
    }
    changed
}

/// A theme that is being made or changed.
pub struct Making {
    theme: Theme,
    /// Its name in the settings, if it is there already.
    was: Option<String>,
}

impl App {
    pub fn dark(&self) -> bool {
        match self.set.general.theme.as_str() {
            "light" => false,
            "system" => self.system_dark,
            _ => true,
        }
    }

    /// The theme being made is shown on the page it is made on.
    pub fn trying(&self) -> Option<&Making> {
        self.options.making.as_ref().filter(|_| self.page == Page::Settings)
    }

    pub fn look(&self) -> Look {
        Look::named(&self.set.colors.style)
    }

    pub fn colors(&self) -> Palette {
        if self.look() == Look::Cover {
            return self.cover.colors(&self.wish());
        }
        let c = &self.set.colors;
        dressed(self.look(), self.trying().map_or_else(|| tinted(chosen(c, self.look(), self.dark()).1, wear(c, self.look())), |m| read(&m.theme)))
    }

    /// What Cover should make of the wallpaper.
    pub fn wish(&self) -> cover::Wish {
        if let Some(m) = self.trying() {
            let t = read(&m.theme);
            return cover::Wish { dark: is_dark(t[0]), theme: Some(t), accent: None };
        }
        let (c, dark) = (&self.set.colors, self.dark());
        let (name, t) = chosen(c, Look::Cover, dark);
        cover::Wish { dark, theme: (!name.is_empty()).then_some(t), accent: parse(&c.cover.accent) }
    }

    /// Everything that makes up the look, by name. An accent color that is only being chosen is not a new look.
    pub fn worn(&self) -> (Look, bool, String) {
        (self.look(), self.dark(), chosen(&self.set.colors, self.look(), self.dark()).0.to_owned())
    }

    fn wear(&mut self, name: String, dark: bool) {
        let look = self.look();
        let w = wear_mut(&mut self.set.colors, look);
        *(if dark { &mut w.dark } else { &mut w.light }) = name;
        let word = if dark { "dark" } else { "light" };
        if self.set.general.theme != "system" {
            self.set.general.theme = word.into();
        } else if self.system_dark != dark {
            self.say(format!("You see this one when Windows is set to {word}"), false);
        }
    }

    pub fn theme_options(&mut self, ui: &mut Ui) {
        if self.options.making.is_some() {
            return self.theme_maker(ui);
        }
        let (now, look) = (self.colors(), self.look());
        options::line(ui, "Accent color", |ui| {
            let c = wear_mut(&mut self.set.colors, look);
            let mut v = written(now.accent);
            if picked(ui, &mut v, "Accent color") {
                c.accent = v;
            }
            if !c.accent.is_empty() && ui.add(Push::new("Back to the theme's").with(UNDO).small()).clicked() {
                c.accent.clear();
            }
        });
        if let Some(w) = weak(&now) {
            text(ui, w, 12.0, now.deep);
        }
        let (mut put_on, mut change) = (None, None);
        for (dark, words) in [(true, "Dark themes"), (false, "Light themes")] {
            label(ui, words);
            let c = &self.set.colors;
            let on = chosen(c, look, dark).0;
            let first_own = all(c, look).count() - c.themes.len();
            let wide = ((ui.available_width() - 48.0) / 5.0).max(120.0).floor();
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(12.0, 12.0);
                for (i, (name, t)) in all(c, look).enumerate().filter(|(_, (_, t))| is_dark(t[0]) == dark) {
                    let own = i >= first_own;
                    let words = if !name.is_empty() { name } else if look == Look::Cover { "Wallpaper" } else { "Standard" };
                    let w = wear(c, look);
                    let p = match self.cover.auto {
                        Some(auto) if look == Look::Cover && name.is_empty() => Palette { accent: parse(&w.accent).unwrap_or(auto[!dark as usize].accent), ..auto[!dark as usize] },
                        _ => dressed(look, tinted(t, w)),
                    };
                    let (pick, pencil) = tile(ui, i, words, &p, on == name, own, wide);
                    if pencil {
                        change = Some(i - first_own);
                    } else if pick {
                        put_on = Some((name.to_owned(), dark));
                    }
                }
            });
        }
        if let Some((name, dark)) = put_on {
            self.wear(name, dark);
        }
        if let Some(theme) = change.map(|i| self.set.colors.themes[i].clone()) {
            self.options.making = Some(Making { was: Some(theme.name.clone()), theme });
        }
        if ui.add(Push::new("Make your own").with(PLUS).small()).clicked() {
            let name = (1..).map(|i| if i == 1 { "My theme".to_owned() } else { format!("My theme {i}") }).find(|n| self.free(n, None)).unwrap_or_default();
            // The page of Cover has the wallpaper in it.
            let [paper, ink, _] = self.wish().theme.filter(|_| look == Look::Cover).unwrap_or([now.paper, now.ink, now.accent]);
            self.options.making = Some(Making { theme: theme(name, [paper, ink, now.accent]), was: None });
        }
    }

    /// No other theme has this name.
    fn free(&self, name: &str, was: Option<&str>) -> bool {
        all(&self.set.colors, Look::Slab).all(|(n, _)| Some(n) == was || n.to_lowercase() != name.to_lowercase())
    }

    fn theme_maker(&mut self, ui: &mut Ui) {
        let Some(m) = &mut self.options.making else { return };
        let (mut save, mut cancel, mut delete) = (false, false, None);
        let p = pal();
        Frame::new().fill(p.surface).stroke(look::edge()).corner_radius(if soft() { look::ROUND } else { 0.0 }).inner_margin(18.0).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 14.0;
            text(ui, "This window shows the colors while you choose them.", 12.0, p.soft);
            labelled(ui, "Name", |ui| field(ui, &mut m.theme.name, "Name", 300.0, None));
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 24.0;
                for (words, v) in [("Background", &mut m.theme.paper), ("Text and lines", &mut m.theme.ink), ("Accent", &mut m.theme.accent)] {
                    labelled(ui, words, |ui| picked(ui, v, words));
                }
            });
            let [paper, ink, accent] = read(&m.theme);
            let now = palette(paper, ink, accent);
            text(ui, if is_dark(paper) { "This is a dark theme." } else { "This is a light theme." }, 12.0, p.soft);
            if let Some(w) = weak(&now) {
                text(ui, w, 12.0, p.deep);
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 14.0;
                save = ui.add(Push::new("Save").strong().small()).clicked();
                cancel = ui.add(Push::new("Cancel").small()).clicked();
                if let Some(was) = &m.was
                    && ui.add(Push::new("Delete").with(TRASH).small()).clicked()
                {
                    delete = Some(was.clone());
                }
            });
        });
        if let Some(name) = delete {
            self.question = Some(Question {
                title: "Delete this theme?".into(),
                text: format!("{name} is gone for good. If it is on, the standard theme comes back."),
                yes: "Delete",
                what: Sure::RemoveTheme(name),
            });
        }
        if save {
            self.keep_theme();
        }
        if cancel {
            self.options.making = None;
        }
    }

    fn keep_theme(&mut self) {
        let Some(m) = &self.options.making else { return };
        let (mut theme, was) = (m.theme.clone(), m.was.clone());
        theme.name = theme.name.trim().to_owned();
        if theme.name.is_empty() {
            return self.say("Give the theme a name", true);
        }
        if !self.free(&theme.name, was.as_deref()) {
            return self.say(format!("There already is a theme called {}", theme.name), true);
        }
        let (name, dark) = (theme.name.clone(), is_dark(read(&theme)[0]));
        let look = self.look();
        let c = &mut self.set.colors;
        match c.themes.iter_mut().find(|t| Some(&t.name) == was.as_ref()) {
            Some(t) => *t = theme,
            None => c.themes.push(theme),
        }
        // Otherwise it would not look the way it did while it was made.
        wear_mut(c, look).accent.clear();
        self.options.making = None;
        self.wear(name, dark);
    }
}

/// A small window in the colours of a theme. Returns whether it was chosen, and whether its pencil was.
fn tile(ui: &mut Ui, i: usize, name: &str, t: &Palette, on: bool, own: bool, wide: f32) -> (bool, bool) {
    let p = pal();
    let (rect, _) = ui.allocate_exact_size(vec2(wide, 84.0), Sense::hover());
    let id = Id::unique(("theme", i));
    let r = ui.interact(rect, id, Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
    r.widget_info(|| WidgetInfo::selected(Role::RadioButton, ui.is_enabled(), on, name));
    let (face, up) = lift(ui, rect, &r, 3.0);
    let k = follow(ui.ctx(), id.with("on"), on as u8 as f32, 0.2, LIFT);
    let paint = ui.painter();
    paint.rect_filled(face, look::corner(face), t.paper);
    let block = Rect::from_min_size(face.min + vec2(14.0, 14.0), Vec2::splat(16.0));
    paint.rect_filled(block.translate(Vec2::splat(4.0)), 0.0, t.accent);
    paint.rect_filled(block, 0.0, t.ink);
    let g = caps(paint, name, medium(11.5), t.ink, wide - if own { 52.0 } else { 26.0 }, 1);
    paint.galley(pos2(face.min.x + 13.0, face.max.y - 14.0 - g.size().y), g, t.ink);
    paint.hline(face.min.x + 13.0..=face.min.x + wide * 0.6, face.max.y - 11.0, Stroke::new(2.0, t.soft));
    rim(paint, face, up, k);
    picked_mark(paint, id, face, on);
    ring(ui, rect, &r);
    let mut pencil = false;
    if own {
        let spot = Rect::from_center_size(face.right_bottom() - Vec2::splat(20.0), Vec2::splat(28.0));
        let words = format!("Change {name}");
        let e = ui.interact(spot, id.with("pencil"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        e.widget_info(|| WidgetInfo::labeled(Role::Button, true, &words));
        icon(ui.painter(), spot.center(), 14.0, PENCIL, if e.hovered() { t.deep } else { t.ink });
        ring(ui, spot.shrink(5.0), &e);
        pencil = e.on_hover_ui(|ui| _ = text(ui, &words, 12.0, p.ink)).clicked();
    }
    (r.clicked(), pencil)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn made(name: &str, paper: &str, ink: &str, accent: &str) -> Theme {
        Theme { name: name.into(), paper: paper.into(), ink: ink.into(), accent: accent.into() }
    }

    #[test]
    fn colours_are_read_and_written() {
        assert_eq!(parse(" #e5383B "), Some(hex(0xE5383B)));
        assert_eq!(parse("e5383b").map(written).as_deref(), Some("#E5383B"));
        for bad in ["", "#", "#12345", "#1234567", "+12345", "red", "#ÄÖÜ", "zzzzzz"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn contrast_is_measured() {
        assert!((contrast(Color32::BLACK, Color32::WHITE) - 21.0).abs() < 0.01);
        assert!((contrast(hex(0x777777), Color32::WHITE) - 4.48).abs() < 0.01);
        assert_eq!(contrast(hex(0x123456), hex(0x123456)), 1.0);
    }

    #[test]
    fn the_standard_themes_stay_as_they_were() {
        let c = Colors::default();
        assert!(chosen(&c, Look::Slab, true).0 == "Coal" && chosen(&c, Look::Slab, false).0 == "Paper");
        let built: Vec<_> = all(&c, Look::Slab).map(|(n, t)| (n, dressed(Look::Slab, t))).collect();
        assert!(built[0] == ("Coal", DARK) && built[5] == ("Paper", LIGHT));
        // The first half is dark, the others light, and none has anything to complain about.
        assert!(built.iter().enumerate().all(|(i, (_, p))| is_dark(p.paper) == (i < 5) && weak(p).is_none()));
        // Another accent leaves the rest alone.
        let blue = dressed(Look::Slab, tinted(stock(Look::Slab, true), &Wear { accent: "#0000FF".into(), ..Default::default() }));
        assert!((blue.surface, blue.soft, blue.accent) == (DARK.surface, DARK.soft, hex(0x0000FF)));
    }

    #[test]
    fn small_text_can_be_read_in_any_theme() {
        let steps = [0u32, 51, 102, 119, 153, 204, 255];
        let some: Vec<Color32> = steps.iter().flat_map(|r| steps.iter().map(move |g| (r, g))).flat_map(|(r, g)| steps.iter().map(move |b| hex(r << 16 | g << 8 | b))).collect();
        for paper in &some {
            for (i, accent) in some.iter().enumerate().step_by(5) {
                let ink = some[(i * 31) % some.len()];
                let p = palette(*paper, ink, *accent);
                for back in [p.paper, p.surface] {
                    assert!(contrast(p.deep, back) >= 4.5, "deep {paper:?} {accent:?}");
                    assert!(contrast(p.soft, back) >= 4.5 || contrast(p.ink, back) < 4.6, "soft {paper:?} {ink:?}");
                }
                assert!(contrast(p.ink, p.paper) >= 3.0 && contrast(p.on, p.accent) >= 4.0);
            }
        }
        assert!(weak(&palette(hex(0x202020), hex(0x202020), hex(0xFF0000))).is_some());
    }

    #[test]
    fn styles_can_be_read() {
        for look in [Look::Rail, Look::Cover, Look::Terminal] {
            for (name, t) in all(&Colors::default(), look) {
                let p = dressed(look, t);
                assert!(weak(&p).is_none() && contrast(p.on, p.accent) >= 4.0 && contrast(p.soft, p.surface) >= 4.5, "{look:?} {name} {t:?}");
            }
            assert!(is_dark(stock(look, true)[0]) && !is_dark(stock(look, false)[0]));
        }
    }

    #[test]
    fn rail_can_be_read_in_any_colours() {
        let steps = [0u32, 64, 118, 128, 190, 255];
        let some: Vec<Color32> = steps.iter().flat_map(|r| steps.iter().map(move |g| (r, g))).flat_map(|(r, g)| steps.iter().map(move |b| hex(r << 16 | g << 8 | b))).collect();
        for (i, paper) in some.iter().enumerate() {
            for (j, accent) in some.iter().enumerate().step_by(7) {
                let p = rail([*paper, some[(i * 31 + j) % some.len()], *accent]);
                for back in [p.paper, p.surface, p.key, p.tint, p.side] {
                    assert!([p.ink, p.soft, p.deep].iter().all(|c| contrast(*c, back) >= 4.5), "{paper:?} {accent:?}");
                }
                assert!(contrast(p.on, p.accent) >= 4.0);
            }
        }
        // The standard ones are taken as they are, also after a way through the settings.
        for (dark, [paper, surface, accent]) in [true, false].into_iter().zip(RAIL.map(|c| c.map(hex))) {
            let p = rail(stock(Look::Rail, dark));
            assert!((p.paper, p.surface, p.accent) == (paper, surface, accent) && weak(&p).is_none());
            assert!(rail(read(&from_tones(&Tones::default(), dark, ""))) == p);
        }
    }

    #[test]
    fn broken_themes_do_no_harm() {
        let bad = made("Bad", "nonsense", "", "#12");
        assert!(dressed(Look::Slab, read(&bad)) == DARK);
        let mut c = Colors { slab: Wear { dark: "Mine".into(), light: "Gone".into(), accent: "no colour".into() }, themes: vec![bad, made("Mine", "#102030", "#FFFFFF", "#FFCC00")], ..Default::default() };
        assert_eq!((chosen(&c, Look::Slab, true).0, chosen(&c, Look::Slab, false).0), ("Mine", "Paper"));
        // A theme that was made light is no longer the dark one.
        c.themes[1].paper = "#FFEEDD".into();
        assert_eq!(chosen(&c, Look::Slab, true).0, "Coal");
        // The other styles go their own way.
        assert_eq!(chosen(&c, Look::Rail, true).0, "");
        assert!(dressed(Look::Slab, tinted(stock(Look::Slab, true), &c.slab)) == DARK);
    }
}
