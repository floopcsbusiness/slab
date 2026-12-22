//! Text layers: lines laid out at 300 dpi with whole-pixel advances, which is what wallpapers are
//! designed around, and glyphs rasterised with exact coverage.
use crate::Result;
use crate::math::V3;
use crate::world::Object;
use ab_glyph_rasterizer::{Rasterizer, point};
use formats::source::Source;
use skrifa::color::{Brush, ColorGlyphFormat, ColorPainter, CompositeMode, Transform};
use skrifa::instance::{LocationRef, Size};
use skrifa::outline::{DrawSettings, Engine, HintingInstance, HintingOptions, OutlinePen};
use skrifa::raw::types::BoundingBox;
use skrifa::raw::{FontRef, TableProvider};
use skrifa::{GlyphId, MetadataProvider, Tag};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

/// Largest side of a text picture in pixels.
const LIMIT: f32 = 8192.0;

const EMOJI: &str = "seguiemj.ttf";

/// Fonts to look in, in this order, for characters the chosen font does not have.
const FALLBACK: [&str; 10] =
    ["arial.ttf", "segoeui.ttf", "seguisym.ttf", "msyh.ttc", "YuGothM.ttc", "malgun.ttf", EMOJI, "Nirmala.ttc", "LeelawUI.ttf", "seguihis.ttf"];

#[derive(Clone, PartialEq, Debug, Default)]
struct Style {
    text: String,
    font: String,
    points: f32,
    padding: [f32; 2],
    spacing: [f32; 2],
    horizontal: String,
    vertical: String,
    max_width: Option<f32>,
    max_rows: Option<usize>,
    ellipsis: bool,
    justify: bool,
}

/// A finished piece of text.
#[derive(Default)]
pub struct Block {
    style: Style,
    seen: Option<u32>,
    pub width: u32,
    pub height: u32,
    /// Coverage per pixel, or RGBA if the text has coloured glyphs.
    pub pixels: Vec<u8>,
    pub colored: bool,
    color: V3,
    /// Middle of the picture relative to the layer's position.
    pub offset: [f32; 2],
    /// Changes with every new picture; 0 before the first.
    pub rev: u64,
}

struct Glyph {
    left: i32,
    top: i32,
    w: usize,
    h: usize,
    cover: Vec<u8>,
    /// Straight RGBA for coloured glyphs, same size as `cover`.
    color: Option<Vec<u8>>,
    advance: f32,
}

/// A glyph in its place within a run of text.
#[derive(Clone)]
struct Shaped {
    glyph: Rc<Glyph>,
    /// The character it came from.
    at: usize,
    advance: f32,
    shift: [f32; 2],
}

struct Face {
    data: Arc<Vec<u8>>,
    shaper: harfrust::Font,
    size: Size,
    upem: f32,
    ascent: f32,
    descent: f32,
    line: f32,
    hint: Option<HintingInstance>,
    glyphs: HashMap<u32, Rc<Glyph>>,
}

#[derive(Default)]
pub struct Fonts {
    faces: HashMap<(String, u32), Option<Face>>,
    /// Font files in use, shared by all sizes.
    files: HashMap<String, Option<Arc<Vec<u8>>>>,
    /// Runs of characters that came from another font, by text and size.
    borrowed: HashMap<(Vec<char>, u32), Vec<Shaped>>,
    counter: u64,
}

fn system_folder() -> PathBuf {
    PathBuf::from(std::env::var_os("WINDIR").unwrap_or("C:\\Windows".into())).join("Fonts")
}

/// File of a `systemfont_name` font.
fn system_font(name: &str) -> Option<Vec<u8>> {
    let file = match name {
        "arial" => "arial.ttf",
        "segoe" | "segoeui" => "segoeui.ttf",
        "consolas" => "consola.ttf",
        "sansserif" => "micross.ttf",
        "cambria" => "cambria.ttc",
        "times" | "timesnewroman" => "times.ttf",
        "courier" | "couriernew" => "cour.ttf",
        "comicsans" | "comicsansms" => "comic.ttf",
        "trebuchet" | "trebuchetms" => "trebuc.ttf",
        "lucidaconsole" => "lucon.ttf",
        "palatino" => "pala.ttf",
        n if n.chars().all(|c| c.is_ascii_alphanumeric()) => &format!("{n}.ttf"),
        _ => return None,
    };
    std::fs::read(system_folder().join(file)).ok()
}

