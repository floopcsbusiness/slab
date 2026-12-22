//! Draws a `World`: layers and their effect chains into one frame target, then bloom.
use crate::gfx::{Blend, Gpu, Sampling, Target, Texture};
use crate::image::ImageLayer;
use crate::lighting::Lights;
use crate::math::{M4, V3};
use crate::pass::{Bound, Draw, Frame, Pass, Spectrum};
use crate::shader::{Cache, Combos, Element, Library, SLOTS};
use crate::world::{EffectPass, Kind, World};
use formats::json::Value;
use formats::source::Source;
use formats::tex::Format;
use formats::Result;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;

/// Far enough for layers that sit deep in a flat scene.
const DEPTH: f32 = 20000.0;

/// Where a texture slot gets its picture from.
#[derive(Clone)]
pub enum Input {
    File(Rc<Texture>),
    /// The layer as the previous pass left it.
    Previous,
    /// A buffer private to the effect.
    Buffer(usize),
    /// Everything drawn below this layer so far.
    Below,
    BelowMipped,
    /// The finished picture of another layer, by id.
    Layer(i64),
    /// A picture the user picked, or the current song's cover.
    User(String, Option<Rc<Texture>>),
}

/// A pass plus the sources of its textures.
pub struct Stage {
    pub pass: Pass,
    pub slots: [Option<Input>; SLOTS],
    /// Revision of the overrides last copied into the pass.
    pub rev: u32,
}

pub struct Quad {
    pub buffer: ID3D11Buffer,
}

pub const QUAD: &[Element] = &[("a_Position", DXGI_FORMAT_R32G32B32_FLOAT, 0), ("a_TexCoord", DXGI_FORMAT_R32G32_FLOAT, 12)];

/// Four corners as a strip: position, then texture coordinate with v pointing down.
pub fn corners(w: f32, h: f32, off: [f32; 2], uv: [f32; 2]) -> [[f32; 5]; 4] {
    let (x0, x1, y0, y1) = (off[0] - w * 0.5, off[0] + w * 0.5, off[1] - h * 0.5, off[1] + h * 0.5);
    [[x0, y0, 0.0, 0.0, uv[1]], [x1, y0, 0.0, uv[0], uv[1]], [x0, y1, 0.0, 0.0, 0.0], [x1, y1, 0.0, uv[0], 0.0]]
}

pub struct Screen {
    pub main: Target,
    pub depth: Option<ID3D11DepthStencilView>,
    copy: Option<Target>,
    mipped: Option<Target>,
    /// Bumped whenever `main` was drawn to, so passes reading it know it changed.
    pub version: u64,
}

enum Layer {
    Unbuilt,
    Nothing,
    Image(Box<ImageLayer>),
    Particles(Box<crate::particles::Particles>),
    Model(Box<crate::model::Model>),
}

/// Pictures supplied by the outside world while a scene runs.
#[derive(Default)]
pub struct Media {
    pub cover: Option<Rc<Texture>>,
    pub previous_cover: Option<Rc<Texture>>,
}

pub struct Renderer {
    pub gpu: Rc<Gpu>,
    pub files: Rc<Source>,
    pub lib: Library,
    pub cache: Cache,
    pub hdr: bool,
    pub media: Media,
    pub screen: Screen,
    pub ndc: Quad,
    pub zero: ID3D11Buffer,
    /// Layers whose finished picture other layers use.
    pub wanted: HashSet<i64>,
    /// Problems worth telling the user about, without repeats.
    pub problems: Vec<String>,
    /// Set when anything on screen changed during the last frame.
    pub changed: bool,
    pub frame_no: u64,
    pub now: Rc<Now>,
    /// The sprite sheet frame to use instead of the one the clock is at.
    pub frame_of_sheet: Option<usize>,
    versions: u64,
    layers: Vec<Layer>,
    /// Which layer each of `layers` was built for; places are reused.
    built_for: Vec<u32>,
    textures: HashMap<String, Option<Rc<Texture>>>,
    picked: HashMap<String, Option<Rc<Texture>>>,
    bloom: Option<Bloom>,
    drawn: Vec<usize>,
    films: Vec<Film>,
}

