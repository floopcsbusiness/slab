//! Making wallpapers, and changing the ones made here.
use super::details::{flat, switch};
use super::installed::{Tile, cards, working};
use super::kit::*;
use super::library::Origin;
use super::*;
use crate::make::{self, Ready};
use egui::{Align, Layout};
use engine::pass::Spectrum;
use engine::scene::{Options, Scene};
use engine::shader::{Dial, DialKind, dials};
use engine::value::Val;
use engine::world::{Input, Kind as Sort, Slot, World};
use formats::json::{self, Value};
use formats::project::{Kind, Project};
use formats::source::Source;
use serde_json::json;
use std::collections::HashMap;
use windows::Win32::Graphics::Direct3D11::ID3D11ShaderResourceView;

/// The scene being edited, as the painter knows it.
pub const VIEW: TextureId = TextureId::User(1);

#[derive(Default)]
pub struct State {
    /// A new picture of the scene, for the painter.
    pub seen: Option<ID3D11ShaderResourceView>,
    work: Option<Work>,
    /// A wallpaper that is being made.
    busy: Option<Receiver<Result<PathBuf>>>,
    address: Option<String>,
    /// Which layer, effect, pass and slot the next picture is for.
    slot: (i64, usize, usize, usize),
    /// The original's shared files, and what they offer.
    assets: Option<PathBuf>,
    known: bool,
    effects: Rc<Vec<(String, String)>>,
    ready: Rc<Vec<Ready>>,
    fonts: Rc<Vec<(String, String)>>,
    dials: HashMap<String, Rc<Vec<Vec<Dial>>>>,
}

/// An open wallpaper.
struct Work {
    dir: PathBuf,
    kind: Kind,
    file: String,
    project: Value,
    scene: Value,
    /// Both as they are on the disk.
    saved: (Value, Value),
    live: Option<Scene>,
    /// The scene has to be loaded again to show the last change.
    stale: bool,
    problem: Option<String>,
    size: [u32; 2],
    last: Instant,
    pick: Option<i64>,
    /// The effect whose settings are open.
    effect: Option<usize>,
    undo: Vec<Value>,
    redo: Vec<Value>,
    /// What was changed last and when; dragging a slider is one step.
    changing: (String, f64),
}

const BLENDS: [&str; 33] = [
    "Normal", "Darken", "Multiply", "Color burn", "Subtract", "Minimum", "Lighten", "Screen", "Color dodge", "Add", "Maximum", "Overlay", "Soft light", "Hard light", "Vivid light", "Linear light", "Pin light",
    "Hard mix", "Difference", "Exclusion", "Subtract 2", "Reflect", "Glow", "Phoenix", "Average", "Negation", "Hue", "Saturation", "Color", "Luminosity", "Tint", "Add over", "Strengthen",
];

/// A value that may be wrapped together with a script, an animation or a user's choice.
fn bare(v: &Value) -> &Value {
    if v.is_object() { &v["value"] } else { v }
}

fn put(o: &mut Value, key: &str, v: Value) {
    match o.get_mut(key) {
        Some(old) if old.is_object() => old["value"] = v,
        _ => o[key] = v,
    }
}

fn three(v: [f32; 3]) -> Value {
    format!("{:.5} {:.5} {:.5}", v[0], v[1], v[2]).into()
}

fn number(v: f64) -> Value {
    json!((v * 1e5).round() / 1e5)
}

/// A step that leaves about three digits.
fn step(low: f64, high: f64) -> f64 {
    10f64.powf(((high - low).max(1e-6).log10()).floor() - 2.0).min(1.0)
}

/// A slider with its name. Returns the new value when it was moved.
fn dial(ui: &mut Ui, words: &str, v: f64, low: f64, high: f64, normal: Option<f64>) -> Option<f64> {
    // Values from elsewhere may lie outside.
    let (low, high) = (low.min(v), high.max(v));
    let mut new = v;
    labelled(ui, words, |ui| slider(ui, &mut new, low..=high, step(low, high), normal, words).changed()).then_some(new)
}

impl Work {
    fn open(dir: &Path) -> Result<Self> {
        let p = Project::load(dir)?;
        let read = |f: &str| -> Result<Value> { json::parse(&std::fs::read(dir.join(f)).map_err(|e| format!("{f}: {e}"))?) };
        let project = read("project.json")?;
        let scene = if p.kind == Kind::Scene { read(&p.file)? } else { Value::Null };
        Ok(Self {
            dir: dir.into(),
            kind: p.kind,
            file: p.file,
            saved: (project.clone(), scene.clone()),
            project,
            scene,
            live: None,
            stale: true,
            problem: None,
            size: [0; 2],
            last: Instant::now(),
            pick: None,
            effect: None,
            undo: Vec::new(),
            redo: Vec::new(),
            changing: Default::default(),
        })
    }

    fn objects(&self) -> &[Value] {
        self.scene["objects"].as_array().map_or(&[], |a| a)
    }

    fn at(&self, id: i64) -> Option<usize> {
        self.objects().iter().position(|o| json::num(&o["id"]) == Some(id as f64))
    }

    fn canvas(&self) -> [f64; 2] {
        let p = &self.scene["general"]["orthogonalprojection"];
        ["width", "height"].map(|k| json::num(&p[k]).filter(|v| *v > 0.0)).map(|v| v.unwrap_or(0.0)).map(|v| if v > 0.0 { v } else { 1080.0 })
    }

    /// Remembers how it was, for undoing.
    fn mark(&mut self, tag: &str, now: f64) {
        if self.changing.0 != tag || now - self.changing.1 > 0.8 {
            self.undo.push(self.scene.clone());
            self.redo.clear();
            if self.undo.len() > 100 {
                self.undo.remove(0);
            }
        }
        self.changing = (tag.into(), now);
    }

    fn back(&mut self, again: bool) {
        let (from, to) = if again { (&mut self.redo, &mut self.undo) } else { (&mut self.undo, &mut self.redo) };
        if let Some(s) = from.pop() {
            to.push(std::mem::replace(&mut self.scene, s));
            (self.stale, self.changing) = (true, Default::default());
            self.pick = self.pick.filter(|p| self.at(*p).is_some());
        }
    }

    /// Changes the running scene without loading it again.
    fn tell(&self, id: i64, slot: impl FnOnce(usize) -> Slot, v: &Value) {
        let Some(s) = &self.live else { return };
        let mut w = s.world.borrow_mut();
        if let (Some(i), Some(v)) = (w.objects.iter().position(|o| o.id == id && o.alive), Val::from_json(v)) {
            w.set(&slot(i), v);
        }
    }

    fn set(&mut self, id: i64, key: &str, v: Value, now: f64) {
        let Some(i) = self.at(id) else { return };
        self.mark(&format!("{id} {key}"), now);
        put(&mut self.scene["objects"][i], key, v.clone());
        self.tell(id, |i| Slot::Object(i, key.into()), &v);
    }

    fn set_general(&mut self, key: &str, v: Value, now: f64) {
        self.mark(key, now);
        put(&mut self.scene["general"], key, v.clone());
        if let (Some(s), Some(v)) = (&self.live, Val::from_json(&v)) {
            s.world.borrow_mut().set(&Slot::General(key.into()), v);
        }
    }

    /// Changes something that needs the scene to be loaded again.
    fn rebuild(&mut self, tag: &str, now: f64, change: impl FnOnce(&mut Self)) {
        self.mark(tag, now);
        change(self);
        self.stale = true;
    }

    /// A layer and everything that hangs on it.
    fn family(&self, id: i64) -> Vec<i64> {
        let mut all = vec![id];
        let mut k = 0;
        while k < all.len() {
            let more = self.objects().iter().filter(|o| json::num(&o["parent"]) == Some(all[k] as f64)).filter_map(|o| json::num(&o["id"])).map(|n| n as i64);
            let more: Vec<_> = more.filter(|n| !all.contains(n)).collect();
            all.extend(more);
            k += 1;
        }
        all
    }