impl Face {
    fn new(data: Arc<Vec<u8>>, points: f32) -> Option<Self> {
        let shared: Arc<dyn AsRef<[u8]> + Send + Sync> = data.clone();
        let shaper = harfrust::Font::new(harfrust::font::Blob::from(shared), 0)?;
        let font = FontRef::from_index(&data, 0).ok()?;
        // The same rounding steps as the font library wallpapers were made with.
        let em = ((points * 64.0).round() * 300.0 / 72.0 + 0.5).floor() / 64.0;
        let head = font.head().ok()?;
        let upem = head.units_per_em() as f32;
        let k = em / upem;
        let hhea = font.hhea().ok()?;
        let (mut a, mut d, mut gap) = (hhea.ascender().to_i16(), hhea.descender().to_i16(), hhea.line_gap().to_i16());
        if let Ok(os2) = font.os2() {
            let typo = (os2.s_typo_ascender(), os2.s_typo_descender(), os2.s_typo_line_gap());
            if os2.fs_selection().bits() & 128 != 0 || ((a, d) == (0, 0) && (typo.0, typo.1) != (0, 0)) {
                (a, d, gap) = typo;
            } else if (a, d) == (0, 0) {
                (a, d, gap) = (os2.us_win_ascent() as i16, -(os2.us_win_descent() as i16), 0);
            }
        }
        let fixed = |units: i32| (units as f32 * k * 64.0).round() / 64.0;
        let line = (fixed(a as i32 - d as i32 + gap as i32) + 0.5).floor();
        let (ascent, descent) = (fixed(a as i32).ceil(), fixed(d as i32).floor());
        let size = Size::new(em);
        // Fonts whose hinting programs do nothing get automatic hinting.
        let table = |t: &[u8; 4]| font.table_data(Tag::new(t)).map_or(0, |d| d.len());
        let idle = font.glyf().is_ok() && table(b"fpgm") == 0 && table(b"prep") <= 7 && font.maxp().is_ok_and(|m| m.max_size_of_instructions().unwrap_or(0) == 0);
        let options = HintingOptions { engine: if idle { Engine::Auto(None) } else { Engine::AutoFallback }, ..Default::default() };
        let hint = HintingInstance::new(&font.outline_glyphs(), size, LocationRef::default(), options).ok();
        Some(Self { size, upem, ascent, descent, line, hint, glyphs: HashMap::new(), shaper, data })
    }

