//! A box to type in that a hotkey brings up. It finds a wallpaper by name and shows it, and moves a lot on the way.
use super::installed::{matches, working};
use super::kit::*;
use super::library::Entry;
use super::look::{self, Look};
use super::*;
use egui::text::{CCursor, LayoutJob, TextWrapping};

/// The box without its list, with room around it for the shadow and for movement.
const WIDE: f32 = 680.0;
const BAR: f32 = 64.0;
const ROW: f32 = 60.0;
const ROWS: usize = 7;
const TOP: f32 = 24.0;
pub const SIZE: [f32; 2] = [WIDE + 96.0, TOP + BAR + ROW * ROWS as f32 + 72.0];

/// Seconds of folding up.
const END: f32 = 0.27;

struct Letter {
    c: char,
    id: u64,
    born: f64,
    /// Where it was drawn last, from the start of the line.
    x: f32,
}

#[derive(Default)]
pub struct State {
    text: String,
    letters: Vec<Letter>,
    /// Deleted letters that are still falling.
    fallen: Vec<Letter>,
    count: u64,
    found: Vec<Rc<Entry>>,
    /// Rows that are on their way out, with the height they were at.
    gone: Vec<(Rc<Entry>, f32, f64)>,
    made_of: Option<(u64, String)>,
    at: usize,
    /// The first row in view.
    top: usize,
    passes: u32,
    opened: f64,
    /// When the line was last empty, and when something was last typed.
    empty: f64,
    typed: f64,
    shaken: f64,
    chosen: Option<(Rc<Entry>, f64)>,
    /// The picture of the chosen row.
    spot: Option<Rect>,
    leaving: Option<f64>,
}

impl State {
    /// Folds up and then closes the window.
    pub fn leave(&mut self, now: f64) {
        self.leaving.get_or_insert(now);
    }
}

/// How many letters at the start and at the end stayed the same.
fn same(old: &[char], new: &[char]) -> (usize, usize) {
    let most = old.len().min(new.len());
    let start = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    (start, old.iter().rev().zip(new.iter().rev()).take_while(|(a, b)| a == b).count().min(most - start))
}

/// How well a name fits, smaller is better: it starts with the words, one of its words does, they are in it, or only in the tags.
fn rank(title: &str, find: &str) -> u8 {
    let t = title.to_lowercase();
    let word = |w: &str| t.split(|c: char| !c.is_alphanumeric()).any(|p| p.starts_with(w));
    if t.starts_with(find) {
        0
    } else if find.split_whitespace().all(word) {
        1
    } else if find.split_whitespace().all(|w| t.contains(w)) {
        2
    } else {
        3
    }
}

/// Which letters of a name were searched for. Both in capitals.
fn marks(name: &[char], find: &str) -> Vec<bool> {
    let mut on = vec![false; name.len()];
    for w in find.split_whitespace().map(|w| w.chars().collect::<Vec<_>>()) {
        for i in (0..=name.len().saturating_sub(w.len())).filter(|i| name[*i..].starts_with(&w)) {
            on[i..i + w.len()].fill(true);
        }
    }
    on
}

