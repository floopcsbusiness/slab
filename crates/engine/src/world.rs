//! The scene as data: layers, their properties, and everything that changes them over time.
//! Nothing here touches the GPU, so scripts and tests can work with it directly.
use crate::lighting::{self, Light};
use crate::math::{M4, V3, add, cross, normalize, scale, sub};
use crate::puppet::Puppet;
use crate::shader::Combos;
use crate::text::{Block, Fonts};
use crate::value::{Curve, Play, Script, Setting, User, Val};
use formats::Result;
use formats::json::{self, Value};
use formats::mdl::{Mdl, Mesh};
use formats::source::Source;
use formats::tex::Tex;
use std::cell::Cell;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Image,
    Text,
    Shape,
    Particle,
    Sound,
    Light,
    Model,
    Camera,
    Group,
}

/// Named values that can change at run time. `rev` tells users of the values when to look again.
#[derive(Default, Clone, Debug)]
pub struct Props {
    values: HashMap<Rc<str>, Val>,
    pub rev: u32,
}

impl Props {
    pub fn get(&self, name: &str) -> Option<&Val> {
        self.values.get(name)
    }
    pub fn num(&self, name: &str, default: f32) -> f32 {
        self.get(name).and_then(Val::num).unwrap_or(default)
    }
    pub fn flag(&self, name: &str, default: bool) -> bool {
        self.get(name).map_or(default, Val::bool)
    }
    pub fn v3(&self, name: &str, default: V3) -> V3 {
        self.get(name).and_then(Val::v3).unwrap_or(default)
    }
    pub fn text(&self, name: &str) -> String {
        self.get(name).map(Val::text).unwrap_or_default()
    }
    pub fn set(&mut self, name: &str, v: Val) {
        match self.values.get_mut(name) {
            Some(old) if *old == v => return,
            Some(old) => *old = v,
            None => _ = self.values.insert(name.into(), v),
        }
        self.rev += 1;
    }
    pub fn iter(&self) -> impl Iterator<Item = (&Rc<str>, &Val)> {
        self.values.iter()
    }
}

#[derive(Clone, Debug, Default)]
pub struct EffectPass {
    pub constants: Props,
    pub combos: Combos,
    pub textures: Vec<Option<String>>,
    pub user_textures: Vec<Option<String>>,
}

#[derive(Clone, Debug)]
pub struct Effect {
    pub name: String,
    pub file: String,
    pub visible: bool,
    pub passes: Vec<EffectPass>,
}

/// Playback of a sprite sheet, video, sound or particle system, as far as scripts control it.
#[derive(Clone, Debug)]
pub struct Player {
    /// A script took over the sprite sheet, which otherwise follows the clock all sheets share.
    pub manual: bool,
    pub playing: bool,
    /// Whether a sound can be heard or a particle system has anything in it.
    pub active: Cell<bool>,
    pub rate: f32,
    pub looping: bool,
    /// Seconds, or the frame of a sprite sheet.
    pub time: Cell<f64>,
    pub length: Cell<f64>,
    /// How long each frame of the sprite sheet lasts. `None` until somebody asks.
    frames: Option<Rc<[f32]>>,
    video: Option<bool>,
    /// These only ever go up: starts, jumps to another time, finished rounds, and particles asked for per emitter.
    pub plays: u32,
    pub jumps: u32,
    pub ends: Cell<u32>,
    pub bursts: u32,
}

impl Default for Player {
    fn default() -> Self {
        Self {
            manual: false,
            playing: true,
            active: Cell::new(true),
            rate: 1.0,
            looping: true,
            time: Cell::new(0.0),
            length: Cell::new(0.0),
            frames: None,
            video: None,
            plays: 0,
            jumps: 0,
            ends: Cell::new(0),
            bursts: 0,
        }
    }
}

impl Player {
    fn seek(&mut self, to: f64) {
        self.time.set(to.max(0.0));
        self.jumps += 1;
    }

    /// The sprite sheet frame a script chose, if one did.
    pub fn frame(&self) -> Option<usize> {
        self.manual.then_some(self.time.get() as usize)
    }

    /// Where the clock all sprite sheets share is: the frame, and as a fraction how much of it has passed.
    fn shared(&self, time: f64) -> f64 {
        let mut t = time.rem_euclid(self.length.get().max(1e-6)) as f32;
        for (i, f) in self.frames.iter().flat_map(|f| f.iter()).enumerate() {
            if t < *f {
                return i as f64 + (t / f) as f64;
            }
            t -= f;
        }
        0.0
    }

    /// Moves a sprite sheet on.
    fn advance(&mut self, dt: f32) {
        let Some(frames) = self.frames.as_ref().filter(|f| self.manual && self.playing && !f.is_empty()) else { return };
        let n = frames.len();
        let (mut frame, mut part) = (self.time.get() as usize % n, self.time.get().fract() as f32);
        let mut left = dt * self.rate.max(0.0);
        for _ in 0..n {
            let rest = frames[frame].max(1e-4) * (1.0 - part);
            if left < rest {
                part += left / frames[frame].max(1e-4);
                break;
            }
            left -= rest;
            (frame, part) = ((frame + 1) % n, 0.0);
            self.ends.set(self.ends.get() + (frame == 0) as u32);
        }
        self.time.set(frame as f64 + part.min(0.999) as f64);
    }
}