/// A video and the layers that show it.
struct Film {
    texture: Rc<Texture>,
    layers: Vec<usize>,
    /// Scripted starts and jumps that were already carried out, and how often it had ended by then.
    done: (u32, u32, u32),
}

/// Everything passes need to know about the frame being drawn.
pub struct Now {
    pub frame: Frame,
    pub view: View,
}

/// The matrices a layer is drawn with.
#[derive(Clone, Copy)]
pub struct View {
    /// From the camera with depth to a flat scene.
    distance: f32,
    pub flat: M4,
    pub perspective: M4,
}

impl Renderer {
    pub fn new(gpu: Rc<Gpu>, files: Rc<Source>, cache: Option<PathBuf>, w: u32, h: u32, hdr: bool, depth: bool) -> Result<Self> {
        let q = corners(2.0, 2.0, [0.0; 2], [1.0; 2]);
        Ok(Self {
            screen: Screen::new(&gpu, w, h, hdr, depth)?,
            ndc: Quad { buffer: gpu.static_buffer(&q, D3D11_BIND_VERTEX_BUFFER)? },
            zero: gpu.static_buffer(&[0f32; 16], D3D11_BIND_VERTEX_BUFFER)?,
            files,
            lib: Library::default(),
            cache: Cache { dir: cache },
            hdr,
            media: Media::default(),
            wanted: HashSet::new(),
            problems: Vec::new(),
            changed: true,
            frame_no: 0,
            now: Rc::new(Now { frame: Frame::default(), view: View { distance: 0.0, flat: M4::IDENTITY, perspective: M4::IDENTITY } }),
            frame_of_sheet: None,
            versions: 0,
            layers: Vec::new(),
            built_for: Vec::new(),
            textures: HashMap::new(),
            picked: HashMap::new(),
            bloom: None,
            drawn: Vec::new(),
            films: Vec::new(),
            gpu,
        })
    }

    pub fn resize(&mut self, w: u32, h: u32) -> Result<()> {
        if (self.screen.main.w, self.screen.main.h) != (w, h) {
            self.screen = Screen::new(&self.gpu, w, h, self.hdr, self.screen.depth.is_some())?;
            self.bloom = None;
            self.gpu.clear_pool();
        }
        Ok(())
    }

    pub fn format(&self) -> DXGI_FORMAT {
        self.screen.main.format
    }

    pub fn problem(&mut self, text: String) {
        if !self.problems.contains(&text) {
            self.problems.push(text);
        }
    }

    /// Loads a texture by the name scene files use.
    pub fn texture(&mut self, name: &str) -> Option<Rc<Texture>> {
        if let Some(t) = self.textures.get(name) {
            return t.clone();
        }
        let path = format!("materials/{name}.tex");
        let t = match self.files.read(&path) {
            Some(b) => self.gpu.load_tex(&b).map(Rc::new).map_err(|e| self.problem(format!("{path}: {e}"))).ok(),
            None => self.plain_texture(name).or_else(|| {
                self.problem(format!("missing texture {path}"));
                None
            }),
        };
        self.textures.insert(name.into(), t.clone());
        t
    }

    /// A few textures of the original exist only as the picture they are made from.
    fn plain_texture(&self, name: &str) -> Option<Rc<Texture>> {
        let b = ["png", "jpg"].iter().find_map(|e| self.files.read(&format!("materials/{name}.{e}")))?;
        let mut t = self.gpu.load_image(&b).ok()?;
        t.sampling.clamp = self.files.json(&format!("materials/{name}.tex-json")).is_ok_and(|j| formats::json::boolean(&j["clampuvs"]) == Some(true));
        Some(Rc::new(t))
    }

    /// A picture chosen by the user: a path inside the wallpaper or anywhere on disk.
    fn picked(&mut self, path: &str) -> Option<Rc<Texture>> {
        if let Some(t) = self.picked.get(path) {
            return t.clone();
        }
        let film = Path::new(path).extension().is_some_and(|e| ["mp4", "webm", "m4v", "mov", "wmv", "avi"].iter().any(|v| e.eq_ignore_ascii_case(v)));
        let t = if film {
            self.gpu.load_film(Path::new(path)).map_err(|e| self.problem(format!("{path}: {e}"))).ok()
        } else {
            let bytes = self.files.read(path).or_else(|| std::fs::read(path).ok());
            bytes.and_then(|b| if b.starts_with(b"TEXV") { self.gpu.load_tex(&b).ok() } else { self.gpu.load_image(&b).ok() })
        };
        let t = t.map(Rc::new);
        self.picked.insert(path.into(), t.clone());
        t
    }