    fn remove(&mut self, id: i64, now: f64) {
        let gone = self.family(id);
        self.rebuild("remove", now, |w| {
            if let Some(a) = w.scene["objects"].as_array_mut() {
                a.retain(|o| !json::num(&o["id"]).is_some_and(|n| gone.contains(&(n as i64))));
            }
            w.pick = None;
        });
    }

    fn double(&mut self, id: i64, now: f64) {
        let Some(i) = self.at(id) else { return };
        self.rebuild("double", now, |w| {
            let mut o = w.scene["objects"][i].clone();
            let mut next = make::next_id(&w.scene);
            renumber(&mut o, &mut next);
            let v = json::vec(bare(&o["origin"]), [0.0; 3]);
            put(&mut o, "origin", three([v[0] + 30.0, v[1] - 30.0, v[2]]));
            o["name"] = format!("{} 2", o["name"].as_str().unwrap_or("Layer")).into();
            w.pick = json::num(&o["id"]).map(|n| n as i64);
            if let Some(a) = w.scene["objects"].as_array_mut() {
                a.insert(i + 1, o);
            }
        });
    }

    /// Changes one of the passes of an effect, which old scenes may not list.
    fn change_pass(&mut self, id: i64, e: usize, p: usize, change: impl FnOnce(&mut Value)) {
        let next = make::next_id(&self.scene);
        let Some(i) = self.at(id) else { return };
        let fx = &mut self.scene["objects"][i]["effects"][e];
        if !fx["passes"].is_array() {
            fx["passes"] = json!([]);
        }
        if let Some(a) = fx["passes"].as_array_mut() {
            while a.len() <= p {
                a.push(json!({ "id": next + a.len() as i64 }));
            }
            change(&mut a[p]);
        }
    }

    fn set_texture(&mut self, (id, e, p, slot): (i64, usize, usize, usize), name: Value, now: f64) {
        self.rebuild("texture", now, |w| {
            w.change_pass(id, e, p, |pass| {
                if !pass["textures"].is_array() {
                    pass["textures"] = json!([]);
                }
                if let Some(a) = pass["textures"].as_array_mut() {
                    a.resize(a.len().max(slot + 1), Value::Null);
                    a[slot] = name;
                }
            })
        });
    }

    fn save(&mut self) -> Result<bool> {
        if self.saved.0 == self.project && self.saved.1 == self.scene {
            return Ok(false);
        }
        if self.kind == Kind::Scene {
            make::write_json(&self.dir.join(&self.file), &self.scene)?;
            if let (Some(s), Some("preview.png")) = (&self.live, self.project["preview"].as_str()) {
                let m = &s.renderer.screen.main;
                make::preview(&self.dir, m.w, m.h, s.renderer.read_frame()?)?;
            }
        }
        make::write_json(&self.dir.join("project.json"), &self.project)?;
        self.saved = (self.project.clone(), self.scene.clone());
        Ok(true)
    }

    fn load(&mut self, gpu: &Rc<Gpu>, assets: &Path) -> Result<Scene> {
        let project = Project::load(&self.dir)?;
        let options = Options { size: self.size, cache: Some(settings::cache().join("shaders")), draft: serde_json::to_vec(&self.scene).ok(), ..Default::default() };
        Scene::load(gpu, &project, assets, options)
    }
}

/// Gives a copied layer and its effects numbers of their own.
fn renumber(v: &mut Value, next: &mut i64) {
    match v {
        Value::Object(o) => o.iter_mut().for_each(|(k, v)| {
            if k == "id" {
                *v = (*next).into();
                *next += 1;
            } else {
                renumber(v, next);
            }
        }),
        Value::Array(a) => a.iter_mut().for_each(|v| renumber(v, next)),
        _ => {}
    }
}

/// The topmost layer under the pointer, or `now` if that is under it too.
fn under(w: &mut World, now: Option<i64>) -> Option<i64> {
    let mut found = None;
    for i in w.order.clone().into_iter().rev() {
        if !w.objects[i].shown || !matches!(w.objects[i].kind, Sort::Image | Sort::Text) {
            continue;
        }
        let (size, at) = (w.layer_size(i), w.local(i));
        if (0..2).all(|a| (0.0..=size[a]).contains(&at[a])) {
            let id = w.objects[i].id;
            if Some(id) == now {
                return now;
            }
            found = found.or(Some(id));
        }
    }
    found
}

/// Where a layer's corners are in a picture of the scene. Layers without a size have one point.
fn outline(w: &mut World, id: i64, onto: Rect) -> Option<Vec<Pos2>> {
    let i = w.objects.iter().position(|o| o.id == id && o.alive)?;
    let (size, off) = (w.layer_size(i), w.middle_offset(i));
    let (view, focus, o) = (w.view_size(), w.focus(), &w.objects[i]);
    let more = engine::math::add(w.parallax_offset(o), w.anchor_offset(o));
    let place = |x: f32, y: f32| {
        let p = engine::math::add(o.world.point([off[0] + x, off[1] + y, 0.0]), more);
        onto.center() + vec2((p[0] - focus[0]) / view[0] * onto.width(), -(p[1] - focus[1]) / view[1] * onto.height())
    };
    if !matches!(o.kind, Sort::Image | Sort::Text) {
        return Some(vec![place(0.0, 0.0)]);
    }
    let [x, y] = size.map(|v| v / 2.0);
    Some(vec![place(-x, y), place(x, y), place(x, -y), place(-x, -y)])
}

/// What a layer is, in a word.
fn sort(o: &Value) -> &'static str {
    let has = |k: &str| o.get(k).is_some_and(|v| !v.is_null());
    if has("image") {
        if o["image"].as_str().is_some_and(|s| s.contains("solid")) { "Color" } else { "Picture" }
    } else if has("text") {
        "Text"
    } else if has("particle") {
        "Particles"
    } else if has("sound") {
        "Sound"
    } else if has("light") {
        "Light"
    } else if has("shape") {
        "Shape"
    } else {
        "Group"
    }
}

impl App {
    fn ours(dir: &Path) -> bool {
        dir.starts_with(make::place())
    }

    /// Opens a wallpaper for editing. Those that belong to Wallpaper Engine are copied first.
    pub fn edit(&mut self, dir: &Path) {
        self.page = Page::Editor;
        if dir.is_file() {
            // A picture becomes a scene of its own.
            return self.make_from(dir.to_owned());
        }
        if !Self::ours(dir) {
            let from = dir.to_owned();
            return self.make(move || make::copy(&from));
        }
        self.save_work();
        match Work::open(dir) {
            Ok(w) => self.editor.work = Some(w),
            Err(e) => self.say(e, true),
        }
    }