pub struct Object {
    pub id: i64,
    pub name: String,
    pub kind: Kind,
    pub json: Rc<Value>,
    pub parent: Option<usize>,
    pub attachment: Option<String>,
    pub origin: V3,
    /// Radians.
    pub angles: V3,
    pub scale: V3,
    pub visible: bool,
    pub alpha: f32,
    pub color: V3,
    pub brightness: f32,
    pub parallax: [f32; 2],
    pub size: [f32; 2],
    pub blend_mode: i32,
    pub effects: Vec<Effect>,
    /// Overrides for the layer's own material; 3D models have one per part.
    pub materials: Vec<EffectPass>,
    /// Everything that is not a field of its own, by its name in the scene file.
    pub props: Props,
    /// Particle adjustments, by name.
    pub instance: Props,
    pub puppet: Option<Puppet>,
    /// Laid out text, for text layers that have been visible.
    pub text: Option<Block>,
    pub alive: bool,
    /// Tells a new layer from the destroyed one whose place it took.
    pub generation: u32,
    pub play: Player,
    /// Local space to scene space; valid after `World::transforms`.
    pub world: M4,
    /// Visible, and so are all its parents.
    pub shown: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Slot {
    Object(usize, Rc<str>),
    General(Rc<str>),
    EffectVisible(usize, usize),
    Constant(usize, usize, usize, Rc<str>),
    /// Layer, part, name.
    Material(usize, usize, Rc<str>),
    Instance(usize, Rc<str>),
    /// A puppet animation: layer, position in its list, `visible`, `blend` or `rate`.
    Animation(usize, usize, Rc<str>),
}

impl Slot {
    /// The layer a property belongs to.
    pub fn object(&self) -> Option<usize> {
        match self {
            Self::General(_) => None,
            Self::Object(o, _) | Self::EffectVisible(o, _) | Self::Constant(o, ..) | Self::Material(o, ..) | Self::Instance(o, _) | Self::Animation(o, ..) => Some(*o),
        }
    }
    /// Whether two properties belong to the same thing.
    pub fn beside(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Constant(a, b, c, _), Self::Constant(x, y, z, _)) => (a, b, c) == (x, y, z),
            (Self::EffectVisible(a, b), Self::EffectVisible(x, y)) | (Self::Animation(a, b, _), Self::Animation(x, y, _)) | (Self::Material(a, b, _), Self::Material(x, y, _)) => (a, b) == (x, y),
            _ => std::mem::discriminant(self) == std::mem::discriminant(other) && self.object() == other.object(),
        }
    }
    pub fn name(&self) -> &str {
        match self {
            Self::Object(_, n) | Self::General(n) | Self::Constant(.., n) | Self::Material(.., n) | Self::Instance(_, n) | Self::Animation(.., n) => n,
            Self::EffectVisible(..) => "visible",
        }
    }
}

pub struct CurveState {
    pub curve: Rc<Curve>,
    pub frame: f32,
    pub playing: bool,
    pub rate: f32,
}

pub struct Binding {
    pub slot: Slot,
    pub user: Option<User>,
    pub curve: Option<CurveState>,
    /// The value before curves are applied.
    pub base: Val,
}

/// What the desktop tells a scene each frame.
#[derive(Clone, Copy, Default, Debug)]
pub struct Input {
    /// 0..1 across the screen, y down.
    pub pointer: [f32; 2],
    pub down: bool,
    /// Something covers the desktop under the pointer.
    pub covered: bool,
}

/// What scripts keep between runs: per screen, then shared by all screens.
#[derive(Default)]
pub struct Storage {
    pub places: [BTreeMap<String, String>; 2],
    pub changed: bool,
}

pub struct World {
    pub files: Rc<Source>,
    pub objects: Vec<Object>,
    /// Drawing order, bottom first.
    pub order: Vec<usize>,
    pub general: Props,
    pub user: HashMap<String, Val>,
    pub user_rev: u32,
    pub bindings: Vec<Binding>,
    /// Scripts nobody has started yet.
    pub fresh: Vec<(Slot, Script)>,
    pub storage: Storage,
    /// User shortcuts a script wants opened.
    pub opens: Vec<String>,
    /// A script or shader listens to audio.
    pub listens: bool,
    /// How fast everything runs; 1 is normal.
    pub pace: f32,
    pub screensaver: bool,
    free: Vec<usize>,
    defaults: HashMap<(String, usize), Rc<BTreeMap<String, Val>>>,
    models: HashMap<String, Option<Rc<Mdl>>>,
    /// Shapes of models that layers are about to be built from.
    shapes: RefCell<HashMap<String, Rc<Vec<Mesh>>>>,
    fonts: Fonts,
    /// Things that went wrong, for the log.
    pub problems: Vec<String>,
    pub time: f64,
    pub dt: f32,
    pub input: Input,
    pub input_last: Input,
    /// Pointer position after the parallax delay, 0..1.
    pub parallax: [f32; 2],
    pub screen: [f32; 2],
    /// Scene size for flat scenes; `None` means a perspective camera.
    pub ortho: Option<[f32; 2]>,
    pub eye: V3,
    pub center: V3,
    pub up: V3,
}

fn vec2(v: &Value) -> Option<[f32; 2]> {
    let f = json::floats(v)?;
    Some([f[0], *f.get(1).unwrap_or(&f[0])])
}

fn combos(v: &Value) -> Combos {
    v.as_object().into_iter().flatten().filter_map(|(k, v)| Some((k.to_uppercase(), json::num(v)? as i32))).collect()
}

fn names(v: &Value) -> Vec<Option<String>> {
    v.as_array().into_iter().flatten().map(|t| t.as_str().map(str::to_owned)).collect()
}

/// `usertextures` entries are names or `{ "name": .., "type": .. }`.
pub fn user_textures(v: &Value) -> Vec<Option<String>> {
    v.as_array().into_iter().flatten().map(|t| t.as_str().or(t["name"].as_str()).map(str::to_owned)).collect()
}

impl EffectPass {
    /// Reads a `passes` entry, a material pass or an `instance` block; they share their keys.
    pub fn parse(v: &Value) -> (Self, Vec<(Rc<str>, Setting)>) {
        let settings = v["constantshadervalues"].as_object().into_iter().flatten().map(|(k, v)| (Rc::from(k.to_lowercase()), Setting::parse(v)));
        let p = Self { constants: Props::default(), combos: combos(&v["combos"]), textures: names(&v["textures"]), user_textures: user_textures(&v["usertextures"]) };
        (p, settings.collect())
    }
}

impl World {
    pub fn load(files: Rc<Source>, main: &str, user: HashMap<String, Val>) -> Result<Self> {
        let scene = files.json(main)?;
        let general = &scene["general"];
        let camera = &scene["camera"];
        let p = &general["orthogonalprojection"];
        let ortho = p.is_object().then(|| {
            let n = |k, d| json::num(&p[k]).filter(|v| *v > 0.0).unwrap_or(d) as f32;
            [n("width", 1920.0), n("height", 1080.0)]
        });
        let mut w = Self {
            files,
            objects: Vec::new(),
            order: Vec::new(),
            general: Props::default(),
            user,
            user_rev: 1,
            bindings: Vec::new(),
            fresh: Vec::new(),
            storage: Storage::default(),
            opens: Vec::new(),
            listens: false,
            pace: 1.0,
            screensaver: false,
            free: Vec::new(),
            defaults: HashMap::new(),
            models: HashMap::new(),
            shapes: RefCell::default(),
            fonts: Fonts::default(),
            problems: Vec::new(),
            time: 0.0,
            dt: 0.0,
            input: Input { pointer: [0.5; 2], down: false, covered: false },
            input_last: Input { pointer: [0.5; 2], down: false, covered: false },
            parallax: [0.5; 2],
            screen: [1920.0, 1080.0],
            ortho,
            eye: json::vec(&camera["eye"], [0.0, 0.0, 1.0]),
            center: json::vec(&camera["center"], [0.0; 3]),
            up: json::vec(&camera["up"], [0.0, 1.0, 0.0]),
        };
        for (k, v) in general.as_object().into_iter().flatten().filter(|(k, _)| *k != "orthogonalprojection") {
            w.bind(Slot::General(k.as_str().into()), Setting::parse(v));
        }
        for o in scene["objects"].as_array().into_iter().flatten().filter(|o| o.is_object()) {
            w.add(o.clone());
        }
        w.link_parents(0..w.objects.len());
        w.transforms();
        Ok(w)
    }