    fn font(&self) -> FontRef<'_> {
        FontRef::from_index(&self.data, 0).expect("checked when loaded")
    }

    fn has(&self, c: char) -> bool {
        self.font().charmap().map(c).is_some_and(|g| g.to_u32() != 0)
    }

    /// Picks and places the glyphs for a run of characters.
    fn shape(&mut self, text: &[char]) -> Vec<Shaped> {
        let mut buffer = harfrust::Buffer::new();
        for (i, c) in text.iter().enumerate() {
            buffer.push(*c as u32, i as u32);
        }
        buffer.guess_segment_properties();
        if harfrust::shape(&harfrust::ShaperFont::new(&self.shaper), &mut buffer, harfrust::ShapeOptions::new()).is_err() {
            return Vec::new();
        }
        let k = self.size.ppem().unwrap_or(0.0) / self.upem;
        let fixed = |units: i32| (units as f32 * k * 64.0).round() / 64.0;
        let mut out = Vec::with_capacity(buffer.len());
        for (info, pos) in buffer.glyph_infos().iter().zip(buffer.glyph_positions()) {
            let glyph = self.glyph(info.glyph_id);
            let plain = self.font().hmtx().ok().and_then(|h| h.advance(GlyphId::new(info.glyph_id))).unwrap_or(0) as i32;
            let advance = (glyph.advance + fixed(pos.x_advance - plain)).floor();
            out.push(Shaped { glyph, at: info.cluster as usize, advance, shift: [fixed(pos.x_offset).floor(), fixed(pos.y_offset).floor()] });
        }
        out
    }

    fn glyph(&mut self, id: u32) -> Rc<Glyph> {
        if let Some(g) = self.glyphs.get(&id) {
            return g.clone();
        }
        let g = Rc::new(self.draw(GlyphId::new(id)));
        self.glyphs.insert(id, g.clone());
        g
    }

    fn draw(&self, id: GlyphId) -> Glyph {
        let font = self.font();
        let outline = self.outline(&font, id, true);
        let em = self.size.ppem().unwrap_or(0.0);
        let advance = (font.hmtx().ok().and_then(|h| h.advance(id)).unwrap_or(0) as f32 * em / self.upem * 64.0).round() / 64.0;
        let mut shapes = vec![(outline, None)];
        let palettes = font.color_palettes();
        if let (Some(glyph), Some(palette)) = (font.color_glyphs().get_with_format(id, ColorGlyphFormat::ColrV0), palettes.get(0)) {
            let mut layers = Layers(Vec::new());
            let _ = glyph.paint(LocationRef::default(), &mut layers);
            let colors = palette.colors();
            shapes = layers
                .0
                .iter()
                .map(|(id, index, alpha)| {
                    let c = colors.get(*index as usize).map(|c| [c.red, c.green, c.blue, (c.alpha as f32 * alpha) as u8]);
                    (self.outline(&font, *id, false), Some(c.unwrap_or([0, 0, 0, 255])))
                })
                .collect();
        }
        let colored = shapes.iter().any(|s| s.1.is_some());
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for p in shapes.iter().flat_map(|s| s.0.0.iter()).flat_map(|c| c.points()) {
            (x0, y0, x1, y1) = (x0.min(p[0]), y0.min(p[1]), x1.max(p[0]), y1.max(p[1]));
        }
        if x0 > x1 || (x1 - x0).max(y1 - y0) > LIMIT {
            return Glyph { left: 0, top: 0, w: 0, h: 0, cover: Vec::new(), color: None, advance };
        }
        let (left, top) = (x0.floor(), y1.ceil());
        let (w, h) = ((x1.ceil() - left) as usize, (top - y0.floor()) as usize);
        let mut cover = vec![0u8; w * h];
        let mut pixels = if colored { vec![0u8; w * h * 4] } else { Vec::new() };
        for (outline, color) in &shapes {
            let mut r = Rasterizer::new(w, h);
            outline.fill(&mut r, left, top);
            r.for_each_pixel(|i, a| {
                let a = a.min(1.0);
                let Some(color) = color else {
                    cover[i] = (a * 255.0 + 0.5) as u8;
                    return;
                };
                let (src, dst) = (a * color[3] as f32 / 255.0, cover[i] as f32 / 255.0);
                let all = src + dst * (1.0 - src);
                if all > 0.0 {
                    for c in 0..3 {
                        let old = pixels[i * 4 + c] as f32;
                        pixels[i * 4 + c] = ((color[c] as f32 * src + old * dst * (1.0 - src)) / all + 0.5) as u8;
                    }
                }
                cover[i] = (all * 255.0 + 0.5) as u8;
                pixels[i * 4 + 3] = cover[i];
            });
        }
        Glyph { left: left as i32, top: top as i32, w, h, cover, color: colored.then_some(pixels), advance }
    }

    fn outline(&self, font: &FontRef, id: GlyphId, hinted: bool) -> Outline {
        let mut o = Outline::default();
        let Some(g) = font.outline_glyphs().get(id) else { return o };
        if let Some(h) = self.hint.as_ref().filter(|_| hinted) {
            if g.draw(DrawSettings::hinted(h, false), &mut o).is_ok() {
                return o;
            }
            // Broken hinting programs exist; the bare shape is still fine.
            o.0.clear();
        }
        let _ = g.draw(DrawSettings::unhinted(self.size, LocationRef::default()), &mut o);
        o
    }
}

#[derive(Clone, Copy)]
enum Cmd {
    Move([f32; 2]),
    Line([f32; 2]),
    Quad([f32; 2], [f32; 2]),
    Curve([f32; 2], [f32; 2], [f32; 2]),
    Close,
}

impl Cmd {
    fn points(self) -> impl Iterator<Item = [f32; 2]> {
        let p = match self {
            Self::Move(a) | Self::Line(a) => [Some(a), None, None],
            Self::Quad(a, b) => [Some(a), Some(b), None],
            Self::Curve(a, b, c) => [Some(a), Some(b), Some(c)],
            Self::Close => [None; 3],
        };
        p.into_iter().flatten()
    }
}

