//! Turns wallpaper shaders (GLSL-like, with annotations) into Direct3D programs.
//!
//! The source is preprocessed first, so only declarations that are really active remain. Those are
//! then rebuilt as HLSL inputs, constant buffers and textures around the author's untouched code.
use crate::gfx::{Gpu, dx};
use crate::lighting;
use formats::json::{self, Value};
use formats::source::Source;
use formats::tex::Format;
use formats::Result;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::rc::Rc;
use windows::Win32::Graphics::Direct3D::Fxc::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::{PCSTR, s};

pub type Combos = BTreeMap<String, i32>;

/// Highest texture slot a wallpaper shader can use.
pub const SLOTS: usize = 9;

struct Combo {
    name: String,
    default: i32,
}

pub struct UniformInfo {
    /// The name material files use for this value.
    pub material: Option<String>,
    pub default: Option<Vec<f32>>,
}

/// Something about a shader that people can set, as its author described it.
#[derive(Clone, Debug, PartialEq)]
pub struct Dial {
    /// What wallpapers call it.
    pub name: String,
    /// Words for people, or the name of such words.
    pub label: String,
    pub default: Vec<f32>,
    pub what: DialKind,
}

#[derive(Clone, Debug, PartialEq)]
pub enum DialKind {
    /// Between two numbers.
    Range([f32; 2]),
    /// Radians.
    Angle,
    Color,
    /// Builds the shader differently. Choices are pairs of words and number; none means on or off.
    Choice(Vec<(String, i32)>),
    /// Another way to blend, in the order of `BLENDMODE`.
    Blend,
    /// A picture in one of the texture slots.
    Texture(usize),
}

impl Dial {
    fn choice(v: &Value) -> Option<Self> {
        let number = |v: &Value| json::num(v).map(|n| n as i32);
        let choices = match &v["options"] {
            Value::Object(o) => o.iter().filter_map(|(k, v)| Some((k.clone(), number(v)?))).collect(),
            Value::Array(a) => a.iter().filter_map(|v| Some((v.to_string(), number(v)?))).collect(),
            _ => Vec::new(),
        };
        let what = if v["type"] == "imageblending" { DialKind::Blend } else { DialKind::Choice(choices) };
        Some(Self { name: v["combo"].as_str()?.to_uppercase(), label: v["material"].as_str()?.into(), default: vec![number(&v["default"]).unwrap_or(0) as f32], what })
    }

    fn uniform(v: &Value) -> Option<Self> {
        let name = v["material"].as_str().filter(|_| json::boolean(&v["hidden"]) != Some(true))?;
        let default = json::floats(&v["default"]).unwrap_or(vec![0.0]);
        let range = json::floats(&v["range"]).filter(|r| r.len() == 2 && r[0] < r[1]);
        let turns = json::boolean(&v["direction"]) == Some(true) || v["conversion"] == "rad2deg";
        let what = match range {
            _ if v["type"] == "color" => DialKind::Color,
            _ if turns => DialKind::Angle,
            Some(r) => DialKind::Range([r[0], r[1]]),
            None => {
                let most = default.iter().fold(1f32, |a, v| a.max(v.abs() * 2.0));
                DialKind::Range([if default.iter().any(|v| *v < 0.0) { -most } else { 0.0 }, most])
            }
        };
        Some(Self { name: name.into(), label: v["label"].as_str().unwrap_or(name).into(), default, what })
    }
}

/// What can be set about an effect, for each of its passes.
pub fn dials(files: &Source, effect: &str) -> Result<Vec<Vec<Dial>>> {
    if let Some((folder, _)) = effect.rsplit_once('/') {
        files.also(folder);
    }
    let file = files.json(effect)?;
    let one = |pass: &Value| -> Result<Vec<Dial>> {
        // Passes that only copy have no material.
        let Some(m) = pass["material"].as_str() else { return Ok(Vec::new()) };
        let m = files.json(m)?;
        Ok(Source2::load(files, m["passes"][0]["shader"].as_str().ok_or("material has no shader")?)?.dials)
    };
    file["passes"].as_array().ok_or("effect has no passes")?.iter().map(one).collect()
}

#[derive(Default)]
pub struct TextureInfo {
    pub default: Option<String>,
    combo: Option<String>,
    /// Switched on by what the texture's channels hold.
    channels: Vec<String>,
    require: Vec<(String, i32)>,
    require_any: bool,
}

