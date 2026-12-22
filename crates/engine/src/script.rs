//! Runs the JavaScript inside scenes. `prelude.js` holds the objects scripts see; this is what stands behind them.
use crate::math::{self, M4};
use crate::puppet::split;
use crate::value::{User, Val};
use crate::world::{Kind, Slot, World};
use formats::json::{self, Map, Value};
use formats::source::Source;
use rquickjs::convert::List;
use rquickjs::function::{Args, Opt};
use rquickjs::loader::{ImportAttributes, Loader, Resolver};
use rquickjs::module::Declared;
use rquickjs::{CatchResultExt, Context, Ctx, Error, FromJs, Function, IntoJs, Module, Object, Persistent, Runtime, TypedArray};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

type Js<T> = rquickjs::Result<T>;

/// How long scripts may block a frame, and the start of a scene.
const FRAME_LIMIT: Duration = Duration::from_secs(2);
const START_LIMIT: Duration = Duration::from_secs(10);
const STORAGE_LIMIT: usize = 100_000;

pub struct Scripts {
    /// The object `prelude.js` returns. Freed before the context it lives in.
    api: Persistent<Object<'static>>,
    context: Context,
    _runtime: Runtime,
    until: Rc<Cell<Option<Instant>>>,
    world: Rc<RefCell<World>>,
    /// Script properties that follow user properties: script, property, user property.
    follow: Vec<(i32, String, User)>,
    user: Value,
    media: bool,
    screen: [f32; 2],
    modules: u32,
}

impl Drop for Scripts {
    fn drop(&mut self) {
        let _ = self.call::<()>("end", START_LIMIT, |_, _| Ok(()));
    }
}

/// A value on its way between a script and the scene.
struct Wire(Val);

impl<'js> IntoJs<'js> for Wire {
    fn into_js(self, ctx: &Ctx<'js>) -> Js<rquickjs::Value<'js>> {
        match self.0 {
            Val::Num(n) => (n as f64).into_js(ctx),
            Val::Bool(b) => b.into_js(ctx),
            Val::Text(s) => (&*s).into_js(ctx),
            Val::Vec(v, n) => v[..n].to_vec().into_js(ctx),
        }
    }
}

impl<'js> FromJs<'js> for Wire {
    fn from_js(ctx: &Ctx<'js>, v: rquickjs::Value<'js>) -> Js<Self> {
        Ok(Self(if let Some(b) = v.as_bool() {
            Val::Bool(b)
        } else if let Some(n) = v.as_number() {
            Val::Num(n as f32)
        } else if v.is_array() {
            let f = Vec::<f64>::from_js(ctx, v)?;
            let mut a = [0.0; 4];
            a.iter_mut().zip(&f).for_each(|(a, f)| *a = *f as f32);
            Val::Vec(a, f.len().min(4))
        } else {
            Val::Text(String::from_js(ctx, v)?.into())
        }))
    }
}

/// Turns a stored value into the type a property has: 0 yes/no, 1 number, 2 to 4 vector, 5 text, anything else as it looks.
fn typed(v: Val, t: i32) -> Val {
    match t {
        0 => Val::Bool(v.bool()),
        1 => Val::Num(v.num().unwrap_or(0.0)),
        2..=4 => {
            let (a, n) = v.vec().unwrap_or(([0.0; 4], 4));
            Val::Vec(if n == 1 { [a[0]; 4] } else { a }, t as usize)
        }
        5 => Val::Text(v.text().into()),
        _ => match v {
            Val::Text(ref s) => match v.vec() {
                Some((a, n)) if s.split([' ', ',']).filter(|w| !w.is_empty()).all(|w| w.parse::<f32>().is_ok()) => if n == 1 { Val::Num(a[0]) } else { Val::Vec(a, n) },
                _ => v,
            },
            v => v,
        },
    }
}

fn slot(k: i32, o: i32, e: i32, p: i32, name: &str) -> Slot {
    // A destroyed layer has number -1, which no list has.
    let (o, e, p) = (o as usize, e as usize, p as usize);
    match k {
        0 => Slot::General(name.into()),
        2 => Slot::EffectVisible(o, e),
        3 => Slot::Constant(o, e, p, name.to_lowercase().into()),
        4 => Slot::Material(o, e, name.to_lowercase().into()),
        5 => Slot::Instance(o, name.into()),
        6 => Slot::Animation(o, e, name.into()),
        _ => Slot::Object(o, name.into()),
    }
}

/// The numbers `slot` takes.
fn place(s: &Slot) -> (i32, i32, i32, i32) {
    let n = |v: &usize| *v as i32;
    match s {
        Slot::General(_) => (0, -1, 0, 0),
        Slot::Object(o, _) => (1, n(o), 0, 0),
        Slot::EffectVisible(o, e) => (2, n(o), n(e), 0),
        Slot::Constant(o, e, p, _) => (3, n(o), n(e), n(p)),
        Slot::Material(o, part, _) => (4, n(o), n(part), 0),
        Slot::Instance(o, _) => (5, n(o), 0, 0),
        Slot::Animation(o, l, _) => (6, n(o), n(l), 0),
    }
}

/// Finds the modules scripts may import.
struct Modules(Rc<Source>);

impl Resolver for Modules {
    fn resolve<'js>(&mut self, _: &Ctx<'js>, _: &str, name: &str, _: Option<ImportAttributes<'js>>) -> Js<String> {
        Ok(name.into())
    }
}

