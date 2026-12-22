//! Picture layers: a base picture, a chain of effects, and the final blend into the scene.
use crate::gfx::{Blend, Sampling, Target, Texture};
use crate::math::{M4, V3, add};
use crate::pass::{Bound, Draw};
use crate::render::{CLAMPED, Input, Now, Renderer, Stage, corners, textures};
use crate::shader::{Combos, Element};
use crate::world::{Effect, EffectPass, Kind, Object, World};
use formats::json::{self, Value};
use formats::Result;
use std::collections::HashMap;
use std::rc::Rc;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;

/// Frames a result has to stay the same before it is worth keeping.
const CALM: u32 = 20;

struct Buffer {
    target: Option<Rc<Target>>,
    size: [u32; 2],
    format: DXGI_FORMAT,
    repeat: bool,
    version: u64,
}

enum Step {
    Draw { stage: Stage, to: Option<usize>, pass: usize, square: bool },
    Copy { from: Option<usize>, to: Option<usize> },
}

struct Chain {
    steps: Vec<Step>,
    buffers: Vec<Buffer>,
}

pub struct Mesh {
    vertices: ID3D11Buffer,
    /// Same vertices with texture coordinates for a padded base texture.
    padded: Option<ID3D11Buffer>,
    indices: ID3D11Buffer,
    count: u32,
}

const SKINNED: &[Element] = &[
    ("a_Position", DXGI_FORMAT_R32G32B32_FLOAT, 0),
    ("a_Normal", DXGI_FORMAT_R32G32B32_FLOAT, 12),
    ("a_Tangent4", DXGI_FORMAT_R32G32B32A32_FLOAT, 24),
    ("a_BlendIndices", DXGI_FORMAT_R32G32B32A32_UINT, 40),
    ("a_BlendWeights", DXGI_FORMAT_R32G32B32A32_FLOAT, 56),
    ("a_TexCoord", DXGI_FORMAT_R32G32_FLOAT, 72),
];

pub struct ImageLayer {
    pub size: [f32; 2],
    quad: ID3D11Buffer,
    offset: [f32; 2],
    fullscreen: bool,
    /// Shows what is below it; pointless to draw without effects.
    passthrough: bool,
    material: Value,
    /// Base pass variants: straight to the screen, and into a buffer.
    base: [Option<Stage>; 2],
    /// The base texture itself, when drawing it would only copy it.
    plain: Option<Rc<Texture>>,
    effects: Vec<Option<Chain>>,
    compose: Option<Stage>,
    blend: Blend,
    sampling: Sampling,
    mesh: Option<Mesh>,
    text: Option<Written>,
    /// Fills the box behind text.
    back: Option<Stage>,
    versions: Vec<u64>,
    calm: Vec<u32>,
    visible: Vec<usize>,
    cache: Option<(usize, Rc<Target>)>,
    kept: Option<(Rc<Target>, u64)>,
    kept_frame: u64,
    points: Vec<f32>,
    /// What the shape was made from: settings revision, alignment, used part of the texture.
    shaped: (u32, String, [f32; 2]),
}

fn model_size(model: &Value, given: [f32; 2]) -> [f32; 2] {
    if given[0] > 0.0 && given[1] > 0.0 {
        return given;
    }
    let n = |k: &str| json::num(&model[k]).unwrap_or(0.0) as f32;
    [n("width"), n("height")]
}

/// Where the middle of a layer sits relative to its position.
pub fn alignment(name: &str, [w, h]: [f32; 2]) -> [f32; 2] {
    let x = if name.contains("left") { w * 0.5 } else if name.contains("right") { -w * 0.5 } else { 0.0 };
    let y = if name.contains("top") { -h * 0.5 } else if name.contains("bottom") { h * 0.5 } else { 0.0 };
    [x, y]
}

/// The text picture that is loaded.
#[derive(Default)]
struct Written {
    rev: u64,
    colored: bool,
    picture: Option<Bound>,
}

impl Mesh {
    pub fn new(r: &Renderer, meshes: &[formats::mdl::Mesh], uv: [f32; 2]) -> Result<Self> {
        let (mut v, mut idx) = (Vec::new(), Vec::new());
        for m in meshes {
            let first = v.len() as u32;
            v.extend_from_slice(&m.vertices);
            idx.extend(m.indices.iter().map(|i| i + first));
        }
        if v.is_empty() || idx.is_empty() {
            return Err("model has no mesh".into());
        }
        let padded = if uv == [1.0; 2] {
            None
        } else {
            let p: Vec<_> = v.iter().map(|x| formats::mdl::Vertex { uv: [x.uv[0] * uv[0], x.uv[1] * uv[1]], ..*x }).collect();
            Some(r.gpu.static_buffer(&p, D3D11_BIND_VERTEX_BUFFER)?)
        };
        Ok(Self {
            vertices: r.gpu.static_buffer(&v, D3D11_BIND_VERTEX_BUFFER)?,
            padded,
            indices: r.gpu.static_buffer(&idx, D3D11_BIND_INDEX_BUFFER)?,
            count: idx.len() as u32,
        })
    }

