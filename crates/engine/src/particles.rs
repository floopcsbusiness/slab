//! Particle systems: emitters, initial values, forces over time, and the sprite, trail and rope looks.
use crate::gfx::Gpu;
use crate::math::{M4, V3, add, cross, dot, length, normalize, scale, sub};
use crate::noise::{Rng, fixed, simplex_v3, simplex1, simplex3};
use crate::pass::{Draw, Spectrum};
use crate::render::{Renderer, Stage, textures};
use crate::shader::{Combos, Element};
use crate::value::Val;
use crate::world::{Props, World};
use formats::Result;
use formats::json::{self, Value};
use std::collections::HashMap;
use std::f32::consts::{PI, TAU};
use std::rc::Rc;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;

const WORLD_SPACE: u32 = 1;
const NO_FRAME_BLENDING: u32 = 2;
const PERSPECTIVE: u32 = 4;
/// Child systems deeper than this are ignored; nobody nests them, and a file can refer to itself.
const MAX_DEPTH: u32 = 4;

fn num(v: &Value, k: &str, d: f32) -> f32 {
    json::num(&v[k]).map_or(d, |n| n as f32)
}

fn v3(v: &Value, k: &str, d: V3) -> V3 {
    match Val::from_json(&v[k]) {
        Some(Val::Num(n)) => [n, n, n],
        Some(v) => {
            let f = v.floats();
            let g = |i: usize| f.get(i).copied().unwrap_or(0.0);
            if f.is_empty() { d } else { [g(0), g(1), g(2)] }
        }
        None => d,
    }
}

fn mul(a: V3, b: V3) -> V3 {
    [a[0] * b[0], a[1] * b[1], a[2] * b[2]]
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

struct Range {
    min: V3,
    max: V3,
    exponent: f32,
}

impl Range {
    fn new(v: &Value, min: V3, max: V3) -> Self {
        Self { min: v3(v, "min", min), max: v3(v, "max", max), exponent: num(v, "exponent", 1.0).max(0.0) }
    }
    fn at(&self, t: V3) -> V3 {
        std::array::from_fn(|i| lerp(self.min[i], self.max[i], t[i].powf(self.exponent)))
    }
    fn each(&self, r: &mut Rng) -> V3 {
        self.at([r.unit(), r.unit(), r.unit()])
    }
    fn one(&self, r: &mut Rng) -> f32 {
        lerp(self.min[0], self.max[0], r.unit().powf(self.exponent))
    }
}

/// How strongly the current sound drives something.
#[derive(Clone)]
struct Audio {
    mode: u32,
    bounds: [f32; 2],
    from: usize,
    to: usize,
    exponent: f32,
}

impl Audio {
    fn new(v: &Value) -> Self {
        let b = v3(v, "audioprocessingbounds", [0.0, 1.0, 0.0]);
        let band = |k: &str, d: f32| (num(v, k, d).max(0.0) as usize).min(15);
        Self { mode: num(v, "audioprocessingmode", 0.0) as u32, bounds: [b[0], b[1]], from: band("audioprocessingfrequencystart", 0.0), to: band("audioprocessingfrequencyend", 15.0), exponent: num(v, "audioprocessingexponent", 1.0) }
    }
    fn level(&self, s: &Spectrum) -> f32 {
        if self.mode == 0 {
            return 1.0;
        }
        let (from, to) = (self.from.min(self.to), self.from.max(self.to));
        let mean = |c: usize| s.look().b16[c][from..=to].iter().sum::<f32>() / (to - from + 1) as f32;
        let v = match self.mode {
            1 => mean(0),
            2 => mean(1),
            _ => (mean(0) + mean(1)) * 0.5,
        };
        ((v - self.bounds[0]) / (self.bounds[1] - self.bounds[0]).max(1e-4)).clamp(0.0, 1.0).powf(self.exponent)
    }
}

struct Emitter {
    sphere: bool,
    origin: V3,
    directions: V3,
    min: V3,
    max: V3,
    sign: V3,
    speed: [f32; 2],
    rate: f32,
    burst: u32,
    duration: f32,
    delay: f32,
    point: usize,
    one_per_frame: bool,
    /// Pause and run lengths (min, max each) and the most particles per run.
    periodic: Option<([f32; 2], [f32; 2], u32)>,
    audio: Audio,
}

struct Remap {
    input: String,
    points: [usize; 2],
    from: [V3; 2],
    output: String,
    to: [V3; 2],
    operation: String,
    wave: String,
    wave_scale: f32,
}

enum Init {
    Life(Range),
    Size(Range),
    Alpha(Range),
    Color(Range),
    Hsv { hue: [f32; 2], sat: [f32; 2], val: [f32; 2] },
    Colors(Vec<V3>),
    Velocity(Range),
    Rotation(Range),
    Spin(Range),
    Turbulent { scale: f32, time: f32, offset: f32, speed: [f32; 2], phase: [f32; 2], forward: V3, right: V3, audio: Audio },
    Between { count: f32, points: [usize; 2], mirror: bool, arc: f32, arc_dir: V3 },
    Around { count: f32, point: usize, axis: V3, speed: [V3; 2], radius: f32 },
    Offset { distance: f32, scale: f32, time: f32 },
    PointVelocity { point: usize, range: [f32; 2] },
    Remap(Remap),
}

struct Change {
    start: f32,
    end: f32,
    from: V3,
    to: V3,
}

struct Wave {
    frequency: [f32; 2],
    scale: [f32; 2],
    phase: [f32; 2],
    mask: V3,
}

#[derive(PartialEq, Clone, Copy)]
enum Hit {
    Bounce,
    Slide,
    Stop,
    Delete,
}

enum Force {
    Movement { gravity: V3, drag: f32 },
    Angular { force: V3, drag: f32 },
    Fade { fade_in: f32, fade_out: f32 },
    Alpha(Change),
    Size(Change),
    Color(Change),
    WaveAlpha(Wave),
    WaveSize(Wave),
    WavePosition(Wave),
    Turbulence { speed: [f32; 2], scale: f32, time: f32, mask: V3, audio: Audio },
    Vortex { point: usize, offset: V3, axis: V3, inner: f32, outer: f32, speed: [f32; 2], audio: Audio },
    Attract { point: usize, origin: V3, scale: f32, threshold: f32 },
    Between { points: [usize; 2] },
    Distance { point: usize, distance: f32, strength: f32 },
    Reduce { point: usize, inner: f32, outer: f32, amount: [f32; 2] },
    Cap { max: f32 },
    Remap(Remap),
    Boids { radius: f32, separation: f32, align: f32, cohere: f32 },
    Plane { normal: V3, distance: f32, hit: Hit, bounce: f32 },
    Ball { origin: V3, radius: f32, hit: Hit, bounce: f32 },
    Bounds { hit: Hit, bounce: f32 },
}

struct Operator {
    force: Force,
    /// Lifetime fractions between which the operator fades in and out.
    blend: Option<[f32; 4]>,
}

#[derive(PartialEq, Clone, Copy)]
enum Shape {
    Sprite,
    Trail,
    Rope,
    RopeTrail,
}

struct Look {
    shape: Shape,
    stage: Stage,
    vars: [[f32; 4]; 2],
    subdivision: usize,
    segments: usize,
    seconds: f32,
    /// Direction sprites face when they do not simply face the screen.
    axis: Option<(V3, bool)>,
    buffer: Option<(ID3D11Buffer, usize)>,
}

#[derive(PartialEq, Clone, Copy)]
enum When {
    Always,
    Spawn,
    Follow,
    Death,
}

struct Child {
    system: System,
    when: When,
    probability: f32,
    max: usize,
    first_point: usize,
}

#[derive(Clone, Copy, Default)]
struct Point {
    offset: V3,
    pointer: bool,
    world: bool,
    parent: Option<usize>,
}

#[derive(Clone)]
struct Particle {
    id: u32,
    seed: u32,
    age: f32,
    life: f32,
    pos: V3,
    vel: V3,
    rot: V3,
    spin: V3,
    color: V3,
    alpha: f32,
    size: f32,
    /// What it looks like this frame, after operators.
    now: (V3, f32, f32),
    /// Order in its sequence, for initializers that place particles one after another.
    index: u32,
    trail: Vec<V3>,
}

#[derive(Default, Clone)]
struct Emitting {
    owed: f32,
    burst_done: bool,
    /// Whether the periodic emitter is on, how long this phase lasts, and what it sent out.
    on: bool,
    left: f32,
    sent: u32,
}

/// One running copy of a system. Event children have one per event.
struct Group {
    at: V3,
    follow: Option<u32>,
    orphan: bool,
    age: f32,
    emitters: Vec<Emitting>,
    particles: Vec<Particle>,
    trail_clock: f32,
}

struct System {
    max: usize,
    start: f32,
    flags: u32,
    random_frame: bool,
    once: bool,
    frame_speed: f32,
    frames: f32,
    emitters: Vec<Emitter>,
    init: Vec<Init>,
    operators: Vec<Operator>,
    looks: Vec<Look>,
    points: [Point; 8],
    children: Vec<Child>,
    /// This system's space to the layer's.
    frame: M4,
    groups: Vec<Group>,
    counter: u32,
    /// Where the control points were last frame, for their velocity.
    last_points: Option<[V3; 8]>,
}

struct Event {
    death: bool,
    id: u32,
    at: V3,
}

/// Everything a step needs to know about the outside.
#[derive(Clone, Copy)]
struct Env<'a> {
    dt: f32,
    time: f32,
    spectrum: &'a Spectrum,
    /// Pointer in the layer's space.
    pointer: V3,
    model: M4,
    model_inverse: M4,
    size: f32,
    speed: f32,
    life: f32,
    rate: f32,
    count: f32,
    instance: Option<&'a Props>,
    bounds: [f32; 2],
    /// Whether emitters run, and how many particles a script wants from each on top.
    emit: bool,
    extra: u32,
}