impl Loader for Modules {
    fn load<'js>(&mut self, ctx: &Ctx<'js>, name: &str, _: Option<ImportAttributes<'js>>) -> Js<Module<'js, Declared>> {
        let known = name.chars().all(|c| c.is_ascii_alphanumeric());
        let file = format!("scripts/jsmodules/{}.js", name.to_lowercase());
        let text = self.0.read(&file).filter(|_| known).ok_or_else(|| Error::new_loading(name))?;
        Module::declare(ctx.clone(), name, text)
    }
}

impl Scripts {
    /// Starts the scripts of a scene, or returns `None` if it has none. `user` is the project's property list.
    pub fn new(world: &Rc<RefCell<World>>, user: Value, media: bool) -> formats::Result<Option<Self>> {
        if world.borrow().fresh.is_empty() {
            return Ok(None);
        }
        let files = world.borrow().files.clone();
        let base = files.read("scripts/jsclasses/baseclasses.js").ok_or("Wallpaper Engine's script files are missing")?;
        let runtime = Runtime::new().map_err(|e| e.to_string())?;
        runtime.set_memory_limit(512 << 20);
        runtime.set_loader(Modules(files.clone()), Modules(files));
        let until = Rc::new(Cell::new(None::<Instant>));
        let end = until.clone();
        runtime.set_interrupt_handler(Some(Box::new(move || end.get().is_some_and(|t| Instant::now() > t))));
        let context = Context::full(&runtime).map_err(|e| e.to_string())?;
        until.set(Some(Instant::now() + START_LIMIT));
        let api = context.with(|ctx| {
            let run = || {
                ctx.eval::<(), _>(base)?;
                ctx.globals().set("__host", host(&ctx, world)?)?;
                ctx.eval::<Object, _>(include_str!("prelude.js")).map(|o| Persistent::save(&ctx, o))
            };
            run().catch(&ctx).map_err(|e| format!("scripts: {e}"))
        })?;
        let screen = world.borrow().screen;
        let mut s = Self { api, context, _runtime: runtime, until, world: world.clone(), follow: Vec::new(), user, media, screen, modules: 0 };
        s.begin();
        Ok(Some(s))
    }

    /// Calls into `prelude.js`.
    fn call<T: for<'js> FromJs<'js>>(&self, name: &str, limit: Duration, args: impl for<'js> FnOnce(&Ctx<'js>, &mut Args<'js>) -> Js<()>) -> Option<T> {
        self.until.set(Some(Instant::now() + limit));
        let r = self.context.with(|ctx| {
            let run = || {
                let f: Function = self.api.clone().restore(&ctx)?.get(name)?;
                let mut a = Args::new_unsized(ctx.clone());
                args(&ctx, &mut a)?;
                f.call_arg::<T>(a)
            };
            run().catch(&ctx).map_err(|e| e.to_string())
        });
        self.until.set(None);
        r.map_err(|e| self.world.borrow_mut().problems.push(format!("scripts: {e}"))).ok()
    }