    /// Adds a layer from its scene file description and returns its index.
    pub fn add(&mut self, o: Value) -> usize {
        let i = self.free.pop().unwrap_or(self.objects.len());
        let generation = self.objects.get(i).map_or(0, |o| o.generation + 1);
        let given = |k: &str| o.get(k).is_some_and(|v| !v.is_null());
        let kind = if given("image") {
            Kind::Image
        } else if given("text") {
            Kind::Text
        } else if given("particle") {
            Kind::Particle
        } else if given("sound") {
            Kind::Sound
        } else if given("light") {
            Kind::Light
        } else if given("model") {
            Kind::Model
        } else if given("camera") {
            Kind::Camera
        } else if given("shape") {
            Kind::Shape
        } else {
            Kind::Group
        };
        let id = json::num(&o["id"]).map(|n| n as i64).unwrap_or_else(|| self.objects.iter().map(|o| o.id).max().unwrap_or(0) + 1);
        let object = Object {
            id,
            name: o["name"].as_str().unwrap_or_default().into(),
            kind,
            parent: None,
            attachment: o["attachment"].as_str().map(str::to_owned),
            origin: [0.0; 3],
            angles: [0.0; 3],
            scale: [1.0; 3],
            visible: true,
            alpha: 1.0,
            color: [1.0; 3],
            brightness: 1.0,
            parallax: [1.0; 2],
            size: vec2(&o["size"]).unwrap_or([0.0; 2]),
            blend_mode: json::num(&o["colorBlendMode"]).unwrap_or(0.0) as i32,
            effects: Vec::new(),
            materials: vec![EffectPass::default()],
            props: Props::default(),
            instance: Props::default(),
            puppet: None,
            text: None,
            alive: true,
            generation,
            play: {
                let silent = kind == Kind::Sound && o["startsilent"].as_bool() == Some(true);
                Player { playing: !silent, active: Cell::new(!silent), ..Default::default() }
            },
            world: M4::IDENTITY,
            shown: false,
            json: Rc::new(Value::Null),
        };
        if i < self.objects.len() {
            self.objects[i] = object;
        } else {
            self.objects.push(object);
        }
        // These are structure, not properties, and are read elsewhere.
        const SKIP: [&str; 12] =
            ["id", "name", "parent", "effects", "instance", "instanceoverride", "animationlayers", "dependencies", "size", "colorBlendMode", "attachment", "config"];
        for (k, v) in o.as_object().into_iter().flatten().filter(|(k, v)| !SKIP.contains(&k.as_str()) && !v.is_null()) {
            self.bind(Slot::Object(i, k.as_str().into()), Setting::parse(v));
        }
        let model = o["image"].as_str().filter(|_| kind == Kind::Image).and_then(|m| self.files.json(m).ok()).unwrap_or(Value::Null);
        let bones = if kind == Kind::Model { o["model"].as_str() } else { model["puppet"].as_str() }.and_then(|f| self.model(f));
        let parts: Vec<String> = match (&bones, model["material"].as_str()) {
            (Some(m), None) => m.meshes.iter().map(|m| m.material.clone()).collect(),
            (_, own) => own.map(str::to_owned).into_iter().collect(),
        };
        self.objects[i].materials.resize(parts.len().max(1), EffectPass::default());
        for (part, file) in parts.iter().enumerate() {
            let Ok(m) = self.files.json(file) else { continue };
            // Fixed values are read when the material is loaded; these can change later.
            for (k, s) in EffectPass::parse(&m["passes"][0]).1.into_iter().filter(|(_, s)| s.dynamic()) {
                self.bind(Slot::Material(i, part, k), s);
            }
        }
        self.objects[i].puppet = bones.filter(|m| !m.bones.is_empty()).map(Puppet::new);
        for v in o["animationlayers"].as_array().into_iter().flatten() {
            let Some(l) = self.objects[i].puppet.as_mut().and_then(|p| p.add_layer(v)) else { continue };
            for k in ["visible", "blend", "rate"] {
                if let Some(v) = v.get(k).filter(|v| !v.is_null()) {
                    self.bind(Slot::Animation(i, l, k.into()), Setting::parse(v));
                }
            }
        }
        for (k, v) in o["instanceoverride"].as_object().into_iter().flatten().filter(|(k, _)| *k != "id") {
            self.bind(Slot::Instance(i, k.as_str().into()), Setting::parse(v));
        }
        if o["instance"].is_object() {
            let (pass, constants) = EffectPass::parse(&o["instance"]);
            let constants_so_far = std::mem::take(&mut self.objects[i].materials[0].constants);
            self.objects[i].materials[0] = EffectPass { constants: constants_so_far, ..pass };
            for (k, s) in constants {
                self.bind(Slot::Material(i, 0, k), s);
            }
        }
        for (e, fx) in o["effects"].as_array().into_iter().flatten().filter(|e| e["file"].is_string()).enumerate() {
            self.objects[i].effects.push(Effect {
                name: fx["name"].as_str().unwrap_or_default().into(),
                file: fx["file"].as_str().unwrap_or_default().into(),
                visible: true,
                passes: Vec::new(),
            });
            for (p, pass) in fx["passes"].as_array().into_iter().flatten().enumerate() {
                let (data, constants) = EffectPass::parse(pass);
                self.objects[i].effects[e].passes.push(data);
                for (k, s) in constants {
                    self.bind(Slot::Constant(i, e, p, k), s);
                }
            }
            if let Some(v) = fx.get("visible") {
                self.bind(Slot::EffectVisible(i, e), Setting::parse(v));
            }
        }
        self.objects[i].json = Rc::new(o);
        self.order.push(i);
        i
    }