    /// Makes a wallpaper in the background and opens it.
    fn make(&mut self, f: impl FnOnce() -> Result<PathBuf> + Send + 'static) {
        if self.editor.busy.is_some() {
            return self.say("One at a time. The last one is still being made", true);
        }
        let (tell, done) = channel();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
            let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or_else(|_| Err("this file cannot be used".into()));
            let _ = tell.send(r);
            ctx.request_repaint();
        });
        self.editor.busy = Some(done);
        self.page = Page::Editor;
    }

    pub fn make_from(&mut self, p: PathBuf) {
        self.make(move || make::from_file(&p));
    }

    /// Files dropped on the window become a layer or a wallpaper.
    pub fn dropped(&mut self, ctx: &Context) {
        let files: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_owned()).collect());
        for f in files {
            let editing = self.page == Page::Editor && self.editor.work.as_ref().is_some_and(|w| w.kind == Kind::Scene);
            if editing && (make::is_picture(&f) || make::is_sound(&f)) { self.add_file(&f) } else { self.make_from(f) }
        }
        if ctx.input(|i| !i.raw.hovered_files.is_empty()) {
            let p = pal();
            let paint = ctx.layer_painter(LayerId::new(Order::Tooltip, Id::unique("drop")));
            let all = ctx.content_rect();
            paint.rect_filled(all, 0.0, p.paper.gamma_multiply(0.85));
            match look() {
                look::Look::Slab => _ = paint.rect_stroke(all.shrink(14.0), 0.0, Stroke::new(4.0, p.accent), StrokeKind::Inside),
                look::Look::Rail | look::Look::Cover => _ = paint.rect(all.shrink(16.0), look::ROUND, p.accent.gamma_multiply(0.12), Stroke::new(2.0, p.accent), StrokeKind::Inside),
                look::Look::Terminal => look::brackets(&paint, all.shrink(20.0), 1.0, p.accent),
            }
            let g = caps(&paint, "Drop it here", medium(30.0), p.ink, 600.0, 1);
            paint.galley(all.center() - g.size() / 2.0, g, p.ink);
        }
    }

    pub fn add_file(&mut self, file: &Path) {
        let now = self.ctx.time();
        let Some(w) = self.editor.work.as_mut().filter(|w| w.kind == Kind::Scene) else { return };
        let name = make::stem(file);
        let layer = if make::is_sound(file) {
            make::add_sound(&w.dir, file).map(|s| json!({ "sound": [s], "playbackmode": "loop", "volume": 1.0 }))
        } else {
            make::add_picture(&w.dir, file).map(|(model, size)| {
                let c = w.canvas();
                // Large pictures cover the scene, small ones keep their size.
                let k = (c[0] / size[0] as f64).max(c[1] / size[1] as f64).min(1.0);
                make::picture_layer(&model, size, k)
            })
        };
        match layer {
            Ok(l) => w.rebuild("add", now, |w| w.pick = Some(make::add_layer(&mut w.scene, &name, l))),
            Err(e) => self.say(e, true),
        }
    }

    pub fn set_texture(&mut self, file: &Path) {
        let (now, slot) = (self.ctx.time(), self.editor.slot);
        let Some(w) = &mut self.editor.work else { return };
        match make::add_texture(&w.dir, file) {
            Ok((name, _)) => w.set_texture(slot, name.into(), now),
            Err(e) => self.say(e, true),
        }
    }

    pub fn set_preview(&mut self, file: &Path) {
        let Some(w) = &mut self.editor.work else { return };
        // Another name keeps saving from replacing it.
        let done = std::fs::read(file).map_err(|e| e.to_string()).and_then(|b| engine::gfx::decode_image(&b)).and_then(|(x, y, px)| {
            let (x, y, px) = engine::gfx::shrink(x, y, px, 512);
            settings::write(&w.dir.join("cover.png"), &engine::gfx::encode_png(x, y, &px)?)
        });
        match done {
            Ok(()) => {
                w.project["preview"] = "cover.png".into();
                let f = w.dir.join("cover.png");
                self.pictures.forget(&f);
                self.save_work();
            }
            Err(e) => self.say(e, true),
        }
    }

    /// Writes the open wallpaper if it changed.
    pub fn save_work(&mut self) {
        let Some(w) = &mut self.editor.work else { return };
        match w.save() {
            Ok(false) => {}
            Ok(true) => {
                let (dir, key) = (w.dir.clone(), settings::key(&w.dir));
                self.pictures.forget(&dir.join("preview.png"));
                self.library.look(places(&self.set));
                if self.link.state.shown.iter().any(|s| s.folder == key) {
                    self.ask(Ask::Reload(key));
                }
            }
            Err(e) => self.say(format!("Not saved. {e}"), true),
        }
    }

    /// Reads what Wallpaper Engine's files offer, once.
    fn know(&mut self) {
        if std::mem::replace(&mut self.editor.known, true) {
            return;
        }
        self.read_words();
        let assets = self.set.steam().and_then(|s| formats::steam::Library::locate(&s).assets());
        if let Some(a) = &assets {
            let words = |s: &str| flat(&self.words(s));
            let (effects, ready) = (make::effects(a, &words), make::ready_made(a, &words));
            let own = std::fs::read_dir(a.join("fonts")).into_iter().flatten().flatten().map(|f| f.file_name().to_string_lossy().into_owned());
            let own = own.filter(|n| n.ends_with(".ttf") || n.ends_with(".otf")).map(|n| (format!("fonts/{n}"), n[..n.len() - 4].to_owned()));
            let system = [("arial", "Arial"), ("segoeui", "Segoe UI"), ("consolas", "Consolas"), ("cambria", "Cambria"), ("timesnewroman", "Times New Roman"), ("couriernew", "Courier New"), ("trebuchetms", "Trebuchet"), ("comicsansms", "Comic Sans")];
            let fonts = system.iter().map(|(f, n)| (format!("systemfont_{f}"), n.to_string())).chain(own).collect();
            (self.editor.effects, self.editor.ready, self.editor.fonts) = (Rc::new(effects), Rc::new(ready), Rc::new(fonts));
        }
        self.editor.assets = assets;
    }

    pub fn editor_page(&mut self, ui: &mut Ui) {
        self.know();
        if let Some(r) = self.editor.busy.as_ref().and_then(|b| b.try_recv().ok()) {
            self.editor.busy = None;
            match r {
                Ok(dir) => {
                    self.library.look(places(&self.set));
                    self.edit(&dir);
                }
                Err(e) => self.say(e, true),
            }
        }
        if self.editor.busy.is_some() {
            ui.centered_and_justified(|ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(ui.available_height() * 0.4);
                    working(ui);
                    text(ui, "Making your wallpaper", 13.0, pal().soft);
                });
            });
            return;
        }
        match self.editor.work.as_ref().map(|w| w.kind) {
            None => self.beginnings(ui),
            Some(Kind::Scene) => self.scene_page(ui),
            Some(_) => self.plain_page(ui),
        }
        self.ask_address(&ui.ctx().clone());
    }

    /// What can be made, and what was made before.
    fn beginnings(&mut self, ui: &mut Ui) {
        Frame::new().inner_margin(Margin { left: 24, right: 8, top: 20, bottom: 0 }).show(ui, |ui| {
            heading(ui, "New wallpaper");
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(14.0, 14.0);
                if ui.add(Push::new("Picture or GIF").with(PICTURE).strong()).clicked() {
                    self.choose_file(Chosen::Wallpaper, false, Some(("Pictures", "*.png;*.jpg;*.jpeg;*.gif;*.bmp;*.webp")));
                }
                if ui.add(Push::new("Video").with(PLAY)).clicked() {
                    self.choose_file(Chosen::Wallpaper, false, Some(("Videos", "*.mp4;*.webm;*.m4v;*.mov;*.wmv;*.avi;*.mkv")));
                }
                if ui.add(Push::new("Web page").with(WINDOW)).clicked() {
                    self.choose_file(Chosen::Wallpaper, false, Some(("Web pages", "*.html;*.htm")));
                }
                if ui.add(Push::new("Web address").with(LINK)).clicked() {
                    self.editor.address = Some(String::new());
                }
                if ui.add(Push::new("Empty scene").with(SCREEN)).clicked() {
                    let size = self.link.state.screens.get(self.screen).or(self.link.state.screens.first()).map_or([1920, 1080], |s| [s.rect[2].max(16) as u32, s.rect[3].max(16) as u32]);
                    self.make(move || make::empty(size));
                }
            });
            ui.add_space(4.0);
            text(ui, "Or drop a file on this window.", 12.0, pal().soft);
            ui.add_space(14.0);
            heading(ui, "Yours");
            ui.add_space(4.0);
            let mut own: Vec<_> = self.library.all.iter().filter(|e| e.origin == Origin::Own && e.p.kind != Kind::Application).cloned().collect();
            own.sort_by_key(|e| (!Self::ours(&e.p.dir), std::cmp::Reverse(e.updated)));
            if own.is_empty() {
                text(ui, "Nothing yet.", 13.0, pal().soft);
                return;
            }
            let mut open = None;
            cards(ui, "own", 190.0, own.len(), None, |i| Id::unique(("own", &own[i].key)), |ui, i, id, rect, late| {
                let e = &own[i];
                let (r, paint, image) = Tile { id, rect, title: &e.p.title, late, on: false, picked: false, keys: false }.show(ui, |ctx, paint, image, _| self.picture(ctx, paint, id, image, e, false));
                let ours = Self::ours(&e.p.dir);
                if super::kit::soft() {
                    super::installed::kind_tag(&paint, image, &if ours { super::installed::kind_of(e) } else { "Edits a copy".into() });
                } else if !ours {
                    super::installed::tag(&paint, image.left_bottom() + vec2(8.0, -26.0), "Edits a copy", pal().ink, pal().paper);
                }
                if r.clicked() {
                    open = Some(e.p.dir.clone());
                }
            });
            if let Some(d) = open {
                self.edit(&d);
            }
        });
    }

    fn ask_address(&mut self, ctx: &Context) {
        let Some(mut url) = self.editor.address.take() else { return };
        let mut done = None;
        let open = dialog(ctx, "address", 440.0, |ui| {
            text(ui, "WEB ADDRESS", 18.0, pal().ink);
            ui.add_space(6.0);
            let f = field(ui, &mut url, "https://", 440.0, Some(LINK));
            if !f.has_focus() && url.is_empty() {
                f.request_focus();
            }
            let enter = f.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            text(ui, "The page is loaded from the internet whenever the wallpaper starts.", 12.0, pal().soft);
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 14.0;
                if ui.add(Push::new("Make it").strong()).clicked() || enter {
                    done = Some(true);
                }
                if ui.add(Push::new("Cancel")).clicked() {
                    done = Some(false);
                }
            });
        });
        match done {
            Some(true) => match make::from_address(url.trim()) {
                Ok(d) => {
                    self.library.look(places(&self.set));
                    self.edit(&d);
                }
                Err(e) => {
                    self.say(e, true);
                    self.editor.address = Some(url);
                }
            },
            None if open.is_some() => self.editor.address = Some(url),
            _ => {}
        }
    }

    /// Name and buttons, the same for every kind.
    fn work_bar(&mut self, ui: &mut Ui) {
        let r = Panel::top("work").exact_size(58.0).resizable(false).show_separator_line(false).frame(Frame::new().fill(look::page()).inner_margin(Margin::symmetric(20, 0))).show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                if ui.add(Push::new("Done").with(CHECK).small()).clicked() {
                    self.save_work();
                    self.editor.work = None;
                    return;
                }
                let Some(w) = &mut self.editor.work else { return };
                let mut title = w.project["title"].as_str().unwrap_or_default().to_owned();
                if field(ui, &mut title, "Name", 260.0, Some(PENCIL)).changed() {
                    w.project["title"] = title.into();
                }
                if w.kind == Kind::Scene {
                    let (u, r) = (!w.undo.is_empty(), !w.redo.is_empty());
                    if ui.add_enabled_ui(u, |ui| Push::icon(UNDO).small().named(ui, "Undo")).inner.clicked() {
                        w.back(false);
                    }
                    if ui.add_enabled_ui(r, |ui| Push::icon(REDO).small().named(ui, "Do it again")).inner.clicked() {
                        w.back(true);
                    }
                }
                let dirty = w.saved.0 != w.project || w.saved.1 != w.scene;
                let dir = w.dir.clone();
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(Push::new("Show on the desktop").with(SCREEN).strong().small()).clicked() {
                        self.save_work();
                        self.show_there(Action::Wallpaper(settings::key(&dir)));
                    }
                    if ui.add_enabled(dirty, Push::new(if dirty { "Save" } else { "Saved" }).small()).clicked() {
                        self.save_work();
                    }
                    if Push::icon(FOLDER).small().named(ui, "Open its files").clicked() {
                        open_outside(&dir.to_string_lossy());
                    }
                    if Push::icon(PICTURE).small().named(ui, "Choose the preview picture").clicked() {
                        self.choose_file(Chosen::Preview, false, Some(("Pictures", "*.png;*.jpg;*.jpeg;*.bmp;*.webp")));
                    }
                });
            });
        });
        let r = r.response.rect;
        ui.painter().hline(r.x_range(), r.max.y - 1.0, look::seam());
    }

    /// Videos and pages have nothing inside to change here.
    fn plain_page(&mut self, ui: &mut Ui) {
        self.work_bar(ui);
        let Some(w) = &self.editor.work else { return };
        let (dir, file, web) = (w.dir.clone(), w.file.clone(), w.kind == Kind::Web);
        let picture = w.project["preview"].as_str().map(|p| dir.join(p));
        Frame::new().inner_margin(24.0).show(ui, |ui| {
            let wide = ui.available_width().min(760.0);
            let (rect, _) = ui.allocate_exact_size(vec2(wide, wide * 0.5625), Sense::hover());
            super::details::stand(ui, rect, 6.0, pal().surface);
            if let Some(f) = picture {
                let ctx = ui.ctx().clone();
                self.pictures.show(&ctx, ui.painter(), Id::unique(("plain", &dir)), rect, Job::Still(f), None);
            }
            rim(ui.painter(), rect, 0.0, 0.0);
            ui.add_space(16.0);
            text(ui, &file, 13.0, pal().ink);
            let words = if web { "Pages are changed in their own files. Speed, volume and placement are options of the wallpaper on the Installed page." } else { "Speed, volume, placement and colors are options of the wallpaper on the Installed page." };
            text(ui, words, 12.0, pal().soft);
        });
    }

    fn scene_page(&mut self, ui: &mut Ui) {
        self.work_bar(ui);
        if self.editor.work.is_none() {
            return;
        }
        self.keys(ui);
        let left = Panel::left("layers").exact_size(250.0).resizable(false).show_separator_line(false).frame(Frame::new().fill(look::bar()).inner_margin(Margin { left: 20, right: 12, top: 14, bottom: 10 })).show(ui, |ui| self.layers(ui));
        let right = Panel::right("layer").exact_size(330.0).resizable(false).show_separator_line(false).frame(Frame::new().fill(look::aside())).show(ui, |ui| {
            ScrollArea::vertical().auto_shrink(false).id_salt(("layer", self.editor.work.as_ref().and_then(|w| w.pick))).show(ui, |ui| {
                Frame::new().inner_margin(Margin { left: 20, right: 10, top: 14, bottom: 30 }).show(ui, |ui| {
                    ui.set_width(330.0 - 20.0 - 10.0 - 16.0);
                    ui.spacing_mut().item_spacing = vec2(8.0, 9.0);
                    match self.editor.work.as_ref().and_then(|w| w.pick.filter(|p| w.at(*p).is_some())) {
                        Some(id) => self.layer_options(ui, id),
                        None => self.scene_options(ui),
                    }
                });
            });
        });
        let lines = [left.response.rect.max.x - 1.0, right.response.rect.min.x + 1.0];
        CentralPanel::no_frame().show(ui, |ui| self.view(ui));
        lines.iter().for_each(|x| _ = ui.painter().vline(*x, left.response.rect.y_range(), look::seam()));
    }

    fn keys(&mut self, ui: &mut Ui) {
        if ui.ctx().memory(|m| m.focused().is_some()) || self.question.is_some() {
            return;
        }
        let now = ui.ctx().time();
        let ctrl = Modifiers::COMMAND;
        let hit = |ui: &mut Ui, m, k| ui.input_mut(|i| i.consume_key(m, k));
        if hit(ui, ctrl, Key::S) {
            self.save_work();
        }
        let Some(w) = &mut self.editor.work else { return };
        if hit(ui, ctrl | Modifiers::SHIFT, Key::Z) || hit(ui, ctrl, Key::Y) {
            w.back(true);
        }
        if hit(ui, ctrl, Key::Z) {
            w.back(false);
        }
        let Some(id) = w.pick else { return };
        if hit(ui, ctrl, Key::D) {
            w.double(id, now);
        }
        if hit(ui, Modifiers::NONE, Key::Delete) {
            w.remove(id, now);
        }
    }

    fn view(&mut self, ui: &mut Ui) {
        let p = pal();
        let all = ui.max_rect().shrink(24.0);
        let Some(assets) = self.editor.assets.clone() else {
            text(ui, "Wallpaper Engine has to be installed to show scenes. Choose Steam's folder in the settings.", 13.0, p.soft);
            return;
        };
        let Some(w) = &mut self.editor.work else { return };
        let own = w.canvas().map(|v| v as f32);
        let k = (all.width() / own[0]).min(all.height() / own[1]);
        if !(k > 0.0) {
            return;
        }
        let rect = Rect::from_center_size(all.center(), vec2(own[0], own[1]) * k);
        let r = ui.interact(rect, Id::unique("view"), Sense::click_and_drag());
        r.widget_info(|| WidgetInfo::labeled(Role::Image, true, "The wallpaper"));
        let size = [rect.width(), rect.height()].map(|v| ((v * ui.pixels_per_point()).round() as u32).clamp(1, 8192));
        if std::mem::replace(&mut w.stale, false) {
            w.size = size;
            match w.load(&self.gpu, &assets) {
                Ok(s) => (w.live, w.problem) = (Some(s), None),
                Err(e) => (w.live, w.problem) = (None, Some(e)),
            }
        }
        let now = Instant::now();
        let dt = (now - w.last).as_secs_f32().min(0.1);
        w.last = now;
        // The picture keeps its square corners in every style: what is at the edge of a wallpaper has to be seen here.
        if look() == look::Look::Slab {
            ui.painter().rect_filled(rect.translate(Vec2::splat(6.0)), 0.0, p.accent);
        }
        ui.painter().rect_filled(rect, 0.0, Color32::BLACK);
        let mut moved = None;
        if let Some(s) = &mut w.live {
            if w.size != size {
                w.size = size;
                let _ = s.resize(size[0], size[1]);
            }
            let at = ui.input(|i| i.pointer.latest_pos()).filter(|a| rect.contains(*a));
            let pointer = at.map_or(s.world.borrow().input.pointer, |a| [(a.x - rect.min.x) / rect.width(), (a.y - rect.min.y) / rect.height()]);
            s.step(dt, Input { pointer, down: false, covered: at.is_none() }, Spectrum::default());
            if let Err(e) = s.draw() {
                w.problem = Some(e);
            }
            w.problem = w.problem.take().or(s.problems().into_iter().next());
            self.editor.seen = Some(s.renderer.screen.main.srv.clone());
            ui.painter().image(VIEW, rect, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
            let mut world = s.world.borrow_mut();
            // At the press, because a quick drag has left a small layer by the time it counts as one.
            let pressed = r.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_pressed());
            if pressed || r.clicked() {
                let pick = under(&mut world, w.pick.filter(|_| pressed));
                if pick != w.pick {
                    (w.pick, w.effect) = (pick, None);
                }
            }
            if let Some(id) = w.pick {
                if let Some(o) = outline(&mut world, id, rect) {
                    let paint = ui.painter().with_clip_rect(rect.expand(10.0).intersect(ui.clip_rect()));
                    if o.len() == 1 {
                        paint.circle_stroke(o[0], 9.0, Stroke::new(2.0, p.accent));
                    } else {
                        paint.add(Shape::closed_line(o.clone(), Stroke::new(4.0, Color32::BLACK)));
                        paint.add(Shape::closed_line(o.clone(), Stroke::new(2.0, p.accent)));
                        o.iter().for_each(|c| _ = paint.rect(Rect::from_center_size(*c, Vec2::splat(9.0)), if soft() { 4.5 } else { 0.0 }, p.paper, Stroke::new(2.0, p.accent), StrokeKind::Inside));
                    }
                }
                if r.dragged() && r.drag_delta() != Vec2::ZERO {
                    let (view, d) = (world.view_size(), r.drag_delta());
                    let d = [d.x / rect.width() * view[0], -d.y / rect.height() * view[1], 0.0];
                    let parent = world.objects.iter().find(|o| o.id == id).and_then(|o| o.parent).map(|i| world.objects[i].world.inverse());
                    moved = Some((id, parent.map_or(d, |m| m.dir(d))));
                }
            }
            // As smooth as wallpapers usually are, without drawing for nothing.
            ui.ctx().request_repaint_after(Duration::from_millis(16));
        }
        ui.painter().rect_stroke(rect, 0.0, look::edge(), StrokeKind::Outside);
        if let Some((id, d)) = moved {
            let time = ui.ctx().time();
            if let Some(o) = w.at(id).map(|i| &w.scene["objects"][i]).filter(|o| json::boolean(bare(&o["locktransforms"])) != Some(true)) {
                let at = json::vec(bare(&o["origin"]), [0.0; 3]);
                w.set(id, "origin", three([at[0] + d[0], at[1] + d[1], at[2]]), time);
            }
        }
        if let Some(e) = &w.problem {
            let g = plain(ui.painter(), e, font(12.0), p.deep, all.width(), 2);
            ui.painter().galley(pos2(all.min.x, all.max.y + 2.0 - g.size().y + 18.0), g, p.deep);
        }
    }

    fn layers(&mut self, ui: &mut Ui) {
        let now = ui.ctx().time();
        ui.spacing_mut().item_spacing.y = 6.0;
        heading(ui, "Layers");
        let add = ui.add(Push::new("Add").with(PLUS).wide());
        self.add_menu(&add, now);
        let Some(w) = &mut self.editor.work else { return };
        let mut change = None;
        let left = ui.available_height() - 44.0;
        ScrollArea::vertical().auto_shrink(false).max_height(left).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            for i in (0..w.objects().len()).rev() {
                let o = &w.scene["objects"][i];
                let Some(id) = json::num(&o["id"]).map(|n| n as i64) else { continue };
                let shown = json::boolean(bare(&o["visible"])).unwrap_or(true);
                let name = o["name"].as_str().filter(|n| !n.is_empty()).unwrap_or(sort(o)).to_owned();
                let inside = !o["parent"].is_null();
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if inside {
                        ui.add_space(12.0);
                    }
                    if ui.push_id(id, |ui| Push::icon(if shown { EYE } else { EYE_OFF }).small().morph("eye").named(ui, &format!("{} {name}", if shown { "Hide" } else { "Show" }))).inner.clicked() {
                        change = Some((id, !shown));
                    }
                    let r = row(ui, Id::unique(("layer row", id)), &name, w.pick == Some(id));
                    if r.clicked() {
                        (w.pick, w.effect) = (Some(id), None);
                    }
                    r.on_hover_text(sort(o));
                });
            }
            ui.add_space(4.0);
            if row(ui, Id::unique("scene row"), "Scene", w.pick.is_none()).clicked() {
                w.pick = None;
            }
        });
        if let Some((id, on)) = change {
            w.set(id, "visible", on.into(), now);
        }
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let at = w.pick.and_then(|p| w.at(p));
                let n = w.objects().len();
                ui.add_enabled_ui(at.is_some(), |ui| {
                    let (Some(i), Some(id)) = (at.or(Some(0)), w.pick.or(Some(0))) else { return };
                    let go = |w: &mut Work, to: usize| w.rebuild("order", now, |w| _ = w.scene["objects"].as_array_mut().map(|a| a.swap(i, to)));
                    if Push::icon(UP).small().named(ui, "Move up").clicked() && i + 1 < n {
                        go(w, i + 1);
                    }
                    if Push::icon(DOWN).small().named(ui, "Move down").clicked() && i > 0 {
                        go(w, i - 1);
                    }
                    if Push::icon(PLUS).small().named(ui, "Copy this layer").clicked() {
                        w.double(id, now);
                    }
                    if Push::icon(TRASH).small().named(ui, "Delete this layer").clicked() {
                        w.remove(id, now);
                    }
                });
            });
        });
    }

    fn add_menu(&mut self, r: &Response, now: f64) {
        let frame = look::menu();
        let ready = self.editor.ready.clone();
        let mut failed = None;
        Popup::from_toggle_button_response(r).close_behavior(PopupCloseBehavior::CloseOnClickOutside).frame(frame).gap(4.0).width(270.0).show(|ui| {
            ui.set_width(270.0);
            ui.spacing_mut().item_spacing.y = 0.0;
            if row(ui, Id::unique("add picture"), "Picture or GIF", false).clicked() {
                ui.close();
                self.choose_file(Chosen::Layer, false, Some(("Pictures", "*.png;*.jpg;*.jpeg;*.gif;*.bmp;*.webp")));
            }
            if row(ui, Id::unique("add sound"), "Sound", false).clicked() {
                ui.close();
                self.choose_file(Chosen::Layer, false, Some(("Sounds", "*.mp3;*.ogg;*.wav;*.flac")));
            }
            let Some(w) = &mut self.editor.work else { return };
            if row(ui, Id::unique("add text"), "Text", false).clicked() {
                ui.close();
                let more = json!({
                    "text": { "value": "Text" }, "font": "systemfont_arial", "pointsize": 48.0, "padding": 32, "horizontalalign": "center", "verticalalign": "center", "anchor": "none", "size": "400 120",
                    "alpha": 1.0, "color": "1 1 1", "brightness": 1.0, "colorBlendMode": 0, "copybackground": true, "solid": true, "opaquebackground": false, "backgroundcolor": "0 0 0"
                });
                w.rebuild("add", now, |w| w.pick = Some(make::add_layer(&mut w.scene, "Text", more)));
            }
            if row(ui, Id::unique("add color"), "Color", false).clicked() {
                ui.close();
                let c = w.canvas();
                let more = make::picture_layer("models/util/solidlayer.json", [(c[0] / 3.0) as u32, (c[1] / 3.0) as u32], 1.0);
                w.rebuild("add", now, |w| w.pick = Some(make::add_layer(&mut w.scene, "Color", more)));
            }
            ui.painter().hline(ui.max_rect().x_range(), ui.cursor().min.y + 1.0, look::edge());
            ui.add_space(3.0);
            let (find, mut enter) = finder(ui, Id::unique("add find"));
            ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                for (i, k) in ready.iter().enumerate().filter(|(_, k)| k.title.to_lowercase().contains(&find)) {
                    if row(ui, Id::unique(("ready", i)), &k.title, false).clicked() || std::mem::take(&mut enter) {
                        w.rebuild("add", now, |w| match k.add(&w.dir, &mut w.scene) {
                            Ok(id) => w.pick = Some(id),
                            Err(e) => failed = Some(e),
                        });
                        ui.close();
                    }
                }
            });
        });
        if let Some(e) = failed {
            self.say(e, true);
        }
    }

    fn scene_options(&mut self, ui: &mut Ui) {
        let now = ui.ctx().time();
        let Some(w) = &mut self.editor.work else { return };
        heading(ui, "Scene");
        let size = w.canvas();
        for (i, (key, words)) in [("width", "Width"), ("height", "Height")].into_iter().enumerate() {
            if let Some(v) = dial(ui, words, size[i], 64.0, 7680.0, None) {
                w.rebuild(key, now, |w| {
                    if !w.scene["general"]["orthogonalprojection"].is_object() {
                        w.scene["general"]["orthogonalprojection"] = json!({ "width": size[0], "height": size[1] });
                    }
                    w.scene["general"]["orthogonalprojection"][key] = json!(v.round() as u32);
                });
            }
        }
        let g = w.scene["general"].clone();
        let num = |k: &str, d: f64| json::num(bare(&g[k])).unwrap_or(d);
        let flag = |k: &str| json::boolean(bare(&g[k])).unwrap_or(false);
        let mut c = json::vec(bare(&g["clearcolor"]), [0.0; 3]);
        if labelled(ui, "Background", |ui| colour(ui, &mut c, "Background")) {
            w.set_general("clearcolor", three(c), now);
        }
        let groups: [(&str, &str, &[(&str, &str, f64, f64)]); 3] = [
            ("cameraparallax", "Follows the mouse", &[("cameraparallaxamount", "How far", 2.0, 0.5), ("cameraparallaxmouseinfluence", "How much of it", 1.0, 0.5), ("cameraparallaxdelay", "How late", 2.0, 0.1)]),
            ("camerashake", "Camera moves by itself", &[("camerashakeamplitude", "How far", 2.0, 0.5), ("camerashakespeed", "How fast", 10.0, 3.0), ("camerashakeroughness", "How rough", 5.0, 1.0)]),
            ("bloom", "Bright parts glow", &[("bloomstrength", "How strong", 5.0, 2.0), ("bloomthreshold", "From which brightness", 1.0, 0.65)]),
        ];
        for (key, words, more) in groups {
            ui.add_space(4.0);
            let mut on = flag(key);
            if switch(ui, &mut on, words) {
                w.set_general(key, on.into(), now);
            }
            if on {
                for (k, words, high, d) in more {
                    if let Some(v) = dial(ui, words, num(k, *d), 0.0, *high, Some(*d)) {
                        w.set_general(k, number(v), now);
                    }
                }
            }
        }
    }

    fn layer_options(&mut self, ui: &mut Ui, id: i64) {
        let now = ui.ctx().time();
        let fonts = self.editor.fonts.clone();
        let Some(w) = &mut self.editor.work else { return };
        let Some(o) = w.at(id).map(|i| w.scene["objects"][i].clone()) else { return };
        let what = sort(&o);
        heading(ui, what);
        let mut name = o["name"].as_str().unwrap_or_default().to_owned();
        if field(ui, &mut name, "Name", ui.available_width(), None).changed() {
            w.mark(&format!("{id} name"), now);
            if let Some(i) = w.at(id) {
                w.scene["objects"][i]["name"] = name.into();
            }
        }
        let num = |k: &str, d: f64| json::num(bare(&o[k])).unwrap_or(d);
        if ["script", "animation", "user"].iter().any(|k| ["origin", "scale", "angles", "alpha", "color", "text"].iter().any(|p| o[*p].get(*k).is_some_and(|v| !v.is_null()))) {
            text(ui, "A script, an animation or an option of this wallpaper also changes some of these values.", 12.0, pal().soft);
        }
        if what == "Sound" {
            if let Some(v) = dial(ui, "Volume", num("volume", 1.0), 0.0, 1.0, Some(1.0)) {
                w.set(id, "volume", number(v), now);
            }
            text(ui, "Sounds are not played here, only on the desktop.", 12.0, pal().soft);
            return;
        }
        if what == "Text" {
            Self::text_options(ui, w, id, &o, &fonts, now);
        }
        if what != "Particles" && what != "Group" {
            let mut c = json::vec(bare(&o["color"]), [1.0; 3]);
            if labelled(ui, "Color", |ui| colour(ui, &mut c, "Color")) {
                w.set(id, "color", three(c), now);
            }
            for (k, words, high) in [("alpha", "Opacity", 1.0), ("brightness", "Brightness", 4.0)] {
                if let Some(v) = dial(ui, words, num(k, 1.0), 0.0, high, Some(1.0)) {
                    w.set(id, k, number(v), now);
                }
            }
            let mut blend = num("colorBlendMode", 0.0) as usize;
            let all: Vec<_> = BLENDS.iter().enumerate().map(|(i, s)| (i, s.to_string())).collect();
            if labelled(ui, "Mixes with what is below", |ui| choose(ui, "blend", &mut blend, &all, ui.available_width())) {
                w.rebuild("blend", now, |w| _ = w.at(id).map(|i| w.scene["objects"][i]["colorBlendMode"] = blend.into()));
            }
        }
        ui.add_space(4.0);
        heading(ui, "Place");
        let size = w.canvas();
        let at = json::vec(bare(&o["origin"]), [0.0; 3]);
        for (i, words) in ["Across", "Up"].into_iter().enumerate() {
            if let Some(v) = dial(ui, words, at[i] as f64, -size[i] * 0.5, size[i] * 1.5, Some(size[i] / 2.0)) {
                let mut at = at;
                at[i] = v as f32;
                w.set(id, "origin", three(at), now);
            }
        }
        let scale = json::vec(bare(&o["scale"]), [1.0; 3]);
        if let Some(v) = dial(ui, "Size in percent", scale[0] as f64 * 100.0, 1.0, 400.0, Some(100.0)) {
            // Stretched layers stay as stretched as they are.
            let k = v as f32 / 100.0 / if scale[0].abs() > 1e-4 { scale[0] } else { 1.0 };
            w.set(id, "scale", three([v as f32 / 100.0, if scale[0].abs() > 1e-4 { scale[1] * k } else { v as f32 / 100.0 }, scale[2]]), now);
        }
        let turn = json::vec(bare(&o["angles"]), [0.0; 3]);
        if let Some(v) = dial(ui, "Turned by degrees", (turn[2] as f64).to_degrees(), -180.0, 180.0, Some(0.0)) {
            w.set(id, "angles", three([turn[0], turn[1], (v as f32).to_radians()]), now);
        }
        if json::boolean(bare(&w.scene["general"]["cameraparallax"])) == Some(true) {
            let depth = json::vec(bare(&o["parallaxDepth"]), [1.0; 2]);
            if let Some(v) = dial(ui, "How much it follows the mouse", depth[0] as f64, -2.0, 4.0, Some(1.0)) {
                w.set(id, "parallaxDepth", format!("{v:.3} {v:.3}").into(), now);
            }
        }
        if what == "Particles" {
            ui.add_space(4.0);
            heading(ui, "Particles");
            let given = &o["instanceoverride"];
            for (k, words, high) in [("rate", "How many are made", 5.0), ("count", "How many at most", 5.0), ("size", "Size", 5.0), ("speed", "Speed", 5.0), ("lifetime", "How long they live", 5.0), ("alpha", "Opacity", 1.0)] {
                if let Some(v) = dial(ui, words, json::num(bare(&given[k])).unwrap_or(1.0), 0.0, high, Some(1.0)) {
                    w.mark(&format!("{id} {k}"), now);
                    let next = make::next_id(&w.scene);
                    if let Some(i) = w.at(id) {
                        let o = &mut w.scene["objects"][i];
                        if !o["instanceoverride"].is_object() {
                            o["instanceoverride"] = json!({ "id": next });
                        }
                        put(&mut o["instanceoverride"], k, number(v));
                    }
                    w.tell(id, |i| Slot::Instance(i, k.into()), &number(v));
                }
            }
        }
        if ["Picture", "Text", "Color"].contains(&what) {
            self.effect_options(ui, id, &o);
        }
    }

    fn text_options(ui: &mut Ui, w: &mut Work, id: i64, o: &Value, fonts: &[(String, String)], now: f64) {
        let p = pal();
        if o["text"]["script"].is_null() {
            let mut t = bare(&o["text"]).as_str().unwrap_or_default().to_owned();
            let round = if soft() { 10.0 } else { 0.0 };
            let frame = Frame::new().fill(p.surface).stroke(look::edge()).corner_radius(round).inner_margin(Margin::symmetric(10, 7));
            let r = frame.show(ui, |ui| ui.add(TextEdit::multiline(&mut t).frame(Frame::NONE).font(font(13.0)).desired_rows(2).desired_width(ui.available_width()))).inner;
            r.clone().accessible_name("Text");
            if r.changed() {
                w.set(id, "text", t.into(), now);
            }
        }
        // What the script of a clock and the like can be told.
        let given = o["text"]["scriptproperties"].as_object().cloned().unwrap_or_default();
        for (k, v) in &given {
            let words = k.chars().fold(String::new(), |mut s, c| {
                if c.is_uppercase() && !s.is_empty() {
                    s.push(' ');
                }
                s.extend(c.to_lowercase());
                s
            });
            let new = match bare(v) {
                Value::Bool(b) => {
                    let mut b = *b;
                    switch(ui, &mut b, &words).then_some(Value::from(b))
                }
                Value::String(s) => {
                    let mut s = s.clone();
                    labelled(ui, &words, |ui| field(ui, &mut s, &words, ui.available_width(), None).changed()).then_some(s.into())
                }
                Value::Number(n) => {
                    let n = n.as_f64().unwrap_or(0.0);
                    dial(ui, &words, n, 0.0, (n.abs() * 2.0).max(10.0), None).map(number)
                }
                _ => None,
            };
            if let Some(new) = new {
                w.rebuild(&format!("{id} {k}"), now, |w| {
                    if let Some(i) = w.at(id) {
                        put(&mut w.scene["objects"][i]["text"]["scriptproperties"], k, new);
                    }
                });
            }
        }
        let mut f = bare(&o["font"]).as_str().unwrap_or_default().to_owned();
        let mut all = fonts.to_vec();
        if !all.iter().any(|a| a.0 == f) {
            all.push((f.clone(), Path::new(&f).file_stem().map_or(f.clone(), |s| s.to_string_lossy().into_owned())));
        }
        if labelled(ui, "Font", |ui| choose(ui, "font", &mut f, &all, ui.available_width())) {
            w.rebuild("font", now, |w| _ = w.at(id).map(|i| w.scene["objects"][i]["font"] = f.into()));
        }
        if let Some(v) = dial(ui, "Text size", json::num(bare(&o["pointsize"])).unwrap_or(24.0), 4.0, 200.0, None) {
            w.set(id, "pointsize", number(v), now);
        }
        let mut side = bare(&o["horizontalalign"]).as_str().unwrap_or("center").to_owned();
        if segments(ui, "side", &mut side, &[("left".to_owned(), "Left"), ("center".to_owned(), "Middle"), ("right".to_owned(), "Right")], 11.5) {
            w.set(id, "horizontalalign", side.into(), now);
        }
    }

    fn effect_options(&mut self, ui: &mut Ui, id: i64, o: &Value) {
        let now = ui.ctx().time();
        ui.add_space(4.0);
        heading(ui, "Effects");
        let (effects, assets) = (self.editor.effects.clone(), self.editor.assets.clone());
        let mut new = String::new();
        let mut all = vec![(String::new(), "Add an effect".to_owned())];
        all.extend(effects.iter().map(|(n, f)| (f.clone(), n.clone())));
        choose(ui, "effect", &mut new, &all, ui.available_width());
        if !new.is_empty() {
            let known = self.dials_of(&new, assets.as_deref());
            if let Some(w) = &mut self.editor.work {
                w.rebuild("effect", now, |w| {
                    let first = make::next_id(&w.scene);
                    let passes: Vec<Value> = (0..known.len().max(1)).map(|p| json!({ "id": first + 1 + p as i64, "constantshadervalues": {} })).collect();
                    let Some(i) = w.at(id) else { return };
                    let o = &mut w.scene["objects"][i];
                    if !o["effects"].is_array() {
                        o["effects"] = json!([]);
                    }
                    if let Some(a) = o["effects"].as_array_mut() {
                        a.push(json!({ "file": new, "id": first, "name": "", "visible": true, "passes": passes }));
                        w.effect = Some(a.len() - 1);
                    }
                });
            }
        }
        for (e, fx) in o["effects"].as_array().into_iter().flatten().enumerate() {
            let file = fx["file"].as_str().unwrap_or_default().to_owned();
            let name = effects.iter().find(|x| x.1 == file).map(|x| x.0.clone()).or_else(|| fx["name"].as_str().filter(|n| !n.is_empty()).map(str::to_owned)).unwrap_or(file.clone());
            let shown = json::boolean(bare(&fx["visible"])).unwrap_or(true);
            let Some(w) = &mut self.editor.work else { return };
            let open = w.effect == Some(e);
            let mut gone = false;
            ui.push_id(("fx", e), |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if Push::icon(if shown { EYE } else { EYE_OFF }).small().morph(id).named(ui, &format!("{} {name}", if shown { "Hide" } else { "Show" })).clicked() {
                        w.mark("fx visible", now);
                        if let Some(i) = w.at(id) {
                            put(&mut w.scene["objects"][i]["effects"][e], "visible", (!shown).into());
                        }
                        w.tell(id, |i| Slot::EffectVisible(i, e), &(!shown).into());
                    }
                    let wide = ui.available_width() - 34.0;
                    ui.allocate_ui(vec2(wide, 28.0), |ui| {
                        if row(ui, Id::unique(("fx row", id, e)), &name, open).clicked() {
                            w.effect = if open { None } else { Some(e) };
                        }
                    });
                    gone = Push::icon(TRASH).small().named(ui, &format!("Remove {name}")).clicked();
                });
            });
            if gone {
                w.rebuild("fx gone", now, |w| {
                    if let Some(i) = w.at(id) {
                        w.scene["objects"][i]["effects"].as_array_mut().into_iter().for_each(|a| _ = a.remove(e));
                    }
                    w.effect = None;
                });
                return;
            }
            if open {
                let known = self.dials_of(&file, assets.as_deref());
                let mut seen: Vec<(usize, String)> = Vec::new();
                for (p, d) in known.iter().enumerate().flat_map(|(p, l)| l.iter().map(move |d| (p, d))) {
                    if !seen.contains(&(p, d.name.to_lowercase())) {
                        seen.push((p, d.name.to_lowercase()));
                        ui.push_id((e, p, &d.name), |ui| self.effect_dial(ui, id, (e, p), &fx["passes"][p], d, now));
                    }
                }
                text(ui, "A mask says where an effect applies: a black picture with the parts painted white.", 12.0, pal().soft);
            }
        }
    }

    fn dials_of(&mut self, file: &str, assets: Option<&Path>) -> Rc<Vec<Vec<Dial>>> {
        if let Some(d) = self.editor.dials.get(file) {
            return d.clone();
        }
        let (Some(w), Some(a)) = (&self.editor.work, assets) else { return Rc::default() };
        let d = Source::open(&w.dir, &[a.to_owned()]).and_then(|s| dials(&s, file)).unwrap_or_else(|e| {
            crate::log(&format!("{file}: {e}"));
            Vec::new()
        });
        let d = Rc::new(d);
        self.editor.dials.insert(file.into(), d.clone());
        d
    }

    /// One setting of an effect.
    fn effect_dial(&mut self, ui: &mut Ui, id: i64, (e, p): (usize, usize), pass: &Value, d: &Dial, now: f64) {
        let words = flat(&self.words(&d.label));
        let choice = matches!(d.what, DialKind::Choice(_) | DialKind::Blend);
        let group = if choice { "combos" } else { "constantshadervalues" };
        // Old scenes write the names in other cases.
        let key = pass[group].as_object().and_then(|o| o.keys().find(|k| k.eq_ignore_ascii_case(&d.name))).cloned().unwrap_or(d.name.clone());
        let given = pass[group].get(&key).map(bare).filter(|v| !v.is_null());
        let mut floats = given.and_then(json::floats).unwrap_or(d.default.clone());
        let mut new = None;
        match &d.what {
            DialKind::Color => {
                let mut c = [0, 1, 2].map(|i| floats.get(i).copied().unwrap_or(floats[0]));
                if labelled(ui, &words, |ui| colour(ui, &mut c, &words)) {
                    new = Some(three(c));
                }
            }
            DialKind::Choice(all) => {
                let mut v = floats[0] as i32;
                if all.is_empty() {
                    let mut on = v != 0;
                    if switch(ui, &mut on, &words) {
                        new = Some((on as i32).into());
                    }
                } else {
                    let all: Vec<_> = all.iter().map(|(s, n)| (*n, flat(&self.words(s)))).collect();
                    if labelled(ui, &words, |ui| choose(ui, "choice", &mut v, &all, ui.available_width())) {
                        new = Some(v.into());
                    }
                }
            }
            DialKind::Blend => {
                let mut v = floats[0] as usize;
                let all: Vec<_> = BLENDS.iter().enumerate().map(|(i, s)| (i, s.to_string())).collect();
                if labelled(ui, &words, |ui| choose(ui, "blend", &mut v, &all, ui.available_width())) {
                    new = Some((v as i32).into());
                }
            }
            DialKind::Texture(slot) => {
                let own = pass["textures"][*slot].as_str().map(str::to_owned);
                let mut gone = false;
                labelled(ui, &words, |ui| {
                    ui.horizontal(|ui| {
                        let name = own.as_deref().map(|n| n.rsplit('/').next().unwrap_or(n).to_owned());
                        if ui.add(Push::new(&name.unwrap_or("Choose a picture".into())).small()).clicked() {
                            self.editor.slot = (id, e, p, *slot);
                            self.choose_file(Chosen::Texture, false, Some(("Pictures", "*.png;*.jpg;*.jpeg;*.bmp;*.webp")));
                        }
                        gone = own.is_some() && Push::icon(CLOSE).small().named(ui, &format!("Without {words}")).clicked();
                    })
                });
                if let (true, Some(w)) = (gone, &mut self.editor.work) {
                    w.set_texture((id, e, p, *slot), Value::Null, now);
                }
                return;
            }
            DialKind::Angle => {
                if let Some(v) = dial(ui, &words, (floats[0] as f64).to_degrees(), 0.0, 360.0, Some((d.default[0] as f64).to_degrees())) {
                    new = Some(number(v.to_radians()));
                }
            }
            DialKind::Range([low, high]) => {
                let n = floats.len();
                for i in 0..n {
                    let words = if n > 1 { format!("{words} {}", ["x", "y", "z", "w"][i.min(3)]) } else { words.clone() };
                    let normal = d.default.get(i).map(|v| *v as f64);
                    if let Some(v) = dial(ui, &words, floats[i] as f64, *low as f64, *high as f64, normal) {
                        floats[i] = v as f32;
                        new = Some(if n > 1 { floats.iter().map(|f| format!("{f:.5}")).collect::<Vec<_>>().join(" ").into() } else { number(v) });
                    }
                }
            }
        }
        let Some(v) = new else { return };
        let Some(w) = self.editor.work.as_mut() else { return };
        w.mark(&format!("{id} {e} {p} {key}"), now);
        w.change_pass(id, e, p, |pass| {
            if !pass[group].is_object() {
                pass[group] = json!({});
            }
            put(&mut pass[group], &key, v.clone());
        });
        if choice {
            w.stale = true;
        } else {
            w.tell(id, |i| Slot::Constant(i, e, p, key.to_lowercase().into()), &v);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn work(scene: Value) -> Work {
        Work {
            dir: PathBuf::new(),
            kind: Kind::Scene,
            file: String::new(),
            project: Value::Null,
            saved: (Value::Null, Value::Null),
            scene,
            live: None,
            stale: false,
            problem: None,
            size: [1; 2],
            last: Instant::now(),
            pick: None,
            effect: None,
            undo: Vec::new(),
            redo: Vec::new(),
            changing: Default::default(),
        }
    }

    #[test]
    fn changes_can_be_taken_back() {
        let mut w = work(json!({ "objects": [{ "id": 1, "alpha": { "user": "x", "value": 1 } }, { "id": 2, "parent": 1, "origin": "0 0 0" }, { "id": 3 }] }));
        w.set(1, "alpha", json!(0.5), 0.0);
        w.set(1, "alpha", json!(0.2), 0.1);
        // One movement of a slider is one step, and the link to the option stays.
        assert_eq!((w.undo.len(), &w.scene["objects"][0]["alpha"]), (1, &json!({ "user": "x", "value": 0.2 })));
        w.double(2, 5.0);
        assert_eq!((w.objects().len(), w.pick, w.scene["objects"][2]["parent"].as_i64()), (4, Some(4), Some(1)));
        w.remove(1, 9.0);
        assert_eq!(w.objects().len(), 1);
        (0..3).for_each(|_| w.back(false));
        assert_eq!((w.objects().len(), w.scene["objects"][0]["alpha"]["value"].as_i64()), (3, Some(1)));
        w.back(true);
        assert_eq!(w.scene["objects"][0]["alpha"]["value"], json!(0.2));
    }
}