    /// Loads and starts scripts that joined the scene.
    fn begin(&mut self) {
        let fresh = std::mem::take(&mut self.world.borrow_mut().fresh);
        for (slot, script) in fresh {
            self.modules += 1;
            let owner = slot.object().and_then(|o| self.world.borrow().objects.get(o).map(|o| o.name.clone())).unwrap_or("scene".into());
            let place_name = format!("{owner}.{}", slot.name());
            let (mut vars, mut follow) = (Map::new(), Vec::new());
            for (k, v) in script.properties.as_object().into_iter().flatten() {
                let s = crate::value::Setting::parse(v);
                if let Some(u) = s.user {
                    follow.push((k.clone(), u));
                }
                vars.insert(k.clone(), if v.is_object() { v["value"].clone() } else { v.clone() });
            }
            for (k, u) in &follow {
                if let Some(v) = self.resolve(u) {
                    vars.insert(k.clone(), v);
                }
            }
            let vars = Value::Object(vars).to_string();
            let (k, o, e, p) = place(&slot);
            self.until.set(Some(Instant::now() + START_LIMIT));
            let id = self.context.with(|ctx| {
                let run = || {
                    let source = script.source.trim_start_matches('\u{feff}');
                    let (module, done) = Module::declare(ctx.clone(), format!("script{}", self.modules), source)?.eval()?;
                    done.finish::<()>()?;
                    let mut a = Args::new_unsized(ctx.clone());
                    a.push_arg(module.namespace()?)?;
                    a.push_args([k, o, e, p])?;
                    a.push_args([slot.name(), &vars, &place_name])?;
                    let api = self.api.clone().restore(&ctx)?;
                    api.get::<_, Function>("add")?.call_arg::<i32>(a)
                };
                run().catch(&ctx).map_err(|e| e.to_string())
            });
            match id {
                Ok(id) => self.follow.extend(follow.into_iter().map(|(k, u)| (id, k, u))),
                Err(e) => self.world.borrow_mut().problems.push(format!("{place_name}: {}", e.trim())),
            }
        }
        let (user, settings, media) = (self.user.to_string(), r#"{"language":"en-us"}"#, self.media);
        self.call::<()>("begin", START_LIMIT, |_, a| {
            a.push_args([user.as_str(), settings])?;
            a.push_arg(media)
        });
    }

    /// The value a user property gives to something bound to it.
    fn resolve(&self, u: &User) -> Option<Value> {
        let v = &self.user[&u.name]["value"];
        match &u.condition {
            None => Some(v.clone()).filter(|v| !v.is_null()),
            Some(_) => Some(Value::Bool(u.resolve(&Val::from_json(v)?).bool())),
        }
    }

    /// One frame. `levels` holds audio bands: left then right, for 16, 32 and 64 bands.
    pub fn frame(&mut self, levels: Option<&[f32]>) {
        if !self.world.borrow().fresh.is_empty() {
            self.begin();
        }
        let (dt, time, screen) = {
            let w = self.world.borrow();
            (w.dt, w.time, w.screen)
        };
        if screen != self.screen {
            self.screen = screen;
            self.call::<()>("resized", FRAME_LIMIT, |_, a| a.push_args(screen));
        }
        self.call::<()>("frame", FRAME_LIMIT, |ctx, a| {
            // The clock starts over every five days so that it stays precise.
            a.push_args([dt as f64, time % 432_000.0])?;
            match levels {
                Some(l) => a.push_arg(TypedArray::<f32>::new_copy(ctx.clone(), l)?),
                None => a.push_arg(()),
            }
        });
    }

    /// Whether scripts do something every frame.
    pub fn busy(&self) -> bool {
        self.call("busy", FRAME_LIMIT, |_, _| Ok(())).unwrap_or(true)
    }

    /// Passes on changed user properties, given as `{ name: value }`.
    pub fn set_user(&mut self, changes: &Map<String, Value>) {
        let mut changed = Map::new();
        for (k, v) in changes {
            if !self.user[k].is_object() {
                self.user[k] = serde_json::json!({ "type": "hidden" });
            }
            self.user[k]["value"] = v.clone();
            changed.insert(k.clone(), self.user[k].clone());
        }
        for (id, name, u) in &self.follow {
            if let Some(v) = self.resolve(u).filter(|_| changes.contains_key(&u.name)) {
                let vars = serde_json::json!({ name: v }).to_string();
                self.call::<()>("vars", FRAME_LIMIT, |_, a| {
                    a.push_arg(*id)?;
                    a.push_arg(vars)
                });
            }
        }
        let (changed, all) = (Value::Object(changed).to_string(), self.user.to_string());
        self.call::<()>("user", FRAME_LIMIT, |_, a| a.push_args([changed, all]));
    }

    /// Tells scripts about music. `event` is the name of their function, colours are arrays of three numbers.
    pub fn media(&mut self, event: &str, data: &Value) {
        if event == "mediaStatusChanged" {
            self.media = json::boolean(&data["enabled"]).unwrap_or(false);
        }
        self.call::<()>("media", FRAME_LIMIT, |_, a| a.push_args([event, &data.to_string()]));
    }
}

fn floats(m: M4) -> Vec<f32> {
    m.0.to_vec()
}

fn to_matrix(v: &[f64]) -> Option<M4> {
    let m: [f32; 16] = v.iter().map(|n| *n as f32).collect::<Vec<_>>().try_into().ok()?;
    m.iter().all(|n| n.is_finite()).then_some(M4(m))
}

/// Finds a file named by a script. Files of a Workshop item live in a folder of their own inside each main folder.
fn locate(world: &World, name: &str, item: &str) -> String {
    let own = name.split_once('/').filter(|_| !item.is_empty()).map(|(folder, rest)| format!("{folder}/workshop/{item}/{rest}"));
    own.filter(|n| world.files.read(n).is_some()).unwrap_or_else(|| name.into())
}

/// The description of a layer to create, from a full configuration or just a file name.
fn describe(world: &World, c: &str, item: &str) -> Value {
    if c.trim_start().starts_with('{') {
        let mut v = json::parse(c.as_bytes()).unwrap_or(Value::Null);
        for k in ["image", "particle", "model"] {
            if let Some(f) = v[k].as_str() {
                v[k] = locate(world, f, item).into();
            }
        }
        return v;
    }
    let c = locate(world, c, item);
    let kind = match c.rsplit_once('.').map(|(_, e)| e.to_lowercase()).as_deref() {
        Some("mdl") => "model",
        Some("mp3" | "ogg" | "wav" | "flac") => return serde_json::json!({ "sound": [c] }),
        _ if world.files.json(&c).is_ok_and(|j| j["emitter"].is_array() || j["renderer"].is_array()) => "particle",
        _ => "image",
    };
    serde_json::json!({ kind: c })
}

/// A layer's settings as they are now, for copying it.
fn snapshot(world: &World, i: usize) -> Option<Value> {
    let o = world.objects.get(i).filter(|o| o.alive)?;
    let mut v = (*o.json).clone();
    let text = |v: math::V3| Value::String(format!("{} {} {}", v[0], v[1], v[2]));
    for (k, now) in [("origin", text(o.origin)), ("angles", text(o.angles)), ("scale", text(o.scale)), ("color", text(o.color)), ("alpha", o.alpha.into()), ("visible", o.visible.into())] {
        match v.get_mut(k) {
            // Bindings stay; only their starting value changes.
            Some(Value::Object(m)) => _ = m.insert("value".into(), now),
            _ => v[k] = now,
        }
    }
    v.as_object_mut()?.remove("id");
    v.as_object_mut()?.remove("parent");
    Some(v)
}

fn duplicate(world: &mut World, i: usize, parent: Option<usize>) -> Option<usize> {
    let v = snapshot(world, i)?;
    let at = world.order.iter().position(|&o| o == i)?;
    let copy = world.create(v, Some(at + 1));
    world.objects[copy].parent = parent.or(world.objects[i].parent);
    let children: Vec<usize> = (0..world.objects.len()).filter(|&c| world.objects[c].alive && c != copy && world.objects[c].parent == Some(i)).collect();
    for c in children {
        duplicate(world, c, Some(copy));
    }
    Some(copy)
}

fn curve(world: &mut World, s: &Slot, what: &str, n: f64) -> f64 {
    let Some(c) = world.curve(s, s.name()).and_then(|b| b.curve.as_mut()) else { return 0.0 };
    match what {
        "play" => {
            // A finished animation starts over.
            if c.curve.mode == crate::value::Play::Single && c.frame >= c.curve.length {
                c.frame = 0.0;
            }
            c.playing = true;
        }
        "pause" => c.playing = false,
        "stop" => (c.playing, c.frame) = (false, 0.0),
        "playing" => return c.playing as u8 as f64,
        "frame" => return c.curve.mode.fold(c.frame, c.curve.length) as f64,
        "setFrame" => c.frame = n as f32,
        "rate" => return c.rate as f64,
        "setRate" => c.rate = n as f32,
        _ => {}
    }
    0.0
}

/// Puppet animations: `l` is the animation layer or bone in question, `text` a name or configuration.
fn bones(world: &mut World, o: i32, what: &str, l: f64, text: &str) -> Option<Val> {
    let p = world.objects.get_mut(o as usize)?.puppet.as_mut()?;
    let num = |n: usize| Some(Val::Num(n as f32));
    let at = |n: Option<usize>| Some(Val::Num(n.map_or(-1.0, |n| n as f32)));
    match what {
        "count" => return num(p.layers.iter().filter(|l| !l.gone).count()),
        "find" => {
            let mut there = p.layers.iter().enumerate().filter(|(_, l)| !l.gone);
            return at(if l >= 0.0 { there.nth(l as usize) } else { there.find(|(_, l)| l.name == text) }.map(|(n, _)| n));
        }
        "add" | "once" => {
            let n = p.add_layer(&json::parse(text.as_bytes()).ok()?)?;
            p.layers[n].once = what == "once";
            return num(n);
        }
        "bones" => return num(p.world.len()),
        "bone" => return at(p.bone(text)),
        "boneParent" => return at(p.mdl.bones.get(l as usize)?.parent),
        _ => {}
    }
    let mdl = p.mdl.clone();
    let layer = p.layers.get_mut(l as usize)?;
    let a = &mdl.animations[layer.animation];
    match what {
        "fps" => return Some(Val::Num(a.fps)),
        "frames" => return Some(Val::Num(a.length as f32)),
        "name" => return Some(Val::Text(layer.name.as_str().into())),
        "setName" => layer.name = text.into(),
        "play" => (layer.playing, layer.frame) = (true, if layer.frame >= a.length as f32 { 0.0 } else { layer.frame }),
        "pause" => layer.playing = false,
        "stop" => (layer.playing, layer.frame) = (false, 0.0),
        "playing" => return Some(Val::Bool(layer.playing)),
        "frame" => return Some(Val::Num(layer.frame.min(a.length as f32))),
        "setFrame" => layer.frame = text.parse().unwrap_or(0.0),
        "ends" => return Some(Val::Num(layer.ends as f32)),
        "remove" => {
            (layer.visible, layer.gone) = (false, true);
            return Some(Val::Bool(true));
        }
        _ => {}
    }
    None
}

/// Turns a layer towards a point, `share` of the way. `flat` only turns it around the vertical axis.
fn look_at(world: &mut World, i: usize, center: [f32; 3], up: [f32; 3], share: f32, flat: bool) {
    let from = world.matrix(i).translation();
    let mut z = math::sub(center, from);
    if flat {
        z[1] = 0.0;
    }
    let z = math::normalize(z);
    let x = math::normalize(math::cross(up, z));
    let y = math::cross(z, x);
    let turned = M4([x[0], x[1], x[2], 0.0, y[0], y[1], y[2], 0.0, z[0], z[1], z[2], 0.0, 0.0, 0.0, 0.0, 1.0]);
    let Some(o) = world.objects.get_mut(i).filter(|_| math::length(x) > 0.5) else { return };
    let goal = split(&turned.0).angles;
    for (a, g) in o.angles.iter_mut().zip(goal) {
        let turn = (g - *a + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
        *a += turn * share.clamp(0.0, 1.0);
    }
}

/// Name of the current time zone, as in dates printed by browsers.
fn zone() -> String {
    use windows::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
    let mut t = TIME_ZONE_INFORMATION::default();
    let summer = unsafe { GetTimeZoneInformation(&mut t) } == 2;
    let name = if summer { &t.DaylightName } else { &t.StandardName };
    String::from_utf16_lossy(&name[..name.iter().position(|c| *c == 0).unwrap_or(name.len())])
}

fn host<'js>(ctx: &Ctx<'js>, world: &Rc<RefCell<World>>) -> Js<Object<'js>> {
    let out = Object::new(ctx.clone())?;
    macro_rules! host {
        ($($name:ident $(: $r:ty)? = |$w:ident $(, $a:ident: $t:ty)*| $body:expr;)*) => {$({
            let world = world.clone();
            out.set(stringify!($name), Function::new(ctx.clone(), move |$($a: $t),*| $(-> $r)? {
                #[allow(unused_mut)]
                let mut guard = world.borrow_mut();
                let $w = &mut *guard;
                $body
            })?)?;
        })*};
    }
    let radians = |v: Val| match v {
        Val::Vec(v, n) => Val::Vec(v.map(f32::to_radians), n),
        v => v,
    };
    let degrees = |v: Val| match v {
        Val::Vec(v, n) => Val::Vec(v.map(f32::to_degrees), n),
        v => v,
    };
    // Scripts measure angles in degrees, scenes in radians.
    fn turned(s: &Slot) -> bool {
        matches!(s, Slot::Object(_, n) if &**n == "angles")
    }
    host! {
        log = |w, text: String| w.log(text);
        get: Option<Wire> = |w, k: i32, o: i32, e: i32, p: i32, name: String, t: i32| {
            let s = slot(k, o, e, p, &name);
            if let Slot::Object(o, n) = &s && &**n == "size" {
                w.layer_size(*o);
            }
            let v = w.get(&s).or_else(|| match &s {
                Slot::Constant(o, e, p, n) => w.defaults(*o, *e, *p).get(&**n).cloned(),
                _ => None,
            })?;
            let v = typed(v, t);
            Some(Wire(if turned(&s) { degrees(v) } else { v }))
        };
        set = |w, k: i32, o: i32, e: i32, p: i32, name: String, v: Wire| {
            let s = slot(k, o, e, p, &name);
            w.set(&s, if turned(&s) { radians(v.0) } else { v.0 });
        };
        curve = |w, k: i32, o: i32, e: i32, p: i32, name: String| w.curve(&slot(k, o, e, p, ""), &name).map(|b| b.slot.name().to_owned());
        curveInfo = |w, k: i32, o: i32, e: i32, p: i32, name: String| {
            let c = w.curve(&slot(k, o, e, p, ""), &name).and_then(|b| b.curve.as_ref());
            List(c.map_or((String::new(), 30.0, 0.0), |c| (c.curve.name.clone(), c.curve.fps as f64, c.curve.length as f64)))
        };
        curveDo = |w, k: i32, o: i32, e: i32, p: i32, name: String, what: String, n: Opt<f64>| curve(w, &slot(k, o, e, p, &name), &what, n.0.unwrap_or(0.0));
        player = |w, o: i32, what: String, n: Opt<f64>| w.player(o as usize, &what, n.0.unwrap_or(0.0));
        bones = |w, o: i32, what: String, l: Opt<f64>, text: Opt<rquickjs::Coerced<String>>| bones(w, o, &what, l.0.unwrap_or(0.0), text.0.as_ref().map_or("", |t| t.0.as_str())).map(Wire);
        boneMatrix: Vec<f32> = |w, o: i32, b: i32, local: bool| {
            let p = w.objects.get(o as usize).and_then(|o| o.puppet.as_ref());
            floats(p.and_then(|p| p.get_bone(b as usize, local)).unwrap_or(M4::IDENTITY))
        };
        setBoneMatrix = |w, o: i32, b: i32, local: bool, m: Vec<f64>| {
            if let (Some(p), Some(m)) = (w.objects.get_mut(o as usize).and_then(|o| o.puppet.as_mut()), to_matrix(&m)) {
                p.set_bone(b as usize, local, m);
            }
        };
        turnBone = |w, o: i32, b: i32, x: f64, y: f64, z: f64| {
            if let Some(p) = w.objects.get_mut(o as usize).and_then(|o| o.puppet.as_mut()) {
                p.turn_bone(b as usize, [x as f32, y as f32, z as f32]);
            }
        };
        matrix: Vec<f32> = |w, o: i32| {
            let off = w.middle_offset(o as usize);
            floats(M4::translate([off[0], off[1], 0.0]).then(&w.matrix(o as usize)))
        };
        rotate = |w, o: i32, x: f64, y: f64, z: f64| {
            if let Some(o) = w.objects.get_mut(o as usize) {
                o.angles = split(&M4::euler([x as f32, y as f32, z as f32]).then(&M4::euler(o.angles)).0).angles;
            }
        };
        lookAt = |w, o: i32, c: Vec<f64>, up: Vec<f64>, share: f64, flat: bool| {
            let v = |v: &[f64]| [0, 1, 2].map(|i| v.get(i).copied().unwrap_or(0.0) as f32);
            look_at(w, o as usize, v(&c), v(&up), share as f32, flat);
        };
        parent = |w, o: i32| w.objects.get(o as usize).and_then(|o| o.parent).map_or(-1, |p| p as i32);
        children: Vec<i32> = |w, o: i32| w.order.iter().filter(|&&c| w.objects[c].parent == Some(o as usize)).map(|&c| c as i32).collect();
        setParent = |w, o: i32, p: i32, at: String, stay: bool| {
            let at = at.parse::<usize>().ok().and_then(|n| w.objects.get(p as usize)?.puppet.as_ref()?.mdl.attachments.get(n).map(|a| a.name.clone())).or(Some(at).filter(|a| !a.is_empty()));
            w.set_parent(o as usize, usize::try_from(p).ok(), at, stay);
        };
        attachment: i32 = |w, o: i32, name: String| {
            let p = w.objects.get(o as usize).and_then(|o| o.puppet.as_ref());
            p.and_then(|p| p.mdl.attachments.iter().position(|a| a.name == name)).map_or(-1, |i| i as i32)
        };
        attachmentMatrix = |w, o: i32, name: String| floats(attachment(w, o as usize, &name));
        toTexture: Vec<f32> = |w, o: i32, other: i32, name: String| {
            // Scene to texture coordinates, where y points down.
            let (size, off) = (w.layer_size(o as usize), w.middle_offset(o as usize));
            let m = attachment(w, other as usize, &name).then(&w.matrix(o as usize).inverse());
            let (x, y, t) = (m.row(0), m.row(1), m.translation());
            let [sx, sy] = size.map(|s| 1.0 / s.max(1e-6));
            vec![x[0] * sx, -x[1] * sy, y[0] * sx, -y[1] * sy, (t[0] - off[0]) * sx + 0.5, 0.5 - (t[1] - off[1]) * sy]
        };
        effects = |w, o: i32| w.objects.get(o as usize).map_or(0, |o| o.effects.len() as i32);
        effect: i32 = |w, o: i32, i: i32, name: String| {
            let fx = w.objects.get(o as usize).map_or(&[][..], |o| &o.effects);
            if i >= 0 { if (i as usize) < fx.len() { i } else { -1 } } else { fx.iter().position(|e| e.name == name).map_or(-1, |i| i as i32) }
        };
        effectName = |w, o: i32, e: i32| w.objects.get(o as usize).and_then(|o| o.effects.get(e as usize)).map_or(String::new(), |e| e.name.clone());
        passes: i32 = |w, o: i32, e: i32| {
            let Some(fx) = w.objects.get(o as usize).and_then(|o| o.effects.get(e as usize)) else { return 0 };
            let file = w.files.json(&fx.file).ok().and_then(|f| Some(f["passes"].as_array()?.len()));
            file.unwrap_or(0).max(fx.passes.len()) as i32
        };
        constants: Vec<String> = |w, k: i32, o: i32, e: i32, p: i32| {
            let Some(l) = w.objects.get(o as usize) else { return Vec::new() };
            let set = if k == 4 { l.materials.get(e as usize).map(|m| &m.constants) } else { l.effects.get(e as usize).and_then(|e| e.passes.get(p as usize)).map(|p| &p.constants) };
            let mut names: Vec<String> = set.into_iter().flat_map(|s| s.iter().map(|(n, _)| n.to_string())).collect();
            if k == 3 {
                names.extend(w.defaults(o as usize, e as usize, p as usize).keys().cloned());
            }
            names.sort();
            names.dedup();
            names
        };
        kind: &'static str = |w, o: i32| {
            match w.objects.get(o as usize).map(|o| o.kind) {
                Some(Kind::Image) => "image",
                Some(Kind::Text) => "text",
                Some(Kind::Particle) => "particle",
                Some(Kind::Sound) => "sound",
                Some(Kind::Light) => "light",
                Some(Kind::Model) => "model",
                Some(Kind::Camera) => "camera",
                Some(Kind::Shape) => "shape",
                _ => "",
            }
        };
        layers: Vec<i32> = |w| w.order.iter().map(|o| *o as i32).collect();
        byName = |w, name: String| w.order.iter().find(|&&o| w.objects[o].name == name).map_or(-1, |o| *o as i32);
        byId = |w, id: String| w.order.iter().find(|&&o| w.objects[o].id.to_string() == id).map_or(-1, |o| *o as i32);
        asset = |w, file: String, item: String| locate(w, &file, &item);
        create: i32 = |w, c: String, at: i32, item: String| {
            let v = describe(w, &c, &item);
            w.create(v, usize::try_from(at).ok()) as i32
        };
        duplicate = |w, o: i32| duplicate(w, o as usize, None).map_or(-1, |o| o as i32);
        destroy: Vec<i32> = |w, o: i32| w.destroy(o as usize).into_iter().map(|o| o as i32).collect();
        move = |w, o: i32, at: i32| w.reorder(o as usize, at.max(0) as usize);
        config = |w, o: i32| w.objects.get(o as usize).map_or("null".into(), |o| o.json.to_string());
        camera: Vec<f32> = |w| w.lookout().concat();
        setCamera = |w, v: Vec<f64>| {
            let at = |i: usize| [0, 1, 2].map(|c| v.get(i * 3 + c).copied().unwrap_or(0.0) as f32);
            (w.eye, w.center, w.up) = (at(0), at(1), at(2));
        };
        daytime = |w| w.daytime() as f64;
        canvas: Vec<f32> = |w| w.ortho.unwrap_or([0.0; 2]).to_vec();
        screen: Vec<f32> = |w| w.screen.to_vec();
        screensaver = |w| w.screensaver;
        listen = |w| w.listens = true;
        open = |w, name: String| {
            w.opens.push(name);
            true
        };
        cursor: Vec<f64> = |w| {
            let (c, s, p) = (w.cursor(), w.screen, w.input.pointer);
            vec![c[0] as f64, c[1] as f64, c[2] as f64, (p[0] * s[0]) as f64, (p[1] * s[1]) as f64, w.input.down as u8 as f64]
        };
        hits: Vec<f64> = |w| w.hits().into_iter().flat_map(|(i, p)| [i as f64, p[0] as f64, p[1] as f64]).collect();
        local = |w, o: i32| w.local(o as usize).to_vec();
        store: bool = |w, what: String, place: String, key: String, value: String| {
            let map = &mut w.storage.places[(place == "global") as usize];
            w.storage.changed = true;
            match what.as_str() {
                "set" => {
                    let others: usize = map.iter().filter(|(k, _)| **k != key).map(|(k, v)| k.len() + v.len()).sum();
                    if others + key.len() + value.len() > STORAGE_LIMIT {
                        return false;
                    }
                    map.insert(key, value);
                    true
                }
                "delete" => map.remove(&key).is_some(),
                _ => {
                    map.clear();
                    true
                }
            }
        };
        stored = |w, place: String, key: String| w.storage.places[(place == "global") as usize].get(&key).cloned();
        zone = |_w| zone();
    }
    Ok(out)
}