#[derive(Default)]
struct Outline(Vec<Cmd>);

impl OutlinePen for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.push(Cmd::Move([x, y]));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.push(Cmd::Line([x, y]));
    }
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        self.0.push(Cmd::Quad([cx, cy], [x, y]));
    }
    fn curve_to(&mut self, ax: f32, ay: f32, bx: f32, by: f32, x: f32, y: f32) {
        self.0.push(Cmd::Curve([ax, ay], [bx, by], [x, y]));
    }
    fn close(&mut self) {
        self.0.push(Cmd::Close);
    }
}

impl Outline {
    fn fill(&self, r: &mut Rasterizer, left: f32, top: f32) {
        let at = |p: [f32; 2]| point(p[0] - left, top - p[1]);
        let (mut start, mut last) = ([0.0; 2], [0.0; 2]);
        for c in &self.0 {
            match *c {
                Cmd::Move(p) => {
                    r.draw_line(at(last), at(start));
                    (start, last) = (p, p);
                }
                Cmd::Line(p) => {
                    r.draw_line(at(last), at(p));
                    last = p;
                }
                Cmd::Quad(a, p) => {
                    r.draw_quad(at(last), at(a), at(p));
                    last = p;
                }
                Cmd::Curve(a, b, p) => {
                    r.draw_cubic(at(last), at(a), at(b), at(p));
                    last = p;
                }
                Cmd::Close => {
                    r.draw_line(at(last), at(start));
                    last = start;
                }
            }
        }
        r.draw_line(at(last), at(start));
    }
}

/// Collects the flat layers of a coloured glyph.
struct Layers(Vec<(GlyphId, u16, f32)>);

impl ColorPainter for Layers {
    fn push_transform(&mut self, _: Transform) {}
    fn pop_transform(&mut self) {}
    fn push_clip_glyph(&mut self, _: GlyphId) {}
    fn push_clip_box(&mut self, _: BoundingBox<f32>) {}
    fn pop_clip(&mut self) {}
    fn fill(&mut self, _: Brush<'_>) {}
    fn fill_glyph(&mut self, id: GlyphId, _: Option<Transform>, brush: Brush<'_>) {
        if let Brush::Solid { palette_index, alpha } = brush {
            self.0.push((id, palette_index, alpha));
        }
    }
    fn push_layer(&mut self, _: CompositeMode) {}
    fn pop_layer(&mut self) {}
}

impl Shaped {
    fn right(&self) -> f32 {
        self.shift[0] + (self.glyph.left + self.glyph.w as i32) as f32
    }
}

#[derive(Default)]
struct Row {
    /// Glyphs with their pen position.
    glyphs: Vec<(f32, Shaped)>,
    width: f32,
    /// Ended because the next word did not fit.
    wrapped: bool,
}

impl Row {
    fn measure(&mut self) {
        self.width = self.glyphs.iter().map(|(x, g)| x + g.right()).fold(0.0, f32::max);
    }

    /// Spreads the words so that the line is `wide`.
    fn stretch(&mut self, wide: f32, space: impl Fn(&Shaped) -> bool) {
        self.measure();
        let gaps = self.glyphs.iter().filter(|g| space(&g.1)).count();
        let (extra, mut passed) = ((wide - self.width) / gaps.max(1) as f32, 0);
        for g in &mut self.glyphs {
            g.0 += (extra * passed as f32).round();
            passed += space(&g.1) as usize;
        }
    }

    /// Where the pen goes for one more glyph.
    fn pen(&self, g: &Shaped, spacing: f32) -> f32 {
        // A line starts where its first glyph has room to the left.
        self.glyphs.last().map_or(-g.glyph.left.min(0) as f32, |(x, last)| x + last.advance + spacing)
    }
}

impl Fonts {
    fn face(&mut self, files: &Source, name: &str, points: f32) -> Option<&mut Face> {
        let kept = &mut self.files;
        let mut load = |name: &str| {
            let read = || match name.strip_prefix("systemfont_") {
                Some(n) => system_font(&n.to_lowercase()),
                None => files.read(name),
            };
            let data = kept.entry(name.into()).or_insert_with(|| read().map(Arc::new)).clone()?;
            Face::new(data, points)
        };
        self.faces
            .entry((name.into(), points.to_bits()))
            .or_insert_with(|| load(name).or_else(|| load("systemfont_arial")))
            .as_mut()
    }