    pub fn input(&mut self, name: &str, buffers: &HashMap<String, usize>) -> Option<Input> {
        if let Some(&b) = buffers.get(name) {
            return Some(Input::Buffer(b));
        }
        if let Some(rest) = name.strip_prefix("_rt_imageLayerComposite_") {
            let id = rest.split('_').next()?.parse().ok()?;
            self.wanted.insert(id);
            return Some(Input::Layer(id));
        }
        match name {
            "_rt_FullFrameBuffer" => Some(Input::Below),
            "_rt_MipMappedFrameBuffer" => Some(Input::BelowMipped),
            // Internal buffers we have no equivalent for; the shader then reads zeros.
            n if n.starts_with("_rt_") || n.starts_with("_alias_") => None,
            n => self.texture(n).map(Input::File),
        }
    }

    /// Builds one pass from a material, with optional overrides from the scene.
    pub fn stage(&mut self, material: &Value, over: Option<&EffectPass>, bind: &[(usize, Input)], first: Option<Input>, engine: &Combos, buffers: &HashMap<String, usize>) -> Result<Stage> {
        let shader = material["shader"].as_str().ok_or("material has no shader")?;
        let source = self.lib.source(&self.files, shader)?;
        let (own, constants) = EffectPass::parse(material);
        let pick = |a: &[Option<String>], b: Option<&Vec<Option<String>>>, s: usize| b.and_then(|v| v.get(s).cloned().flatten()).or_else(|| a.get(s).cloned().flatten()).filter(|n| !n.is_empty());
        let mut slots: [Option<Input>; SLOTS] = Default::default();
        for (s, slot) in slots.iter_mut().enumerate() {
            if let Some((_, i)) = bind.iter().find(|(b, _)| *b == s) {
                *slot = Some(i.clone());
                continue;
            }
            let named = pick(&own.textures, over.map(|o| &o.textures), s);
            *slot = named.and_then(|n| self.input(&n, buffers));
            if let Some(user) = pick(&own.user_textures, over.map(|o| &o.user_textures), s) {
                let fallback = match slot.take() {
                    Some(Input::File(t)) => Some(t),
                    _ => None,
                };
                *slot = Some(Input::User(user, fallback));
            }
            if slot.is_none() && s == 0 {
                *slot = first.clone();
            }
        }
        let mut combos = own.combos;
        combos.extend(over.into_iter().flat_map(|o| o.combos.iter().map(|(k, v)| (k.clone(), *v))));
        let format = |s: usize| {
            slots[s].as_ref().map(|i| match i {
                Input::File(t) | Input::User(_, Some(t)) => (t.format, t.channels),
                _ => (Format::Rgba8, 0),
            })
        };
        let combos = source.combos(&combos, &format, engine);
        let program = self.lib.program(&self.gpu, &self.cache, &source, combos)?;
        let used = |s: usize| program.pixel.textures.contains(&s) || program.vertex.textures.contains(&s);
        for (s, slot) in slots.iter_mut().enumerate() {
            if !used(s) {
                *slot = None;
            } else if slot.is_none()
                && let Some(d) = source.textures.get(&s).and_then(|t| t.default.clone())
            {
                *slot = self.input(&d, buffers);
            }
        }
        let mut values: HashMap<String, Vec<f32>> = constants.iter().filter_map(|(k, v)| Some((k.to_string(), v.value.as_ref()?.floats()))).collect();
        if let Some(o) = over {
            values.extend(o.constants.iter().map(|(k, v)| (k.to_string(), v.floats())));
        }
        let mut pass = Pass::new(&self.gpu, program, &source, &values)?;
        pass.blend = blend(material["blending"].as_str());
        pass.cull = material["cullmode"].as_str().is_some_and(|c| c != "nocull");
        let on = |k: &str| material[k].as_str() == Some("enabled");
        pass.depth = (on("depthtest"), on("depthwrite"));
        Ok(Stage { pass, slots, rev: over.map_or(0, |o| o.constants.rev) })
    }