    /// Keeps a message for the log. Repeats are dropped, and so is everything after the first few hundred.
    pub fn log(&mut self, text: String) {
        if self.problems.len() < 300 && !self.problems.contains(&text) {
            self.problems.push(text);
        }
    }

    fn read_model(&self, name: &str) -> Option<Mdl> {
        let mut m = Mdl::parse(&self.files.read(name)?).ok()?;
        let bare = m.meshes.iter().map(|m| Mesh { material: m.material.clone(), skinned: m.skinned, vertices: Vec::new(), indices: Vec::new() }).collect();
        self.shapes.borrow_mut().insert(name.into(), Rc::new(std::mem::replace(&mut m.meshes, bare)));
        Some(m)
    }

    /// Loads a model file once. Its meshes come without points, see `meshes`.
    pub fn model(&mut self, name: &str) -> Option<Rc<Mdl>> {
        if let Some(m) = self.models.get(name) {
            return m.clone();
        }
        let m = self.read_model(name).map(Rc::new);
        self.models.insert(name.into(), m.clone());
        m
    }

    /// The full meshes of a model.
    pub fn meshes(&self, name: &str) -> Option<Rc<Vec<Mesh>>> {
        if !self.shapes.borrow().contains_key(name) {
            self.read_model(name)?;
        }
        self.shapes.borrow().get(name).cloned()
    }

    /// Frees the meshes once the graphics card has them. Layers built later read their file again.
    pub fn forget_meshes(&self) {
        self.shapes.borrow_mut().clear();
    }

    /// Turns parent ids into indices.
    pub fn link_parents(&mut self, layers: std::ops::Range<usize>) {
        for i in layers {
            let Some(id) = json::num(&self.objects[i].json["parent"]).map(|n| n as i64) else { continue };
            self.objects[i].parent = self.objects.iter().position(|o| o.id == id && o.alive).filter(|&p| p != i);
        }
    }

    fn bind(&mut self, slot: Slot, s: Setting) {
        let dynamic = s.dynamic();
        let mut base = s.value.clone().unwrap_or(Val::Num(0.0));
        if let Some(u) = &s.user
            && let Some(v) = self.user.get(&u.name)
        {
            base = u.resolve(v);
        }
        if s.value.is_some() || s.user.is_some() {
            self.set(&slot, base.clone());
        }
        if dynamic {
            // Without a stored value the property keeps its default as the starting point.
            let base = if s.value.is_some() || s.user.is_some() { base } else { self.get(&slot).unwrap_or(base) };
            let curve = s.curve.map(|c| CurveState { frame: 0.0, playing: !c.start_paused, rate: 1.0, curve: c });
            if let Some(s) = s.script {
                self.fresh.push((slot.clone(), s));
            }
            if s.user.is_some() || curve.is_some() {
                self.bindings.push(Binding { slot, user: s.user, curve, base });
            }
        }
    }

    pub fn get(&self, slot: &Slot) -> Option<Val> {
        match slot {
            Slot::General(n) => self.general.get(n).cloned(),
            Slot::EffectVisible(o, e) => Some(Val::Bool(self.objects.get(*o)?.effects.get(*e)?.visible)),
            Slot::Constant(o, e, p, n) => self.objects.get(*o)?.effects.get(*e)?.passes.get(*p)?.constants.get(n).cloned(),
            Slot::Material(o, p, n) => self.objects.get(*o)?.materials.get(*p)?.constants.get(n).cloned(),
            Slot::Instance(o, n) => self.objects.get(*o)?.instance.get(n).cloned(),
            Slot::Object(o, n) => self.objects.get(*o)?.get(n),
            Slot::Animation(o, l, n) => {
                let l = self.objects.get(*o)?.puppet.as_ref()?.layers.get(*l)?;
                Some(match &**n {
                    "visible" => Val::Bool(l.visible),
                    "blend" => Val::Num(l.blend),
                    _ => Val::Num(l.rate),
                })
            }
        }
    }

    pub fn set(&mut self, slot: &Slot, v: Val) {
        match slot {
            Slot::General(n) => self.general.set(n, v),
            Slot::Object(o, n) => {
                if let Some(o) = self.objects.get_mut(*o) {
                    o.set(n, v);
                }
            }
            Slot::EffectVisible(o, e) => {
                if let Some(e) = self.objects.get_mut(*o).and_then(|o| o.effects.get_mut(*e)) {
                    e.visible = v.bool();
                }
            }
            Slot::Constant(o, e, p, n) => {
                if let Some(p) = self.objects.get_mut(*o).and_then(|o| o.effects.get_mut(*e)?.passes.get_mut(*p)) {
                    p.constants.set(n, v);
                }
            }
            Slot::Animation(o, l, n) => {
                if let Some(l) = self.objects.get_mut(*o).and_then(|o| o.puppet.as_mut()?.layers.get_mut(*l)) {
                    match &**n {
                        "visible" => l.visible = v.bool(),
                        "blend" => l.blend = v.num().unwrap_or(l.blend),
                        _ => l.rate = v.num().unwrap_or(l.rate),
                    }
                }
            }
            Slot::Material(o, p, n) => {
                if let Some(m) = self.objects.get_mut(*o).and_then(|o| o.materials.get_mut(*p)) {
                    m.constants.set(n, v);
                }
            }
            Slot::Instance(o, n) => {
                if let Some(o) = self.objects.get_mut(*o) {
                    o.instance.set(n, v);
                }
            }
        }
    }

    /// Applies changed user properties to everything bound to them.
    pub fn set_user(&mut self, changes: &[(String, Val)]) {
        for (k, v) in changes {
            self.user.insert(k.clone(), v.clone());
        }
        self.user_rev += 1;
        for i in 0..self.bindings.len() {
            let b = &self.bindings[i];
            let Some(u) = &b.user else { continue };
            let Some((_, v)) = changes.iter().rev().find(|(k, _)| *k == u.name) else { continue };
            let v = u.resolve(v);
            let slot = b.slot.clone();
            self.bindings[i].base = v.clone();
            self.set(&slot, v);
        }
    }

    /// One frame of everything that moves, without scripts.
    pub fn step(&mut self, dt: f32, input: Input) {
        self.advance(dt, input);
        self.settle();
    }

    /// Brings everything in line with changed properties. Scripts run between `advance` and this.
    pub fn settle(&mut self) {
        self.puppets();
        self.transforms();
        self.texts();
    }