    /// Shapes characters the chosen font lacks with whichever system fonts have them.
    fn borrow(&mut self, run: &[char], points: f32) -> Vec<Shaped> {
        let key = (run.to_vec(), points.to_bits());
        if let Some(s) = self.borrowed.get(&key) {
            return s.clone();
        }
        if self.borrowed.len() > 256 {
            self.borrowed.clear();
        }
        let mut out: Vec<Shaped> = Vec::new();
        let mut left: Vec<bool> = vec![true; run.len()];
        // Pictographs come in colour; older symbols exist as plain ones, which text prefers.
        for (file, pictographs) in [(EMOJI, true)].into_iter().chain(FALLBACK.map(|f| (f, false))) {
            let suits = |c: char| !pictographs || c >= '\u{1F000}';
            if !(0..run.len()).any(|i| left[i] && suits(run[i])) {
                continue;
            }
            // Loaded only while needed: some of these are 20 MB.
            let Some(mut face) = std::fs::read(system_folder().join(file)).ok().and_then(|d| Face::new(d.into(), points)) else { continue };
            let mut i = 0;
            while i < run.len() {
                let n = (i..run.len()).take_while(|&j| left[j] && suits(run[j]) && face.has(run[j])).count();
                if n > 0 {
                    left[i..i + n].fill(false);
                    out.extend(face.shape(&run[i..i + n]).into_iter().map(|s| Shaped { at: s.at + i, ..s }));
                }
                i += n.max(1);
            }
        }
        out.sort_by_key(|s| s.at);
        self.borrowed.insert(key, out.clone());
        out
    }

    /// Glyphs for a paragraph, borrowing what the chosen font does not have.
    fn shape(&mut self, files: &Source, s: &Style, text: &[char]) -> Option<Vec<Shaped>> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < text.len() {
            let face = self.face(files, &s.font, s.points)?;
            let own = |face: &Face, c: char| c.is_whitespace() || face.has(c);
            let mine = own(face, text[i]);
            let n = text[i..].iter().take_while(|c| own(face, **c) == mine).count();
            let run = &text[i..i + n];
            let shaped = if mine { face.shape(run) } else { self.borrow(run, s.points) };
            out.extend(shaped.into_iter().map(|s| Shaped { at: s.at + i, ..s }));
            i += n;
        }
        Some(out)
    }

    fn rows(&mut self, files: &Source, s: &Style) -> Option<Vec<Row>> {
        let text: Vec<char> = s.text.trim_end_matches(['\n', '\r']).chars().filter(|c| *c == '\n' || !c.is_control()).collect();
        let mut rows: Vec<Row> = Vec::new();
        let full = |rows: &Vec<Row>| s.max_rows.is_some_and(|m| rows.len() >= m);
        let mut paragraphs = text.split(|c| *c == '\n').peekable();
        while let Some(chars) = paragraphs.next().filter(|_| !full(&rows)) {
            let glyphs = self.shape(files, s, chars)?;
            let space = |g: &Shaped| chars[g.at] == ' ';
            let mut i = 0;
            loop {
                let last = s.max_rows == Some(rows.len() + 1);
                let mut row = Row::default();
                let mut cut = false;
                while i < glyphs.len() {
                    let g = &glyphs[i];
                    if !(row.glyphs.is_empty() && chars[g.at].is_whitespace()) {
                        let x = row.pen(g, s.spacing[0]);
                        if s.max_width.is_some_and(|m| x + g.right() > m) && !row.glyphs.is_empty() {
                            cut = true;
                            break;
                        }
                        row.glyphs.push((x, g.clone()));
                    }
                    i += 1;
                }
                if cut && !last {
                    // Break at the last space, which disappears.
                    row.wrapped = true;
                    if let Some(n) = row.glyphs.iter().rposition(|g| space(&g.1)) {
                        i -= row.glyphs.len() - n - 1;
                        row.glyphs.truncate(n);
                    }
                }
                if last && s.ellipsis && (cut || paragraphs.peek().is_some()) {
                    let dots = self.shape(files, s, &['…'])?;
                    if let Some(d) = dots.first() {
                        while !row.glyphs.is_empty() && s.max_width.is_some_and(|m| row.pen(d, s.spacing[0]) + d.right() > m) {
                            row.glyphs.pop();
                        }
                        row.glyphs.push((row.pen(d, s.spacing[0]), d.clone()));
                    }
                }
                if s.justify && row.wrapped {
                    row.stretch(s.max_width.unwrap_or(0.0), space);
                }
                row.measure();
                rows.push(row);
                if !cut || last {
                    break;
                }
            }
        }
        Some(rows)
    }