    /// Resolves an input to something that can be bound right now.
    pub fn bound(&mut self, world: &World, input: &Input, previous: Option<&Bound>, buffers: &[Option<Bound>], into_screen: bool) -> Option<Bound> {
        let time = world.time as f32;
        match input {
            Input::File(t) => Some(match self.frame_of_sheet {
                Some(f) => Bound::texture_frame(t, Some(f)),
                None => Bound::texture(t, time),
            }),
            Input::Previous => previous.cloned(),
            Input::Buffer(i) => buffers.get(*i).cloned().flatten(),
            Input::Below if into_screen => self.screen.copy(&self.gpu).ok(),
            Input::Below => {
                let m = &self.screen.main;
                Some(Bound::target(m, [m.w as f32, m.h as f32], self.screen.version))
            }
            Input::BelowMipped => self.screen.mipped(&self.gpu).ok(),
            Input::Layer(id) => {
                let i = world.objects.iter().position(|o| o.id == *id && o.alive)?;
                self.finish(world, i);
                match &self.layers[i] {
                    Layer::Image(l) => l.result(),
                    _ => None,
                }
            }
            Input::User(name, fallback) => {
                let t = match name.as_str() {
                    "$mediaThumbnail" => self.media.cover.clone(),
                    "$mediaPreviousThumbnail" => self.media.previous_cover.clone(),
                    _ => {
                        let path = world.user.get(name).map(|v| v.text()).filter(|p| !p.trim().is_empty());
                        path.and_then(|p| self.picked(&p))
                    }
                };
                let t = t.or_else(|| fallback.clone())?;
                let mut b = Bound::texture(&t, time);
                // Covers and picked files change without the slot changing.
                b.version ^= (Rc::as_ptr(&t) as u64) << 8;
                Some(b)
            }
        }
    }

    /// Makes sure a layer's finished picture exists for this frame.
    fn finish(&mut self, world: &World, i: usize) {
        self.build(world, i);
        if let Layer::Image(mut l) = std::mem::replace(&mut self.layers[i], Layer::Nothing) {
            l.finish(self, world, i);
            self.layers[i] = Layer::Image(l);
        }
    }

    fn build(&mut self, world: &World, i: usize) {
        while self.layers.len() < world.objects.len() {
            self.layers.push(Layer::Unbuilt);
            self.built_for.push(0);
        }
        let generation = world.objects[i].generation;
        if self.built_for[i] != generation {
            (self.built_for[i], self.layers[i]) = (generation, Layer::Unbuilt);
        }
        if !matches!(self.layers[i], Layer::Unbuilt) {
            return;
        }
        // Keeps a layer that refers to itself from building forever.
        self.layers[i] = Layer::Nothing;
        let o = &world.objects[i];
        let built = match o.kind {
            Kind::Image | Kind::Text | Kind::Shape => ImageLayer::build(self, world, i).map(|l| Layer::Image(Box::new(l))),
            Kind::Particle => crate::particles::Particles::build(self, world, i).map(|l| Layer::Particles(Box::new(l))),
            Kind::Model => crate::model::Model::build(self, world, i).map(|l| Layer::Model(Box::new(l))),
            _ => Ok(Layer::Nothing),
        };
        if o.kind == Kind::Image
            && let Some(t) = world.picture_name(i).and_then(|n| self.textures.get(&n).cloned().flatten()).filter(|t| t.video.is_some())
        {
            match self.films.iter_mut().find(|f| Rc::ptr_eq(&f.texture, &t)) {
                Some(f) => f.layers.push(i),
                None => self.films.push(Film { texture: t, layers: vec![i], done: (o.play.plays, o.play.jumps, 0) }),
            }
        }
        match built {
            Ok(l) => self.layers[i] = l,
            Err(e) => self.problem(format!("{}: {e}", if o.name.is_empty() { "layer" } else { &o.name })),
        }
    }