    /// Lays out visible text that changed.
    fn texts(&mut self) {
        for o in self.objects.iter_mut().filter(|o| o.kind == Kind::Text && o.shown) {
            if let Err(e) = self.fonts.update(&self.files, o) {
                self.problems.push(format!("{}: {e}", o.name));
            }
        }
    }

    /// Moves time forward and applies keyframes.
    pub fn advance(&mut self, dt: f32, input: Input) {
        self.time += dt as f64;
        self.dt = dt;
        self.input_last = std::mem::replace(&mut self.input, input);
        let delay = self.general.num("cameraparallaxdelay", 0.1);
        let k = if delay <= 0.0 { 1.0 } else { 1.0 - (-dt / delay).exp() };
        for (p, target) in self.parallax.iter_mut().zip(input.pointer) {
            *p += (target - *p) * k;
        }
        for i in 0..self.bindings.len() {
            let b = &mut self.bindings[i];
            let Some(c) = &mut b.curve else { continue };
            if c.playing {
                c.frame += dt * c.curve.fps * c.rate;
                if c.curve.mode == Play::Single && !(0.0..=c.curve.length).contains(&c.frame) {
                    c.frame = c.frame.clamp(0.0, c.curve.length);
                    c.playing = false;
                }
                // Counting on for days would cost precision.
                let round = c.curve.length * if c.curve.mode == Play::Mirror { 2.0 } else { 1.0 };
                if c.curve.mode != Play::Single && round > 0.0 && !(0.0..round).contains(&c.frame) {
                    c.frame = c.frame.rem_euclid(round);
                }
            }
            let v = c.curve.at(c.curve.mode.fold(c.frame, c.curve.length), &b.base);
            let slot = b.slot.clone();
            self.set(&slot, v);
        }
        for o in self.objects.iter_mut().filter(|o| o.alive) {
            o.play.advance(dt);
        }
    }

    /// The curve on a property, looked up by either of their names, among what belongs to the same thing.
    pub fn curve(&mut self, like: &Slot, name: &str) -> Option<&mut Binding> {
        self.bindings.iter_mut().find(|b| b.slot.beside(like) && b.curve.as_ref().is_some_and(|c| b.slot.name() == name || c.curve.name == name))
    }

    /// Scene-space matrix of a layer as it is right now.
    pub fn matrix(&self, i: usize) -> M4 {
        self.matrix_at(i, 0)
    }

    fn matrix_at(&self, i: usize, depth: usize) -> M4 {
        let Some(o) = self.objects.get(i).filter(|_| depth < 64) else { return M4::IDENTITY };
        let m = M4::trs(o.origin, o.angles, o.scale);
        o.parent.map_or(m, |p| m.then(&self.socket(p, o.attachment.as_deref(), depth + 1)))
    }

    /// The matrix children of a layer hang on.
    fn socket(&self, parent: usize, attachment: Option<&str>, depth: usize) -> M4 {
        let m = self.matrix_at(parent, depth);
        let at = attachment.and_then(|a| self.objects.get(parent)?.puppet.as_ref()?.attachment(a));
        at.map_or(m, |a| a.then(&m))
    }

    /// Size of a layer in its own units, working it out if nothing has needed it yet.
    pub fn layer_size(&mut self, i: usize) -> [f32; 2] {
        let Some(o) = self.objects.get_mut(i) else { return [0.0; 2] };
        if o.kind == Kind::Text {
            let _ = self.fonts.update(&self.files, o);
        } else if o.kind == Kind::Image && (o.size[0] <= 0.0 || o.size[1] <= 0.0) {
            let model = o.json["image"].as_str().and_then(|m| self.files.json(m).ok()).unwrap_or(Value::Null);
            let n = |k: &str| json::num(&model[k]).unwrap_or(0.0) as f32;
            o.size = [n("width"), n("height")];
            if json::boolean(&model["projectlayer"]) == Some(true) || json::boolean(&model["fullscreen"]) == Some(true) {
                o.size = self.ortho.unwrap_or(self.screen);
            } else if o.size[0] <= 0.0
                && let Some(b) = self.picture(i)
                && let Ok(t) = Tex::parse(&b)
            {
                self.objects[i].size = if t.frames.is_empty() { t.image } else { t.frame_size }.map(|v| v as f32);
            }
        }
        self.objects[i].size
    }

    /// The name of the first texture of an image layer.
    pub fn picture_name(&self, i: usize) -> Option<String> {
        let o = self.objects.get(i)?;
        let given = o.materials.first()?.textures.first().cloned().flatten();
        given.or_else(|| {
            let model = self.files.json(o.json["image"].as_str()?).ok()?;
            let material = self.files.json(model["material"].as_str()?).ok()?;
            material["passes"][0]["textures"][0].as_str().map(str::to_owned)
        })
    }

    /// The file behind the first texture of an image layer.
    pub fn picture(&self, i: usize) -> Option<Vec<u8>> {
        self.files.read(&format!("materials/{}.tex", self.picture_name(i)?))
    }

    /// Where the middle of a layer's picture is, relative to its position.
    pub fn middle_offset(&mut self, i: usize) -> [f32; 2] {
        let size = self.layer_size(i);
        let Some(o) = self.objects.get(i) else { return [0.0; 2] };
        match o.kind {
            Kind::Text => o.text.as_ref().map_or([0.0; 2], |t| t.offset),
            Kind::Image => crate::image::alignment(&o.props.text("alignment"), size),
            _ => [0.0; 2],
        }
    }

    /// Creates a layer while the scene runs and puts it at a place in the drawing order.
    pub fn create(&mut self, v: Value, at: Option<usize>) -> usize {
        let i = self.add(v);
        self.link_parents(i..i + 1);
        if let Some(at) = at {
            self.reorder(i, at);
        }
        i
    }

    /// Moves a layer to a place in the drawing order.
    pub fn reorder(&mut self, i: usize, at: usize) -> bool {
        let Some(from) = self.order.iter().position(|&o| o == i) else { return false };
        self.order.remove(from);
        self.order.insert(at.min(self.order.len()), i);
        true
    }

    /// Removes a layer with everything attached to it, and says which places became free.
    pub fn destroy(&mut self, i: usize) -> Vec<usize> {
        if !self.objects.get(i).is_some_and(|o| o.alive) {
            return Vec::new();
        }
        let mut gone = vec![i];
        self.objects[i].alive = false;
        for c in 0..self.objects.len() {
            if self.objects[c].alive && self.objects[c].parent == Some(i) {
                gone.extend(self.destroy(c));
            }
        }
        let o = &mut self.objects[i];
        (o.puppet, o.text, o.parent, o.shown) = (None, None, None, false);
        o.effects.clear();
        self.order.retain(|&o| o != i);
        self.bindings.retain(|b| b.slot.object() != Some(i));
        self.fresh.retain(|(s, _)| s.object() != Some(i));
        self.free.push(i);
        gone
    }