/// A name with the searched letters underlined.
fn marked(p: &Painter, name: &str, find: &str, plain: Color32, hit: Color32, width: f32) -> Arc<Galley> {
    let slab = look() == Look::Slab;
    let name: Vec<char> = cased(name).chars().collect();
    // One letter for each, so that the marks stay where they belong.
    let loud = |c: char| c.to_uppercase().next().unwrap_or(c);
    let on = if slab { marks(&name, &find.to_uppercase()) } else { marks(&name.iter().map(|c| loud(*c)).collect::<Vec<_>>(), &find.chars().map(loud).collect::<String>()) };
    let mut job = LayoutJob::default();
    let mut from = 0;
    for part in on.chunk_by(|a, b| a == b) {
        let (color, line) = if part[0] { (hit, if look() == Look::Minimal { Stroke::NONE } else { Stroke::new(2.0, hit) }) } else { (plain, Stroke::NONE) };
        let format = TextFormat { font_id: medium(14.0), extra_letter_spacing: if look() == Look::Minimal { 0.0 } else { 0.56 }, color, underline: line, ..Default::default() };
        job.append(&name[from..from + part.len()].iter().collect::<String>(), 0.0, format);
        from += part.len();
    }
    job.wrap = TextWrapping { max_width: width, max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
    p.layout_job(job)
}

fn between(a: Rect, b: Rect, t: f32) -> Rect {
    Rect::from_min_max(a.min.lerp(b.min, t), a.max.lerp(b.max, t))
}

impl App {
    fn find(&mut self, now: f64) {
        let s = &self.search;
        let text = s.text.trim().to_lowercase();
        let made = Some((self.library.version, text.clone()));
        if s.made_of == made {
            return;
        }
        let typed = s.made_of.as_ref().is_none_or(|m| m.1 != text);
        let grown = s.made_of.as_ref().is_some_and(|m| m.1.len() < text.len());
        let words: Vec<&str> = text.split_whitespace().collect();
        let favorite = |e: &Entry| self.set.favorites.contains(&e.key);
        let mut found: Vec<Rc<Entry>> = Vec::new();
        if !words.is_empty() {
            found.extend(self.library.all.iter().filter(|e| matches(e, &self.set.browser, favorite(e), &words)).cloned());
            found.sort_by_cached_key(|e| (rank(&e.p.title, &text), !favorite(e), e.p.title.to_lowercase()));
        }
        let s = &mut self.search;
        // Those that were in view fade where they are.
        for (i, e) in s.found.iter().enumerate().skip(s.top).take(ROWS) {
            if !found.iter().any(|f| f.key == e.key) {
                s.gone.push((e.clone(), (i - s.top) as f32 * ROW, now));
            }
        }
        let id = Id::unique("search");
        if s.found.len() != found.len() {
            kick(&self.ctx, id.with("count"), 1.0, 0.0, 0.35);
        }
        if grown && found.is_empty() && self.library.ready {
            s.shaken = now;
        }
        let pick = s.found.get(s.at).and_then(|e| found.iter().position(|f| f.key == e.key));
        // The best match is chosen after typing. When only the library changed, the choice stays.
        s.at = if typed { 0 } else { pick.unwrap_or(0) };
        (s.found, s.made_of) = (found, made);
        s.top = if typed { 0 } else { s.top.min(s.at) };
    }

    fn take(&mut self, e: &Rc<Entry>, now: f64) {
        self.use_card(e);
        if e.p.kind == formats::project::Kind::Application {
            self.search.shaken = now;
        } else {
            self.search.chosen = Some((e.clone(), now));
        }
    }

    pub fn search_page(&mut self, ui: &mut Ui) {
        let (p, ctx, id) = (pal(), ui.ctx().clone(), Id::unique("search"));
        let now = ctx.time();
        let view = (((ui.max_rect().height() - TOP - BAR - 40.0) / ROW) as usize).clamp(1, ROWS);
        let s = &mut self.search;
        s.passes += 1;
        if s.passes <= 2 {
            // The first picture takes longest; nothing of the movement should be lost to it.
            (s.opened, s.empty, s.typed, s.shaken) = (now, now + 0.2, now, now - 9.0);
        }
        if s.chosen.as_ref().is_some_and(|c| since(&ctx, c.1, 0.0, 0.46, EASE) >= 1.0) {
            s.leave(now);
        }
        if s.leaving.is_some_and(|t| since(&ctx, t, 0.0, END, EASE) >= 1.0) {
            self.switcher.close = true;
        }

        // ---- keys ----
        let mut enter = false;
        if s.leaving.is_some() || s.chosen.is_some() {
            ctx.input_mut(|i| i.events.clear());
        } else {
            let key = |m, k| ctx.input_mut(|i| i.count_and_consume_key(m, k)) as isize;
            let none = Modifiers::NONE;
            let back = key(Modifiers::SHIFT, Key::Tab);
            let by = key(none, Key::ArrowDown) + key(none, Key::Tab) - key(none, Key::ArrowUp) - back;
            let pages = key(none, Key::PageDown) - key(none, Key::PageUp);
            let before = (s.at as f32, s.top as f32);
            if let Some(last) = s.found.len().checked_sub(1) {
                // Single steps go around, pages stop at the end.
                s.at = (s.at as isize + by).rem_euclid(last as isize + 1) as usize;
                s.at = (s.at as isize + pages * view as isize).clamp(0, last as isize) as usize;
                if by != 0 || pages != 0 {
                    s.top = s.top.clamp((s.at + 1).saturating_sub(view), s.at);
                }
                let wheel = ctx.input(|i| i.smooth_scroll_delta().y);
                let turned = ctx.data_mut(|d| {
                    let sum = d.get_temp_mut_or(id.with("wheel"), 0.0f32);
                    *sum += wheel;
                    let rows = (*sum / ROW).trunc();
                    *sum -= rows * ROW;
                    rows as isize
                });
                if turned != 0 {
                    s.top = (s.top as isize - turned).clamp(0, (last + 1).saturating_sub(view) as isize) as usize;
                    s.at = s.at.clamp(s.top, (s.top + view - 1).min(last));
                }
            }
            // From one end of a long list to the other, only the last part of the way is shown.
            let way = s.top as f32 - before.1;
            if way.abs() > view as f32 {
                let from = s.top as f32 - way.signum() * view as f32;
                kick(&ctx, id.with("scroll"), from * ROW, s.top as f32 * ROW, 0.28);
                for (what, secs) in [("first", 0.15), ("second", 0.32)] {
                    kick(&ctx, id.with(what), (from + before.0 - before.1) * ROW, s.at as f32 * ROW, secs);
                }
            }
            enter = key(none, Key::Enter) > 0;
            if key(none, Key::Escape) > 0 {
                s.leave(now);
            }
        }

        // ---- the box ----
        // It starts as a block, opens to the sides, and goes the same way back.
        let fold = s.leaving.map_or(0.0, |t| since(&ctx, t, 0.0, 0.19, SLIDE));
        let small = s.leaving.map_or(0.0, |t| since(&ctx, t, 0.14, END - 0.14, EASE));
        let scale = since(&ctx, s.opened, 0.0, 0.16, LIFT) * (1.0 - small);
        let open = since(&ctx, s.opened, 0.1, 0.42, SOFT) * (1.0 - fold);
        let slab = look() == Look::Slab;
        let (minimal, terminal) = (look() == Look::Minimal, look() == Look::Terminal);
        let shake = 1.0 - since(&ctx, s.shaken, 0.0, 0.4, EASE);
        let dx = ((now - s.shaken) as f32 * 45.0).sin() * 10.0 * shake;
        let mid = pos2(ui.max_rect().center().x + dx, ui.max_rect().min.y + TOP + BAR / 2.0);
        let full = Rect::from_center_size(mid, vec2(WIDE, BAR));
        let bar = match look() {
            Look::Slab => Rect::from_center_size(mid, vec2(BAR + (WIDE - BAR) * open, BAR) * scale),
            // Has its size from the start. It fades in and comes closer, and goes the same way.
            Look::Minimal => full,
            // Like a screen that is switched on: a line first, then all of it.
            Look::Terminal => Rect::from_center_size(mid, vec2(WIDE * scale, 3.0 + (BAR - 3.0) * open.min(1.0))),
        };
        let base = ui.painter().clone();
        let scale = if look() == Look::Slab { scale } else { 1.0 };
        let mut there = 1.0;
        if minimal {
            there = since(&ctx, s.opened, 0.0, 0.2, EASE) * (1.0 - s.leaving.map_or(0.0, |t| since(&ctx, t, 0.0, 0.2, EASE)));
            let near = since(&ctx, s.opened, 0.0, 0.34, SPRING) * (1.0 - 0.6 * (1.0 - there) * s.leaving.is_some() as u8 as f32);
            let k = 0.94 + 0.06 * near;
            ctx.set_transform_layer(ui.layer_id(), if k == 1.0 { emath::TSTransform::IDENTITY } else { emath::TSTransform::new(full.center().to_vec2() * (1.0 - k), k) });
        }
        let fold = if minimal { 0.0 } else { fold };
        // The height of the list is only known after the typing.
        let below = base.add(Shape::Noop);

        // ---- the line ----
        let line = Rect::from_min_max(pos2(full.min.x + BAR, full.min.y), pos2(full.max.x - 74.0, full.max.y));
        let clip = bar.shrink(if minimal { 0.0 } else { 2.0 }).intersect(ui.clip_rect());
        let mut child = ui.new_child(UiBuilder::new().max_rect(line).layout(egui::Layout::left_to_right(Align::Center)));
        child.set_clip_rect(clip);
        // The letters and the cursor are drawn here instead, one by one.
        child.visuals_mut().text_cursor.stroke = Stroke::NONE;
        child.visuals_mut().text_cursor.blink = false;
        let edit = TextEdit::singleline(&mut s.text).id(id.with("line")).frame(Frame::NONE).font(font(22.0)).text_color(Color32::TRANSPARENT).desired_width(line.width()).char_limit(80);
        let out = edit.show(&mut child);
        let typing = &out.response.response;
        if !typing.has_focus() {
            typing.request_focus();
        }
        typing.clone().accessible_name("Search");
        let from = out.galley_pos - line.min;
        let place = |i: usize| from.x + out.galley.pos_from_cursor(CCursor::new(i)).min.x;
        let new: Vec<char> = s.text.chars().collect();
        let old: Vec<char> = s.letters.iter().map(|l| l.c).collect();
        if new != old {
            let (start, end) = same(&old, &new);
            let out = s.letters.splice(start..old.len() - end, []).collect::<Vec<_>>();
            s.fallen.extend(out.into_iter().map(|l| Letter { born: now, ..l }));
            for (n, i) in (start..new.len() - end).enumerate() {
                s.count += 1;
                // What was pasted comes in as a wave.
                s.letters.insert(i, Letter { c: new[i], id: s.count, born: now + (n as f64 * 0.018).min(0.4), x: place(i) });
            }
            if new.is_empty() {
                s.empty = now + 0.08;
            }
            s.typed = now;
        }
        let paint = base.with_clip_rect(clip);
        let high = out.galley.size().y;
        let letter = |c: char, color: Color32| paint.layout_no_wrap(c.to_string(), font(22.0), color);
        if s.letters.is_empty() {
            // Not under the cursor.
            let mut x = line.min.x + from.x + if minimal { 5.0 } else { 0.0 };
            for (i, c) in recased("Search your wallpapers", look()).chars().enumerate() {
                let t = since(&ctx, s.empty, if minimal { 0.0 } else { i as f32 * 0.012 }, 0.3, RISE);
                let g = letter(c, p.soft.gamma_multiply(t));
                let w = g.size().x;
                paint.galley(pos2(x, line.min.y + from.y + if look() == Look::Slab { 14.0 * (1.0 - t) } else { 0.0 }), g, p.soft);
                x += w;
            }
        }
        for (i, l) in s.letters.iter_mut().enumerate() {
            // Letters behind something typed in the middle make room.
            l.x = follow(&ctx, id.with(("letter", l.id)), place(i), 0.14, LIFT);
            let at = line.min + vec2(l.x, from.y);
            if minimal {
                let t = since(&ctx, l.born, 0.0, 0.18, EASE);
                let color = p.ink.gamma_multiply(t);
                paint.galley(at + vec2(0.0, 5.0 * (1.0 - t)), letter(l.c, color), color);
                continue;
            }
            let up = if terminal { 1.0 } else { since(&ctx, l.born, 0.04, 0.3, SPRING) };
            let color = mix(p.accent, p.ink, since(&ctx, l.born, 0.12, 0.3, EASE));
            if now >= l.born {
                paint.galley(at + vec2(0.0, 12.0 * (1.0 - up)), letter(l.c, color), color);
            }
            // Each one comes out from behind a block that drops away.
            let drop = since(&ctx, l.born, 0.03, 0.2, SLIDE);
            if drop < 1.0 && now >= l.born && !l.c.is_whitespace() {
                paint.rect_filled(Rect::from_min_max(at + vec2(0.0, high * drop), at + vec2(place(i + 1) - place(i), high)), 0.0, p.accent);
            }
        }
        s.fallen.retain(|l| since(&ctx, l.born, 0.0, 0.34, EASE) < 1.0);
        for l in &s.fallen {
            let t = (now - l.born) as f32 / 0.34;
            if !slab {
                // Fades where it was, or is gone at once.
                let color = p.ink.gamma_multiply((1.0 - 2.5 * t).max(0.0));
                if minimal {
                    paint.galley(line.min + vec2(l.x, from.y), letter(l.c, color), color);
                }
                continue;
            }
            let at = line.min + vec2(l.x + ((l.id * 37 % 9) as f32 - 4.0) * 5.0 * t, from.y - 26.0 * t + 80.0 * t * t);
            let color = p.deep.gamma_multiply(1.0 - t * t);
            paint.galley(at, letter(l.c, color), color);
        }
        // The cursor leaves a trail when it jumps.
        let at = place(out.cursor_range.map_or(new.len(), |r| r.primary.index.0));
        let (a, b) = (follow(&ctx, id.with("cursor"), at, 0.07, LIFT), follow(&ctx, id.with("trail"), at, 0.2, LIFT));
        let idle = (now - s.typed).max(0.0) % 1.06;
        ctx.request_repaint_after(Duration::from_secs_f64(if idle < 0.6 { 0.6 - idle } else { 1.06 - idle } + 0.005));
        if minimal {
            // Comes and goes softly.
            let blink = if idle < 0.5 { 1.0 } else if idle < 0.68 { 1.0 - (idle - 0.5) / 0.18 } else if idle < 0.88 { 0.0 } else { (idle - 0.88) / 0.18 } as f32;
            if motion() && idle > 0.45 {
                ctx.request_repaint();
            }
            let r = Rect::from_center_size(pos2(line.min.x + a + 1.0, line.center().y), vec2(2.0, 27.0));
            look::gliding(&paint, r, 1.0, p.accent.gamma_multiply(if motion() { blink } else { (idle < 0.6) as u8 as f32 }), Stroke::NONE);
        } else if terminal {
            if idle < 0.6 {
                paint.rect_filled(Rect::from_x_y_ranges(line.min.x + at + 1.0..=line.min.x + at + 13.0, line.center().y - 14.0..=line.center().y + 13.0), 0.0, p.accent);
            }
        } else if idle < 0.6 {
            let tall = 30.0 * since(&ctx, s.opened, 0.3, 0.25, SPRING);
            let mid = line.center().y;
            paint.rect_filled(Rect::from_x_y_ranges(line.min.x + a.min(b)..=line.min.x + a.max(b) + 3.0, mid - tall / 2.0..=mid + tall / 2.0), 0.0, p.accent);
        }

        // ---- the list ----
        self.find(now);
        let s = &mut self.search;
        let some = !s.text.trim().is_empty();
        let rows = if some && s.found.is_empty() { 1 } else { s.found.len().min(view) };
        // In Minimal there is as much room above and below the rows as beside them.
        let pad = if minimal && rows > 0 { 3.0 } else { 0.0 };
        let tall = follow(&ctx, id.with("tall"), rows as f32 * ROW + pad * 2.0, 0.36, SOFT).max(0.0) * (1.0 - fold);
        let whole = Rect::from_min_max(bar.min, bar.max + vec2(0.0, tall));
        let inner = whole.shrink(if slab { 2.0 } else { 1.0 });
        let list = Rect::from_min_max(pos2(inner.min.x, bar.max.y), inner.max).intersect(ui.clip_rect());
        let origin = pos2(full.min.x, full.max.y + pad);
        let paint = base.with_clip_rect(list);
        let scroll = follow(&ctx, id.with("scroll"), s.top as f32 * ROW, 0.28, LIFT);
        let flood = s.chosen.as_ref().map_or(0.0, |c| since(&ctx, c.1, 0.0, 0.26, LIFT));
        // The highlight stretches on its way, because its back edge follows a little later.
        let to = s.at as f32 * ROW;
        let (a, b) = match look() {
            Look::Slab => (follow(&ctx, id.with("first"), to, 0.15, LIFT) - scroll, follow(&ctx, id.with("second"), to, 0.32, LIFT) - scroll),
            Look::Minimal => [follow(&ctx, id.with("first"), to, 0.22, LIFT) - scroll; 2].into(),
            Look::Terminal => (to - scroll, to - scroll),
        };
        let mut block = Rect::NOTHING;
        if !s.found.is_empty() {
            let come = appear(&ctx, id.with("block"), 0.04, 0.32, LIFT);
            let wide = if minimal { WIDE } else { WIDE * come };
            block = Rect::from_min_max(origin + vec2(0.0, a.min(b)), origin + vec2(wide, a.max(b) + ROW));
            if minimal {
                // Lies in the box with the same distance to every side, so its corners are rounder by as much less.
                block = block.shrink2(vec2(6.0, 3.0));
                let mut paint = paint.clone();
                paint.multiply_opacity(come * (1.0 - flood));
                look::key(&paint, block, 1.0, 0.0, 0.0);
            } else {
                block = between(block, whole, flood);
                paint.rect_filled(block, 0.0, p.accent);
            }
        } else if some {
            let t = appear(&ctx, id.with("nothing"), if slab { 0.05 } else { 0.12 }, 0.3, RISE);
            let ready = self.library.ready;
            let g = caps(&paint, if ready { "Nothing matches" } else { "Looking for wallpapers" }, medium(14.0), p.soft.gamma_multiply(t), 400.0, 1);
            paint.galley(origin + vec2(BAR + if slab { 14.0 * (1.0 - t) } else { 0.0 }, (ROW - g.size().y) / 2.0), g, p.soft);
            if !ready {
                let mut ui = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_size(origin + vec2(WIDE - 110.0, 12.0), vec2(90.0, 40.0))));
                ui.set_clip_rect(list);
                working(&mut ui);
            }
        }

        let s = &mut self.search;
        s.gone.retain(|g| since(&ctx, g.2, 0.0, 0.12, EASE) < 1.0);
        let gone: Vec<_> = s.gone.iter().map(|(e, y, t)| (e.clone(), *y, since(&ctx, *t, 0.0, 0.12, EASE))).collect();
        let (found, find, spot, busy) = (s.found.clone(), s.text.clone(), s.spot, s.chosen.is_some() || s.leaving.is_some());
        for (e, y, t) in gone {
            let mut paint = paint.clone();
            paint.multiply_opacity(1.0 - t);
            let g = marked(&paint, &e.p.title, "", p.soft, p.soft, WIDE - 230.0);
            paint.galley(origin + vec2(76.0 - if slab { 24.0 * t } else { 0.0 }, y + (ROW - g.size().y) / 2.0), g, p.soft);
        }
        let on = self.shown().map(|s| s.folder.clone());
        let turned = if minimal { look::key_word(p) } else { p.on };
        let mut click = None;
        let moved = ctx.input(|i| i.pointer.is_moving());
        let range = (scroll / ROW).floor().max(0.0) as usize..((scroll + tall) / ROW).ceil() as usize;
        for (i, e) in found.iter().enumerate().take(range.end).skip(range.start) {
            let row = id.with(&e.key);
            let y = follow(&ctx, row.with("y"), i as f32 * ROW, 0.35, LIFT) - scroll;
            let rect = Rect::from_min_size(origin + vec2(0.0, y), vec2(WIDE, ROW));
            if !busy {
                let r = ui.interact(rect.intersect(list), row, Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
                r.widget_info(|| WidgetInfo::selected(Role::Button, true, i == self.search.at, &e.p.title));
                if r.hovered() && moved {
                    self.search.at = i;
                }
                if r.clicked() {
                    click = Some(e.clone());
                }
            }
            let picked = i == self.search.at;
            let t = appear(&ctx, row.with("in"), i.saturating_sub(self.search.top) as f32 * 0.03, 0.4, RISE);
            let sel = follow(&ctx, row.with("sel"), picked as u8 as f32, 0.28, SPRING);
            let mut paint = paint.clone();
            paint.multiply_opacity(t);
            let x = if slab { 34.0 * (1.0 - t) } else { 0.0 };
            let y = if minimal { 6.0 * (1.0 - t) } else { 0.0 };
            // Only Slab makes the chosen one larger.
            let (sel, grown) = if slab { (sel, 8.0 * sel) } else { (picked as u8 as f32, 0.0) };
            let image = Rect::from_center_size(rect.min + vec2(38.0 + x, ROW / 2.0 + y), Vec2::splat(42.0 + grown));
            let shift = match look() {
                Look::Slab => 7.0 * sel,
                Look::Minimal => 0.0,
                Look::Terminal => 16.0 * sel,
            };
            // The words turn over where the highlight passes.
            let over = paint.with_clip_rect(block.intersect(list));
            let is_on = on.as_deref() == Some(&e.key);
            for (paint, plain, hit, quiet) in [(&paint, p.ink, p.deep, p.soft), (&over, turned, turned, turned)] {
                let g = marked(paint, &e.p.title, &find, plain, hit, WIDE - 230.0);
                paint.galley(rect.min + vec2(76.0 + x + shift, (ROW - g.size().y) / 2.0 + y), g, plain);
                let kind = recased(if is_on { "On now" } else if e.p.preset { "Preset" } else { e.p.kind.label() }, look());
                let g = caps(paint, &kind, font(11.0), if is_on { hit } else { quiet }, 100.0, 1);
                paint.galley(pos2(rect.max.x - 20.0 - x - 28.0 * sel - g.size().x, rect.center().y - g.size().y / 2.0 + y), g, quiet);
            }
            if terminal && picked {
                let g = plain(&paint, ">", medium(14.0), p.on, 20.0, 1);
                paint.galley(pos2(rect.min.x + 74.0, rect.center().y - g.size().y / 2.0), g, p.on);
            }
            morph(&over, row.with("enter"), pos2(rect.max.x - 27.0, rect.center().y + y), 13.0, if picked { ENTER } else { EMPTY }, turned, false);
            paint.rect_filled(image, look::corner(image), p.surface);
            let moves = picked && e.p.preview.as_ref().is_some_and(|f| f.extension().is_some_and(|x| x.eq_ignore_ascii_case("gif")));
            self.picture(&ctx, &paint.with_clip_rect(image.intersect(list)), row, image, e, moves);
            match look() {
                Look::Slab => _ = paint.rect_stroke(image, 0.0, Stroke::new(2.0, mix(p.ink, p.on, sel)), StrokeKind::Inside),
                Look::Minimal => rim(&paint, image, 0.0, 0.0),
                Look::Terminal => _ = paint.rect_stroke(image, 0.0, Stroke::new(1.0, if picked { p.on } else { look::veil(0.45) }), StrokeKind::Inside),
            }
            if picked && !busy {
                self.search.spot = Some(image);
            }
        }
        // Where the list goes on.
        if found.len() > view && !busy {
            let track = list.height() - 8.0;
            let long = (track * view as f32 / found.len() as f32).max(18.0);
            let y = list.min.y + 4.0 + (track - long) * (scroll / ((found.len() - view) as f32 * ROW)).clamp(0.0, 1.0);
            if minimal {
                let r = Rect::from_min_size(pos2(full.max.x - 5.0, y.min(list.max.y - long - 8.0)), vec2(3.0, long));
                look::gliding(&paint, r, 1.5, look::veil(0.4), Stroke::NONE);
            } else {
                paint.rect_filled(Rect::from_min_size(pos2(full.max.x - 8.0, y), vec2(4.0, long)), 0.0, p.ink);
            }
        }

        // ---- on top ----
        let paint = base.with_clip_rect(clip);
        if some && self.library.ready {
            let jump = follow(&ctx, id.with("count"), 0.0, 0.35, SPRING);
            let g = plain(&paint, &found.len().to_string(), font(13.0), if slab { mix(p.soft, p.accent, jump) } else { p.soft }, 60.0, 1);
            paint.galley(pos2(full.max.x - 24.0 - g.size().x, full.center().y - g.size().y / 2.0 - if slab { 7.0 * jump } else { 0.0 }), g, p.soft);
        }
        if tall > 1.0 {
            base.with_clip_rect(inner).hline(whole.x_range(), bar.max.y, look::edge());
        }
        // It stays where it is while the box closes over it in Terminal.
        let block = Rect::from_min_size(if terminal { pos2(bar.min.x, full.min.y) } else { bar.min }, Vec2::splat(BAR * scale));
        let mut color = p.ink;
        if let Some((e, t)) = self.search.chosen.clone() {
            // The picture of what was chosen grows until it fills the box, and is folded up with it.
            let grow = since(&ctx, t, 0.05, 0.33, SLIDE);
            let image = between(spot.unwrap_or(whole), whole, grow);
            let film = e.p.preview.as_ref().is_some_and(|f| f.extension().is_some_and(|x| x.eq_ignore_ascii_case("gif")));
            self.picture(&ctx, &base.with_clip_rect(image.intersect(inner)), id.with(&e.key), image, &e, film);
            let side = follow(&ctx, id.with("check"), 1.0, 0.2, LIFT) * flood;
            if minimal {
                base.circle_filled(block.center(), 17.0 * side, p.accent);
            } else {
                let r = Rect::from_min_size(block.min, vec2(block.width() * side, block.height()));
                base.rect_filled(if terminal { r.intersect(whole) } else { r }, 0.0, p.accent);
            }
            color = p.on;
        }
        let what = if self.search.passes < 4 || !minimal && self.search.leaving.is_some() && self.search.chosen.is_none() {
            EMPTY
        } else if self.search.chosen.is_some() {
            CHECK
        } else {
            SEARCH
        };
        morph(&base.with_clip_rect(whole), id.with("icon"), block.center(), if minimal { if what == CHECK { 13.0 } else { 18.0 } } else { 22.0 * scale.max(0.3) }, what, if minimal && what == SEARCH { p.soft } else { color }, false);
        let border = mix(p.ink, p.accent, flood);
        match look() {
            Look::Slab => _ = base.rect_stroke(whole, 0.0, Stroke::new(2.0 * scale, border), StrokeKind::Inside),
            Look::Minimal => look::gliding(&base, whole, look::ROUND, Color32::TRANSPARENT, look::edge()),
            Look::Terminal => _ = base.rect_stroke(whole, 0.0, Stroke::new(1.0, p.ink), StrokeKind::Inside),
        }
        let shadow = 8.0 * since(&ctx, self.search.opened, 0.34, 0.32, SPRING) * (1.0 - fold);
        let under = match look() {
            Look::Slab => Shape::rect_filled(whole.translate(Vec2::splat(shadow)), 0.0, p.accent),
            // Ends before the window does, which would cut it off.
            Look::Minimal => look::shadow(20.0).as_shape(whole, look::ROUND).into(),
            Look::Terminal => Shape::Noop,
        };
        let back = epaint::RectShape::filled(whole, if minimal { look::ROUND } else { 0.0 }, p.paper).with_round_to_pixels(!minimal);
        base.set(below, Shape::Vec(vec![under, back.into()]));
        if there < 1.0 {
            // The box fades as one picture, so that nothing shows through anything else.
            let mut m = Mesh::with_texture(paint::FADE);
            m.add_rect_with_uv(base.clip_rect().expand(99.0), Rect::from_min_max(epaint::WHITE_UV, epaint::WHITE_UV), Color32::from_black_alpha(((1.0 - there) * 255.0).round() as u8));
            base.add(m);
        }

        if ctx.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|at| !whole.contains(at))) {
            self.search.leave(now);
        }
        if let Some(e) = click.or(found.get(self.search.at).filter(|_| enter).cloned()) {
            self.take(&e, now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing() {
        let c = |s: &str| s.chars().collect::<Vec<_>>();
        for (old, new, want) in [("", "a", (0, 0)), ("ab", "abc", (2, 0)), ("abc", "ac", (1, 1)), ("aa", "aaa", (2, 0)), ("aaa", "aa", (2, 0)), ("abc", "xyz", (0, 0)), ("ab", "ab", (2, 0))] {
            assert_eq!(same(&c(old), &c(new)), want, "{old} {new}");
        }
    }

    #[test]
    fn best_first() {
        let r = |t| rank(t, "red sky");
        assert_eq!([r("Red Sky at night"), r("The sky is red"), r("Bored skyline"), r("Blue")], [0, 1, 2, 3]);
    }

    #[test]
    fn found_letters() {
        let m = |name: &str, find: &str| marks(&name.chars().collect::<Vec<_>>(), find).into_iter().map(|b| if b { '#' } else { '.' }).collect::<String>();
        assert_eq!(m("SEA OF SEASONS", "SEA SO"), "###....#####..");
        assert_eq!(m("AB", "ABC"), "..");
        assert_eq!(m("", "A"), "");
        assert_eq!(m("AB", ""), "..");
    }
}