    fn block(&mut self, files: &Source, s: &Style, color: V3) -> Result<Block> {
        let empty = || Block { style: s.clone(), ..Default::default() };
        let points_ok = s.points > 0.0 && s.points * 300.0 / 72.0 < LIMIT;
        if s.text.trim().is_empty() || !points_ok {
            return Ok(empty());
        }
        let rows = self.rows(files, s).ok_or("no usable font")?;
        let face = self.face(files, &s.font, s.points).ok_or("no usable font")?;
        let (ascent, descent, line) = (face.ascent, face.descent, face.line);
        let mut wide = rows.iter().map(|r| r.width).fold(0.0, f32::max);
        if wide <= 0.0 {
            return Ok(empty());
        }
        if let (true, Some(max)) = (s.justify, s.max_width) {
            wide = max;
        }
        let pitch = line + s.spacing[1];
        let pad = s.padding.map(|p| p.max(0.0).round());
        let (w, h) = ((wide + 2.0 * pad[0]).ceil(), (rows.len() as f32 * pitch + 2.0 * pad[1]).ceil().max(1.0));
        if w > LIMIT || h > LIMIT {
            return Err(format!("text is too big ({w}x{h})"));
        }
        let colored = rows.iter().flat_map(|r| &r.glyphs).any(|g| g.1.glyph.color.is_some());
        let step = if colored { 4 } else { 1 };
        let mut pixels = vec![0u8; w as usize * h as usize * step];
        let ink = color.map(|c| (c.clamp(0.0, 1.0) * 255.0 + 0.5) as u8);
        for (n, row) in rows.iter().enumerate() {
            let x = match s.horizontal.as_str() {
                "left" => 0.0,
                "right" => wide - row.width,
                _ => ((wide - row.width) * 0.5).floor(),
            };
            let base = (pad[1] + ascent + n as f32 * pitch).round() as i32;
            for (at, shaped) in &row.glyphs {
                let g = &shaped.glyph;
                let gx = (pad[0] + x + at + shaped.shift[0]).round() as i32 + g.left;
                let base = base - shaped.shift[1] as i32;
                for y in 0..g.h as i32 {
                    let py = base - g.top + y;
                    if py < 0 || py >= h as i32 {
                        continue;
                    }
                    for x in 0..g.w as i32 {
                        let (px, from) = (gx + x, y as usize * g.w + x as usize);
                        let a = g.cover[from] as u32;
                        if a == 0 || px < 0 || px >= w as i32 {
                            continue;
                        }
                        let to = (py as usize * w as usize + px as usize) * step;
                        if step == 1 {
                            let old = pixels[to] as u32;
                            pixels[to] = (a + old * (255 - a) / 255) as u8;
                        } else {
                            let c = g.color.as_ref().map_or(ink, |c| [c[from * 4], c[from * 4 + 1], c[from * 4 + 2]]);
                            pixels[to..to + 3].copy_from_slice(&c);
                            pixels[to + 3] = pixels[to + 3].max(a as u8);
                        }
                    }
                }
            }
        }
        // Text is centred on the letters without the space below the last line.
        let tall = (rows.len() as f32 - 1.0) * pitch + ascent;
        let top = match s.vertical.as_str() {
            "top" => 0.0,
            "bottom" => tall - descent,
            _ => tall * 0.5,
        };
        let side = match s.horizontal.as_str() {
            "left" => w * 0.5 - pad[0],
            "right" => pad[0] - w * 0.5,
            _ => 0.0,
        };
        self.counter += 1;
        Ok(Block { style: s.clone(), seen: None, width: w as u32, height: h as u32, pixels, colored, color, offset: [side, top + pad[1] - h * 0.5], rev: self.counter })
    }