    /// Hangs a layer on another one, or on nothing.
    pub fn set_parent(&mut self, i: usize, parent: Option<usize>, attachment: Option<String>, stay: bool) {
        let mut up = parent;
        while let Some(p) = up {
            if p == i {
                return;
            }
            up = self.objects.get(p).and_then(|o| o.parent);
        }
        if i >= self.objects.len() || parent.is_some_and(|p| !self.objects.get(p).is_some_and(|o| o.alive)) {
            return;
        }
        let local = match (stay, &attachment, parent) {
            (false, ..) => None,
            (true, Some(_), Some(_)) => Some(M4::IDENTITY),
            (true, _, p) => Some(p.map_or(self.matrix(i), |p| self.matrix(i).then(&self.matrix(p).inverse()))),
        };
        let o = &mut self.objects[i];
        (o.parent, o.attachment) = (parent, attachment);
        if let Some(m) = local {
            let k = crate::puppet::split(&m.0);
            (o.origin, o.angles, o.scale) = (k.pos, k.angles, k.scale);
        }
    }

    /// Where the pointer is on a layer, in the layer's own pixels from its top left corner.
    pub fn local(&mut self, i: usize) -> [f32; 2] {
        let (size, off) = (self.layer_size(i), self.middle_offset(i));
        let Some(o) = self.objects.get(i) else { return [0.0; 2] };
        let mut m = self.matrix(i);
        let p = add(add(m.translation(), self.parallax_offset(o)), self.anchor_offset(o));
        m.0[12..15].copy_from_slice(&p);
        let (from, dir) = match self.ortho {
            Some(_) => (self.cursor(), [0.0, 0.0, 1.0]),
            None => {
                let [eye, center, up] = self.lookout();
                let forward = normalize(sub(center, eye));
                let right = normalize(cross(forward, up));
                let up = cross(right, forward);
                let reach = (self.fov().to_radians() * 0.5).tan();
                let [x, y] = [(self.input.pointer[0] * 2.0 - 1.0) * reach * self.screen[0] / self.screen[1], (1.0 - self.input.pointer[1] * 2.0) * reach];
                (eye, add(forward, add(scale(right, x), scale(up, y))))
            }
        };
        let back = m.inverse();
        let (from, dir) = (back.point(from), back.dir(dir));
        // Follow the line of sight to the plane the layer lies in.
        let t = if dir[2].abs() > 1e-6 { -from[2] / dir[2] } else { 0.0 };
        let [x, y] = [from[0] + dir[0] * t, from[1] + dir[1] * t];
        [x - off[0] + size[0] * 0.5, size[1] * 0.5 - (y - off[1])]
    }

    /// Layers under the pointer that react to it, topmost first, with the pointer's place on them.
    pub fn hits(&mut self) -> Vec<(usize, [f32; 2])> {
        let mut out = Vec::new();
        if self.input.covered {
            return out;
        }
        for i in self.order.clone().into_iter().rev() {
            let o = &self.objects[i];
            if !o.shown || !matches!(o.kind, Kind::Image | Kind::Text) || !o.props.flag("solid", true) {
                continue;
            }
            let stop = o.props.flag("disablepropagation", false);
            let (size, at) = (self.layer_size(i), self.local(i));
            if (0..2).all(|a| (0.0..=size[a]).contains(&at[a])) {
                out.push((i, at));
                if stop {
                    break;
                }
            }
        }
        out
    }

    /// Everything the shader of an effect pass can be told, with the values it has if nobody does.
    pub fn defaults(&mut self, i: usize, e: usize, p: usize) -> Rc<BTreeMap<String, Val>> {
        let Some(file) = self.objects.get(i).and_then(|o| o.effects.get(e)).map(|e| e.file.clone()) else { return Rc::default() };
        if let Some(d) = self.defaults.get(&(file.clone(), p)) {
            return d.clone();
        }
        let read = || {
            let effect = self.files.json(&file).ok()?;
            let pass = self.files.json(effect["passes"][p]["material"].as_str()?).ok()?["passes"][0].clone();
            let shader = crate::shader::Source2::load(&self.files, pass["shader"].as_str()?).ok()?;
            let mut out = BTreeMap::new();
            for u in shader.uniforms.values() {
                let (Some(name), Some(v)) = (&u.material, &u.default) else { continue };
                let mut a = [0.0; 4];
                a.iter_mut().zip(v).for_each(|(a, v)| *a = *v);
                out.insert(name.clone(), if v.len() == 1 { Val::Num(v[0]) } else { Val::Vec(a, v.len().min(4)) });
            }
            for (k, v) in pass["constantshadervalues"].as_object().into_iter().flatten() {
                out.extend(Val::from_json(v).map(|v| (k.to_lowercase(), v)));
            }
            Some(Rc::new(out))
        };
        let d = read().unwrap_or_default();
        self.defaults.insert((file, p), d.clone());
        d
    }

    /// Commands scripts give to sprite sheets, videos, sounds and particle systems. Questions return a number.
    pub fn player(&mut self, i: usize, what: &str, n: f64) -> Option<f64> {
        let time = self.time;
        if matches!(what, "sheet" | "video") && self.objects.get(i)?.play.video.is_none() {
            let b = self.picture(i).unwrap_or_default();
            let t = Tex::parse(&b);
            let p = &mut self.objects[i].play;
            p.video = Some(t.as_ref().is_ok_and(|t| t.video));
            let frames: Rc<[f32]> = t.iter().flat_map(|t| &t.frames).map(|f| f.time).collect();
            if !frames.is_empty() {
                p.length.set(frames.iter().map(|f| *f as f64).sum());
            }
            p.frames = Some(frames);
        }
        let o = self.objects.get_mut(i)?;
        let (p, counted) = (&mut o.play, matches!(o.kind, Kind::Particle | Kind::Sound));
        let frames = p.frames.as_ref().map_or(0, |f| f.len());
        if frames > 0 && !p.manual {
            p.time.set(p.shared(time));
            p.manual = matches!(what, "pause" | "stop" | "seek") || what == "setRate" && n != 1.0;
        }
        let yes = |b: bool| Some(b as u8 as f64);
        match what {
            "sheet" => return Some(1.0).filter(|_| frames > 0),
            "video" => return Some(1.0).filter(|_| p.video == Some(true)),
            "playing" => return yes(if counted || p.video == Some(true) { p.active.get() } else { p.playing }),
            "time" => return Some(p.time.get()),
            "duration" => return Some(p.length.get()),
            "frames" => return Some(frames as f64),
            "rate" => return Some(p.rate as f64),
            "looping" => return yes(p.looping),
            "ends" => return Some(p.ends.get() as f64),
            "setRate" => p.rate = n as f32,
            "setLoop" => p.looping = n != 0.0,
            "play" => {
                (p.playing, p.plays) = (true, p.plays + 1);
                p.active.set(true);
            }
            "pause" => {
                p.playing = false;
                if o.kind != Kind::Particle {
                    p.active.set(false);
                }
            }
            "stop" => {
                p.playing = false;
                p.active.set(false);
                p.seek(0.0);
            }
            "seek" => p.seek(if frames > 0 { n.trunc().clamp(0.0, frames as f64 - 1.0) } else { n }),
            "join" => (p.manual, p.rate) = (false, 1.0),
            "emit" => p.bursts += n.clamp(0.0, 10000.0) as u32,
            _ => {}
        }
        None
    }