    pub fn view(&self, world: &World) -> View {
        let size = world.view_size();
        let m = world.focus();
        let shake = world.shake();
        let at = [m[0] + shake[0], m[1] + shake[1]];
        let aspect = world.screen[0] / world.screen[1];
        match world.ortho {
            Some(_) => {
                let centre = M4::translate([-at[0], -at[1], 0.0]);
                let fov = world.general.num("perspectiveoverridefov", 50.0).clamp(1.0, 170.0).to_radians();
                let distance = size[1] * 0.5 / (fov * 0.5).tan();
                View {
                    distance,
                    flat: centre.then(&M4::ortho(size[0], size[1], -DEPTH, DEPTH)),
                    perspective: M4::translate([-at[0], -at[1], -distance]).then(&M4::perspective(fov, aspect, distance * 0.01, distance + DEPTH)),
                }
            }
            None => {
                let g = &world.general;
                let (near, far) = (g.num("nearz", 0.01).max(1e-4), g.num("farz", 10000.0));
                let fov = world.fov().clamp(1.0, 170.0).to_radians();
                let [eye, center, up] = world.lookout();
                let p = M4::look_at(eye, center, up).then(&M4::perspective(fov, aspect, near, far.max(near + 1.0)));
                View { distance: 0.0, flat: p, perspective: p }
            }
        }
    }

    /// Runs the videos on visible layers the way scripts ask for, and tells scripts how far they are.
    fn roll(&mut self, world: &World) {
        for t in self.picked.values().flatten() {
            if let Some(v) = &t.video {
                v.play(world.pace > 0.0);
                self.changed |= v.update(&self.gpu).unwrap_or(false);
            }
        }
        for f in &mut self.films {
            let Some(v) = &f.texture.video else { continue };
            let shown = f.layers.iter().filter_map(|i| world.objects.get(*i)).filter(|o| o.alive);
            let Some(o) = shown.max_by_key(|o| o.shown) else {
                v.play(false);
                continue;
            };
            let p = &o.play;
            v.set_looping(p.looping);
            v.set_rate((p.rate * world.pace) as f64);
            if f.done.1 != p.jumps {
                v.seek(p.time.get());
            } else {
                p.time.set(v.time());
            }
            if f.done.0 != p.plays && p.playing {
                v.replay();
            }
            v.play(o.shown && p.playing && p.rate * world.pace > 0.0);
            p.length.set(v.length());
            if v.ends() != f.done.2 {
                p.ends.set(p.ends.get() + 1);
                p.active.set(p.looping);
            }
            f.done = (p.plays, p.jumps, v.ends());
            match v.update(&self.gpu) {
                Ok(new) => self.changed |= new,
                Err(e) => {
                    let e = format!("{}: {e}", o.name);
                    if !self.problems.contains(&e) {
                        self.problems.push(e);
                    }
                }
            }
        }
    }

    /// Whether anything runs on real time instead of the time steps it is given.
    pub fn films(&self) -> bool {
        !self.films.is_empty() || self.picked_films().next().is_some()
    }

    fn picked_films(&self) -> impl Iterator<Item = &crate::video::Video> {
        self.picked.values().flatten().filter_map(|t| t.video.as_ref())
    }

    /// Stops videos until the next frame is drawn.
    pub fn hold(&self) {
        self.films.iter().filter_map(|f| f.texture.video.as_ref()).chain(self.picked_films()).for_each(|v| v.play(false));
    }

    /// Whether the last frame used the levels of what the computer plays.
    pub fn hears(&self) -> bool {
        self.now.frame.spectrum.used.get()
    }