    /// Brings a text layer's picture up to date. Reports a problem at most once per change.
    pub fn update(&mut self, files: &Source, o: &mut Object) -> Result<()> {
        let old = o.text.take().unwrap_or_default();
        if old.seen == Some(o.props.rev) && (!old.colored || old.color == o.color) {
            o.text = Some(old);
            return Ok(());
        }
        let p = &o.props;
        let pair = |k: &str| p.get(k).and_then(|v| v.vec()).map_or([0.0; 2], |(v, n)| [v[0], if n > 1 { v[1] } else { v[0] }]);
        let style = Style {
            text: p.text("text"),
            font: p.text("font"),
            points: p.num("pointsize", 32.0),
            padding: pair("padding"),
            spacing: pair("spacing"),
            horizontal: p.text("horizontalalign"),
            vertical: p.text("verticalalign"),
            max_width: p.flag("limitwidth", false).then(|| p.num("maxwidth", 500.0)).filter(|w| *w > 0.0),
            max_rows: p.flag("limitrows", false).then(|| p.num("maxrows", 1.0).max(1.0) as usize),
            ellipsis: p.flag("limituseellipsis", false),
            justify: p.flag("blockalign", false),
        };
        let rev = p.rev;
        let mut block = if old.seen.is_some() && old.style == style && (!old.colored || old.color == o.color) { Ok(old) } else { self.block(files, &style, o.color) };
        if let Ok(b) = &mut block {
            b.seen = Some(rev);
            o.size = [b.width as f32, b.height as f32];
        }
        let (block, result) = match block {
            Ok(b) => (b, Ok(())),
            Err(e) => (Block { style, seen: Some(rev), ..Default::default() }, Err(e)),
        };
        o.text = Some(block);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn style(text: &str) -> Style {
        Style { text: text.into(), font: "systemfont_arial".into(), points: 24.0, padding: [8.0; 2], ..Default::default() }
    }

    #[test]
    fn layout_rules() {
        let dir = std::env::temp_dir();
        let files = Source::open(&dir, &[]).unwrap();
        let mut f = Fonts::default();
        // 24 points are 100 pixels. Arial: ascent 0.905, descent 0.212, gap 0.033, H advance 0.722.
        let b = f.block(&files, &style("HH"), [1.0; 3]).unwrap();
        assert_eq!(b.height, 115 + 16);
        assert!((b.width as i32 - (72 + 65 + 16)).abs() <= 1, "{}", b.width);
        assert_eq!(b.offset, [0.0, 91.0 * 0.5 + 8.0 - 131.0 * 0.5]);
        // Glyphs per line.
        let rows = |f: &mut Fonts, s: &Style| f.rows(&files, s).unwrap().iter().map(|r| r.glyphs.len()).collect::<Vec<_>>();
        let mut s = style("HH HH HHH H");
        s.max_width = Some(230.0);
        assert_eq!(rows(&mut f, &s), [2, 2, 3, 1]);
        s.max_rows = Some(2);
        assert_eq!(rows(&mut f, &s), [2, 3]);
        s.ellipsis = true;
        assert_eq!(rows(&mut f, &s), [2, 2]);
        assert_eq!(rows(&mut f, &style(" a\r\n\n b\n")), [1, 0, 1]);
        // Characters missing from the font come from another one, coloured ones in colour.
        assert!(!f.block(&files, &style("日"), [1.0; 3]).unwrap().colored);
        assert!(f.block(&files, &style("a😀"), [1.0; 3]).unwrap().colored);
        assert_eq!(f.block(&files, &style(" \n "), [1.0; 3]).unwrap().rev, 0);
    }
}


#[cfg(test)]
#[test]
#[ignore = "prints which system fonts have a character, for finding out where a glyph came from"]
fn candidates() {
    let text: Vec<char> = std::env::var("CHARS").unwrap().chars().collect();
    let points: f32 = std::env::var("PT").unwrap().parse().unwrap();
    for f in std::fs::read_dir(system_folder()).unwrap().flatten() {
        let Some(mut face) = std::fs::read(f.path()).ok().and_then(|d| Face::new(d.into(), points)) else { continue };
        if !text.iter().all(|c| face.has(*c)) {
            continue;
        }
        let g = face.shape(&text);
        println!("{:?} {}", f.file_name(), g.iter().map(|g| format!("{}+{}/{} ", g.glyph.left, g.glyph.w, g.advance)).collect::<String>());
    }
}