    pub fn puppets(&mut self) {
        let dt = self.dt;
        for o in self.objects.iter_mut().filter(|o| o.alive) {
            if let Some(p) = &mut o.puppet {
                p.advance(dt);
            }
        }
    }

    /// Resolves parents into scene-space matrices.
    pub fn transforms(&mut self) {
        let mut done = vec![false; self.objects.len()];
        for i in 0..self.objects.len() {
            self.resolve(i, &mut done, 0);
        }
    }

    fn resolve(&mut self, i: usize, done: &mut [bool], depth: usize) {
        if std::mem::replace(&mut done[i], true) {
            return;
        }
        let o = &self.objects[i];
        let mut m = M4::trs(o.origin, o.angles, o.scale);
        let mut shown = o.visible && o.alive;
        // The depth limit also ends accidental parent loops.
        if let Some(p) = o.parent.filter(|_| depth < 64) {
            self.resolve(p, done, depth + 1);
            let parent = &self.objects[p];
            if let (Some(a), Some(puppet)) = (&self.objects[i].attachment, &parent.puppet)
                && let Some(at) = puppet.attachment(a)
            {
                m = m.then(&at);
            }
            m = m.then(&parent.world);
            shown &= parent.shown;
        }
        let o = &mut self.objects[i];
        (o.world, o.shown) = (m, shown);
    }

    pub fn find(&self, name: &str) -> Option<usize> {
        self.objects.iter().position(|o| o.alive && o.name == name)
    }

    /// The camera layer in charge, for scenes that have one.
    fn camera(&self) -> Option<&Object> {
        self.order.iter().map(|&i| &self.objects[i]).find(|o| o.kind == Kind::Camera && o.shown)
    }

    /// Eye, the point it looks at, and what is up, for scenes with depth.
    pub fn lookout(&self) -> [V3; 3] {
        self.camera().map_or([self.eye, self.center, self.up], |c| {
            let at = c.world.translation();
            [at, sub(at, normalize(c.world.row(2))), normalize(c.world.row(1))]
        })
    }

    /// The point in the middle of the picture, for flat scenes.
    pub fn focus(&self) -> [f32; 2] {
        let (m, c) = (self.middle(), self.camera().map_or([0.0; 3], |c| c.world.translation()));
        if self.ortho.is_some() { [m[0] + c[0], m[1] + c[1]] } else { m }
    }

    /// How much of the scene is visible, in scene units.
    pub fn view_size(&self) -> [f32; 2] {
        let [w, h] = self.ortho.unwrap_or(self.screen);
        let zoom = self.general.num("zoom", 1.0) * self.camera().map_or(1.0, |c| c.props.num("zoom", 1.0));
        let fit = (self.screen[0] / w).max(self.screen[1] / h) * zoom.max(0.01);
        [self.screen[0] / fit, self.screen[1] / fit]
    }

    /// Middle of the scene, where the flat camera looks.
    pub fn middle(&self) -> [f32; 2] {
        self.ortho.map_or([0.0; 2], |[w, h]| [w * 0.5, h * 0.5])
    }

    pub fn fov(&self) -> f32 {
        let own = self.general.num("fov", 50.0);
        self.camera().map_or(own, |c| c.props.num("fov", own))
    }

    /// Time of day as 0..1.
    pub fn daytime(&self) -> f32 {
        let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
        (t.wHour as f32 * 3600.0 + t.wMinute as f32 * 60.0 + t.wSecond as f32 + t.wMilliseconds as f32 * 1e-3) / 86400.0
    }

    /// Camera movement from the scene's shake settings.
    pub fn shake(&self) -> [f32; 2] {
        let g = &self.general;
        if !g.flag("camerashake", false) {
            return [0.0; 2];
        }
        let (amplitude, speed, rough) = (g.num("camerashakeamplitude", 0.5), g.num("camerashakespeed", 3.0), g.num("camerashakeroughness", 1.0));
        let t = self.time as f32 * speed;
        let wave = |a: f32, b: f32| (t * a).sin() + rough * 0.5 * (t * b).sin();
        let unit = self.ortho.map_or(1.0, |s| s[1] / 1080.0) * 10.0 * amplitude;
        [wave(0.73, 1.91) * unit, wave(0.61, 2.17) * unit]
    }

    /// Scene position under the pointer.
    pub fn cursor(&self) -> V3 {
        let (v, m) = (self.view_size(), self.focus());
        [m[0] + (self.input.pointer[0] - 0.5) * v[0], m[1] + (0.5 - self.input.pointer[1]) * v[1], 0.0]
    }

    /// How far parallax moves a layer. Attached layers move along with the one everything hangs on.
    pub fn parallax_offset(&self, o: &Object) -> V3 {
        let mut o = o;
        for _ in 0..64 {
            let Some(p) = o.parent else { break };
            o = &self.objects[p];
        }
        let g = &self.general;
        let (Some(size), true) = (self.ortho, g.flag("cameraparallax", false)) else { return [0.0; 3] };
        let (amount, influence) = (g.num("cameraparallaxamount", 0.5), g.num("cameraparallaxmouseinfluence", 0.5));
        let m = self.middle();
        let at = o.world.translation();
        let mouse = [(0.5 - self.parallax[0]) * size[0] * influence, (self.parallax[1] - 0.5) * size[1] * influence];
        [(at[0] - m[0] + mouse[0]) * o.parallax[0] * amount, (at[1] - m[1] + mouse[1]) * o.parallax[1] * amount, 0.0]
    }