    /// Draws the whole scene into `screen.main`.
    pub fn draw(&mut self, world: &World, spectrum: Spectrum) -> Result<()> {
        self.frame_no += 1;
        self.gpu.tick();
        self.changed = false;
        self.roll(world);
        let view = self.view(world);
        self.now = Rc::new(Now { frame: self.frame(world, &view, spectrum), view });
        let now = self.now.clone();
        let g = &world.general;
        let clear = g.v3("clearcolor", [0.0; 3]);
        unsafe {
            let m = &self.screen.main;
            self.gpu.unbind_textures();
            self.gpu.ctx.ClearRenderTargetView(&m.rtv, &[clear[0], clear[1], clear[2], 1.0]);
            if let Some(d) = &self.screen.depth {
                self.gpu.ctx.ClearDepthStencilView(d, D3D11_CLEAR_DEPTH.0 as u32, 1.0, 0);
            }
            self.gpu.ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
        }
        self.screen.version += 1;
        for (l, _) in self.layers.iter_mut().zip(&world.objects).filter(|(_, o)| !o.alive) {
            *l = Layer::Unbuilt;
        }
        let mut drawn = Vec::with_capacity(world.order.len());
        for &i in &world.order {
            let o = &world.objects[i];
            if !o.shown || !matches!(o.kind, Kind::Image | Kind::Text | Kind::Shape | Kind::Particle | Kind::Model) {
                continue;
            }
            self.build(world, i);
            drawn.push(i);
            let mut layer = std::mem::replace(&mut self.layers[i], Layer::Nothing);
            match &mut layer {
                Layer::Image(l) => l.draw(self, world, i),
                Layer::Particles(l) => l.draw(self, world, i),
                Layer::Model(l) => l.draw(self, world, i),
                _ => {}
            }
            self.layers[i] = layer;
        }
        self.changed |= drawn != self.drawn;
        self.drawn = drawn;
        if g.flag("bloom", false) {
            self.bloom(world, &now.frame)?;
        }
        Ok(())
    }

    fn frame(&self, world: &World, view: &View, spectrum: Spectrum) -> Frame {
        let input = &world.input;
        let [w, h] = [self.screen.main.w as f32, self.screen.main.h as f32];
        let m = world.focus();
        let [eye, center, up] = world.lookout();
        let (eyes, forward) = match world.ortho {
            Some(_) => ([1000.0, view.distance].map(|z| [m[0], m[1], z]), [0.0, 0.0, -1.0]),
            None => ([eye; 2], crate::math::normalize(crate::math::sub(center, eye))),
        };
        let right = crate::math::normalize(crate::math::cross(forward, up));
        let (right, up): (V3, V3) = if world.ortho.is_some() { ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]) } else { (right, crate::math::cross(right, forward)) };
        Frame {
            time: world.time as f32,
            dt: world.dt,
            daytime: world.daytime(),
            pointer: input.pointer,
            pointer_last: world.input_last.pointer,
            pointer_state: [0.0, 0.0, input.down as u8 as f32, 0.0],
            parallax: world.parallax,
            screen: [w, h, w / h],
            cameras: [(view.flat, eyes[0]), (view.perspective, eyes[1])],
            right,
            up,
            forward,
            ambient: world.general.v3("ambientcolor", [0.3; 3]),
            skylight: world.general.v3("skylightcolor", [0.3; 3]),
            spectrum,
            lights: Lights::new(&world.lights()),
        }
    }

    /// A number no picture has used before.
    pub fn fresh_version(&mut self) -> u64 {
        self.versions += 1;
        self.versions
    }

    /// Binds the frame as the place to draw to.
    pub fn to_screen(&mut self) {
        self.gpu.bind_target(&self.screen.main, self.screen.depth.as_ref());
        self.gpu.keep_alpha.set(true);
        self.screen.version += 1;
    }

    pub fn draw_quad(&self, stage: &Stage, buffer: &ID3D11Buffer, first: u32) -> Result<()> {
        let layout = stage.pass.program.layout(&self.gpu, "quad", QUAD, false)?;
        unsafe {
            let c = &self.gpu.ctx;
            c.IASetInputLayout(&layout);
            c.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            let (b, s, o) = ([Some(buffer.clone()), Some(self.zero.clone())], [20u32, 0], [0u32, 0]);
            c.IASetVertexBuffers(0, 2, Some(b.as_ptr()), Some(s.as_ptr()), Some(o.as_ptr()));
            c.Draw(4, first);
        }
        Ok(())
    }

    /// Full-screen pass from a material in the shared assets.
    fn post(&mut self, name: &str, engine: &Combos) -> Result<Stage> {
        let m = self.files.json(&format!("materials/util/{name}.json"))?;
        self.stage(&m["passes"][0], None, &[], None, engine, &HashMap::new())
    }

    fn bloom(&mut self, world: &World, frame: &Frame) -> Result<()> {
        let mut b = match self.bloom.take() {
            Some(b) => b,
            None => Bloom::new(self)?,
        };
        let r = b.run(self, world, frame);
        self.bloom = Some(b);
        r
    }

    /// The current frame as RGBA bytes.
    pub fn read_frame(&self) -> Result<Vec<u8>> {
        let px = self.gpu.read(&self.screen.main)?;
        Ok(if self.hdr { px.as_chunks::<2>().0.iter().map(|&b| (half(u16::from_le_bytes(b)) * 255.0 + 0.5).clamp(0.0, 255.0) as u8).collect() } else { px })
    }

    /// Frees textures nothing on screen uses any more.
    pub fn trim(&mut self) {
        self.textures.retain(|_, t| t.as_ref().is_none_or(|t| Rc::strong_count(t) > 1));
        self.gpu.clear_pool();
    }
}