fn attachment(world: &World, o: usize, name: &str) -> M4 {
    let m = world.matrix(o);
    let p = world.objects.get(o).and_then(|o| o.puppet.as_ref());
    let by_number = |p: &crate::puppet::Puppet| name.parse::<usize>().ok().and_then(|n| p.mdl.attachments.get(n)).map(|a| a.name.clone());
    p.and_then(|p| p.attachment(name).or_else(|| p.attachment(&by_number(p)?))).map_or(m, |a| a.then(&m))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::Input;
    use std::path::Path;

    /// Everything here was seen in the original first.
    #[test]
    fn scripts_behave_like_the_original() {
        let assets = Path::new("C:/Program Files (x86)/Steam/steamapps/common/wallpaper_engine/assets");
        if !assets.join("scripts").is_dir() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("slab-script-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("models/workshop/77")).unwrap();
        std::fs::write(dir.join("models/workshop/77/bar.json"), r#"{"width":40,"height":20}"#).unwrap();
        let main = r#"'use strict';
            import * as WEMath from 'WEMath';
            export let __workshopId = '77';
            export var scriptProperties = createScriptProperties().addSlider({name:'speed',value:1}).addColor({name:'tint',value:new Vec3(1,1,1)}).finish();
            const early = thisLayer;
            const log = shared.log = [];
            const say = (...a) => log.push(a.map(v => typeof v === 'object' && v ? JSON.stringify(v) : String(v)).join(' '));
            export function init(v) {
                const box = thisScene.getLayer('box');
                say('init', v, early, scriptProperties.speed, scriptProperties.tint.x, WEMath.smoothStep(0, 1, 0.5));
                say(thisObject === thisLayer, thisScene.getLayer('box') === box, thisScene.getLayer('nope'), thisScene.getLayerIndex('nope'));
                box.alpha = '0.1'; say(box.alpha); box.alpha = 0.25; say(box.alpha);
                box.scale = 2; say(box.scale); box.origin = new Vec2(1, 2); say(box.origin);
                box.visible = 1; box.visible = false; say(box.visible); box.visible = true;
                box.angles = new Vec3(0, 0, 90); say(Math.round(box.getTransformMatrix().m[1]), box.origin.copy() !== box.origin);
                const bar = thisScene.createLayer('models/bar.json');
                say(thisScene.getLayerIndex(bar), bar.size, bar.parallaxDepth, bar.name === '');
                say(thisScene.sortLayer(bar, 0), thisScene.getLayer(0) === bar, thisScene.getLayerCount(), thisScene.destroyLayer(bar), thisScene.getLayerCount());
                const a = box.getAnimation('fade');
                say(a.name, a.fps, a.frameCount, a.duration, a.isPlaying(), thisObject.getAnimation(), box.getAnimation('color') === a);
                say(localStorage.get('x')); localStorage.set('x', new Vec3(1, 2, 3)); say(localStorage.get('x'));
                engine.setTimeout(() => say('timer'), 50);
                engine.animate(box, 'alpha', 1, { duration: 100, easing: 'easeOut' }).then(() => say('there', box.alpha));
            }
            export function applyUserProperties(p) { say('user', p.on, p.col, p.speed); }
            export function applyGeneralSettings() { say('settings'); }
            export function mediaStatusChanged(e) { say('media', e.enabled); }
            let n = 0;
            export function update(v) { if (n++ < 1) say('update', v, engine.runtime > 0); return 7; }"#;
        let bad = "export function init() { shared.log.push('bad init'); } export function update() { shared.count = (shared.count || 0) + 1; shared.log.push('bad'); throw new Error('no'); }";
        let clicks = "let o=''; const f = n => e => { o += n + (n === 'D' ? Math.round(e.localPosition.x) + ',' + Math.round(e.localPosition.y) : '') };
            export const cursorEnter = f('E'), cursorMove = f('M'), cursorDown = f('D'), cursorUp = f('U'), cursorClick = f('C'), cursorLeave = f('L');
            export function update() { shared.clicks = o; }";
        let scene = serde_json::json!({ "general": { "orthogonalprojection": { "width": 200, "height": 100 } }, "objects": [
            { "id": 1, "name": "main", "origin": { "value": "5 6 7", "script": main, "scriptproperties": { "speed": { "user": "speed", "value": 3 }, "tint": "0.5 0 0" } }, "size": "10 10", "image": "a.json" },
            { "id": 2, "name": "box", "image": "a.json", "size": "20 10", "origin": "150 50 0", "alpha": 1, "visible": { "value": true, "script": bad },
              "color": { "value": "1 1 1", "animation": { "c0": [{ "frame": 0, "value": 0 }], "options": { "fps": 10, "length": 20, "mode": "loop", "name": "fade" } } } },
            { "id": 3, "name": "button", "image": "a.json", "size": "20 10", "origin": "150 50 0", "scale": "2 2 2", "angles": { "value": "0 0 0", "script": clicks } },
        ] });
        std::fs::write(dir.join("scene.json"), scene.to_string()).unwrap();
        let files = Rc::new(Source::open(&dir, &[assets.to_owned()]).unwrap());
        let user = [("speed".to_owned(), Val::Num(4.0))].into();
        let world = Rc::new(RefCell::new(World::load(files, "scene.json", user).unwrap()));
        world.borrow_mut().screen = [200.0, 100.0];
        let list = serde_json::json!({ "on": { "type": "bool", "value": true }, "col": { "type": "color", "value": "1 0 0" }, "speed": { "type": "slider", "value": 4 } });
        let mut s = Scripts::new(&world, list, true).unwrap().unwrap();
        let mut frame = |pointer, down| {
            world.borrow_mut().advance(0.03, Input { pointer, down, covered: false });
            s.frame(None);
            world.borrow_mut().settle();
        };
        for (x, down) in [(0.1, false), (0.75, false), (0.8, false), (0.8, true), (0.8, false), (0.1, false)] {
            frame([x, 0.5], down);
        }
        let read = |s: &Scripts, what: &str| s.context.with(|c| c.eval::<String, _>(what).unwrap());
        let log = read(&s, "shared.log.join('\\n')");
        let expected = r#"init {"x":5,"y":6,"z":7} null 4 0.5 0.5
true true null -1
1
0.25
{"x":2,"y":2,"z":2}
{"x":150,"y":50,"z":0}
false
2 true
3 {"x":40,"y":20} {"x":1,"y":1} true
true true 4 true 3
fade 10 20 2 true null true
undefined
{"x":1,"y":2,"z":3}
bad init
user true {"x":1,"y":0,"z":0} 4
settings
media true
update {"x":5,"y":6,"z":7} true
bad
timer
there 1"#;
        assert_eq!(log, expected, "{:?}", world.borrow().problems);
        assert_eq!(world.borrow().objects[0].origin, [7.0; 3], "a number fills a vector");
        assert_eq!(read(&s, "shared.clicks"), "EMMD15,5UCL");
        assert_eq!(read(&s, "String(shared.count)"), "1", "failing scripts stop");
        s.set_user(json::parse(br#"{"speed":9}"#).unwrap().as_object().unwrap());
        assert!(read(&s, "shared.log.at(-1)").ends_with(" 9"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