    /// Keeps layers tied to a screen edge at the same distance from it when the picture is cropped.
    pub fn anchor_offset(&self, o: &Object) -> V3 {
        let (Some(size), Some(Val::Text(a))) = (self.ortho, o.props.get("anchor")) else { return [0.0; 3] };
        let view = self.view_size();
        let crop = [(size[0] - view[0]) * 0.5, (size[1] - view[1]) * 0.5];
        let side = |plus: &str, minus: &str| a.contains(plus) as i32 as f32 - a.contains(minus) as i32 as f32;
        [side("left", "right") * crop[0], side("bottom", "top") * crop[1], 0.0]
    }

    pub fn lights(&self) -> Vec<Light> {
        let lit = |o: &&Object| o.kind == Kind::Light && o.shown;
        self.objects
            .iter()
            .filter(lit)
            .map(|o| {
                let p = &o.props;
                Light {
                    kind: match p.text("light").as_str() {
                        "lpoint" => Some(lighting::Kind::Point),
                        "lspot" => Some(lighting::Kind::Spot),
                        "ltube" => Some(lighting::Kind::Tube),
                        "ldirectional" => Some(lighting::Kind::Directional),
                        _ => None,
                    },
                    position: o.world.translation(),
                    end: o.world.point(p.v3("controlpoint", [0.0; 3])),
                    direction: crate::math::normalize(o.world.dir([1.0, 0.0, 0.0])),
                    color: o.color,
                    intensity: p.num("intensity", 1.0),
                    radius: p.num("radius", 500.0),
                    exponent: p.num("exponent", 2.0),
                    cone: [p.num("innercone", 30.0), p.num("outercone", 45.0)],
                }
            })
            .collect()
    }
}

impl Object {
    pub fn get(&self, name: &str) -> Option<Val> {
        let v3 = |v: V3| Val::Vec([v[0], v[1], v[2], 0.0], 3);
        Some(match name {
            "origin" => v3(self.origin),
            "angles" => v3(self.angles),
            "scale" => v3(self.scale),
            "color" => v3(self.color),
            "visible" => Val::Bool(self.visible),
            "alpha" => Val::Num(self.alpha),
            "brightness" => Val::Num(self.brightness),
            "parallaxDepth" => Val::Vec([self.parallax[0], self.parallax[1], 0.0, 0.0], 2),
            "size" if self.kind != Kind::Particle => Val::Vec([self.size[0], self.size[1], 0.0, 0.0], 2),
            "name" => Val::Text(self.name.as_str().into()),
            _ => return self.props.get(name).cloned(),
        })
    }

    pub fn set(&mut self, name: &str, v: Val) {
        let finite = |v: V3| v.iter().all(|n| n.is_finite()).then_some(v);
        let v3 = |old: V3| v.v3().and_then(finite).unwrap_or(old);
        let num = |old: f32| v.num().filter(|n| n.is_finite()).unwrap_or(old);
        match name {
            "origin" => {
                // A two-part position keeps its depth.
                let z = self.origin[2];
                self.origin = v3(self.origin);
                if matches!(v.vec(), Some((_, 2))) {
                    self.origin[2] = z;
                }
            }
            "angles" => self.angles = v3(self.angles),
            "scale" => {
                self.scale = v3(self.scale);
                if matches!(v.vec(), Some((_, 2))) {
                    self.scale[2] = 1.0;
                }
            }
            "color" => self.color = v3(self.color),
            "visible" => self.visible = v.bool(),
            "alpha" => self.alpha = num(self.alpha),
            "brightness" => self.brightness = num(self.brightness),
            "parallaxDepth" => {
                if let Some((p, n)) = v.vec() {
                    self.parallax = [p[0], if n > 1 { p[1] } else { p[0] }];
                }
            }
            "name" => self.name = v.text(),
            _ => self.props.set(name, v),
        }
    }

    /// Colour, brightness and alpha the way layer shaders take them.
    pub fn tint(&self) -> [f32; 4] {
        // Text keeps its colour whatever its brightness is set to.
        let b = if self.kind == Kind::Text { 1.0 } else { self.brightness };
        [self.color[0] * b, self.color[1] * b, self.color[2] * b, self.alpha]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn world(scene: &str) -> World {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("slab-world-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("scene.json"), scene).unwrap();
        let w = World::load(Rc::new(Source::open(&dir, &[]).unwrap()), "scene.json", [("on".into(), Val::Bool(false))].into()).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
        w
    }

    #[test]
    fn parents_visibility_and_user_properties() {
        let mut w = world(
            r#"{"general":{"orthogonalprojection":{"width":200,"height":100}},"objects":[
            {"id":2,"name":"child","image":"a.json","parent":1,"origin":"10 0 0","alpha":{"user":"fade","value":0.5}},
            {"id":1,"name":"group","origin":"100 50 0","scale":"2 2 1","visible":{"user":"on","value":true}}]}"#,
        );
        assert_eq!(w.objects[0].world.translation(), [120.0, 50.0, 0.0]);
        assert!(!w.objects[0].shown);
        w.set_user(&[("on".into(), Val::Bool(true)), ("fade".into(), Val::Num(0.25))]);
        w.transforms();
        assert!(w.objects[0].shown);
        assert_eq!(w.objects[0].alpha, 0.25);
    }

    #[test]
    fn keyframes_and_view() {
        let mut w = world(
            r#"{"general":{"orthogonalprojection":{"width":200,"height":100}},"objects":[
            {"id":1,"image":"a.json","origin":{"value":"5 6 7","animation":{"c0":[{"frame":0,"value":0},{"frame":10,"value":10}],
            "c1":[{"frame":0,"value":1}],"c2":[{"frame":0,"value":2}],"relative":true,"options":{"fps":10,"length":10,"mode":"single"}}}}]}"#,
        );
        w.advance(0.5, Input { pointer: [1.0, 0.0], down: false, covered: false });
        w.transforms();
        let p = w.objects[0].world.translation();
        assert!((p[0] - 10.0).abs() < 1e-3 && p[1] == 7.0 && p[2] == 9.0, "{p:?}");
        w.screen = [100.0, 100.0];
        assert_eq!(w.view_size(), [100.0, 100.0]);
        assert_eq!(w.cursor(), [150.0, 100.0, 0.0]);
    }
}