fn half(h: u16) -> f32 {
    let (e, m) = (h >> 10 & 31, (h & 1023) as f32);
    let v = if e == 0 { m * 2f32.powi(-24) } else { (1.0 + m / 1024.0) * 2f32.powi(e as i32 - 15) };
    if h >> 15 == 1 { -v } else { v }
}

pub fn blend(name: Option<&str>) -> Blend {
    match name {
        Some("translucent") => Blend::Translucent,
        Some("additive" | "modulatedadditive") => Blend::Additive,
        Some("multiply") => Blend::Multiply,
        Some("screen") => Blend::Screen,
        _ => Blend::Normal,
    }
}

impl Screen {
    fn new(gpu: &Gpu, w: u32, h: u32, hdr: bool, depth: bool) -> Result<Self> {
        let format = if hdr { DXGI_FORMAT_R16G16B16A16_FLOAT } else { DXGI_FORMAT_R8G8B8A8_UNORM };
        let depth = if depth { Some(gpu.depth_target(w, h)?) } else { None };
        Ok(Self { main: gpu.target(w, h, format, false)?, depth, copy: None, mipped: None, version: 1 })
    }

    fn copy(&mut self, gpu: &Gpu) -> Result<Bound> {
        let m = &self.main;
        if self.copy.is_none() {
            self.copy = Some(gpu.target(m.w, m.h, m.format, false)?);
        }
        let c = self.copy.as_ref().unwrap();
        // shortcut: copies the whole frame, limit it to the layer's rectangle if blend modes show up in profiles.
        unsafe { gpu.ctx.CopyResource(&c.tex, &m.tex) };
        Ok(Bound::target(c, [m.w as f32, m.h as f32], self.version))
    }

    fn mipped(&mut self, gpu: &Gpu) -> Result<Bound> {
        let m = &self.main;
        if self.mipped.is_none() {
            self.mipped = Some(gpu.target(m.w, m.h, m.format, true)?);
        }
        let c = self.mipped.as_ref().unwrap();
        unsafe {
            gpu.ctx.CopySubresourceRegion(&c.tex, 0, 0, 0, 0, &m.tex, 0, None);
            gpu.ctx.GenerateMips(&c.srv);
        }
        Ok(Bound::target(c, [m.w as f32, m.h as f32], self.version))
    }
}

/// Glow around bright parts, in the two variants scenes choose from.
struct Bloom {
    targets: Vec<Target>,
    first: Stage,
    down: Stage,
    up: Stage,
    combine: Stage,
    out: Target,
}

impl Bloom {
    fn new(r: &mut Renderer) -> Result<Self> {
        let (w, h, f) = (r.screen.main.w, r.screen.main.h, r.format());
        let gpu = r.gpu.clone();
        let t = |d: u32| gpu.target((w / d).max(1), (h / d).max(1), f, false);
        let out = t(1)?;
        if !r.hdr {
            let none = Combos::new();
            return Ok(Self {
                targets: vec![t(4)?, t(8)?, t(8)?],
                first: r.post("downsample_quarter_bloom", &none)?,
                down: r.post("downsample_eighth_blur_v", &none)?,
                up: r.post("blur_h_bloom", &none)?,
                combine: r.post("combine_ldr", &none)?,
                out,
            });
        }
        Ok(Self {
            targets: (1..=8).map(|i| t(1 << i)).collect::<Result<_>>()?,
            first: r.post("hdr_downsample_bloom", &Combos::new())?,
            down: r.post("hdr_downsample", &Combos::new())?,
            up: r.post("hdr_upsample_cubic", &Combos::new())?,
            combine: r.post("combine_hdr_upsample_linear", &Combos::new())?,
            out,
        })
    }

