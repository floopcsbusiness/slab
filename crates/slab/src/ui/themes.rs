//! Themes: the ones that come along, and making your own.
use super::kit::*;
use super::look::Look;
use super::*;
use crate::settings::{Colors, Theme, Tones};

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

/// The Rail style in the user's colours. Whatever they are, words can be read on everything they are on.
fn rail(t: &Tones, dark: bool) -> Palette {
    let [paper, surface, accent] = RAIL[!dark as usize].map(hex);
    let own = parse(&t.paper);
    let paper = own.unwrap_or(paper);
    let (far, near) = if is_dark(paper) { (Color32::WHITE, Color32::BLACK) } else { (Color32::BLACK, Color32::WHITE) };
    let accent = parse(&t.accent).unwrap_or(accent);
    let ink = readable(mix(far, paper, 0.05), far, &[paper], 4.5);
    let fits = |c: Color32| contrast(ink, c) >= 4.5;
    let key = |s: Color32| Some(mix(s, ink, 0.08)).filter(|c| fits(*c)).unwrap_or(mix(s, near, 0.08));
    // Cards that go with a background of the user's, until they choose those too.
    let wish = parse(&t.surface).unwrap_or(if own.is_some() { mix(paper, Color32::WHITE, if is_dark(paper) { 0.07 } else { 0.7 }) } else { surface });
    // There is one colour for words, so cards on the other side of it come closer to the page.
    let surface = (0..=20).map(|i| mix(wish, paper, i as f32 / 20.0)).find(|s| fits(*s) && fits(key(*s))).unwrap_or(paper);
    let wash = |on: Color32, most: f32| (0..=8).map(|i| mix(on, accent, most * (1.0 - i as f32 / 8.0))).find(|c| fits(*c)).unwrap_or(on);
    let (key, tint, side) = (key(surface), wash(surface, 0.26), wash(paper, 0.05));
    let all = [paper, surface, key, tint, side];
    let on = if contrast(Color32::WHITE, accent) >= 4.0 { Color32::WHITE } else { Color32::BLACK };
    Palette { paper, surface, ink, soft: readable(mix(ink, paper, 0.3), far, &all, 4.5), accent, deep: readable(accent, far, &all, 4.5), on, key, tint, side }
}

fn tones(c: &Colors, dark: bool) -> &Tones {
    if dark { &c.rail_dark } else { &c.rail_light }
}

/// Anything unreadable in the file becomes the standard colour.
fn read(t: &Theme) -> Palette {
    let paper = parse(&t.paper).unwrap_or(DARK.paper);
    let k = standard(is_dark(paper));
    palette(paper, parse(&t.ink).unwrap_or(k.ink), parse(&t.accent).unwrap_or(k.accent))
}

fn standard(dark: bool) -> Palette {
    if dark { DARK } else { LIGHT }
}

fn all(c: &Colors) -> impl Iterator<Item = (&str, Palette)> {
    BUILT.iter().map(|b| (b.0, palette(hex(b.1), hex(b.2), hex(b.3)))).chain(c.themes.iter().map(|t| (t.name.as_str(), read(t))))
}

/// The theme for dark or light, by name. The standard one when the chosen one is gone or has changed sides.
fn chosen(c: &Colors, dark: bool) -> (&str, Palette) {
    let name = if dark { &c.dark } else { &c.light };
    all(c).find(|(n, p)| n == name && is_dark(p.paper) == dark).unwrap_or((if dark { "Coal" } else { "Paper" }, standard(dark)))
}

/// The colours a style brings along, if it does.
fn styled(look: Look, dark: bool) -> Option<Palette> {
    match look {
        Look::Slab => None,
        Look::Rail => Some(rail(&Tones::default(), dark)),
        Look::Cover => Some(cover::standard(dark)),
        Look::Terminal => Some(palette(hex(0x050805), hex(0x63F28A), hex(0x63F28A))),
    }
}