pub struct Particles {
    root: System,
    rng: Rng,
    warmed: bool,
    /// Starts, stops and extra particles seen so far.
    seen: [u32; 3],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SpriteVertex {
    pos: V3,
    tex: [f32; 4],
    velocity_life: [f32; 4],
    rotation: [f32; 2],
    color: [f32; 4],
}

const SPRITE: &[Element] = &[
    ("a_Position", DXGI_FORMAT_R32G32B32_FLOAT, 0),
    ("a_TexCoordVec4", DXGI_FORMAT_R32G32B32A32_FLOAT, 12),
    ("a_TexCoordVec4C1", DXGI_FORMAT_R32G32B32A32_FLOAT, 28),
    ("a_TexCoordC2", DXGI_FORMAT_R32G32_FLOAT, 44),
    ("a_Color", DXGI_FORMAT_R32G32B32A32_FLOAT, 52),
];

#[repr(C)]
#[derive(Clone, Copy)]
struct RopeVertex {
    start: [f32; 4],
    end: [f32; 4],
    bend_start: [f32; 4],
    bend_end: [f32; 4],
    color_end: [f32; 4],
    color: [f32; 4],
}

const ROPE: &[Element] = &[
    ("a_PositionVec4", DXGI_FORMAT_R32G32B32A32_FLOAT, 0),
    ("a_TexCoordVec4", DXGI_FORMAT_R32G32B32A32_FLOAT, 16),
    ("a_TexCoordVec4C1", DXGI_FORMAT_R32G32B32A32_FLOAT, 32),
    ("a_TexCoordVec4C2", DXGI_FORMAT_R32G32B32A32_FLOAT, 48),
    ("a_TexCoordVec4C3", DXGI_FORMAT_R32G32B32A32_FLOAT, 64),
    ("a_Color", DXGI_FORMAT_R32G32B32A32_FLOAT, 80),
];

fn point_index(v: &Value, k: &str, d: usize) -> usize {
    (num(v, k, d as f32).max(0.0) as usize).min(7)
}

fn pair(v: &Value, a: &str, b: &str, d: [f32; 2]) -> [f32; 2] {
    [num(v, a, d[0]), num(v, b, d[1])]
}

impl Remap {
    fn new(v: &Value) -> Self {
        let text = |k: &str, d: &str| v[k].as_str().unwrap_or(d).to_owned();
        Self {
            input: text("input", "lifetimefraction"),
            points: [point_index(v, "inputcontrolpoint0", 0), point_index(v, "inputcontrolpoint1", 1)],
            from: [v3(v, "inputrangemin", [0.0; 3]), v3(v, "inputrangemax", [1.0; 3])],
            output: text("output", "opacity"),
            to: [v3(v, "outputrangemin", [0.0; 3]), v3(v, "outputrangemax", [1.0; 3])],
            operation: text("operation", "remap"),
            wave: text("transformfunction", "none"),
            wave_scale: num(v, "transforminputscale", 1.0),
        }
    }