    fn run(&mut self, r: &mut Renderer, world: &World, frame: &Frame) -> Result<()> {
        let g = &world.general;
        let tint = g.v3("bloomtint", [1.0; 3]);
        let size = |t: &Target| [t.w as f32, t.h as f32];
        let bound = |t: &Target, v: u64| Bound::target(t, size(t), v);
        // Always redraws: the frame below has changed, or this would not run at all.
        let version = r.screen.version;
        let pass = |r: &Renderer, s: &mut Stage, to: &Target, from: &[&Target], offsets: f32| -> Result<()> {
            r.gpu.bind_target(to, None);
            let mut tex: [Option<Bound>; SLOTS] = Default::default();
            for (t, f) in tex.iter_mut().zip(from) {
                *t = Some(bound(f, version));
            }
            let mut d = Draw::new(M4::IDENTITY);
            let (x, y) = (offsets / from[0].w as f32, offsets / from[0].h as f32);
            d.vars[0] = [-x, -y, x, y];
            s.pass.bind(&r.gpu, frame, &d, &tex);
            r.draw_quad(s, &r.ndc.buffer, 0)
        };
        let main = std::mem::replace(&mut r.screen.main, r.gpu.target(1, 1, DXGI_FORMAT_R8_UNORM, false)?);
        let hdr = r.hdr;
        let strength = if hdr { g.num("bloomhdrstrength", 2.0) } else { g.num("bloomstrength", 2.0) };
        self.first.pass.set("bloomstrength", &[strength]);
        self.first.pass.set("bloomthreshold", &[g.num("bloomthreshold", 0.65)]);
        self.first.pass.set("bloomtint", &tint);
        let t = &self.targets;
        if !hdr {
            pass(r, &mut self.first, &t[0], &[&main], 1.0)?;
            pass(r, &mut self.down, &t[1], &[&t[0]], 1.0)?;
            pass(r, &mut self.up, &t[2], &[&t[1]], 1.0)?;
            pass(r, &mut self.combine, &self.out, &[&main, &t[2]], 1.0)?;
        } else {
            let threshold = g.num("bloomhdrthreshold", 1.0);
            let knee = threshold * g.num("bloomhdrfeather", 0.1);
            self.first.pass.set("blend", &[threshold, threshold - knee, 2.0 * knee, 0.25 / (knee + 1e-5)]);
            let n = (g.num("bloomhdriterations", 8.0) as usize).clamp(1, t.len());
            let scatter = g.num("bloomhdrscatter", 1.619);
            self.up.pass.set("scatter", &[scatter]);
            // Wider scatter adds light, so the original tones the strength down to match. Measured, not documented.
            self.first.pass.set("bloomstrength", &[strength / (1.0 + scatter.powi((n as i32 - 2).max(0)))]);
            pass(r, &mut self.first, &t[0], &[&main], 1.0)?;
            for i in 1..n {
                pass(r, &mut self.down, &t[i], &[&t[i - 1]], 1.0)?;
            }
            for i in (1..n).rev() {
                pass(r, &mut self.up, &t[i - 1], &[&t[i]], 0.5)?;
            }
            pass(r, &mut self.combine, &self.out, &[&main, &t[0]], 1.0)?;
        }
        // The combined picture becomes the frame; the old frame is reused next time.
        r.screen.main = std::mem::replace(&mut self.out, main);
        r.screen.version += 1;
        Ok(())
    }
}

/// How a layer without its own texture flags is sampled.
pub const CLAMPED: Sampling = Sampling { point: false, clamp: true, border: false, top: false };

/// Everything a stage reads, resolved for this frame.
pub fn textures(r: &mut Renderer, world: &World, s: &Stage, previous: Option<&Bound>, buffers: &[Option<Bound>], into_screen: bool) -> [Option<Bound>; SLOTS] {
    let mut out: [Option<Bound>; SLOTS] = Default::default();
    for (o, input) in out.iter_mut().zip(&s.slots) {
        *o = input.as_ref().and_then(|i| r.bound(world, i, previous, buffers, into_screen));
    }
    out
}