/// The same with the user's accent, if there is one.
fn tinted(p: Palette, c: &Colors) -> Palette {
    parse(&c.accent).map_or(p, |a| palette(p.paper, p.ink, a))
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
        if let Some(m) = self.trying() {
            return read(&m.theme);
        }
        let c = &self.set.colors;
        if self.look() == Look::Rail {
            return rail(tones(c, self.dark()), self.dark());
        }
        if self.look() == Look::Cover {
            return self.cover.colors(self.dark());
        }
        tinted(styled(self.look(), self.dark()).unwrap_or_else(|| chosen(c, self.dark()).1), c)
    }

    /// Everything that makes up the look, by name. An accent color that is only being chosen is not a new look.
    pub fn worn(&self) -> (Look, bool, String) {
        let name = if self.look() == Look::Slab { chosen(&self.set.colors, self.dark()).0 } else { "" };
        (self.look(), self.look() == Look::Terminal || self.dark(), name.to_owned())
    }

    fn wear(&mut self, name: String, dark: bool) {
        let c = &mut self.set.colors;
        *(if dark { &mut c.dark } else { &mut c.light }) = name;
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
        let now = self.colors();
        if self.look() == Look::Rail {
            return self.rail_options(ui, &now);
        }
        if self.look() == Look::Cover {
            text(ui, "The colors come from the wallpaper on your desktop.", 12.0, now.soft);
            return;
        }
        options::line(ui, "Accent color", |ui| {
            let c = &mut self.set.colors;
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
        if self.look() != Look::Slab {
            return;
        }
        let (mut wear, mut change) = (None, None);
        for (dark, words) in [(true, "Dark themes"), (false, "Light themes")] {
            label(ui, words);
            let c = &self.set.colors;
            let on = chosen(c, dark).0;
            let wide = ((ui.available_width() - 48.0) / 5.0).max(120.0).floor();
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(12.0, 12.0);
                for (i, (name, p)) in all(c).enumerate().filter(|(_, (_, p))| is_dark(p.paper) == dark) {
                    let own = i >= BUILT.len();
                    let (pick, pencil) = tile(ui, i, name, &tinted(p, c), on == name, own, wide);
                    if pencil {
                        change = Some(i - BUILT.len());
                    } else if pick {
                        wear = Some((name.to_owned(), dark));
                    }
                }
            });
        }
        if let Some((name, dark)) = wear {
            self.wear(name, dark);
        }
        if let Some(theme) = change.map(|i| self.set.colors.themes[i].clone()) {
            self.options.making = Some(Making { was: Some(theme.name.clone()), theme });
        }
        if ui.add(Push::new("Make your own").with(PLUS).small()).clicked() {
            let name = (1..).map(|i| if i == 1 { "My theme".to_owned() } else { format!("My theme {i}") }).find(|n| self.free(n, None)).unwrap_or_default();
            self.options.making = Some(Making { theme: Theme { name, paper: written(now.paper), ink: written(now.ink), accent: written(now.accent) }, was: None });
        }
    }

    /// The three colours of the Rail style, one set for dark and one for light.
    fn rail_options(&mut self, ui: &mut Ui, now: &Palette) {
        let dark = self.dark();
        let c = &mut self.set.colors;
        let t = if dark { &mut c.rail_dark } else { &mut c.rail_light };
        let wish = parse(&t.surface);
        for (words, value, shown) in [("Background", &mut t.paper, now.paper), ("Bars and cards", &mut t.surface, wish.unwrap_or(now.surface)), ("Accent color", &mut t.accent, now.accent)] {
            options::line(ui, words, |ui| {
                let mut v = written(shown);
                if picked(ui, &mut v, words) {
                    *value = v;
                }
            });
        }
        if *t != Tones::default() && ui.add(Push::new("Back to the standard colors").with(UNDO).small()).clicked() {
            *t = Tones::default();
        }
        text(ui, if dark { "These are for dark. Light has its own three." } else { "These are for light. Dark has its own three." }, 12.0, now.soft);
        if wish.is_some_and(|w| w != now.surface) {
            text(ui, "The bars and cards are shown closer to the background, so that the text can be read on both.", 12.0, now.deep);
        }
        if let Some(w) = weak(now) {
            text(ui, w, 12.0, now.deep);
        }
    }

    /// No other theme has this name.
    fn free(&self, name: &str, was: Option<&str>) -> bool {
        all(&self.set.colors).all(|(n, _)| Some(n) == was || n.to_lowercase() != name.to_lowercase())
    }

    fn theme_maker(&mut self, ui: &mut Ui) {
        let Some(m) = &mut self.options.making else { return };
        let (mut save, mut cancel, mut delete) = (false, false, None);
        let p = pal();
        Frame::new().fill(p.surface).stroke(Stroke::new(2.0, p.ink)).inner_margin(18.0).show(ui, |ui| {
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
            let now = read(&m.theme);
            text(ui, if is_dark(now.paper) { "This is a dark theme." } else { "This is a light theme." }, 12.0, p.soft);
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
        let (name, dark) = (theme.name.clone(), is_dark(read(&theme).paper));
        let c = &mut self.set.colors;
        match c.themes.iter_mut().find(|t| Some(&t.name) == was.as_ref()) {
            Some(t) => *t = theme,
            None => c.themes.push(theme),
        }
        // Otherwise it would not look the way it did while it was made.
        c.accent.clear();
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
    paint.rect_filled(face, 0.0, t.paper);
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

    fn theme(name: &str, paper: &str, ink: &str, accent: &str) -> Theme {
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
        assert!(chosen(&c, true) == ("Coal", DARK) && chosen(&c, false) == ("Paper", LIGHT));
        let built: Vec<_> = all(&c).collect();
        assert!(built[0] == ("Coal", DARK) && built[5] == ("Paper", LIGHT));
        // The first half is dark, the others light, and none has anything to complain about.
        assert!(built.iter().enumerate().all(|(i, (_, p))| is_dark(p.paper) == (i < 5) && weak(p).is_none()));
        // Another accent leaves the rest alone.
        let blue = tinted(DARK, &Colors { accent: "#0000FF".into(), ..c });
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
        for (look, dark) in [(Look::Rail, true), (Look::Rail, false), (Look::Cover, true), (Look::Cover, false), (Look::Terminal, true)] {
            let p = styled(look, dark).unwrap();
            assert!(weak(&p).is_none() && contrast(p.on, p.accent) >= 4.0 && contrast(p.soft, p.surface) >= 4.5, "{look:?} {dark}");
        }
    }

    #[test]
    fn rail_can_be_read_in_any_colours() {
        let steps = [0u32, 64, 118, 128, 190, 255];
        let some: Vec<String> = steps.iter().flat_map(|r| steps.iter().map(move |g| (r, g))).flat_map(|(r, g)| steps.iter().map(move |b| written(hex(r << 16 | g << 8 | b)))).collect();
        for (i, paper) in some.iter().enumerate() {
            for (j, accent) in some.iter().enumerate().step_by(7) {
                let t = Tones { paper: paper.clone(), surface: some[(i * 31 + j) % some.len()].clone(), accent: accent.clone() };
                let p = rail(&t, true);
                for back in [p.paper, p.surface, p.key, p.tint, p.side] {
                    assert!([p.ink, p.soft, p.deep].iter().all(|c| contrast(*c, back) >= 4.5), "{t:?}");
                }
                assert!(contrast(p.on, p.accent) >= 4.0);
            }
        }
        // The standard ones are taken as they are, and one colour of one's own leaves the others alone.
        for (dark, [paper, surface, accent]) in [true, false].into_iter().zip(RAIL.map(|c| c.map(hex))) {
            let p = rail(&Tones::default(), dark);
            assert!((p.paper, p.surface, p.accent) == (paper, surface, accent) && weak(&p).is_none());
            let q = rail(&Tones { accent: "#8844FF".into(), paper: "nonsense".into(), ..Default::default() }, dark);
            assert!((q.paper, q.surface, q.accent) == (paper, surface, hex(0x8844FF)));
        }
    }

    #[test]
    fn broken_themes_do_no_harm() {
        let bad = theme("Bad", "nonsense", "", "#12");
        assert!(read(&bad) == DARK);
        let mut c = Colors { dark: "Mine".into(), light: "Gone".into(), themes: vec![bad, theme("Mine", "#102030", "#FFFFFF", "#FFCC00")], ..Default::default() };
        assert_eq!((chosen(&c, true).0, chosen(&c, false).0), ("Mine", "Paper"));
        // A theme that was made light is no longer the dark one.
        c.themes[1].paper = "#FFEEDD".into();
        assert_eq!(chosen(&c, true).0, "Coal");
        c.accent = "no colour".into();
        assert!(tinted(DARK, &c) == DARK);
    }
}