    pub fn draw(&self, r: &Renderer, stage: &Stage, padded: bool) -> Result<()> {
        let layout = stage.pass.program.layout(&r.gpu, "skinned", SKINNED, false)?;
        let v = self.padded.as_ref().filter(|_| padded).unwrap_or(&self.vertices);
        unsafe {
            let c = &r.gpu.ctx;
            c.IASetInputLayout(&layout);
            c.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            let stride = size_of::<formats::mdl::Vertex>() as u32;
            let (b, s, o) = ([Some(v.clone()), Some(r.zero.clone())], [stride, 0], [0u32, 0]);
            c.IASetVertexBuffers(0, 2, Some(b.as_ptr()), Some(s.as_ptr()), Some(o.as_ptr()));
            c.IASetIndexBuffer(&self.indices, DXGI_FORMAT_R32_UINT, 0);
            c.DrawIndexed(self.count, 0, 0);
        }
        Ok(())
    }
}

impl ImageLayer {
    pub fn build(r: &mut Renderer, world: &World, i: usize) -> Result<Self> {
        let o = &world.objects[i];
        let mut text = None;
        let (model, material) = match o.kind {
            Kind::Image => {
                let model = r.files.json(o.json["image"].as_str().ok_or("layer has no model")?)?;
                let m = r.files.json(model["material"].as_str().ok_or("model has no material")?)?;
                (model, m["passes"][0].clone())
            }
            Kind::Text => {
                text = Some(Written::default());
                (Value::Null, json::parse(FONT)?)
            }
            _ => (Value::Null, json::parse(br#"{"shader":"genericimage2","blending":"translucent"}"#)?),
        };
        let flag = |k: &str| json::boolean(&model[k]).unwrap_or(false);
        let fullscreen = flag("fullscreen");
        let size = if fullscreen {
            world.screen
        } else if flag("projectlayer") {
            world.ortho.unwrap_or(world.screen)
        } else if o.kind == Kind::Shape {
            // A square as high as the scene.
            [world.ortho.unwrap_or(world.screen)[1]; 2]
        } else if text.is_some() {
            [1.0; 2]
        } else {
            model_size(&model, o.size)
        };
        let mut l = Self {
            size,
            quad: r.gpu.static_buffer(&[0f32; 40], D3D11_BIND_VERTEX_BUFFER)?,
            offset: [0.0; 2],
            fullscreen,
            passthrough: flag("passthrough"),
            blend: crate::render::blend(material["blending"].as_str()),
            material,
            base: [None, None],
            plain: None,
            effects: Vec::new(),
            compose: None,
            sampling: CLAMPED,
            mesh: None,
            text,
            back: None,
            versions: Vec::new(),
            calm: Vec::new(),
            visible: Vec::new(),
            cache: None,
            kept: None,
            kept_frame: 0,
            points: Vec::new(),
            shaped: Default::default(),
        };
        let texture = l.base_texture(r, o.materials[0].textures.first().cloned().flatten());
        let mut uv = [1.0; 2];
        if let Some(t) = &texture {
            let given = l.size[0] > 0.0 && l.size[1] > 0.0;
            match &t.sheet {
                Some(s) if !given => l.size = s.frame_size.map(|v| v as f32),
                Some(_) => {}
                None => {
                    if !given {
                        l.size = [t.size[2], t.size[3]];
                    }
                    uv = [t.size[2] / t.size[0], t.size[3] / t.size[1]];
                }
            }
            l.sampling = Sampling { clamp: t.sampling.clamp || o.props.flag("clampuvs", false), ..t.sampling };
            l.sampling.point |= o.props.flag("nointerpolation", false);
            let same = t.sheet.is_none() && uv == [1.0; 2] && t.size[..2] == l.size.map(f32::round);
            let simple = l.material["shader"].as_str().is_some_and(|s| s.starts_with("genericimage"))
                && o.materials[0].user_textures.is_empty()
                && l.material["combos"].as_object().is_none_or(|c| c.keys().all(|k| k.eq_ignore_ascii_case("version")));
            l.plain = Some(t.clone()).filter(|_| same && simple);
        }
        if l.size[0] <= 0.0 || l.size[1] <= 0.0 {
            return Err("layer has no size".into());
        }
        l.shaped = (o.props.rev, o.props.text("alignment"), uv);
        l.reshape(r)?;
        if let Some(p) = &o.puppet {
            l.mesh = Some(Mesh::new(r, &p.mdl.meshes, uv)?);
        }
        for e in &o.effects {
            let chain = l.chain(r, e, o.id);
            if let Err(problem) = &chain {
                r.problem(format!("{}: effect {}: {problem}", o.name, e.file));
            }
            l.effects.push(chain.ok());
        }
        Ok(l)
    }

    fn base_texture(&self, r: &mut Renderer, instance: Option<String>) -> Option<Rc<Texture>> {
        let name = instance.or_else(|| self.material["textures"][0].as_str().map(str::to_owned))?;
        if name.starts_with('_') || name.starts_with('$') { None } else { r.texture(&name) }
    }

    fn reshape(&mut self, r: &Renderer) -> Result<()> {
        let (_, align, uv) = &self.shaped;
        let ([w, h], uv) = (self.size, *uv);
        let mut v = if self.fullscreen { corners(2.0, 2.0, [0.0; 2], uv).to_vec() } else { corners(w, h, alignment(align, self.size), uv).to_vec() };
        self.offset = if self.fullscreen { [0.0; 2] } else { alignment(align, self.size) };
        v.extend(if self.fullscreen { corners(2.0, 2.0, [0.0; 2], [1.0; 2]) } else { corners(w, h, self.offset, [1.0; 2]) });
        self.quad = r.gpu.static_buffer(&v, D3D11_BIND_VERTEX_BUFFER)?;
        Ok(())
    }

    /// Pixel size of the layer's own buffers.
    fn pixels(&self) -> [u32; 2] {
        self.size.map(|v| (v.round() as u32).clamp(1, 16384))
    }

    fn chain(&self, r: &mut Renderer, e: &Effect, own: i64) -> Result<Chain> {
        if let Some((folder, _)) = e.file.rsplit_once('/') {
            r.files.also(folder);
        }
        let file = r.files.json(&e.file)?;
        let [w, h] = self.pixels();
        let mut c = Chain { steps: Vec::new(), buffers: Vec::new() };
        let mut names = HashMap::new();
        for b in file["fbos"].as_array().into_iter().flatten() {
            let n = |k: &str| json::num(&b[k]).filter(|v| *v > 0.0).map(|v| v as f32);
            let scale = n("scale").unwrap_or(1.0);
            let mut size = [w as f32 / scale, h as f32 / scale];
            if let Some(fit) = n("fit") {
                let k = fit / size[0].max(size[1]);
                size = [size[0] * k, size[1] * k];
            }
            let size = [n("width").unwrap_or(size[0]), n("height").unwrap_or(size[1])].map(|v| (v as u32).max(1));
            let format = match b["format"].as_str() {
                Some("rgba_backbuffer") => r.format(),
                Some("rg88") => DXGI_FORMAT_R8G8_UNORM,
                Some("r8") => DXGI_FORMAT_R8_UNORM,
                Some("rgba16161616f" | "rgba16f") => DXGI_FORMAT_R16G16B16A16_FLOAT,
                Some("rg1616f") => DXGI_FORMAT_R16G16_FLOAT,
                Some("r16f") => DXGI_FORMAT_R16_FLOAT,
                Some("rgba1010102") => DXGI_FORMAT_R10G10B10A2_UNORM,
                _ => DXGI_FORMAT_R8G8B8A8_UNORM,
            };
            names.insert(b["name"].as_str().unwrap_or_default().to_owned(), c.buffers.len());
            c.buffers.push(Buffer { target: None, size, format, repeat: b["uvs"].as_str() == Some("repeat"), version: 0 });
        }
        let named = |v: &Value| v.as_str().and_then(|n| names.get(n).copied());
        for (at, p) in file["passes"].as_array().into_iter().flatten().enumerate() {
            if p["command"].as_str() == Some("copy") {
                c.steps.push(Step::Copy { from: named(&p["source"]), to: named(&p["target"]) });
                continue;
            }
            let Some(path) = p["material"].as_str() else { continue };
            let material = r.files.json(path)?;
            let bind: Vec<(usize, Input)> = p["bind"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|b| {
                    let name = b["name"].as_str()?;
                    let input = if name == "previous" { Input::Previous } else { r.input(name, &names)? };
                    Some((json::num(&b["index"])? as usize, input))
                })
                .collect();
            for m in material["passes"].as_array().into_iter().flatten() {
                let mut stage = r.stage(m, e.passes.get(at), &bind, Some(Input::Previous), &self.engine(r), &names)?;
                // An effect may ask for its own layer by name, which is what it has been given.
                stage.slots.iter_mut().flatten().filter(|i| matches!(i, Input::Layer(id) if *id == own)).for_each(|i| *i = Input::Previous);
                c.steps.push(Step::Draw { stage, to: named(&p["target"]), pass: at, square: json::boolean(&p["compose"]).unwrap_or(false) });
            }
        }
        Ok(c)
    }

    fn engine(&self, r: &Renderer) -> Combos {
        let mut c = Combos::new();
        c.insert("HDR".into(), r.hdr as i32);
        c.insert("SCENE_ORTHO".into(), 1);
        c
    }

    /// The finished picture for layers that refer to this one.
    pub fn result(&self) -> Option<Bound> {
        self.kept.as_ref().map(|(t, v)| Bound { sampling: self.sampling, ..Bound::target(t, self.size, *v) })
    }

    /// Runs the effects once per frame for a layer that others refer to.
    pub fn finish(&mut self, r: &mut Renderer, world: &World, i: usize) {
        if self.kept_frame == r.frame_no {
            return;
        }
        self.kept_frame = r.frame_no;
        let now = r.now.clone();
        match self.run(r, world, i, &now, false) {
            Ok(Some(k)) => {
                if let Some((old, _)) = self.kept.replace(k) {
                    r.gpu.release(old);
                }
            }
            Ok(None) => {}
            Err(e) => r.problem(format!("{}: {e}", world.objects[i].name)),
        }
    }

    /// Shapes have no picture. Their effect draws light between four points straight into the scene.
    fn shape(&mut self, r: &mut Renderer, world: &World, i: usize) -> Result<()> {
        let o = &world.objects[i];
        let Some((e, fx)) = o.effects.iter().enumerate().find(|(e, fx)| fx.visible && self.effects[*e].is_some()) else { return Ok(()) };
        self.sync(e, fx);
        let Some(settings) = fx.passes.first().map(|p| &p.constants) else { return Ok(()) };
        let point = |n: usize| settings.get(&format!("point{n}")).map(|v| v.floats()).filter(|v| v.len() > 1).unwrap_or(vec![(n % 3 != 0) as u8 as f32, (n > 1) as u8 as f32]);
        let points: Vec<f32> = (0..4).flat_map(|n| point(n).into_iter().take(2)).collect();
        if points != self.points {
            let at = |n: usize| [(points[n * 2] - 0.5) * self.size[0], (0.5 - points[n * 2 + 1]) * self.size[1], 0.0, points[n * 2], points[n * 2 + 1]];
            self.quad = r.gpu.static_buffer(&[at(3), at(2), at(0), at(1)], D3D11_BIND_VERTEX_BUFFER)?;
            self.points = points;
        }
        let now = r.now.clone();
        let (model, mvp) = self.matrices(world, i, &now);
        let mut d = Draw::new(mvp);
        (d.model, d.effect_mvp, d.color) = (model, mvp, o.tint());
        for step in self.effects[e].iter_mut().flat_map(|c| &mut c.steps) {
            if let Step::Draw { stage, .. } = step {
                let tex = textures(r, world, stage, None, &[], true);
                r.to_screen();
                stage.pass.blend = Blend::Additive;
                r.changed |= stage.pass.bind(&r.gpu, &now.frame, &d, &tex);
                r.draw_quad(stage, &self.quad, 0)?;
            }
        }
        Ok(())
    }

    pub fn draw(&mut self, r: &mut Renderer, world: &World, i: usize) {
        if world.objects[i].kind == Kind::Shape {
            if let Err(e) = self.shape(r, world, i) {
                r.problem(format!("{}: {e}", world.objects[i].name));
            }
            return;
        }
        if let Err(e) = self.try_draw(r, world, i) {
            r.problem(format!("{}: {e}", world.objects[i].name));
        }
    }

    fn matrices(&self, world: &World, i: usize, now: &Now) -> (M4, M4) {
        if self.fullscreen {
            return (M4::IDENTITY, M4::IDENTITY);
        }
        let o = &world.objects[i];
        let mut model = o.world;
        let p = add(add(model.translation(), world.parallax_offset(o)), world.anchor_offset(o));
        model.0[12..15].copy_from_slice(&p);
        let view = if o.props.flag("perspective", false) { &now.view.perspective } else { &now.view.flat };
        (model, model.then(view))
    }

    fn try_draw(&mut self, r: &mut Renderer, world: &World, i: usize) -> Result<()> {
        let o = &world.objects[i];
        if self.text.is_some() && !self.retype(r, world, i)? {
            return Ok(());
        }
        if self.text.is_none() && self.shaped.0 != o.props.rev {
            self.shaped.0 = o.props.rev;
            let align = o.props.text("alignment");
            if align != self.shaped.1 {
                self.shaped.1 = align;
                self.reshape(r)?;
            }
        }
        let effects = self.effects.iter().zip(&o.effects).any(|(c, e)| c.is_some() && e.visible);
        let wanted = r.wanted.contains(&o.id);
        if !effects && o.blend_mode == 0 && (self.passthrough || o.alpha <= 0.0) && !wanted {
            return Ok(());
        }
        let now = r.now.clone();
        let (_, mvp) = self.matrices(world, i, &now);
        if self.mesh.is_none() && !wanted && !self.fullscreen && self.outside(&mvp) {
            return Ok(());
        }
        let direct = o.blend_mode == 0 && !wanted && (self.mesh.is_none() || !effects);
        let picture = if wanted {
            self.finish(r, world, i);
            self.kept.clone()
        } else {
            self.run(r, world, i, &now, direct)?
        };
        let Some((picture, version)) = picture else { return Ok(()) };
        self.compose(r, world, i, &now, &picture, version)?;
        if !wanted {
            r.gpu.release(picture);
        }
        Ok(())
    }

    /// Whether no corner can end up on screen.
    fn outside(&self, mvp: &M4) -> bool {
        let c = corners(self.size[0], self.size[1], self.offset, [1.0; 2]).map(|c| mvp.transform([c[0], c[1], c[2], 1.0]));
        // Corners behind the camera make the test unreliable, so keep the layer then.
        c.iter().all(|p| p[3] > 0.0) && (0..2).any(|a| c.iter().all(|p| p[a] > p[3]) || c.iter().all(|p| p[a] < -p[3]))
    }

    fn compose(&mut self, r: &mut Renderer, world: &World, i: usize, now: &Now, picture: &Rc<Target>, version: u64) -> Result<()> {
        let o = &world.objects[i];
        if self.compose.is_none() {
            let mut c = self.engine(r);
            c.insert("TRANSFORM".into(), 1);
            if o.blend_mode != 0 {
                c.insert("BLENDMODE".into(), o.blend_mode);
            }
            if let (Some(_), Some(p)) = (&self.mesh, &o.puppet) {
                c.insert("SKINNING".into(), 1);
                c.insert("BONECOUNT".into(), p.world.len().max(1) as i32);
            }
            let m = json::parse(br#"{"shader":"passthroughblend"}"#)?;
            let mut s = r.stage(&m, None, &[(1, Input::Below)], Some(Input::Previous), &c, &HashMap::new())?;
            s.pass.blend = if o.blend_mode == 0 { self.blend } else { Blend::Normal };
            self.compose = Some(s);
        }
        let (model, mvp) = self.matrices(world, i, now);
        let mut d = Draw::new(mvp);
        d.model = model;
        if let Some(p) = &o.puppet {
            d.bones = &p.skin;
        }
        let previous = Bound { sampling: self.sampling, ..Bound::target(picture, self.size, version) };
        let s = self.compose.as_mut().unwrap();
        let tex = textures(r, world, s, Some(&previous), &[], true);
        r.to_screen();
        r.changed |= s.pass.bind(&r.gpu, &now.frame, &d, &tex);
        match &self.mesh {
            Some(m) => m.draw(r, s, false),
            None => r.draw_quad(s, &self.quad, 4),
        }
    }

    /// Runs the base pass and all visible effects. Returns nothing if the last pass went to the screen.
    fn run(&mut self, r: &mut Renderer, world: &World, i: usize, now: &Now, direct: bool) -> Result<Option<(Rc<Target>, u64)>> {
        let o = &world.objects[i];
        let visible: Vec<usize> = (0..self.effects.len()).filter(|&e| self.effects[e].is_some() && o.effects.get(e).is_some_and(|e| e.visible)).collect();
        let units = visible.len() + 1;
        if visible != self.visible || self.calm.len() != units {
            self.visible = visible.clone();
            self.calm = vec![0; units];
            self.versions = vec![0; units];
            self.drop_cache(r);
        }
        for (&e, fx) in visible.iter().map(|e| (e, &o.effects[*e])) {
            self.sync(e, fx);
        }
        let (model, mvp) = self.matrices(world, i, now);
        let [w, h] = self.size;
        let local = if self.fullscreen { M4::IDENTITY } else { M4::translate([-self.offset[0], -self.offset[1], 0.0]).then(&M4::ortho(w, h, -DEPTH, DEPTH)) };
        let square = if self.fullscreen { M4::IDENTITY } else { M4::trs([self.offset[0], self.offset[1], 0.0], [0.0; 3], [w * 0.5, h * 0.5, 1.0]) };
        let mut layer = Draw::new(local);
        (layer.model, layer.effect_mvp, layer.effect_proj, layer.color) = (model, mvp, square.then(&mvp), o.tint());
        let mut screen = Draw::new(mvp);
        (screen.model, screen.effect_mvp, screen.effect_proj, screen.color) = (model, mvp, layer.effect_proj, o.tint());
        (layer.deep, screen.deep) = (o.props.flag("perspective", false), o.props.flag("perspective", false));
        if let Some(p) = &o.puppet {
            screen.bones = &p.skin;
        }

        if visible.is_empty() && direct {
            self.base_stage(r, world, i, 0)?;
            self.backdrop(r, world, i, now, &screen)?;
            let text = self.picture();
            let s = self.base[0].as_mut().unwrap();
            r.frame_of_sheet = o.play.frame();
            let tex = textures(r, world, s, text.as_ref(), &[], true);
            r.frame_of_sheet = None;
            r.to_screen();
            r.changed |= s.pass.bind(&r.gpu, &now.frame, &screen, &tex);
            match &self.mesh {
                Some(m) => m.draw(r, s, true)?,
                None => r.draw_quad(s, &self.quad, 0)?,
            }
            return Ok(None);
        }

        // Reuse the part of the chain that has not changed for a while.
        let calm = self.calm.iter().take_while(|c| **c >= CALM).count();
        let plain = self.plain.clone().filter(|_| o.tint() == [1.0; 4]);
        let mut start = 0;
        if let Some((n, _)) = self.cache {
            if self.unchanged(r, world, i, now, &layer, n, plain.is_some())? { start = n } else { self.drop_cache(r) }
        }
        let [pw, ph] = self.pixels();
        let format = r.format();
        let mut picture: Option<Rc<Target>> = self.cache.as_ref().filter(|_| start > 0).map(|c| c.1.clone());
        let mut previous = picture.as_ref().map(|t| self.wrap(t, start - 1));
        for unit in start..units {
            let mut changed = false;
            let last_unit = unit + 1 == units;
            if unit == 0 {
                if let Some(t) = &plain {
                    // Drawing would only copy the texture, so the first effect reads it directly.
                    previous = Some(Bound { sampling: Sampling { top: true, ..self.sampling }, ..Bound::texture(t, 0.0) });
                    if !(last_unit) {
                        self.calm[0] += 1;
                        continue;
                    }
                }
                self.base_stage(r, world, i, 1)?;
                let target = r.gpu.acquire(pw, ph, format)?;
                r.gpu.bind_target(&target, None);
                let text = self.picture();
                if text.is_some() {
                    let fill = backdrop(o).map_or([0.0; 4], |c| [c[0], c[1], c[2], o.alpha]);
                    unsafe { r.gpu.ctx.ClearRenderTargetView(&target.rtv, &fill) };
                }
                let s = self.base[1].as_mut().unwrap();
                r.frame_of_sheet = o.play.frame();
                let tex = textures(r, world, s, text.as_ref(), &[], false);
                r.frame_of_sheet = None;
                // Layers that show what is below look it up by where they are on screen.
                let d = if self.passthrough { &screen } else { &layer };
                s.pass.blend = if text.is_some() { Blend::Translucent } else { Blend::Normal };
                changed |= s.pass.bind(&r.gpu, &now.frame, d, &tex);
                r.draw_quad(s, &self.quad, 0)?;
                picture = Some(target);
            } else {
                let mut chain = self.effects[visible[unit - 1]].take().unwrap();
                let steps = chain.steps.len();
                let result = (|| -> Result<bool> {
                    for (n, step) in chain.steps.iter_mut().enumerate() {
                        let end = last_unit && n + 1 == steps;
                        let last = end && direct;
                        match step {
                            Step::Copy { from, to } => {
                                let from = match from {
                                    Some(b) => chain.buffers[*b].target.clone(),
                                    None => picture.clone(),
                                };
                                if let (Some(from), Some(to)) = (from, *to) {
                                    let b = &mut chain.buffers[to];
                                    let t = b.ready(r)?;
                                    if (t.w, t.h, t.format) == (from.w, from.h, from.format) {
                                        unsafe { r.gpu.ctx.CopyResource(&t.tex, &from.tex) };
                                    }
                                    b.version += 1;
                                }
                            }
                            Step::Draw { stage, to: Some(to), .. } => {
                                let to = *to;
                                for b in &mut chain.buffers {
                                    b.ready(r)?;
                                }
                                let bound: Vec<_> = chain.buffers.iter().map(Buffer::bound).collect();
                                let tex = textures(r, world, stage, previous.as_ref(), &bound, false);
                                let target = chain.buffers[to].target.clone().unwrap();
                                r.gpu.bind_target(&target, None);
                                if stage.pass.bind(&r.gpu, &now.frame, &buffered(&layer), &tex) {
                                    chain.buffers[to].version += 1;
                                    changed = true;
                                }
                                r.draw_quad(stage, &r.ndc.buffer.clone(), 0)?;
                            }
                            Step::Draw { stage, to: None, square, .. } => {
                                let bound: Vec<_> = chain.buffers.iter().map(Buffer::bound).collect();
                                let tex = textures(r, world, stage, previous.as_ref(), &bound, last);
                                if last {
                                    r.to_screen();
                                    stage.pass.blend = self.blend;
                                    changed |= stage.pass.bind(&r.gpu, &now.frame, &screen, &tex);
                                    r.draw_quad(stage, &self.quad, 4)?;
                                    return Ok(true);
                                }
                                let target = r.gpu.acquire(pw, ph, format)?;
                                r.gpu.bind_target(&target, None);
                                unsafe { r.gpu.ctx.ClearRenderTargetView(&target.rtv, &[0.0; 4]) };
                                stage.pass.blend = Blend::Normal;
                                // Only the end of the chain is drawn in layer units, everything before it covers the whole buffer.
                                if *square || !end {
                                    changed |= stage.pass.bind(&r.gpu, &now.frame, &buffered(&layer), &tex);
                                    r.draw_quad(stage, &r.ndc.buffer.clone(), 0)?;
                                } else {
                                    changed |= stage.pass.bind(&r.gpu, &now.frame, &layer, &tex);
                                    r.draw_quad(stage, &self.quad, 4)?;
                                }
                                if let Some(old) = picture.replace(target) {
                                    r.gpu.release(old);
                                }
                                previous = Some(Bound { sampling: self.sampling, ..Bound::target(picture.as_ref().unwrap(), self.size, r.fresh_version()) });
                            }
                        }
                    }
                    Ok(false)
                })();
                self.effects[visible[unit - 1]] = Some(chain);
                let finished = result?;
                if finished {
                    if let Some(old) = picture {
                        r.gpu.release(old);
                    }
                    r.changed |= changed;
                    self.note(unit, changed, r);
                    return Ok(None);
                }
            }
            r.changed |= changed;
            self.note(unit, changed, r);
            if let Some(t) = &picture {
                previous = Some(self.wrap(t, unit));
                // Everything up to here has been still for a while: keep it instead of redoing it.
                let worth = unit > 0 || plain.is_none();
                if worth && unit + 1 == calm && self.cache.is_none() && !changed {
                    self.cache = Some((unit + 1, t.clone()));
                }
            }
        }
        let version = self.versions[units - 1];
        Ok(picture.map(|p| (p, version)))
    }

    fn wrap(&self, t: &Target, unit: usize) -> Bound {
        Bound { sampling: self.sampling, ..Bound::target(t, self.size, self.versions[unit]) }
    }

    fn note(&mut self, unit: usize, changed: bool, r: &mut Renderer) {
        if changed || self.versions[unit] == 0 {
            self.versions[unit] = r.fresh_version();
            self.calm[unit] = 0;
        } else {
            self.calm[unit] = self.calm[unit].saturating_add(1);
        }
    }

    fn drop_cache(&mut self, r: &Renderer) {
        if let Some((_, t)) = self.cache.take() {
            r.gpu.release(t);
        }
    }

    /// Checks the first `n` units without drawing them.
    fn unchanged(&mut self, r: &mut Renderer, world: &World, i: usize, now: &Now, layer: &Draw, n: usize, plain: bool) -> Result<bool> {
        for unit in 0..n {
            if unit == 0 {
                if plain {
                    continue;
                }
                let Some(mut s) = self.base[1].take() else { return Ok(false) };
                let text = self.picture();
                r.frame_of_sheet = world.objects[i].play.frame();
                let tex = textures(r, world, &s, text.as_ref(), &[], false);
                r.frame_of_sheet = None;
                let mut d = Draw::new(if self.passthrough { layer.effect_mvp } else { layer.mvp });
                (d.model, d.effect_mvp, d.effect_proj, d.color) = (layer.model, layer.effect_mvp, layer.effect_proj, layer.color);
                let changed = s.pass.update(&now.frame, &d, &tex);
                self.base[1] = Some(s);
                if changed {
                    return Ok(false);
                }
                continue;
            }
            let e = self.visible[unit - 1];
            let Some(mut chain) = self.effects[e].take() else { return Ok(false) };
            let bound: Vec<_> = chain.buffers.iter().map(Buffer::bound).collect();
            let mut changed = false;
            for step in &mut chain.steps {
                let Step::Draw { stage, to, square, .. } = step else { continue };
                let mut tex = textures(r, world, stage, None, &bound, false);
                for (s, input) in stage.slots.iter().enumerate() {
                    if matches!(input, Some(Input::Previous)) {
                        // Same picture as last time, by definition of the check.
                        tex[s] = stage.pass.last(s);
                    }
                }
                changed |= if to.is_some() || *square { stage.pass.update(&now.frame, &buffered(layer), &tex) } else { stage.pass.update(&now.frame, layer, &tex) };
            }
            self.effects[e] = Some(chain);
            if changed {
                return Ok(false);
            }
        }
        let _ = i;
        Ok(true)
    }

    fn base_stage(&mut self, r: &mut Renderer, world: &World, i: usize, variant: usize) -> Result<()> {
        let o = &world.objects[i];
        if let Some(s) = &mut self.base[variant] {
            if s.rev != o.materials[0].constants.rev {
                s.rev = o.materials[0].constants.rev;
                copy_constants(s, &o.materials[0]);
            }
            return Ok(());
        }
        let mut c = self.engine(r);
        if let (Some(_), Some(p), 0) = (&self.mesh, &o.puppet, variant) {
            c.insert("SKINNING".into(), 1);
            c.insert("BONECOUNT".into(), p.world.len().max(1) as i32);
        }
        if self.base_texture(r, o.materials[0].textures.first().cloned().flatten()).is_some_and(|t| t.sheet.is_some()) {
            c.insert("SPRITESHEET".into(), 1);
        }
        let lit = |v: &Combos| ["LIGHTING", "REFLECTION"].iter().any(|k| v.get(*k).is_some_and(|v| *v != 0));
        let (own, _) = EffectPass::parse(&self.material);
        if variant == 1 && (lit(&own.combos) || lit(&o.materials[0].combos)) {
            c.insert("PRELIGHTING".into(), 1);
        }
        let first = self.text.as_ref().map(|_| Input::Previous);
        let mut s = r.stage(&self.material, Some(&o.materials[0]), &[], first, &c, &HashMap::new())?;
        if variant == 0 {
            s.pass.blend = self.blend;
        }
        self.base[variant] = Some(s);
        Ok(())
    }

    /// Copies changed effect settings into the passes that use them.
    fn sync(&mut self, e: usize, fx: &Effect) {
        for step in self.effects[e].iter_mut().flat_map(|c| &mut c.steps) {
            if let Step::Draw { stage, pass, .. } = step
                && let Some(p) = fx.passes.get(*pass)
                && p.constants.rev != stage.rev
            {
                stage.rev = p.constants.rev;
                copy_constants(stage, p);
            }
        }
    }

    /// Fills the box behind text, if it wants that.
    fn backdrop(&mut self, r: &mut Renderer, world: &World, i: usize, now: &Now, screen: &Draw) -> Result<()> {
        let o = &world.objects[i];
        let Some(c) = backdrop(o) else { return Ok(()) };
        if self.back.is_none() {
            let m = json::parse(br#"{"shader":"flat","blending":"translucent"}"#)?;
            let mut s = r.stage(&m, None, &[], None, &Combos::new(), &HashMap::new())?;
            s.pass.blend = Blend::Translucent;
            self.back = Some(s);
        }
        let s = self.back.as_mut().unwrap();
        let mut d = Draw::new(screen.mvp);
        (d.model, d.color) = (screen.model, [c[0], c[1], c[2], o.alpha]);
        let tex = textures(r, world, s, None, &[], true);
        r.to_screen();
        r.changed |= s.pass.bind(&r.gpu, &now.frame, &d, &tex);
        r.draw_quad(s, &self.quad, 0)
    }

    /// The current text picture, for text layers.
    fn picture(&self) -> Option<Bound> {
        self.text.as_ref()?.picture.clone()
    }

    /// Loads a changed text picture and adapts everything that depends on its size. False if there is nothing to show.
    fn retype(&mut self, r: &mut Renderer, world: &World, i: usize) -> Result<bool> {
        let o = &world.objects[i];
        let Some(b) = o.text.as_ref().filter(|b| b.rev != 0) else { return Ok(false) };
        if self.text.as_ref().is_some_and(|t| t.rev == b.rev) {
            return Ok(true);
        }
        let (format, bytes) = if b.colored { (DXGI_FORMAT_R8G8B8A8_UNORM, 4) } else { (DXGI_FORMAT_R8_UNORM, 1) };
        let srv = r.gpu.texture(b.width, b.height, format, &[(&b.pixels, b.width * bytes)])?;
        let size = [b.width as f32, b.height as f32];
        let sampling = Sampling { clamp: true, ..Default::default() };
        let picture = Some(Bound { srv, size: [size[0], size[1], size[0], size[1]], sampling, mips: 1, sheet: None, version: b.rev });
        let old = self.text.replace(Written { rev: b.rev, colored: b.colored, picture });
        self.material = json::parse(if b.colored { FONT_COLOR } else { FONT })?;
        if old.is_some_and(|t| t.colored != b.colored) {
            self.base = [None, None];
        }
        self.offset = b.offset;
        if size != self.size {
            self.size = size;
            self.drop_cache(r);
            self.effects = o.effects.iter().map(|e| self.chain(r, e, o.id).ok()).collect();
        }
        let mut v = corners(size[0], size[1], self.offset, [1.0; 2]).to_vec();
        v.extend_from_within(..);
        self.quad = r.gpu.static_buffer(&v, D3D11_BIND_VERTEX_BUFFER)?;
        Ok(true)
    }
}

const FONT: &[u8] = br#"{"shader":"font","blending":"translucent","combos":{"COLORFONT":0}}"#;
const FONT_COLOR: &[u8] = br#"{"shader":"font","blending":"translucent","combos":{"COLORFONT":1}}"#;
/// Colour of the box behind text.
fn backdrop(o: &Object) -> Option<V3> {
    (o.kind == Kind::Text && o.props.flag("opaquebackground", false)).then(|| o.props.v3("backgroundcolor", [0.0; 3]))
}

const DEPTH: f32 = 20000.0;

/// The same layer, drawn as a square that fills a buffer.
fn buffered<'a>(layer: &Draw<'a>) -> Draw<'a> {
    let mut d = Draw::new(M4::IDENTITY);
    (d.model, d.effect_mvp, d.effect_proj, d.color) = (layer.model, layer.effect_mvp, layer.effect_proj, layer.color);
    d
}

pub fn copy_constants(s: &mut Stage, p: &EffectPass) {
    for (k, v) in p.constants.iter() {
        s.pass.set(k, &v.floats());
    }
}

impl Buffer {
    fn ready(&mut self, r: &Renderer) -> Result<&Rc<Target>> {
        if self.target.is_none() {
            let t = r.gpu.target(self.size[0], self.size[1], self.format, false)?;
            unsafe { r.gpu.ctx.ClearRenderTargetView(&t.rtv, &[0.0; 4]) };
            self.target = Some(Rc::new(t));
        }
        Ok(self.target.as_ref().unwrap())
    }

    fn bound(&self) -> Option<Bound> {
        let t = self.target.as_ref()?;
        Some(Bound { sampling: Sampling { clamp: !self.repeat, ..Default::default() }, ..Bound::target(t, [t.w as f32, t.h as f32], self.version) })
    }
}