    fn run(&self, p: &mut Particle, env: &Env, points: &[V3; 8], age: f32, strength: f32) {
        let to = |i: usize| sub(points[self.points[i]], p.pos);
        let one = |v: f32| [v; 3];
        let value = match self.input.as_str() {
            "maxlifetime" => one(p.life),
            "size" => one(p.now.2),
            "opacity" => one(p.now.1),
            "speed" => one(length(p.vel)),
            "rotation" => one(p.rot[2]),
            "angularspeed" => one(length(p.spin)),
            "distancetocontrolpoint" => one(length(to(0))),
            "positionbetweentwocontrolpoints" => {
                let line = sub(points[self.points[1]], points[self.points[0]]);
                one(-dot(to(0), line) / dot(line, line).max(1e-6))
            }
            "runtime" | "layertime" => one(env.time),
            "particlesystemtime" => one(age),
            "color" => p.now.0,
            "position" => p.pos,
            "velocity" => p.vel,
            "controlpoint" => points[self.points[0]],
            "deltatocontrolpoint" => to(0),
            "directiontocontrolpoint" => normalize(to(0)),
            _ => one(p.age / p.life.max(1e-6)),
        };
        let seed = fixed(p.seed, 77) * 100.0;
        let t: V3 = std::array::from_fn(|i| {
            let x = (value[i] - self.from[0][i]) / (self.from[1][i] - self.from[0][i] + 1e-9);
            let s = x * self.wave_scale;
            match self.wave.as_str() {
                "sine" => (s * TAU).sin() * 0.5 + 0.5,
                "square" => (s.rem_euclid(1.0) < 0.5) as u8 as f32,
                "saw" => s.rem_euclid(1.0),
                "triangle" => 1.0 - (s.rem_euclid(1.0) * 2.0 - 1.0).abs(),
                "simplexnoise" => simplex3([s, seed, i as f32 * 17.3]) * 0.5 + 0.5,
                "fbmnoise" => (0..3).map(|o| simplex3([s * (1 << o) as f32, seed, i as f32 * 17.3 + o as f32]) / (1 << o) as f32).sum::<f32>() * 0.3 + 0.5,
                _ => x.clamp(0.0, 1.0),
            }
        });
        let out: V3 = std::array::from_fn(|i| lerp(self.to[0][i], self.to[1][i], t[i]));
        let apply = |old: f32, new: f32| {
            let v = match self.operation.as_str() {
                "multiply" => old * new,
                "add" => old + new,
                "subtract" => old - new,
                _ => new,
            };
            lerp(old, v, strength)
        };
        let apply3 = |old: V3| std::array::from_fn(|i| apply(old[i], out[i]));
        match self.output.as_str() {
            "opacity" => p.now.1 = apply(p.now.1, out[0]),
            "size" => p.now.2 = apply(p.now.2, out[0]),
            "color" => p.now.0 = apply3(p.now.0),
            "velocity" => p.vel = apply3(p.vel),
            "position" => p.pos = apply3(p.pos),
            "rotation" => p.rot[2] = apply(p.rot[2], out[0]),
            "speed" => {
                let s = length(p.vel);
                if s > 1e-6 {
                    p.vel = scale(p.vel, apply(s, out[0]) / s);
                }
            }
            _ => {}
        }
    }
}

/// Puts a colour given as hue, saturation and value (0..1) into red, green and blue.
fn hsv(h: f32, s: f32, v: f32) -> V3 {
    std::array::from_fn(|i| {
        let k = ((h * 6.0 + [5.0, 3.0, 1.0][i]) % 6.0).min(6.0);
        v - v * s * k.min(4.0 - k).clamp(0.0, 1.0)
    })
}

/// The reverse: hue, saturation and value of a colour.
fn to_hsv(c: V3) -> V3 {
    let (hi, lo) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
    let d = hi - lo;
    let h = if d <= 0.0 {
        0.0
    } else if hi == c[0] {
        ((c[1] - c[2]) / d).rem_euclid(6.0)
    } else if hi == c[1] {
        (c[2] - c[0]) / d + 2.0
    } else {
        (c[0] - c[1]) / d + 4.0
    };
    [h / 6.0, if hi > 0.0 { d / hi } else { 0.0 }, hi]
}

/// The colour set on a layer. It moves all picked colours by the way from the last pair's average to it.
fn given_color(n: &Props) -> Option<V3> {
    n.get("colorn").and_then(Val::v3).or_else(|| Some(scale(n.get("color")?.v3()?, 1.0 / 255.0)))
}

/// Turns `v` around a unit axis.
fn turn(v: V3, axis: V3, angle: f32) -> V3 {
    let (s, c) = angle.sin_cos();
    add(add(scale(v, c), scale(cross(axis, v), s)), scale(axis, dot(axis, v) * (1.0 - c)))
}

impl System {
    fn load(r: &mut Renderer, file: &str, frame: M4, depth: u32) -> Result<Self> {
        let j = r.files.json(file)?;
        let flags = num(&j, "flags", 0.0) as u32;
        let list = |k: &str| j[k].as_array().cloned().unwrap_or_default();
        let mut s = Self {
            max: num(&j, "maxcount", 100.0).max(0.0) as usize,
            start: num(&j, "starttime", 0.0).clamp(0.0, 60.0),
            flags,
            random_frame: j["animationmode"].as_str() == Some("randomframe"),
            once: j["animationmode"].as_str() == Some("once"),
            frame_speed: num(&j, "sequencemultiplier", 1.0),
            frames: 1.0,
            emitters: list("emitter").iter().filter_map(Self::emitter).collect(),
            init: list("initializer").iter().filter_map(Self::initializer).collect(),
            operators: Vec::new(),
            looks: Vec::new(),
            points: Default::default(),
            children: Vec::new(),
            frame,
            groups: Vec::new(),
            counter: 0,
            last_points: None,
        };
        for o in list("operator") {
            match Self::operator(&o) {
                Some(force) => {
                    let has = ["blendinstart", "blendinend", "blendoutstart", "blendoutend"].iter().any(|k| !o[*k].is_null());
                    let b = [num(&o, "blendinstart", 0.0), num(&o, "blendinend", 0.0), num(&o, "blendoutstart", 1.0), num(&o, "blendoutend", 1.0)];
                    s.operators.push(Operator { force, blend: has.then_some(b) });
                }
                None if o.is_null() => {}
                None => r.problem(format!("{file}: particle operator {} is not supported", o["name"])),
            }
        }
        for (i, c) in list("controlpoint").iter().enumerate() {
            let i = point_index(c, "id", i);
            let f = num(c, "flags", 0.0) as u32;
            let pointer = f & 1 != 0 || json::boolean(&c["locktopointer"]).unwrap_or(false);
            let parent = json::num(&c["parentcontrolpoint"]).filter(|_| f & 4 != 0).map(|p| (p as usize).min(7));
            s.points[i] = Point { offset: v3(c, "offset", [0.0; 3]), pointer, world: f & 2 != 0, parent };
        }
        let mut looks = list("renderer");
        if looks.is_empty() {
            looks.push(json::parse(br#"{"name":"sprite"}"#)?);
        }
        let material = r.files.json(j["material"].as_str().ok_or("particle system has no material")?)?;
        for l in looks.iter().filter(|l| !l.is_null()) {
            let look = s.look(r, &material["passes"][0], l)?;
            s.looks.push(look);
        }
        if depth < MAX_DEPTH {
            for c in list("children") {
                let Some(name) = c["name"].as_str() else { continue };
                let frame = M4::trs(v3(&c, "origin", [0.0; 3]), v3(&c, "angles", [0.0; 3]).map(f32::to_radians), v3(&c, "scale", [1.0; 3])).then(&frame);
                let system = match Self::load(r, name, frame, depth + 1) {
                    Ok(s) => s,
                    Err(e) => {
                        r.problem(format!("{name}: {e}"));
                        continue;
                    }
                };
                let when = match c["type"].as_str() {
                    Some("eventspawn") => When::Spawn,
                    Some("eventfollow") => When::Follow,
                    Some("eventdeath") => When::Death,
                    _ => When::Always,
                };
                s.children.push(Child { system, when, probability: num(&c, "probability", 1.0), max: num(&c, "maxcount", 20.0).max(0.0) as usize, first_point: point_index(&c, "controlpointstartindex", 0) });
            }
        }
        Ok(s)
    }

    fn emitter(e: &Value) -> Option<Emitter> {
        let sphere = match e["name"].as_str()? {
            "sphererandom" => true,
            "boxrandom" => false,
            // Emitters tied to a picture or path fall back to a point.
            "layerimage" | "layerpath" => true,
            _ => return None,
        };
        let flags = num(e, "flags", 0.0) as u32;
        Some(Emitter {
            sphere,
            origin: v3(e, "origin", [0.0; 3]),
            directions: v3(e, "directions", [1.0, 1.0, 0.0]),
            min: v3(e, "distancemin", [0.0; 3]),
            max: v3(e, "distancemax", [256.0; 3]),
            sign: v3(e, "sign", [0.0; 3]),
            speed: pair(e, "speedmin", "speedmax", [0.0; 2]),
            rate: num(e, "rate", 5.0).max(0.0),
            burst: num(e, "instantaneous", 0.0).max(0.0) as u32,
            duration: num(e, "duration", 0.0),
            delay: num(e, "delay", 0.0),
            point: point_index(e, "controlpoint", 0),
            one_per_frame: flags & 2 != 0,
            periodic: (flags & 4 != 0).then(|| {
                let most = num(e, "maxtoemitperperiod", 0.0) as u32;
                (pair(e, "minperiodicdelay", "maxperiodicdelay", [0.0; 2]), pair(e, "minperiodicduration", "maxperiodicduration", [0.0; 2]), if most == 0 { u32::MAX } else { most })
            }),
            audio: Audio::new(e),
        })
    }

    fn initializer(v: &Value) -> Option<Init> {
        let r = |min: f32, max: f32| Range::new(v, [min; 3], [max; 3]);
        Some(match v["name"].as_str()? {
            "lifetimerandom" => Init::Life(r(0.0, 1.0)),
            "sizerandom" => Init::Size(r(0.0, 20.0)),
            "alpharandom" => Init::Alpha(r(0.05, 1.0)),
            "colorrandom" => Init::Color(r(0.0, 255.0)),
            "hsvcolorrandom" => Init::Hsv { hue: pair(v, "huemin", "huemax", [0.0, 1.0]), sat: pair(v, "saturationmin", "saturationmax", [0.0, 1.0]), val: pair(v, "valuemin", "valuemax", [0.0, 1.0]) },
            "colorlist" => Init::Colors(v["colors"].as_array()?.iter().filter_map(|c| Val::from_json(c)?.v3()).collect::<Vec<_>>()).some_colors()?,
            "velocityrandom" => Init::Velocity(Range::new(v, [-32.0, -32.0, 0.0], [32.0, 32.0, 0.0])),
            "rotationrandom" => {
                // A single number means a turn in the picture plane.
                let axis = |k: &str, d: V3| if v[k].is_number() { [0.0, 0.0, num(v, k, 0.0)] } else { v3(v, k, d) };
                Init::Rotation(Range { min: axis("min", [0.0; 3]), max: axis("max", [0.0, 0.0, TAU]), exponent: num(v, "exponent", 1.0) })
            }
            "angularvelocityrandom" => Init::Spin(Range::new(v, [0.0, 0.0, -5.0], [0.0, 0.0, 5.0])),
            "turbulentvelocityrandom" => Init::Turbulent {
                scale: num(v, "scale", 1.0),
                time: num(v, "timescale", 1.0),
                offset: num(v, "offset", 0.0),
                speed: pair(v, "speedmin", "speedmax", [100.0, 250.0]),
                phase: pair(v, "phasemin", "phasemax", [0.0, 0.1]),
                forward: v3(v, "forward", [0.0, 1.0, 0.0]),
                right: v3(v, "right", [0.0, 0.0, 1.0]),
                audio: Audio::new(v),
            },
            "mapsequencebetweencontrolpoints" => Init::Between {
                count: num(v, "count", 1.0).max(1.0),
                points: [point_index(v, "controlpointstart", 0), point_index(v, "controlpointend", 1)],
                mirror: v["limitbehavior"].as_str() == Some("mirror"),
                arc: num(v, "arcamount", 0.0),
                arc_dir: v3(v, "arcdirection", [0.0, 1.0, 0.0]),
            },
            "mapsequencearoundcontrolpoint" => Init::Around {
                count: num(v, "count", 1.0),
                point: point_index(v, "controlpoint", 0),
                axis: normalize(v3(v, "axis", [0.0, 0.0, 1.0])),
                speed: [v3(v, "speedmin", [0.0; 3]), v3(v, "speedmax", [0.0; 3])],
                radius: num(v, "distance", 0.0),
            },
            "positionoffsetrandom" => Init::Offset { distance: num(v, "distance", 100.0), scale: num(v, "scale", 1.0), time: num(v, "timescale", 1.0) },
            "inheritcontrolpointvelocity" => Init::PointVelocity { point: point_index(v, "controlpoint", 0), range: pair(v, "min", "max", [1.0; 2]) },
            "remapinitialvalue" => Init::Remap(Remap::new(v)),
            _ => return None,
        })
    }

    fn operator(v: &Value) -> Option<Force> {
        let change = |from: f32, to: f32| Change { start: num(v, "starttime", 0.0), end: num(v, "endtime", 1.0), from: v3(v, "startvalue", [from; 3]), to: v3(v, "endvalue", [to; 3]) };
        let wave = |freq: f32, scale: [f32; 2]| Wave {
            frequency: pair(v, "frequencymin", "frequencymax", [0.0, freq]),
            scale: pair(v, "scalemin", "scalemax", scale),
            phase: pair(v, "phasemin", "phasemax", [0.0, TAU]),
            mask: v3(v, "mask", [1.0, 1.0, 0.0]),
        };
        let hit = match v["collisionbehavior"].as_str() {
            Some("delete") => Hit::Delete,
            Some("slide") => Hit::Slide,
            Some("stop") => Hit::Stop,
            _ => Hit::Bounce,
        };
        let bounce = num(v, "bouncefactor", 0.5);
        Some(match v["name"].as_str()? {
            "movement" => Force::Movement { gravity: v3(v, "gravity", [0.0; 3]), drag: num(v, "drag", 0.0) },
            "angularmovement" => Force::Angular { force: v3(v, "force", [0.0; 3]), drag: num(v, "drag", 0.0) },
            "alphafade" => Force::Fade { fade_in: num(v, "fadeintime", 0.5), fade_out: num(v, "fadeouttime", 0.5) },
            "alphachange" => Force::Alpha(change(1.0, 0.0)),
            "sizechange" => Force::Size(change(1.0, 0.0)),
            "colorchange" => Force::Color(change(1.0, 1.0)),
            "oscillatealpha" => Force::WaveAlpha(wave(10.0, [0.0, 1.0])),
            "oscillatesize" => Force::WaveSize(wave(10.0, [0.8, 1.2])),
            "oscillateposition" => Force::WavePosition(wave(5.0, [0.0, 1.0])),
            "turbulence" => Force::Turbulence {
                speed: pair(v, "speedmin", "speedmax", [500.0, 1000.0]),
                scale: num(v, "scale", 0.01),
                time: num(v, "timescale", 20.0),
                mask: v3(v, "mask", [1.0, 1.0, 0.0]),
                audio: Audio::new(v),
            },
            "vortex" | "vortex_v2" => Force::Vortex {
                point: point_index(v, "controlpoint", 0),
                offset: v3(v, "offset", [0.0; 3]),
                axis: normalize(v3(v, "axis", [0.0, 0.0, 1.0])),
                inner: num(v, "distanceinner", 500.0),
                outer: num(v, "distanceouter", 650.0),
                speed: pair(v, "speedinner", "speedouter", [2500.0, 0.0]),
                audio: Audio::new(v),
            },
            "controlpointattract" => Force::Attract { point: point_index(v, "controlpoint", 0), origin: v3(v, "origin", [0.0; 3]), scale: num(v, "scale", 512.0), threshold: num(v, "threshold", 512.0) },
            "maintaindistancebetweencontrolpoints" => Force::Between { points: [point_index(v, "controlpointstart", 0), point_index(v, "controlpointend", 1)] },
            "maintaindistancetocontrolpoint" => Force::Distance { point: point_index(v, "controlpoint", 0), distance: num(v, "distance", 256.0), strength: num(v, "variablestrength", 0.0) },
            "reducemovementnearcontrolpoint" => Force::Reduce { point: point_index(v, "controlpoint", 0), inner: num(v, "distanceinner", 0.0), outer: num(v, "distanceouter", 256.0), amount: pair(v, "reductioninner", "reductionouter", [100.0, 0.0]) },
            "capvelocity" => Force::Cap { max: num(v, "maxspeed", 1000.0) },
            "remapvalue" => Force::Remap(Remap::new(v)),
            "boids" => Force::Boids { radius: num(v, "neighborthreshold", 100.0), separation: num(v, "separationfactor", 1.0), align: num(v, "alignmentfactor", 1.0), cohere: num(v, "cohesionfactor", 1.0) },
            "collisionplane" => Force::Plane { normal: normalize(v3(v, "plane", [0.0, 1.0, 0.0])), distance: num(v, "distance", 0.0), hit, bounce },
            "collisionsphere" => Force::Ball { origin: v3(v, "origin", [0.0; 3]), radius: num(v, "radius", 100.0), hit, bounce },
            "collisionbounds" => Force::Bounds { hit, bounce },
            _ => return None,
        })
    }

    fn look(&mut self, r: &mut Renderer, material: &Value, l: &Value) -> Result<Look> {
        let shape = match l["name"].as_str() {
            Some("spritetrail") => Shape::Trail,
            Some("rope") => Shape::Rope,
            Some("ropetrail") => Shape::RopeTrail,
            _ => Shape::Sprite,
        };
        let rope = matches!(shape, Shape::Rope | Shape::RopeTrail);
        let texture = material["textures"][0].as_str().and_then(|t| r.texture(t));
        let sheet = texture.as_ref().and_then(|t| t.sheet.as_ref());
        let mut c = Combos::new();
        for (k, v) in [("HDR", r.hdr as i32), ("GS_ENABLED", 0), ("THICKFORMAT", 1), ("TRAILRENDERER", (shape == Shape::Trail) as i32), ("FOG", 0)] {
            c.insert(k.into(), v);
        }
        let mut frame = [1.0, 1.0, 1.0, 1.0];
        if let (Some(s), Some(t), false) = (sheet, &texture, rope) {
            c.insert("SPRITESHEET".into(), 1);
            c.insert("SPRITESHEETBLEND".into(), (self.flags & NO_FRAME_BLENDING == 0) as i32);
            c.insert("SPRITESHEETBLENDNPOT".into(), (t.size[0] != t.size[2]) as i32);
            let [w, h] = s.frame_size.map(|v| v as f32);
            self.frames = s.frames.len().max(1) as f32;
            frame = [w / t.size[0], h / t.size[1], self.frames, h / w];
        }
        let mut material = material.clone();
        if rope && let Some(name) = material["shader"].as_str().filter(|n| *n == "genericparticle") {
            material["shader"] = name.replace("particle", "ropeparticle").into();
        }
        let mut stage = r.stage(&material, None, &[], None, &c, &HashMap::new())?;
        stage.pass.cull = false;
        let axis = match l["orientation"].as_str() {
            Some("fixed") => Some((v3(l, "axis", [0.0, 0.0, 1.0]), false)),
            Some("upright") => Some((v3(l, "axis", [0.0, 0.0, 1.0]), true)),
            _ => None,
        };
        Ok(Look {
            shape,
            stage,
            vars: [[num(l, "length", 0.05), num(l, "maxlength", 10.0), num(l, "minlength", 0.0), 0.0], frame],
            subdivision: if rope { num(l, "subdivision", 3.0).clamp(0.0, 16.0) as usize } else { 0 },
            segments: num(l, "segments", 4.0).clamp(2.0, 64.0) as usize,
            seconds: num(l, "length", 1.0).max(0.01),
            axis,
            buffer: None,
        })
    }

    fn points(&self, env: &Env, parent: Option<(&[V3; 8], usize)>) -> [V3; 8] {
        let mut out: [V3; 8] = std::array::from_fn(|i| {
            let p = &self.points[i];
            let given = env.instance.filter(|_| parent.is_none()).and_then(|n| n.get(&format!("controlpoint{i}"))).and_then(Val::v3);
            let offset = given.unwrap_or(p.offset);
            if p.pointer {
                add(env.pointer, offset)
            } else if p.world {
                env.model_inverse.point(offset)
            } else {
                offset
            }
        });
        if let Some((points, first)) = parent {
            for i in 0..8 {
                if first > 0 && i + first < 8 && self.points[i].offset == [0.0; 3] {
                    out[i] = points[i + first];
                } else if let Some(p) = self.points[i].parent {
                    out[i] = add(points[p], self.points[i].offset);
                }
            }
        }
        out
    }

    fn group(&self, at: V3, follow: Option<u32>) -> Group {
        Group { at, follow, orphan: false, age: 0.0, emitters: vec![Emitting::default(); self.emitters.len()], particles: Vec::new(), trail_clock: 0.0 }
    }

    /// Advances everything by one frame. Positions are in the layer's space, or the scene's if the system asks for that.
    fn step(&mut self, env: &Env, rng: &mut Rng, parent: Option<(&[V3; 8], usize)>, events: &mut Vec<Event>) {
        let points = self.points(env, parent);
        let speed_of_points: [V3; 8] = std::array::from_fn(|i| self.last_points.map_or([0.0; 3], |l| scale(sub(points[i], l[i]), 1.0 / env.dt.max(1e-4))));
        self.last_points = Some(points);
        let world = self.flags & WORLD_SPACE != 0;
        let max = (self.max as f32 * env.count).round() as usize;
        let trail = self.looks.iter().find(|l| l.shape == Shape::RopeTrail).map(|l| (l.seconds / l.segments as f32, l.segments));
        let audio: Vec<f32> = self.operators.iter().map(|o| match &o.force { Force::Turbulence { audio, .. } | Force::Vortex { audio, .. } => audio.level(env.spectrum), _ => 1.0 }).collect();
        let mut groups = std::mem::take(&mut self.groups);
        for g in &mut groups {
            g.age += if env.emit { env.dt } else { 0.0 };
            // Control points as this group sees them; event groups sit at their event.
            let here: [V3; 8] = std::array::from_fn(|i| if world { env.model.point(add(self.frame.point(points[i]), g.at)) } else { points[i] });
            self.operate(&mut g.particles, env, &here, g.age, &audio);
            let sample = trail.is_some_and(|(every, _)| {
                g.trail_clock += env.dt;
                let due = g.trail_clock >= every;
                g.trail_clock -= if due { every.max(g.trail_clock - every) } else { 0.0 };
                due
            });
            g.particles.retain_mut(|p| {
                p.age += env.dt;
                let alive = p.age < p.life;
                if !alive && !self.children.is_empty() {
                    events.push(Event { death: true, id: p.id, at: self.root(p.pos, g.at, env) });
                }
                if sample && alive {
                    p.trail.insert(0, p.pos);
                    p.trail.truncate(trail.unwrap().1);
                }
                alive
            });
            if g.orphan {
                continue;
            }
            let old = g.particles.len();
            for (i, e) in self.emitters.iter().enumerate() {
                let n = if env.emit { e.due(&mut g.emitters[i], g.age, env, rng) } else { 0 };
                for _ in 0..n + if parent.is_none() { env.extra } else { 0 } {
                    if g.particles.len() >= max {
                        break;
                    }
                    self.counter = self.counter.wrapping_add(1);
                    let p = self.spawn(e, env, &points, &speed_of_points, g, rng, world);
                    if !self.children.is_empty() {
                        events.push(Event { death: false, id: p.id, at: self.root(p.pos, g.at, env) });
                    }
                    g.particles.push(p);
                }
            }
            // New ones do not move yet, but need their first colour, opacity and size.
            self.operate(&mut g.particles[old..], &Env { dt: 0.0, ..*env }, &here, g.age, &audio);
        }
        self.groups = groups;
    }

    fn operate(&self, ps: &mut [Particle], env: &Env, points: &[V3; 8], age: f32, audio: &[f32]) {
        for p in ps.iter_mut() {
            p.now = (p.color, p.alpha, p.size);
        }
        for (i, (o, level)) in self.operators.iter().zip(audio).enumerate() {
            o.run(ps, env, points, age, *level, i as u32 + 10);
        }
    }

    /// A particle position in the layer's space.
    fn root(&self, p: V3, at: V3, env: &Env) -> V3 {
        if self.flags & WORLD_SPACE != 0 { env.model_inverse.point(p) } else { add(self.frame.point(p), at) }
    }

    /// Steps this system and everything below it.
    fn advance(&mut self, env: &Env, rng: &mut Rng, parent: Option<(&[V3; 8], usize)>) {
        let mut events = Vec::new();
        self.step(env, rng, parent, &mut events);
        if self.children.is_empty() {
            return;
        }
        let points = self.last_points.unwrap();
        let mut children = std::mem::take(&mut self.children);
        let follow = children.iter().any(|c| c.when == When::Follow);
        let alive: HashMap<u32, V3> = if follow { self.groups.iter().flat_map(|g| g.particles.iter().map(move |p| (p.id, g.at, p.pos))).map(|(id, at, p)| (id, self.root(p, at, env))).collect() } else { HashMap::new() };
        for c in &mut children {
            for e in &events {
                let wants = match c.when {
                    When::Always => false,
                    When::Death => e.death,
                    _ => !e.death,
                };
                if wants && c.system.groups.len() < c.max && rng.unit() <= c.probability {
                    let g = c.system.group(e.at, (c.when == When::Follow).then_some(e.id));
                    c.system.groups.push(g);
                }
            }
            for g in &mut c.system.groups {
                if let Some(id) = g.follow {
                    match alive.get(&id) {
                        Some(at) => g.at = *at,
                        None => g.orphan = true,
                    }
                }
            }
            c.system.advance(env, rng, Some((&points, c.first_point)));
            if c.when != When::Always {
                let s = &c.system;
                let finished = |g: &Group| g.particles.is_empty() && (g.orphan || g.follow.is_none() && s.emitters.iter().zip(&g.emitters).all(|(e, m)| e.finished(m, g.age)));
                let keep: Vec<bool> = s.groups.iter().map(|g| !finished(g)).collect();
                let mut k = keep.iter();
                c.system.groups.retain(|_| *k.next().unwrap());
            }
        }
        self.children = children;
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn(&self, e: &Emitter, env: &Env, points: &[V3; 8], point_speed: &[V3; 8], g: &Group, rng: &mut Rng, world: bool) -> Particle {
        let mut aim = [0.0; 3];
        let offset = if e.sphere {
            // A point in a ball, squeezed by the emitter's axes, then pushed out by the smallest distance.
            let z = rng.range(-1.0, 1.0);
            let a = rng.unit() * TAU;
            let flat = (1.0 - z * z).sqrt();
            let ball = mul(scale([flat * a.cos(), flat * a.sin(), z], rng.unit().cbrt()), e.directions);
            aim = normalize(ball);
            add(scale(ball, e.max[0] - e.min[0]), scale(aim, e.min[0]))
        } else {
            let one = |i: usize, rng: &mut Rng| {
                let t = rng.range(-1.0, 1.0);
                t.signum() * lerp(e.min[i], e.max[i], t.abs()) * e.directions[i]
            };
            let v = [one(0, rng), one(1, rng), one(2, rng)];
            aim = if v == [0.0; 3] { aim } else { normalize(v) };
            v
        };
        let signed = |v: V3| -> V3 { std::array::from_fn(|i| if e.sign[i] != 0.0 { v[i].abs() * e.sign[i].signum() } else { v[i] }) };
        let (offset, aim) = (signed(offset), signed(aim));
        let speed = rng.range(e.speed[0], e.speed[1]);
        let mut p = Particle {
            id: self.counter,
            seed: rng.next(),
            age: 0.0,
            life: 1.0,
            pos: add(add(points[e.point], e.origin), offset),
            vel: scale(aim, speed),
            rot: [0.0; 3],
            spin: [0.0; 3],
            color: [1.0; 3],
            alpha: 1.0,
            size: 20.0,
            now: ([1.0; 3], 1.0, 20.0),
            index: self.counter.wrapping_sub(1),
            trail: Vec::new(),
        };
        let given = env.instance.and_then(given_color);
        let shift = given.and_then(|g| {
            let last = self.init.iter().rev().find_map(|i| if let Init::Color(r) = i { Some(r) } else { None })?;
            Some(sub(to_hsv(g), to_hsv(scale(add(last.min, last.max), 0.5 / 255.0))))
        });
        let moved = |c: V3| {
            let c = scale(c, 1.0 / 255.0);
            let Some(by) = shift else { return c };
            let to = add(to_hsv(c), by);
            hsv(to[0].rem_euclid(1.0), to[1].clamp(0.0, 1.0), to[2].clamp(0.0, 1.0))
        };
        for i in &self.init {
            match i {
                Init::Hsv { .. } | Init::Colors(_) if given.is_some() => p.color = mul(p.color, given.unwrap()),
                Init::Life(r) => p.life = r.one(rng),
                Init::Size(r) => p.size = r.one(rng),
                Init::Alpha(r) => p.alpha = r.one(rng),
                Init::Color(r) => {
                    let (t, a, b) = (rng.unit().powf(r.exponent), moved(r.min), moved(r.max));
                    p.color = mul(p.color, add(a, scale(sub(b, a), t)));
                }
                Init::Hsv { hue, sat, val } => p.color = mul(p.color, hsv(rng.range(hue[0], hue[1]), rng.range(sat[0], sat[1]), rng.range(val[0], val[1]))),
                Init::Colors(c) => p.color = mul(p.color, c[rng.next() as usize % c.len()]),
                Init::Velocity(r) => p.vel = add(p.vel, r.each(rng)),
                Init::Rotation(r) => p.rot = add(p.rot, r.each(rng)),
                Init::Spin(r) => p.spin = add(p.spin, r.each(rng)),
                Init::Turbulent { scale: s, time, offset, speed, phase, forward, right, audio } => {
                    let t = env.time * time + rng.range(phase[0], phase[1]);
                    let dir = normalize(turn(*forward, normalize(*right), simplex1(t) * s * PI + offset));
                    p.vel = add(p.vel, scale(dir, rng.range(speed[0], speed[1]) * audio.level(env.spectrum)));
                }
                Init::Between { count, points: ends, mirror, arc, arc_dir } => {
                    let n = (*count as u32).max(2) - 1;
                    let k = p.index % if *mirror { n * 2 } else { n + 1 };
                    let t = if k > n { (2 * n - k) as f32 } else { k as f32 } / n as f32;
                    let (a, b) = (points[ends[0]], points[ends[1]]);
                    let bow = scale(*arc_dir, (t * PI).sin() * arc * length(sub(b, a)));
                    p.pos = add(add(add(a, scale(sub(b, a), t)), bow), offset);
                }
                Init::Around { count, point, axis, speed, radius } => {
                    let angle = p.index as f32 / count.max(1e-3) * TAU;
                    let side = if axis[1].abs() > 0.9 { [1.0, 0.0, 0.0] } else { normalize(cross([0.0, 1.0, 0.0], *axis)) };
                    let out = turn(side, *axis, angle);
                    let off = sub(p.pos, points[*point]);
                    let r = if *radius > 0.0 { *radius } else { length(off) };
                    p.pos = add(points[*point], scale(out, r));
                    let v: V3 = std::array::from_fn(|i| rng.range(speed[0][i], speed[1][i]));
                    // Speed is given along: out, axis, around.
                    p.vel = add(p.vel, add(add(scale(out, v[0]), scale(*axis, v[1])), scale(cross(*axis, out), v[2])));
                }
                Init::Offset { distance, scale: s, time } => {
                    let q = add(scale(p.pos, *s), [0.0, 0.0, env.time * time]);
                    p.pos = add(p.pos, scale(simplex_v3(if *s == 0.0 { [p.index as f32 * 0.37, 0.0, q[2]] } else { q }), *distance));
                }
                Init::PointVelocity { point, range } => p.vel = add(p.vel, scale(point_speed[*point], rng.range(range[0], range[1]))),
                Init::Remap(m) => {
                    p.now = (p.color, p.alpha, p.size);
                    m.run(&mut p, env, points, g.age, 1.0);
                    (p.color, p.alpha, p.size) = p.now;
                }
            }
        }
        p.life = (p.life * env.life).max(1e-3);
        p.vel = scale(p.vel, env.speed);
        p.now = (p.color, p.alpha, p.size);
        if world {
            p.pos = env.model.point(add(self.frame.point(p.pos), g.at));
            p.vel = env.model.dir(self.frame.dir(p.vel));
        }
        p
    }
}

impl Init {
    fn some_colors(self) -> Option<Self> {
        if matches!(&self, Init::Colors(c) if c.is_empty()) { None } else { Some(self) }
    }
}

impl Emitter {
    fn finished(&self, m: &Emitting, age: f32) -> bool {
        let burst = self.burst == 0 || m.burst_done;
        burst && (self.rate <= 0.0 || self.duration > 0.0 && age > self.delay + self.duration)
    }

    /// How many particles to send out this frame.
    fn due(&self, m: &mut Emitting, age: f32, env: &Env, rng: &mut Rng) -> u32 {
        let age = age - self.delay;
        if age < 0.0 {
            return 0;
        }
        let mut n = 0;
        if !m.burst_done {
            m.burst_done = true;
            n = (self.burst as f32 * env.count).round() as u32;
        }
        if self.duration > 0.0 && age > self.duration {
            return n;
        }
        if let Some((pause, run, most)) = &self.periodic {
            m.left -= env.dt;
            if m.left <= 0.0 {
                m.on = !m.on;
                let r = if m.on { run } else { pause };
                (m.left, m.sent) = (rng.range(r[0], r[1]), 0);
            }
            if !m.on || m.sent >= *most {
                return n;
            }
        }
        m.owed += self.rate * env.rate * env.dt * self.audio.level(env.spectrum);
        let mut add = m.owed.floor().min(1e5);
        m.owed -= add;
        if self.one_per_frame {
            add = add.min(1.0);
        }
        if let Some((_, _, most)) = &self.periodic {
            add = add.min((most - m.sent) as f32);
            m.sent += add as u32;
        }
        n + add as u32
    }
}

impl Change {
    fn at(&self, f: f32) -> V3 {
        let t = ((f - self.start) / (self.end - self.start).max(1e-6)).clamp(0.0, 1.0);
        std::array::from_fn(|i| lerp(self.from[i], self.to[i], t))
    }
}

impl Wave {
    /// Frequency, phase and scale of one particle.
    fn of(&self, seed: u32, n: u32) -> (f32, f32, f32) {
        let pick = |r: [f32; 2], k: u32| lerp(r[0], r[1], fixed(seed, n * 4 + k));
        (pick(self.frequency, 0), pick(self.phase, 1), pick(self.scale, 2))
    }
    /// Swings between the lower limit and an upper one picked per particle. Matches recordings of the original.
    fn at(&self, p: &Particle, n: u32) -> f32 {
        let (w, phase, top) = self.of(p.seed, n);
        lerp(self.scale[0], top, (w * (p.age + phase)).sin() * 0.5 + 0.5)
    }
}

/// Forces act this much weaker than their numbers say. Measured against the original at 30 frames per second.
const SOFT: f32 = 0.8;

/// Moves a particle back out of something solid and changes its speed.
fn collide(p: &mut Particle, normal: V3, depth: f32, hit: Hit, bounce: f32) {
    if depth <= 0.0 {
        return;
    }
    p.pos = add(p.pos, scale(normal, depth));
    let into = dot(p.vel, normal);
    match hit {
        Hit::Delete => p.life = 0.0,
        Hit::Stop => p.vel = [0.0; 3],
        _ if into >= 0.0 => {}
        Hit::Slide => p.vel = sub(p.vel, scale(normal, into)),
        Hit::Bounce => p.vel = sub(p.vel, scale(normal, into * (1.0 + bounce))),
    }
}

impl Operator {
    /// `n` is the operator's place in the list, so two of the same kind get different random numbers.
    fn run(&self, ps: &mut [Particle], env: &Env, points: &[V3; 8], age: f32, level: f32, n: u32) {
        let dt = env.dt;
        let weight = |p: &Particle| match self.blend {
            None => 1.0,
            Some([a, b, c, d]) => {
                let f = p.age / p.life;
                let up = if f >= b { 1.0 } else { ((f - a) / (b - a).max(1e-6)).clamp(0.0, 1.0) };
                let down = if f <= c { 1.0 } else { 1.0 - ((f - c) / (d - c).max(1e-6)).clamp(0.0, 1.0) };
                up * down
            }
        };
        match &self.force {
            Force::Movement { gravity, drag } => {
                let keep = 1.0 - (drag * SOFT * dt).min(1.0);
                for p in ps {
                    p.vel = add(scale(p.vel, keep), scale(*gravity, dt * env.speed));
                    p.pos = add(p.pos, scale(p.vel, dt));
                }
            }
            Force::Angular { force, drag } => {
                let keep = 1.0 - (drag * SOFT * dt).min(1.0);
                for p in ps {
                    p.spin = add(scale(p.spin, keep), scale(*force, dt));
                    p.rot = add(p.rot, scale(p.spin, dt));
                }
            }
            Force::Fade { fade_in, fade_out } => {
                for p in ps {
                    let f = p.age / p.life;
                    if f < *fade_in {
                        p.now.1 *= f / fade_in;
                    }
                    if f > *fade_out {
                        p.now.1 *= 1.0 - (f - fade_out) / (1.0 - fade_out);
                    }
                }
            }
            Force::Alpha(c) => ps.iter_mut().for_each(|p| p.now.1 *= lerp(1.0, c.at(p.age / p.life)[0], weight(p))),
            Force::Size(c) => ps.iter_mut().for_each(|p| p.now.2 *= lerp(1.0, c.at(p.age / p.life)[0], weight(p))),
            Force::Color(c) => ps.iter_mut().for_each(|p| p.now.0 = mul(p.now.0, c.at(p.age / p.life))),
            Force::WaveAlpha(w) => ps.iter_mut().for_each(|p| p.now.1 *= lerp(1.0, w.at(p, n), weight(p))),
            Force::WaveSize(w) => ps.iter_mut().for_each(|p| p.now.2 *= lerp(1.0, w.at(p, n), weight(p))),
            Force::WavePosition(w) => {
                for p in ps {
                    let (freq, phase, s) = w.of(p.seed, n);
                    let step = ((freq * (p.age + phase)).sin() - (freq * ((p.age - dt).max(0.0) + phase)).sin()) * s * weight(p);
                    p.pos = add(p.pos, scale(w.mask, step));
                }
            }
            Force::Turbulence { speed, scale: s, time, mask, .. } => {
                // The files also carry a phase, which the original does not use.
                let shift = env.time * time;
                for p in ps {
                    let push = lerp(speed[0], speed[1], fixed(p.seed, n * 4 + 1)) * SOFT * level * weight(p) * dt;
                    p.vel = add(p.vel, scale(mul(simplex_v3(p.pos.map(|v| (v + shift) * s)), *mask), push));
                }
            }
            Force::Vortex { point, offset, axis, inner, outer, speed, .. } => {
                let middle = add(points[*point], *offset);
                for p in ps {
                    let r = sub(p.pos, middle);
                    let d = length(r);
                    let t = ((d - inner) / (outer - inner).max(0.1)).clamp(0.0, 1.0);
                    p.vel = add(p.vel, scale(normalize(cross(r, *axis)), lerp(speed[0], speed[1], t) * SOFT * level * weight(p) * dt));
                }
            }
            Force::Attract { point, origin, scale: s, threshold } => {
                let to = add(points[*point], *origin);
                for p in ps {
                    let d = sub(to, p.pos);
                    let far = length(d);
                    if far < *threshold && far > 1e-4 {
                        p.vel = add(p.vel, scale(d, s * SOFT * (1.0 - far / threshold) * weight(p) * dt / far));
                    }
                }
            }
            Force::Between { .. } => {}
            Force::Distance { point, distance, strength } => {
                for p in ps {
                    let off = sub(p.pos, points[*point]);
                    let far = length(off).max(1e-4);
                    let pull = if *strength > 0.0 { (strength * dt).min(1.0) } else { 1.0 };
                    p.pos = add(p.pos, scale(off, (distance / far - 1.0) * pull * weight(p)));
                }
            }
            Force::Reduce { point, inner, outer, amount } => {
                for p in ps {
                    let t = ((length(sub(p.pos, points[*point])) - inner) / (outer - inner).max(0.1)).clamp(0.0, 1.0);
                    p.vel = scale(p.vel, (-lerp(amount[0], amount[1], t) * weight(p) * dt).exp());
                }
            }
            Force::Cap { max } => {
                for p in ps {
                    let s = length(p.vel);
                    if s > *max {
                        p.vel = scale(p.vel, lerp(1.0, max / s, weight(p)));
                    }
                }
            }
            Force::Remap(m) => ps.iter_mut().for_each(|p| {
                let w = weight(p);
                m.run(p, env, points, age, w);
            }),
            Force::Boids { radius, separation, align, cohere } => {
                // shortcut: compares every pair, add a grid if a wallpaper uses more than a few hundred.
                let all: Vec<(V3, V3)> = ps.iter().take(600).map(|p| (p.pos, p.vel)).collect();
                for p in ps {
                    let (mut near, mut push, mut middle, mut heading) = (0.0, [0.0; 3], [0.0; 3], [0.0; 3]);
                    for (pos, vel) in &all {
                        let d = sub(*pos, p.pos);
                        let far = length(d);
                        if far > 1e-4 && far < *radius {
                            near += 1.0;
                            push = sub(push, scale(d, 1.0 / far));
                            middle = add(middle, d);
                            heading = add(heading, *vel);
                        }
                    }
                    if near > 0.0 {
                        let pull = add(add(scale(push, *separation), scale(middle, cohere / near)), scale(sub(scale(heading, 1.0 / near), p.vel), *align));
                        p.vel = add(p.vel, scale(pull, dt * weight(p)));
                    }
                }
            }
            Force::Plane { normal, distance, hit, bounce } => ps.iter_mut().for_each(|p| {
                let depth = distance - dot(p.pos, *normal);
                collide(p, *normal, depth, *hit, *bounce);
            }),
            Force::Ball { origin, radius, hit, bounce } => ps.iter_mut().for_each(|p| {
                let off = sub(p.pos, add(points[0], *origin));
                collide(p, normalize(off), radius - length(off), *hit, *bounce);
            }),
            Force::Bounds { hit, bounce } => {
                for p in ps {
                    let q = env.model.point(p.pos);
                    for a in 0..2 {
                        for side in [1.0f32, -1.0] {
                            let mut normal = [0.0; 3];
                            normal[a] = side;
                            let depth = if side > 0.0 { -q[a] } else { q[a] - env.bounds[a] };
                            collide(p, normal, depth, *hit, *bounce);
                        }
                    }
                }
            }
        }
    }
}

impl Particles {
    pub fn build(r: &mut Renderer, world: &World, i: usize) -> Result<Self> {
        let o = &world.objects[i];
        let file = o.json["particle"].as_str().ok_or("layer has no particle system")?;
        let mut root = System::load(r, file, M4::IDENTITY, 0)?;
        root.start_groups();
        Ok(Self { root, rng: Rng::new(o.id as u64 ^ 0x51ab), warmed: false, seen: [0; 3] })
    }

    pub fn draw(&mut self, r: &mut Renderer, world: &World, i: usize) {
        let o = &world.objects[i];
        let now = r.now.clone();
        let n = &o.instance;
        let on = n.flag("enabled", true);
        let over = |k: &str| if on { n.num(k, 1.0) } else { 1.0 };
        let cursor = world.cursor();
        let model_inverse = o.world.inverse();
        let mut env = Env {
            dt: world.dt.min(0.1),
            time: world.time as f32,
            spectrum: &now.frame.spectrum,
            pointer: model_inverse.point([cursor[0], cursor[1], 0.0]),
            model: o.world,
            model_inverse,
            size: over("size"),
            speed: over("speed"),
            life: over("lifetime"),
            rate: over("rate"),
            count: over("count"),
            instance: on.then_some(n),
            bounds: world.view_size(),
            emit: o.play.playing,
            extra: o.play.bursts - self.seen[2],
        };
        let p = &o.play;
        if self.seen[1] != p.jumps || self.seen[0] != p.plays && self.root.finished() {
            self.root.clear();
            self.root.start_groups();
        }
        self.seen = [p.plays, p.jumps, p.bursts];
        if !self.warmed {
            self.warmed = true;
            let (dt, end) = (env.dt, env.time);
            let steps = (self.root.start / 0.05).ceil() as usize;
            env.dt = 0.05;
            for s in 0..steps {
                env.time = end - (steps - s) as f32 * 0.05;
                self.root.advance(&env, &mut self.rng, None);
            }
            (env.dt, env.time) = (dt, end);
        }
        self.root.advance(&env, &mut self.rng, None);
        p.active.set(self.count() > 0 || p.playing && !self.root.finished());
        let tint = if on { given_color(n).unwrap_or([1.0; 3]) } else { [1.0; 3] };
        let paint = Paint { tint, alpha: over("alpha"), size: env.size };
        if let Err(e) = self.root.draw(r, world, i, &paint, &env) {
            r.problem(format!("{}: {e}", o.name));
        }
    }

    pub fn count(&self) -> usize {
        fn all(s: &System) -> usize {
            s.groups.iter().map(|g| g.particles.len()).sum::<usize>() + s.children.iter().map(|c| all(&c.system)).sum::<usize>()
        }
        all(&self.root)
    }
}

/// Colour, opacity and size the layer puts on top of its particles.
struct Paint {
    tint: V3,
    alpha: f32,
    size: f32,
}

impl System {
    /// Whether nothing is left and nothing more will come.
    fn finished(&self) -> bool {
        let done = |g: &Group| g.particles.is_empty() && self.emitters.iter().zip(&g.emitters).all(|(e, m)| e.finished(m, g.age));
        self.groups.iter().all(done) && self.children.iter().all(|c| c.system.finished())
    }

    fn clear(&mut self) {
        self.groups.clear();
        self.children.iter_mut().for_each(|c| c.system.clear());
    }

    fn start_groups(&mut self) {
        let g = self.group([0.0; 3], None);
        self.groups.push(g);
        for c in &mut self.children {
            if c.when == When::Always {
                c.system.start_groups();
            }
        }
    }

    fn draw(&mut self, r: &mut Renderer, world: &World, i: usize, paint: &Paint, env: &Env) -> Result<()> {
        for c in &mut self.children {
            c.system.draw(r, world, i, paint, env)?;
        }
        if self.groups.iter().all(|g| g.particles.is_empty()) {
            return Ok(());
        }
        let in_world = self.flags & WORLD_SPACE != 0;
        let now = r.now.clone();
        let o = &world.objects[i];
        let mut model = if in_world { M4::IDENTITY } else { self.frame.then(&o.world) };
        let shifted = add(model.translation(), world.parallax_offset(o));
        model.0[12..15].copy_from_slice(&shifted);
        let deep = self.flags & PERSPECTIVE != 0 || o.props.flag("perspective", false);
        let view = if deep { &now.view.perspective } else { &now.view.flat };
        let mvp = model.then(view);
        let back = model.inverse();
        // Sprites face the screen whatever way the layer is turned.
        let face = [now.frame.right, now.frame.up, now.frame.forward].map(|v| normalize(back.dir(v)));
        // Files give twice the size that ends up on screen.
        let grow = 0.5 * paint.size * if in_world { length(o.world.dir([1.0, 0.0, 0.0])) } else { 1.0 };
        let shift = |at: V3| if in_world || at == [0.0; 3] { [0.0; 3] } else { self.frame.inverse().dir(at) };
        let color = |p: &Particle| { let c = mul(p.now.0, paint.tint); [c[0], c[1], c[2], p.now.1 * paint.alpha] };
        for look in &mut self.looks {
            let mut d = Draw::new(mvp);
            d.deep = deep;
            d.model = model;
            d.vars[0] = look.vars[0];
            d.vars[1] = look.vars[1];
            d.orient = Some(match look.axis {
                None => face,
                Some((axis, upright)) => {
                    let f = normalize(axis);
                    let up = if f[1].abs() > 0.99 { [0.0, 0.0, 1.0] } else { [0.0, 1.0, 0.0] };
                    if upright {
                        let side = normalize(cross(face[2], f));
                        [if length(side) > 0.5 { side } else { face[0] }, f, face[2]]
                    } else {
                        let side = normalize(cross(up, f));
                        [side, cross(f, side), f]
                    }
                }
            });
            let count;
            match look.shape {
                Shape::Sprite | Shape::Trail => {
                    let mut v = Vec::with_capacity(self.groups.iter().map(|g| g.particles.len()).sum());
                    for g in &self.groups {
                        let at = shift(g.at);
                        for p in &g.particles {
                            let frame = if self.random_frame {
                                ((fixed(p.seed, 3) * self.frames).floor() + 0.001) / self.frames
                            } else {
                                let f = p.age / p.life * self.frame_speed;
                                if self.once { f.min(0.9999) } else { f.rem_euclid(1.0) }
                            };
                            v.push(SpriteVertex { pos: add(p.pos, at), tex: [0.0, 0.0, p.rot[2], p.now.2 * grow], velocity_life: [p.vel[0], p.vel[1], p.vel[2], frame], rotation: [p.rot[0], p.rot[1]], color: color(p) });
                        }
                    }
                    count = v.len();
                    fill(&r.gpu, &mut look.buffer, &v)?;
                }
                Shape::Rope | Shape::RopeTrail => {
                    let mut v = Vec::new();
                    for g in &self.groups {
                        let at = shift(g.at);
                        if look.shape == Shape::Rope {
                            let line: Vec<_> = g.particles.iter().map(|p| (add(p.pos, at), p.now.2 * grow, color(p))).collect();
                            rope(&mut v, &line, look.subdivision, face[2]);
                        } else {
                            for p in &g.particles {
                                let line: Vec<_> = p.trail.iter().rev().chain([&p.pos]).map(|t| (add(*t, at), p.now.2 * grow, color(p))).collect();
                                // The oldest point slides towards the next, so the end does not jump.
                                rope(&mut v, &line, look.subdivision, face[2]);
                            }
                        }
                    }
                    count = v.len();
                    fill(&r.gpu, &mut look.buffer, &v)?;
                }
            }
            if count == 0 {
                continue;
            }
            let tex = textures(r, world, &look.stage, None, &[], true);
            r.to_screen();
            look.stage.pass.bind(&r.gpu, &now.frame, &d, &tex);
            r.changed = true;
            let (elements, stride, key) = if matches!(look.shape, Shape::Sprite | Shape::Trail) { (SPRITE, size_of::<SpriteVertex>(), "sprites") } else { (ROPE, size_of::<RopeVertex>(), "ropes") };
            let layout = look.stage.pass.program.layout(&r.gpu, key, elements, true)?;
            unsafe {
                let c = &r.gpu.ctx;
                c.IASetInputLayout(&layout);
                c.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
                let (b, s, o) = ([look.buffer.as_ref().map(|b| b.0.clone()), Some(r.zero.clone())], [stride as u32, 0], [0u32, 0]);
                c.IASetVertexBuffers(0, 2, Some(b.as_ptr()), Some(s.as_ptr()), Some(o.as_ptr()));
                c.DrawInstanced(4, count as u32, 0, 0);
            }
        }
        Ok(())
    }
}

fn fill<T: Copy>(gpu: &Rc<Gpu>, buffer: &mut Option<(ID3D11Buffer, usize)>, data: &[T]) -> Result<()> {
    if data.is_empty() {
        return Ok(());
    }
    let need = size_of_val(data);
    if buffer.as_ref().is_none_or(|b| b.1 < need) {
        let size = need.next_power_of_two().max(4096);
        *buffer = Some((gpu.dynamic_buffer(size, D3D11_BIND_VERTEX_BUFFER)?, size));
    }
    gpu.write(&buffer.as_ref().unwrap().0, data);
    Ok(())
}

/// Turns a line of points (oldest first) into smooth strip pieces.
/// The shader offsets corners by `2 * u * right - 1`, so positions are shifted to end up centred.
fn rope(out: &mut Vec<RopeVertex>, line: &[(V3, f32, [f32; 4])], subdivision: usize, eye: V3) {
    let n = line.len();
    if n < 2 {
        return;
    }
    let pieces = subdivision + 1;
    let total = ((n - 1) * pieces) as f32;
    // Every cross-section: position, sideways vector (half width), direction, colour.
    let mut cuts: Vec<(V3, V3, V3, [f32; 4], f32)> = Vec::with_capacity((n - 1) * pieces + 1);
    for i in 0..n - 1 {
        let (a, b) = (line[i], line[i + 1]);
        let before = if i > 0 { line[i - 1].0 } else { a.0 };
        let after = if i + 2 < n { line[i + 2].0 } else { b.0 };
        let (c0, c1) = (add(a.0, scale(sub(b.0, before), 0.15)), sub(b.0, scale(sub(after, a.0), 0.15)));
        let (da, db) = (sub(b.0, before), sub(after, a.0));
        for s in 0..pieces + (i + 2 == n) as usize {
            let t = s as f32 / pieces as f32;
            let t = t * t * (3.0 - 2.0 * t);
            let u = 1.0 - t;
            let pos: V3 = std::array::from_fn(|k| u * u * u * a.0[k] + 3.0 * u * u * t * c0[k] + 3.0 * u * t * t * c1[k] + t * t * t * b.0[k]);
            let dir = add(scale(da, u), scale(db, t));
            let side = scale(normalize(cross(eye, dir)), lerp(a.1, b.1, t));
            cuts.push((pos, side, dir, std::array::from_fn(|k| lerp(a.2[k], b.2[k], t)), lerp(a.1, b.1, t)));
        }
    }
    for (i, w) in cuts.windows(2).enumerate() {
        let (a, b) = (&w[0], &w[1]);
        let start = add(sub(a.0, a.1), [1.0; 3]);
        let end = add(sub(b.0, b.1), [1.0; 3]);
        let along = sub(end, start);
        // The shader derives its sideways vectors from these bend points.
        let bend_start = sub(add(start, along), a.2);
        let bend_end = add(sub(end, along), b.2);
        let v4 = |v: V3, w: f32| [v[0], v[1], v[2], w];
        out.push(RopeVertex { start: v4(start, a.4), end: v4(end, total + 1.0), bend_start: v4(bend_start, i as f32), bend_end: v4(bend_end, b.4), color_end: b.3, color: a.3 });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn system(j: &str) -> System {
        let j = json::parse(j.as_bytes()).unwrap();
        let list = |k: &str| j[k].as_array().cloned().unwrap_or_default();
        let mut s = System {
            max: num(&j, "maxcount", 100.0) as usize,
            start: 0.0,
            flags: 0,
            random_frame: false,
            once: false,
            frame_speed: 1.0,
            frames: 1.0,
            emitters: list("emitter").iter().filter_map(System::emitter).collect(),
            init: list("initializer").iter().filter_map(System::initializer).collect(),
            operators: list("operator").iter().filter_map(System::operator).map(|force| Operator { force, blend: None }).collect(),
            looks: Vec::new(),
            points: Default::default(),
            children: Vec::new(),
            frame: M4::IDENTITY,
            groups: Vec::new(),
            counter: 0,
            last_points: None,
        };
        s.start_groups();
        s
    }

    fn run(s: &mut System, secs: f32) {
        run_as(s, secs, None);
    }

    fn run_as(s: &mut System, secs: f32, instance: Option<&Props>) {
        let spectrum = Spectrum::default();
        let mut rng = Rng::new(7);
        let steps = (secs * 60.0) as usize;
        for i in 0..steps {
            let env = Env { dt: 1.0 / 60.0, time: i as f32 / 60.0, spectrum: &spectrum, pointer: [0.0; 3], model: M4::IDENTITY, model_inverse: M4::IDENTITY, size: 1.0, speed: 1.0, life: 1.0, rate: 1.0, count: 1.0, instance, bounds: [1920.0, 1080.0], emit: true, extra: 0 };
            s.advance(&env, &mut rng, None);
        }
    }

    /// Values are what the original shows for the same input.
    #[test]
    fn a_layer_colour_moves_all_picked_colours() {
        let shown = |picked: &[&str], given: Option<V3>| {
            let init: Vec<String> = picked.iter().map(|c| format!(r#"{{"name":"colorrandom","min":"{c}","max":"{c}"}}"#)).collect();
            let mut s = system(&format!(r#"{{"maxcount":1,"emitter":[{{"name":"sphererandom","distancemax":0,"rate":60}}],"initializer":[{}]}}"#, init.join(",")));
            let mut n = Props::default();
            if let Some(c) = given {
                n.set("colorn", Val::Vec([c[0], c[1], c[2], 0.0], 3));
            }
            run_as(&mut s, 0.2, Some(&n));
            let tint = given_color(&n).unwrap_or([1.0; 3]);
            mul(s.groups[0].particles[0].color, tint).map(|c| (c * 255.0) as i32)
        };
        let close = |a: [i32; 3], b: [i32; 3]| assert!((0..3).all(|i| (a[i] - b[i]).abs() <= 1), "{a:?} should be {b:?}");
        let (warm, cool) = ("255 128 0", "128 255 255");
        close(shown(&[warm, cool], None), [128, 128, 0]);
        close(shown(&[warm, cool], Some([1.0, 0.5, 0.25])), [0, 10, 16]);
        close(shown(&[warm], Some([1.0, 0.5, 0.25])), [255, 64, 16]);
        close(shown(&["0 0 255", cool], Some([1.0; 3])), [255, 255, 127]);
        close(shown(&[warm, "64 64 64"], Some([1.0; 3])), [255, 128, 0]);
    }

    const DROP: &str = r#"{"maxcount":50,"emitter":[{"name":"sphererandom","distancemax":0,"rate":10}],"initializer":[{"name":"lifetimerandom","min":2,"max":2},{"name":"velocityrandom","min":"100 0 0","max":"100 0 0"}],"operator":[{"name":"movement","gravity":"0 -10 0"},{"name":"alphafade","fadeintime":0.1,"fadeouttime":0.9}]}"#;

    #[test]
    fn emits_moves_and_dies() {
        let mut s = system(DROP);
        run(&mut s, 5.0);
        let ps = &s.groups[0].particles;
        assert!((19..=21).contains(&ps.len()), "{}", ps.len());
        let old = &ps[0];
        assert!((old.pos[0] - old.age * 100.0).abs() < 4.0 && old.vel[1] < -15.0, "{:?} {}", old.pos, old.age);
        assert!(ps.windows(2).all(|w| w[0].age >= w[1].age), "oldest first, ropes rely on it");
        assert!(ps.last().unwrap().now.1 < 1.0);
    }

    #[test]
    fn respects_the_limit_and_children_follow() {
        let mut s = system(&DROP.replace("\"maxcount\":50", "\"maxcount\":5"));
        let child = system(r#"{"maxcount":1,"emitter":[{"name":"sphererandom","distancemax":0,"rate":100}],"initializer":[{"name":"lifetimerandom","min":0.2,"max":0.2}]}"#);
        s.children.push(Child { system: System { groups: Vec::new(), ..child }, when: When::Follow, probability: 1.0, max: 50, first_point: 0 });
        run(&mut s, 1.9);
        assert_eq!(s.groups[0].particles.len(), 5);
        let kids = &s.children[0].system.groups;
        assert_eq!(kids.len(), 5);
        for g in kids {
            let p = s.groups[0].particles.iter().find(|p| Some(p.id) == g.follow).unwrap();
            assert_eq!(g.at, p.pos);
        }
    }

    #[test]
    fn ropes_stay_centred() {
        let line = [([0.0, 0.0, 0.0], 4.0, [1.0; 4]), ([10.0, 0.0, 0.0], 4.0, [1.0; 4]), ([20.0, 0.0, 0.0], 4.0, [1.0; 4])];
        let mut v = Vec::new();
        rope(&mut v, &line, 1, [0.0, 0.0, -1.0]);
        assert_eq!(v.len(), 4);
        // Same arithmetic as the shader: start + right * u * 2 - 1.
        for r in &v {
            let start = [r.start[0], r.start[1], r.start[2]];
            let end = [r.end[0], r.end[1], r.end[2]];
            let delta = sub(end, start);
            let bend = sub(start, [r.bend_start[0], r.bend_start[1], r.bend_start[2]]);
            let right = scale(normalize(cross([0.0, 0.0, -1.0], add(delta, bend))), r.start[3]);
            let edge = |u: f32| add(add(start, scale(right, u * 2.0)), [-1.0; 3]);
            let mid = scale(add(edge(0.0), edge(1.0)), 0.5);
            assert!(mid[1].abs() < 1e-4 && (edge(0.0)[1] - edge(1.0)[1]).abs() - 8.0 < 1e-4, "{mid:?}");
        }
        assert_eq!(hsv(0.0, 1.0, 1.0), [1.0, 0.0, 0.0]);
        assert_eq!(hsv(1.0 / 3.0, 1.0, 1.0), [0.0, 1.0, 0.0]);
    }
}