/// A shader pair with includes resolved and annotations collected.
pub struct Source2 {
    name: String,
    vert: String,
    frag: String,
    combos: Vec<Combo>,
    pub uniforms: HashMap<String, UniformInfo>,
    pub textures: BTreeMap<usize, TextureInfo>,
    pub dials: Vec<Dial>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Scalar {
    Float,
    Int,
}

#[derive(Debug)]
pub struct Var {
    pub name: String,
    pub offset: usize,
    pub rows: usize,
    pub cols: usize,
    pub elements: usize,
    pub scalar: Scalar,
}

#[derive(Default)]
pub struct Stage {
    pub vars: Vec<Var>,
    pub size: usize,
    /// Texture slots the compiled code really samples.
    pub textures: Vec<usize>,
}

pub struct Program {
    pub vs: ID3D11VertexShader,
    pub ps: ID3D11PixelShader,
    pub vertex: Stage,
    pub pixel: Stage,
    pub attributes: Vec<String>,
    code: Vec<u8>,
    layouts: RefCell<Vec<(&'static str, ID3D11InputLayout)>>,
}

/// One vertex attribute a mesh offers: name, format, byte offset.
pub type Element = (&'static str, DXGI_FORMAT, u32);

impl Source2 {
    pub fn load(files: &Source, name: &str) -> Result<Self> {
        let read = |ext: &str| {
            let path = format!("shaders/{name}.{ext}");
            let text = files.read(&path).ok_or_else(|| format!("missing shader {path}"))?;
            let mut seen = HashSet::new();
            let mut out = String::new();
            include(files, &strip_block_comments(&String::from_utf8_lossy(&text)), &path, &mut seen, &mut out)?;
            Ok::<_, String>(out)
        };
        let mut s = Self {
            name: name.into(),
            vert: read("vert")?,
            frag: read("frag")?,
            combos: Vec::new(),
            uniforms: HashMap::new(),
            textures: BTreeMap::new(),
            dials: Vec::new(),
        };
        for text in [s.vert.clone(), s.frag.clone()] {
            text.lines().for_each(|l| s.annotation(l));
        }
        Ok(s)
    }

    fn annotation(&mut self, line: &str) {
        let line = line.trim();
        if let Some(at) = line.find("[COMBO]").filter(|_| line.starts_with("//")) {
            let Ok(v) = json::parse(line[at + 7..].as_bytes()) else { return };
            if let Some(name) = v["combo"].as_str() {
                let name = name.to_uppercase();
                if !self.combos.iter().any(|c| c.name == name) {
                    self.dials.extend(Dial::choice(&v));
                    self.combos.push(Combo { name, default: json::num(&v["default"]).unwrap_or(0.0) as i32 });
                }
            }
            return;
        }
        let Some(rest) = line.strip_prefix("uniform") else { return };
        let (decl, note) = rest.split_once("//").unwrap_or((rest, ""));
        let mut words = decl.trim().trim_end_matches(';').split_whitespace().filter(|w| !is_qualifier(w));
        let (Some(ty), Some(name)) = (words.next(), words.next()) else { return };
        let name = name.split('[').next().unwrap().trim_end_matches(';').to_owned();
        let v = json::parse(note.trim().as_bytes()).unwrap_or(Value::Null);
        if ty.starts_with("sampler") {
            let Some(slot) = slot_of(&name) else { return };
            let words = v["label"].as_str().or(v["material"].as_str()).filter(|_| json::boolean(&v["hidden"]) != Some(true));
            if let Some(w) = words.filter(|_| slot > 0 && !self.textures.contains_key(&slot)) {
                self.dials.push(Dial { name, label: w.into(), default: vec![0.0], what: DialKind::Texture(slot) });
            }
            let t = self.textures.entry(slot).or_default();
            let text = |k: &str| v[k].as_str().filter(|s| !s.is_empty()).map(str::to_owned);
            t.default = t.default.take().or(text("default"));
            t.combo = t.combo.take().or(text("combo").map(|c| c.to_uppercase()));
            if let Some(c) = v["components"].as_array() {
                t.channels = c.iter().map(|c| c["combo"].as_str().unwrap_or("").to_uppercase()).collect();
            }
            if let Some(r) = v["require"].as_object() {
                t.require = r.iter().map(|(k, v)| (k.to_uppercase(), json::num(v).unwrap_or(0.0) as i32)).collect();
                t.require_any = json::boolean(&v["requireany"]).unwrap_or(false);
            }
        } else if !self.uniforms.contains_key(&name) || v.is_object() {
            let info = UniformInfo { material: v["material"].as_str().map(str::to_lowercase), default: json::floats(&v["default"]) };
            if let Some(d) = Dial::uniform(&v).filter(|d| !self.dials.iter().any(|x| x.name.eq_ignore_ascii_case(&d.name))) {
                self.dials.push(d);
            }
            self.uniforms.insert(name, info);
        }
    }

    /// The final `#define` set. `textures` says which slots the material fills, and with what format and channels.
    pub fn combos(&self, material: &Combos, textures: &dyn Fn(usize) -> Option<(Format, u8)>, engine: &Combos) -> Combos {
        let mut out: Combos = self.combos.iter().map(|c| (c.name.clone(), c.default)).collect();
        out.extend(material.iter().map(|(k, v)| (k.to_uppercase(), *v)));
        out.extend(engine.iter().map(|(k, v)| (k.clone(), *v)));
        for (&slot, t) in &self.textures {
            let Some((format, channels)) = textures(slot) else { continue };
            out.insert(format!("TEX{slot}FORMAT"), format_id(format));
            let met = |(k, v): &(String, i32)| out.get(k).copied().unwrap_or(0) == *v;
            let ok = t.require.is_empty() || if t.require_any { t.require.iter().any(met) } else { t.require.iter().all(met) };
            if let (Some(c), true) = (&t.combo, ok) {
                out.insert(c.clone(), 1);
            }
            for (_, c) in t.channels.iter().enumerate().filter(|(i, c)| channels >> i & 1 == 1 && !c.is_empty()) {
                out.insert(c.clone(), 1);
            }
        }
        out
    }

    pub fn compile(&self, gpu: &Gpu, cache: &Cache, combos: &Combos) -> Result<Program> {
        let fail = |e: String| format!("shader {}: {e}", self.name);
        let v = Unit::parse(&self.vert, combos, false).map_err(fail)?;
        let p = Unit::parse(&self.frag, combos, true).map_err(fail)?;
        // Both stages must agree on interpolators, even when the author declared them differently.
        let mut varyings: Vec<&Decl> = v.varyings.iter().collect();
        varyings.extend(p.varyings.iter().filter(|d| !v.varyings.iter().any(|x| x.name == d.name)));
        let vs = cache.compile(&v.vertex_hlsl(&varyings), s!("vs_5_0")).map_err(fail)?;
        let ps = cache.compile(&p.pixel_hlsl(&varyings), s!("ps_5_0")).map_err(fail)?;
        unsafe {
            let (mut vso, mut pso) = (None, None);
            dx!("create vertex shader", gpu.dev.CreateVertexShader(&vs, None, Some(&mut vso)))?;
            dx!("create pixel shader", gpu.dev.CreatePixelShader(&ps, None, Some(&mut pso)))?;
            Ok(Program {
                vs: vso.unwrap(),
                ps: pso.unwrap(),
                vertex: reflect(&vs)?,
                pixel: reflect(&ps)?,
                attributes: v.attributes.into_iter().map(|d| d.name).collect(),
                code: vs,
                layouts: Default::default(),
            })
        }
    }

    /// Full HLSL for error reports and tests.
    pub fn debug_hlsl(&self, combos: &Combos) -> Result<String> {
        let v = Unit::parse(&self.vert, combos, false)?;
        let p = Unit::parse(&self.frag, combos, true)?;
        let varyings: Vec<&Decl> = v.varyings.iter().collect();
        Ok(format!("{}\n//// PIXEL\n{}", v.vertex_hlsl(&varyings), p.pixel_hlsl(&varyings)))
    }
}

impl Program {
    /// Input layout for a mesh. Attributes the mesh lacks read zeros from slot 1.
    pub fn layout(&self, gpu: &Gpu, mesh: &'static str, elements: &[Element], instanced: bool) -> Result<ID3D11InputLayout> {
        if let Some(l) = self.layouts.borrow().iter().find(|l| l.0 == mesh) {
            return Ok(l.1.clone());
        }
        let desc: Vec<_> = self
            .attributes
            .iter()
            .enumerate()
            .map(|(i, name)| {
                let found = elements.iter().find(|e| e.0 == name);
                D3D11_INPUT_ELEMENT_DESC {
                    SemanticName: s!("ATTR"),
                    SemanticIndex: i as u32,
                    Format: found.map_or(if name == "a_BlendIndices" { DXGI_FORMAT_R32G32B32A32_UINT } else { DXGI_FORMAT_R32G32B32A32_FLOAT }, |e| e.1),
                    InputSlot: found.is_none() as u32,
                    AlignedByteOffset: found.map_or(0, |e| e.2),
                    InputSlotClass: if instanced { D3D11_INPUT_PER_INSTANCE_DATA } else { D3D11_INPUT_PER_VERTEX_DATA },
                    InstanceDataStepRate: instanced as u32,
                }
            })
            .collect();
        let mut l = None;
        dx!("create input layout", unsafe { gpu.dev.CreateInputLayout(&desc, &self.code, Some(&mut l)) })?;
        let l = l.unwrap();
        self.layouts.borrow_mut().push((mesh, l.clone()));
        Ok(l)
    }
}

fn slot_of(name: &str) -> Option<usize> {
    name.strip_prefix("g_Texture")?.parse().ok().filter(|&s| s < SLOTS)
}

fn format_id(f: Format) -> i32 {
    match f {
        // Shaders compare ranges of these, so they follow the numbering in texture files.
        Format::Bc3 => 4,
        Format::Bc2 => 6,
        Format::Bc1 => 7,
        Format::Rg8 => 8,
        Format::R8 => 9,
        Format::Rg16F => 10,
        Format::R16F => 11,
        Format::Bc7 => 12,
        Format::Rgba8 | Format::Rgb10A2 | Format::Rgba16F => 0,
    }
}

fn is_qualifier(w: &str) -> bool {
    matches!(w, "highp" | "mediump" | "lowp" | "flat" | "smooth" | "precise" | "invariant" | "centroid")
}

fn strip_block_comments(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    // A line comment may contain "/*"; only look for block comments outside line comments.
    while let Some(at) = rest.find("/*") {
        let line = rest[..at].rfind('\n').map_or(0, |i| i + 1);
        if rest[line..=at].contains("//") {
            let end = rest[at..].find('\n').map_or(rest.len(), |i| at + i);
            out.push_str(&rest[..end]);
            rest = &rest[end..];
            continue;
        }
        out.push_str(&rest[..at]);
        let body = &rest[at + 2..];
        let end = body.find("*/").unwrap_or(body.len());
        out.extend(body[..end].matches('\n'));
        out.push(' ');
        rest = body.get(end + 2..).unwrap_or("");
    }
    out.push_str(rest);
    out
}

fn include(files: &Source, text: &str, path: &str, seen: &mut HashSet<String>, out: &mut String) -> Result<()> {
    for line in text.lines() {
        let t = line.trim_start();
        let Some(directive) = t.strip_prefix('#').map(str::trim_start) else {
            out.push_str(line);
            out.push('\n');
            continue;
        };
        if let Some(name) = directive.strip_prefix("include").and_then(|r| r.split(['"', '<', '>']).nth(1)) {
            if !seen.insert(name.to_lowercase()) {
                continue;
            }
            let near = path.rsplit_once('/').map_or(String::new(), |(d, _)| format!("{d}/{name}"));
            let body = files.read(&format!("shaders/{name}")).or_else(|| files.read(&near)).ok_or_else(|| format!("missing include {name}"))?;
            include(files, &strip_block_comments(&String::from_utf8_lossy(&body)), path, seen, out)?;
        } else if directive.starts_with("require") {
            out.push_str(lighting::SHADER);
        } else if !["version", "extension", "pragma", "line"].iter().any(|d| directive.starts_with(d)) {
            out.push_str(line);
            out.push('\n');
        }
    }
    Ok(())
}

const DEFINES: &str = "\
#define HLSL 1
#define SHADERVERSION 50
#define FORMAT_RGBA8888 0
#define FORMAT_RGB888 1
#define FORMAT_RGB565 2
#define FORMAT_ETC1_RGB8 3
#define FORMAT_DXT5 4
#define FORMAT_ETC2_RGBA8 5
#define FORMAT_DXT3 6
#define FORMAT_DXT1 7
#define FORMAT_RG88 8
#define FORMAT_R8 9
#define FORMAT_RG1616F 10
#define FORMAT_R16F 11
#define FORMAT_BC7 12
#define vec2 float2
#define vec3 float3
#define vec4 float4
#define ivec2 int2
#define ivec3 int3
#define ivec4 int4
#define uvec2 uint2
#define uvec3 uint3
#define uvec4 uint4
#define bvec2 bool2
#define bvec3 bool3
#define bvec4 bool4
#define mat2 float2x2
#define mat3 float3x3
#define mat4 float4x4
#define mat4x3 float4x3
#define mat3x4 float3x4
#define highp
#define mediump
#define lowp
#define mix lerp
#define fract frac
#define dFdx ddx
#define dFdy ddy
#define inversesqrt rsqrt
#define main slab_main
#define CAST2(x) ((float2)(x))
#define CAST3(x) ((float3)(x))
#define CAST4(x) ((float4)(x))
#define CASTF(x) ((float)(x))
#define CASTU(x) ((uint)(x))
#define CASTI(x) ((int)(x))
#define CAST3X3(x) ((float3x3)(x))
#define SLAB_SAMPLE(t, c) t.Sample(t##_s, c)
#define SLAB_SAMPLE2(t, c) t.Sample(t##_s, (c).xy)
#define SLAB_LOD(t, c, l) t.SampleLevel(t##_s, (c).xy, l)
#define SLAB_LOD3(t, c, l) t.SampleLevel(t##_s, c, l)
#define SLAB_CMP(t, c, r) t.SampleCmpLevelZero(t##_s, (c).xy, r)
#define SLAB_PARAM(t) Texture2D t, SamplerState t##_s
#define SLAB_ARG(t) t, t##_s
#define texSample2D(t, c) SLAB_SAMPLE2(t, c)
#define texSample2DBackBuffer(t, c) SLAB_SAMPLE2(t, c)
#define texSample2DLod(t, c, l) SLAB_LOD(t, c, l)
#define texSample2DCompare(t, c, r) SLAB_CMP(t, c, r)
#define texSample3D(t, c) SLAB_SAMPLE(t, c)
#define texSample3DLod(t, c, l) SLAB_LOD3(t, c, l)
#define texLoad2D(t, c) t.Load(int3(c, 0))
#define DECLARE_SAMPLER2D_PARAMETER(t) SLAB_PARAM(t)
#define MAKE_SAMPLER2D_ARGUMENT(t) SLAB_ARG(t)
";

/// GLSL built-ins that HLSL lacks or defines differently.
const HELPERS: &str = "\
float mod(float x, float y) { return x - y * floor(x / y); }
float2 mod(float2 x, float y) { return x - y * floor(x / y); }
float3 mod(float3 x, float y) { return x - y * floor(x / y); }
float4 mod(float4 x, float y) { return x - y * floor(x / y); }
float2 mod(float2 x, float2 y) { return x - y * floor(x / y); }
float3 mod(float3 x, float3 y) { return x - y * floor(x / y); }
float4 mod(float4 x, float4 y) { return x - y * floor(x / y); }
";

#[derive(Clone, Debug)]
struct Decl {
    ty: String,
    name: String,
    array: Option<String>,
}

impl Decl {
    fn text(&self) -> String {
        let a = self.array.as_ref().map(|a| format!("[{a}]")).unwrap_or_default();
        format!("{} {}{a}", self.ty, self.name)
    }

    /// Zero value usable in an initialiser or cast.
    fn cast(&self) -> String {
        let a = self.array.as_ref().map(|a| format!("[{a}]")).unwrap_or_default();
        format!("({}{a})", self.ty)
    }

    fn registers(&self) -> usize {
        // Array sizes are plain numbers or simple products after preprocessing.
        self.array.as_ref().map_or(1, |a| a.split('*').map(|n| n.trim().trim_matches(['(', ')', 'u']).parse().unwrap_or(1)).product())
    }

    /// Writes one line per array element (or just one), given the index text and the used components.
    fn each(&self, h: &mut String, line: impl Fn(&str, &str) -> String) {
        let width = self.ty.chars().last().and_then(|c| c.to_digit(10)).unwrap_or(1) as usize;
        let mask = format!(".{}", &"xyzw"[..width.min(4)]);
        match self.array {
            None => h.push_str(&(line("", &mask) + "\n")),
            Some(_) => (0..self.registers()).for_each(|i| h.push_str(&(line(&format!("[{i}]"), &mask) + "\n"))),
        }
    }
}

#[derive(Default)]
struct Unit {
    uniforms: Vec<Decl>,
    samplers: Vec<Decl>,
    varyings: Vec<Decl>,
    attributes: Vec<Decl>,
    body: String,
}

impl Unit {
    fn parse(source: &str, combos: &Combos, pixel: bool) -> Result<Self> {
        let mut text = String::from(DEFINES);
        for (k, v) in combos {
            if k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && !k.starts_with(|c: char| c.is_ascii_digit()) {
                let _ = writeln!(text, "#define {k} {v}");
            }
        }
        text.push_str(source);
        let flat = preprocess(&text)?;
        let mut u = Unit::default();
        for st in statements(&flat) {
            u.statement(&st, pixel);
        }
        Ok(u)
    }

    fn statement(&mut self, st: &str, pixel: bool) {
        let mut words = st.split_whitespace().peekable();
        let first = words.peek().copied().unwrap_or("");
        let list = match first {
            "uniform" => &mut self.uniforms,
            "varying" => &mut self.varyings,
            "attribute" => &mut self.attributes,
            "in" if !st.contains('{') => if pixel { &mut self.varyings } else { &mut self.attributes },
            "out" if !st.contains('{') && !pixel => &mut self.varyings,
            _ => {
                // A plain global needs `static`, or HLSL would silently turn it into an unset constant.
                let head = st.split('{').next().unwrap();
                let variable = !head.contains('(') || head.contains('=');
                if variable && !matches!(first, "struct" | "static" | "typedef" | "cbuffer" | ";" | "") {
                    self.body.push_str("static ");
                }
                self.body.push_str(st);
                self.body.push('\n');
                return;
            }
        };
        words.next();
        let rest = words.filter(|w| !is_qualifier(w)).collect::<Vec<_>>().join(" ");
        let rest = rest.trim_end_matches(';').trim();
        let Some((ty, names)) = rest.split_once(char::is_whitespace) else { return };
        let mut found = Vec::new();
        for n in names.split(',') {
            let n = n.split('=').next().unwrap().trim();
            let (name, array) = match n.split_once('[') {
                Some((n, a)) => (n.trim(), Some(a.trim_end().trim_end_matches(']').trim().to_owned())),
                None => (n, None),
            };
            if !name.is_empty() {
                found.push(Decl { ty: ty.into(), name: name.into(), array });
            }
        }
        for d in found {
            let list = if d.ty.starts_with("sampler") { &mut self.samplers } else { &mut *list };
            if !list.iter().any(|x| x.name == d.name) {
                list.push(d);
            }
        }
    }

    fn header(&self) -> String {
        let mut h = String::from("#pragma pack_matrix(row_major)\ncbuffer Slab : register(b0) {\n");
        for u in &self.uniforms {
            let _ = writeln!(h, "{};", u.text());
        }
        h.push_str("};\n");
        let mut extra = SLOTS;
        for s in &self.samplers {
            let slot = slot_of(&s.name).unwrap_or_else(|| {
                extra += 1;
                extra - 1
            });
            let (t, sm) = match s.ty.as_str() {
                "sampler3D" => ("Texture3D", "SamplerState"),
                "samplerCube" => ("TextureCube", "SamplerState"),
                "sampler2DComparison" => ("Texture2D", "SamplerComparisonState"),
                _ => ("Texture2D", "SamplerState"),
            };
            let _ = writeln!(h, "{t} {0} : register(t{slot}); {sm} {0}_s : register(s{slot});", s.name);
        }
        h.push_str(HELPERS);
        for v in self.varyings.iter().chain(&self.attributes) {
            let _ = writeln!(h, "static {} = {}0;", v.text(), v.cast());
        }
        h
    }

    fn vertex_hlsl(&self, varyings: &[&Decl]) -> String {
        let mut h = self.header();
        h.push_str("static float4 gl_Position = (float4)0;\n");
        h.push_str(&self.body);
        interpolators(&mut h, varyings);
        h.push_str("SlabV2P main(");
        for (i, a) in self.attributes.iter().enumerate() {
            let _ = write!(h, "{}{} slab_{i} : ATTR{i}", if i > 0 { ", " } else { "" }, a.ty);
        }
        // Particles are drawn as instances: one record each, with the corner taken from the vertex number.
        let has = |n: &str| self.attributes.iter().any(|a| a.name == n);
        let corner = ["a_TexCoordC4", "a_TexCoordC3"].into_iter().find(|n| has(n)).or((has("a_TexCoordVec4") && has("a_TexCoordC2")).then_some("a_TexCoordVec4"));
        if corner.is_some() {
            h.push_str(", uint slab_vid : SV_VertexID");
        }
        h.push_str(") {\n");
        for (i, a) in self.attributes.iter().enumerate() {
            let _ = writeln!(h, "{} = slab_{i};", a.name);
        }
        if let Some(c) = corner {
            let _ = writeln!(h, "{c}.xy = float2(slab_vid & 1, slab_vid >> 1);");
        }
        h.push_str("slab_main();\nSlabV2P o = (SlabV2P)0;\no.slab_pos = gl_Position;\n");
        for v in &self.varyings {
            v.each(&mut h, |i, mask| format!("o.{0}{i}{mask} = {0}{i};", v.name));
        }
        h.push_str("return o;\n}\n");
        h
    }

    fn pixel_hlsl(&self, varyings: &[&Decl]) -> String {
        let mut h = self.header();
        h.push_str("static float4 gl_FragColor = (float4)0;\nstatic float4 gl_FragCoord = (float4)0;\n");
        // Some shaders read values the vertex stage passes on without declaring them again.
        let word = |c: char| c.is_alphanumeric() || c == '_';
        let used = |n: &str| self.body.match_indices(n).any(|(i, _)| !self.body[..i].ends_with(word) && !self.body[i + n.len()..].starts_with(word));
        let undeclared: Vec<&Decl> = varyings.iter().copied().filter(|v| !self.varyings.iter().any(|x| x.name == v.name) && used(&v.name)).collect();
        for v in &undeclared {
            let _ = writeln!(h, "static {};", v.text());
        }
        h.push_str(&self.body);
        interpolators(&mut h, varyings);
        h.push_str("float4 main(SlabV2P i) : SV_Target {\ngl_FragCoord = i.slab_pos;\n");
        for v in self.varyings.iter().chain(undeclared) {
            let from = varyings.iter().find(|x| x.name == v.name).unwrap();
            if v.registers() == from.registers() {
                v.each(&mut h, |i, mask| format!("{0}{i} = ({1})i.{0}{i}{mask};", v.name, v.ty));
            }
        }
        h.push_str("slab_main();\nreturn gl_FragColor;\n}\n");
        h
    }
}

/// Every interpolator is a full float4: neighbours of different widths must not share a register,
/// because shaders index into interpolator arrays.
fn interpolators(h: &mut String, varyings: &[&Decl]) {
    h.push_str("struct SlabV2P {\nfloat4 slab_pos : SV_Position;\n");
    let mut n = 0;
    for v in varyings {
        let a = v.array.as_ref().map(|a| format!("[{a}]")).unwrap_or_default();
        let _ = writeln!(h, "float4 {}{a} : TEXCOORD{n};", v.name);
        n += v.registers();
    }
    h.push_str("};\n");
}

/// Splits preprocessed code into top-level statements, each ending in `;` or a function's `}`.
fn statements(flat: &str) -> Vec<String> {
    let (mut out, mut cur, mut depth) = (Vec::new(), String::new(), 0i32);
    let mut function = false;
    for line in flat.lines().filter(|l| !l.trim_start().starts_with('#')) {
        for c in line.chars() {
            if depth == 0 && c == '{' {
                function = cur.trim_end().ends_with(')');
            }
            match c {
                '{' | '(' => depth += 1,
                '}' | ')' => depth -= 1,
                _ => {}
            }
            cur.push(c);
            if depth == 0 && (c == ';' || (c == '}' && function)) {
                function = false;
                let st = cur.trim();
                if !st.is_empty() && st != ";" {
                    out.push(st.to_owned());
                }
                cur.clear();
            }
        }
        cur.push('\n');
    }
    // Unbalanced code still goes to the compiler, which explains the problem better than we could.
    if !cur.trim().is_empty() {
        out.push(cur);
    }
    out
}

fn blob_bytes(b: &ID3DBlob) -> Vec<u8> {
    unsafe { std::slice::from_raw_parts(b.GetBufferPointer().cast::<u8>(), b.GetBufferSize()).to_vec() }
}

fn blob_text(b: Option<ID3DBlob>) -> String {
    b.map_or("unknown error".into(), |b| String::from_utf8_lossy(&blob_bytes(&b)).trim_end_matches('\0').to_owned())
}

fn preprocess(text: &str) -> Result<String> {
    unsafe {
        let (mut out, mut e) = (None, None);
        D3DPreprocess(text.as_ptr().cast(), text.len(), PCSTR::null(), None, None, &mut out, Some(&mut e)).map_err(|_| blob_text(e))?;
        Ok(blob_text(out))
    }
}

/// Compiled shaders kept on disk, so a wallpaper only pays for compilation once.
pub struct Cache {
    pub dir: Option<PathBuf>,
}

impl Cache {
    pub fn compile(&self, hlsl: &str, target: PCSTR) -> Result<Vec<u8>> {
        let hash = |seed: u8| {
            let mut h = std::hash::DefaultHasher::new();
            (seed, hlsl, unsafe { target.as_bytes() }).hash(&mut h);
            h.finish()
        };
        let path = self.dir.as_ref().map(|d| d.join(format!("{:016x}{:016x}.cso", hash(1), hash(2))));
        if let Some(b) = path.as_ref().and_then(|p| std::fs::read(p).ok()).filter(|b| b.starts_with(b"DXBC")) {
            return Ok(b);
        }
        let code = unsafe {
            let (mut out, mut e) = (None, None);
            D3DCompile(hlsl.as_ptr().cast(), hlsl.len(), PCSTR::null(), None, None, s!("main"), target, 0, 0, &mut out, Some(&mut e))
                .map_err(|_| blob_text(e).lines().filter(|l| l.contains("error")).take(3).collect::<Vec<_>>().join(" / "))?;
            blob_bytes(&out.ok_or("no shader code")?)
        };
        if let Some(p) = path {
            let tmp = p.with_extension(format!("{}.tmp", std::process::id()));
            if std::fs::write(&tmp, &code).is_ok() {
                let _ = std::fs::rename(tmp, p);
            }
        }
        Ok(code)
    }
}

fn reflect(code: &[u8]) -> Result<Stage> {
    let mut stage = Stage::default();
    unsafe {
        let mut ptr = std::ptr::null_mut();
        dx!("reflect shader", D3DReflect(code.as_ptr().cast(), code.len(), &<ID3D11ShaderReflection as windows::core::Interface>::IID, &mut ptr))?;
        let r: ID3D11ShaderReflection = windows::core::Interface::from_raw(ptr);
        let mut d = Default::default();
        dx!("reflect shader", r.GetDesc(&mut d))?;
        for i in 0..d.BoundResources {
            let mut b = Default::default();
            dx!("reflect shader", r.GetResourceBindingDesc(i, &mut b))?;
            if b.Type == D3D_SIT_TEXTURE {
                stage.textures.push(b.BindPoint as usize);
            }
        }
        if d.ConstantBuffers == 0 {
            return Ok(stage);
        }
        let cb = r.GetConstantBufferByIndex(0).ok_or("reflect shader")?;
        let mut cd = Default::default();
        dx!("reflect shader", cb.GetDesc(&mut cd))?;
        stage.size = cd.Size as usize;
        for i in 0..cd.Variables {
            let v = cb.GetVariableByIndex(i).ok_or("reflect shader")?;
            let mut vd = Default::default();
            dx!("reflect shader", v.GetDesc(&mut vd))?;
            if vd.uFlags & D3D_SVF_USED.0 as u32 == 0 {
                continue;
            }
            let mut td = Default::default();
            dx!("reflect shader", v.GetType().ok_or("reflect shader")?.GetDesc(&mut td))?;
            stage.vars.push(Var {
                name: vd.Name.to_string().unwrap_or_default(),
                offset: vd.StartOffset as usize,
                rows: td.Rows.max(1) as usize,
                cols: td.Columns.max(1) as usize,
                elements: td.Elements.max(1) as usize,
                scalar: if td.Type == D3D_SVT_FLOAT { Scalar::Float } else { Scalar::Int },
            });
        }
    }
    Ok(stage)
}

impl Var {
    /// Writes values into constant buffer memory. `stride` is how many source floats one row takes.
    pub fn write(&self, buf: &mut [u8], src: &[f32], stride: usize) {
        for r in 0..self.rows * self.elements {
            let Some(row) = src.get(r * stride..) else { return };
            for (c, v) in row.iter().take(self.cols.min(stride)).enumerate() {
                let at = self.offset + r * 16 + c * 4;
                let raw = match self.scalar {
                    Scalar::Float => v.to_ne_bytes(),
                    Scalar::Int => (*v as i32).to_ne_bytes(),
                };
                if let Some(d) = buf.get_mut(at..at + 4) {
                    d.copy_from_slice(&raw);
                }
            }
        }
    }
}

/// Loaded sources and compiled programs, shared by all layers of a scene.
#[derive(Default)]
pub struct Library {
    sources: RefCell<HashMap<String, Rc<Source2>>>,
    programs: RefCell<HashMap<(String, Combos), Rc<Program>>>,
}

impl Library {
    pub fn source(&self, files: &Source, name: &str) -> Result<Rc<Source2>> {
        if let Some(s) = self.sources.borrow().get(name) {
            return Ok(s.clone());
        }
        let s = Rc::new(Source2::load(files, name)?);
        self.sources.borrow_mut().insert(name.into(), s.clone());
        Ok(s)
    }

    pub fn program(&self, gpu: &Gpu, cache: &Cache, src: &Source2, combos: Combos) -> Result<Rc<Program>> {
        let key = (src.name.clone(), combos);
        if let Some(p) = self.programs.borrow().get(&key) {
            return Ok(p.clone());
        }
        let p = Rc::new(src.compile(gpu, cache, &key.1)?);
        self.programs.borrow_mut().insert(key, p.clone());
        Ok(p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dials_from_notes() {
        let d = |t: &str| Dial::uniform(&json::parse(t.as_bytes()).unwrap());
        assert_eq!(d(r#"{"material":"Speed","label":"x","default":0.1,"range":[0,2]}"#), Some(Dial { name: "Speed".into(), label: "x".into(), default: vec![0.1], what: DialKind::Range([0.0, 2.0]) }));
        assert_eq!(d(r#"{"material":"tint","default":"1 0 0","type":"color"}"#).unwrap().what, DialKind::Color);
        assert_eq!(d(r#"{"material":"way","default":0,"direction":true}"#).unwrap().what, DialKind::Angle);
        assert_eq!(d(r#"{"material":"a","hidden":true}"#), None);
        let c = Dial::choice(&json::parse(br#"{"material":"m","combo":"kernel","options":{"a":0,"b":2},"default":2}"#).unwrap()).unwrap();
        assert_eq!((c.name.as_str(), c.default[0], c.what), ("KERNEL", 2.0, DialKind::Choice(vec![("a".into(), 0), ("b".into(), 2)])));
    }

    #[test]
    fn splits_globals_and_marks_them_static() {
        let u = Unit::parse(
            "uniform vec2 a, b;\nuniform sampler2D g_Texture1;\nvarying vec4 v[3];\nconst float K = 2.0;\nvec2 p[2] = { vec2(1,2), vec2(3,4) };\nstruct S { float x; };\nfloat f(float x);\nfloat f(float x) { if (x > 0) { return 1; } return K; }\n#if ON\nuniform float hidden;\n#endif\nvoid main() { gl_FragColor = CAST4(f(1)); }",
            &Combos::new(),
            true,
        )
        .unwrap();
        assert_eq!(u.uniforms.iter().map(|d| &d.name[..]).collect::<Vec<_>>(), ["a", "b"]);
        assert_eq!((u.samplers.len(), u.varyings[0].registers()), (1, 3));
        let body: String = u.body.split_whitespace().collect();
        for want in ["staticconstfloatK=", "staticfloat2p[2]=", ";structS{", "};floatf(floatx);floatf(floatx){", "voidslab_main(){"] {
            assert!(body.contains(want), "{want} missing in\n{}", u.body);
        }
    }

    #[test]
    fn comments_keep_annotations() {
        let s = strip_block_comments("a /* x\ny */ b // keep /* this\nc //* d\ne");
        assert_eq!(s, "a \n  b // keep /* this\nc //* d\ne");
    }
}
