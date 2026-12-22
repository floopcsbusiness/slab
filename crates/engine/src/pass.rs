//! One draw call: a program, its textures and its constants, and the engine values shaders read.
use crate::gfx::{Blend, Gpu, Sampling, Sheet, Target, Texture};
use crate::math::{M4, V3};
use crate::shader::{Program, SLOTS, Source2, Stage};
use formats::Result;
use std::collections::HashMap;
use std::rc::Rc;
use windows::Win32::Graphics::Direct3D11::*;

/// Values that stay the same for a whole frame.
#[derive(Default)]
pub struct Frame {
    pub time: f32,
    pub dt: f32,
    /// Local time of day, 0..1.
    pub daytime: f32,
    pub pointer: [f32; 2],
    pub pointer_last: [f32; 2],
    /// Left button in `z`, matching how shaders read it.
    pub pointer_state: [f32; 4],
    pub parallax: [f32; 2],
    /// Width, height, aspect ratio.
    pub screen: [f32; 3],
    /// World to screen, and where the camera is: once flat, once with depth.
    pub cameras: [(M4, V3); 2],
    pub right: V3,
    pub up: V3,
    pub forward: V3,
    pub ambient: V3,
    pub skylight: V3,
    pub spectrum: Spectrum,
    pub lights: crate::lighting::Lights,
}

/// Audio levels per frequency band, left channel first, in three resolutions.
#[derive(Clone)]
pub struct Spectrum {
    pub b16: [[f32; 16]; 2],
    pub b32: [[f32; 32]; 2],
    pub b64: [[f32; 64]; 2],
    /// Whether anything looked at the levels.
    pub used: std::cell::Cell<bool>,
}

impl Spectrum {
    /// Remembers that something needs the levels.
    pub fn look(&self) -> &Self {
        self.used.set(true);
        self
    }

    /// All levels in a row, the way scripts take them.
    pub fn levels(&self) -> Vec<f32> {
        [self.b16.as_flattened(), self.b32.as_flattened(), self.b64.as_flattened()].concat()
    }
}

impl Default for Spectrum {
    fn default() -> Self {
        Self { b16: [[0.0; 16]; 2], b32: [[0.0; 32]; 2], b64: [[0.0; 64]; 2], used: Default::default() }
    }
}

/// Values that change per draw.
pub struct Draw<'a> {
    /// Local pixels to the current target's clip space.
    pub mvp: M4,
    pub model: M4,
    /// Local pixels to the screen, whatever the current target is.
    pub effect_mvp: M4,
    /// Local -1..1 square to the screen.
    pub effect_proj: M4,
    /// Which of the frame's cameras the layer is seen with.
    pub deep: bool,
    pub color: [f32; 4],
    pub bones: &'a [f32],
    pub bone_alpha: &'a [f32],
    pub vars: [[f32; 4]; 4],
    /// Right, up and forward of sprites, if they do not follow the camera.
    pub orient: Option<[V3; 3]>,
}

impl Draw<'_> {
    pub fn new(mvp: M4) -> Self {
        Self {
            mvp,
            model: M4::IDENTITY,
            effect_mvp: mvp,
            effect_proj: mvp,
            deep: false,
            color: [1.0; 4],
            bones: &[],
            bone_alpha: &[],
            vars: [[0.0; 4]; 4],
            orient: None,
        }
    }
}

/// What a texture slot currently holds.
#[derive(Clone)]
pub struct Bound {
    pub srv: ID3D11ShaderResourceView,
    pub size: [f32; 4],
    pub sampling: Sampling,
    pub mips: u32,
    /// Sprite frame: translation, then both axes, all in texture coordinates.
    pub sheet: Option<([f32; 2], [f32; 4])>,
    /// Changes whenever the contents do.
    pub version: u64,
}

impl Bound {
    pub fn texture(t: &Texture, time: f32) -> Self {
        Self::texture_frame(t, t.sheet.as_ref().map(|s| s.at(time)))
    }

    pub fn texture_frame(t: &Texture, frame: Option<usize>) -> Self {
        let mut b = Self { srv: t.srv.clone(), size: t.size, sampling: t.sampling, mips: t.mips, sheet: None, version: 0 };
        if let (Some(s), Some(i)) = (&t.sheet, frame) {
            b.version = i as u64 + 1;
            b.sheet(s, i);
        }
        b
    }

    fn sheet(&mut self, s: &Sheet, i: usize) {
        let f = &s.frames[i.min(s.frames.len() - 1)];
        let (srv, [w, h]) = &s.pages[f.image.min(s.pages.len() - 1)];
        self.srv = srv.clone();
        self.size = [*w, *h, s.frame_size[0] as f32, s.frame_size[1] as f32];
        self.sheet = Some(([f.x / w, f.y / h], [f.axis_x[0] / w, f.axis_x[1] / h, f.axis_y[0] / w, f.axis_y[1] / h]));
    }

    /// `size` is what shaders are told, which may be larger than the real target.
    pub fn target(t: &Target, size: [f32; 2], version: u64) -> Self {
        Self {
            srv: t.srv.clone(),
            size: [size[0], size[1], size[0], size[1]],
            sampling: Sampling { clamp: true, ..Default::default() },
            mips: if t.mips { 32 - t.w.max(t.h).leading_zeros() } else { 1 },
            sheet: None,
            version,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Sys {
    Time, FrameTime, DayTime, Pointer, PointerLast, PointerState, Parallax, Screen, Eye, ViewRight, ViewUp, ViewForward,
    ViewProj, Ambient, Skylight, Spectrum16(usize), Spectrum32(usize), Spectrum64(usize),
    Model, ModelInv, Mvp, MvpInv, NormalModel, EffectMvp, EffectModel, EffectProj, EffectProjInv,
    Color, Color4, Alpha, Brightness, Texel, TexelHalf, Size(usize), SizeTexel(usize), SheetAxes(usize), SheetOffset(usize), Mips(usize),
    Bones, BoneAlpha, Var(usize), OrientRight, OrientUp, OrientForward,
    LightPosition, LightPremultiplied, LightColorRadius, Lights(crate::lighting::Field),
}

impl Sys {
    fn parse(name: &str) -> Option<Self> {
        if let Some(rest) = name.strip_prefix("g_Texture") {
            let slot = rest.chars().next()?.to_digit(10)? as usize;
            return Some(match &rest[1..] {
                "Resolution" => Self::Size(slot),
                "Texel" => Self::SizeTexel(slot),
                "Rotation" => Self::SheetAxes(slot),
                "Translation" => Self::SheetOffset(slot),
                "MipMapInfo" => Self::Mips(slot),
                _ => return None,
            });
        }
        Some(match name {
            "g_Time" => Self::Time,
            "g_Frametime" => Self::FrameTime,
            "g_Daytime" => Self::DayTime,
            "g_PointerPosition" => Self::Pointer,
            "g_PointerPositionLast" => Self::PointerLast,
            "g_PointerState" => Self::PointerState,
            "g_ParallaxPosition" => Self::Parallax,
            "g_Screen" => Self::Screen,
            "g_EyePosition" => Self::Eye,
            "g_ViewRight" => Self::ViewRight,
            "g_ViewUp" => Self::ViewUp,
            "g_ViewForward" => Self::ViewForward,
            "g_ViewProjectionMatrix" | "g_AltViewProjectionMatrix" => Self::ViewProj,
            "g_LightAmbientColor" => Self::Ambient,
            "g_LightSkylightColor" => Self::Skylight,
            "g_AudioSpectrum16Left" => Self::Spectrum16(0),
            "g_AudioSpectrum16Right" => Self::Spectrum16(1),
            "g_AudioSpectrum32Left" => Self::Spectrum32(0),
            "g_AudioSpectrum32Right" => Self::Spectrum32(1),
            "g_AudioSpectrum64Left" => Self::Spectrum64(0),
            "g_AudioSpectrum64Right" => Self::Spectrum64(1),
            "g_ModelMatrix" | "g_AltModelMatrix" => Self::Model,
            "g_ModelMatrixInverse" => Self::ModelInv,
            "g_ModelViewProjectionMatrix" => Self::Mvp,
            "g_ModelViewProjectionMatrixInverse" => Self::MvpInv,
            "g_NormalModelMatrix" | "g_AltNormalModelMatrix" => Self::NormalModel,
            "g_EffectModelViewProjectionMatrix" => Self::EffectMvp,
            "g_EffectModelMatrix" => Self::EffectModel,
            "g_EffectTextureProjectionMatrix" => Self::EffectProj,
            "g_EffectTextureProjectionMatrixInverse" => Self::EffectProjInv,
            "g_Color" => Self::Color,
            "g_Color4" => Self::Color4,
            "g_Alpha" | "g_UserAlpha" => Self::Alpha,
            "g_Brightness" => Self::Brightness,
            "g_TexelSize" => Self::Texel,
            "g_TexelSizeHalf" => Self::TexelHalf,
            "g_Bones" => Self::Bones,
            "g_BonesAlpha" => Self::BoneAlpha,
            "g_RenderVar0" => Self::Var(0),
            "g_RenderVar1" => Self::Var(1),
            "g_RenderVar2" => Self::Var(2),
            "g_RenderVar3" => Self::Var(3),
            "g_OrientationRight" => Self::OrientRight,
            "g_OrientationUp" => Self::OrientUp,
            "g_OrientationForward" => Self::OrientForward,
            "g_LightsPosition" => Self::LightPosition,
            "g_LightsColorPremultiplied" => Self::LightPremultiplied,
            "g_LightsColorRadius" => Self::LightColorRadius,
            _ => return crate::lighting::Field::parse(name).map(Self::Lights),
        })
    }
}

enum Feed {
    Engine(Sys),
    /// Index into `Pass::constants`.
    Constant(usize),
}

struct Block {
    buffer: Option<ID3D11Buffer>,
    data: Vec<u8>,
    feeds: Vec<(usize, Feed)>,
    fresh: bool,
}

pub struct Constant {
    pub name: String,
    pub value: Vec<f32>,
}

pub struct Pass {
    pub program: Rc<Program>,
    pub blend: Blend,
    pub cull: bool,
    pub depth: (bool, bool),
    pub constants: Vec<Constant>,
    vertex: Block,
    pixel: Block,
    seen: [Option<Bound>; SLOTS],
}

impl Pass {
    /// `values` are material constants by lower-case name; later entries win.
    pub fn new(gpu: &Gpu, program: Rc<Program>, source: &Source2, values: &HashMap<String, Vec<f32>>) -> Result<Self> {
        let mut constants: Vec<Constant> = Vec::new();
        let mut block = |stage: &Stage| {
            let mut feeds = Vec::new();
            for (i, v) in stage.vars.iter().enumerate() {
                let info = source.uniforms.get(&v.name);
                let sys = Sys::parse(&v.name);
                let Some(key) = info.and_then(|u| u.material.clone()).or_else(|| sys.is_none().then(|| v.name.to_lowercase())) else {
                    feeds.extend(sys.map(|s| (i, Feed::Engine(s))));
                    continue;
                };
                let at = constants.iter().position(|c| c.name == key).unwrap_or_else(|| {
                    let default = info.and_then(|u| u.default.clone());
                    let mut value = values.get(&key).cloned().or(default).unwrap_or_default();
                    // One number for a vector means "all components", as in the editor's linked sliders.
                    if value.len() == 1 && v.cols > 1 {
                        value = vec![value[0]; v.cols];
                    }
                    constants.push(Constant { name: key, value });
                    constants.len() - 1
                });
                feeds.push((i, Feed::Constant(at)));
            }
            let buffer = (stage.size > 0).then(|| gpu.dynamic_buffer(stage.size, D3D11_BIND_CONSTANT_BUFFER)).transpose()?;
            Ok::<_, String>(Block { buffer, data: vec![0; stage.size], feeds, fresh: true })
        };
        let vertex = block(&program.vertex)?;
        let pixel = block(&program.pixel)?;
        Ok(Self { program, blend: Blend::Normal, cull: false, depth: (false, false), constants, vertex, pixel, seen: Default::default() })
    }

    /// Changes a material constant; false if this pass has none by that name.
    pub fn set(&mut self, name: &str, v: &[f32]) -> bool {
        let Some(c) = self.constants.iter_mut().find(|c| c.name.eq_ignore_ascii_case(name)) else { return false };
        // A single number for a vector constant fills it; a longer value is cut by the shader itself.
        c.value = if v.len() == 1 && c.value.len() > 1 { vec![v[0]; c.value.len()] } else { v.to_vec() };
        true
    }

    /// What a slot held the last time this pass ran.
    pub fn last(&self, slot: usize) -> Option<Bound> {
        self.seen[slot].clone()
    }

    /// Fills constant buffers and binds everything. Returns whether anything differs from last time.
    pub fn bind(&mut self, gpu: &Gpu, frame: &Frame, draw: &Draw, textures: &[Option<Bound>; SLOTS]) -> bool {
        let changed = self.update(frame, draw, textures);
        let ctx = &gpu.ctx;
        unsafe {
            for (block, vertex) in [(&mut self.vertex, true), (&mut self.pixel, false)] {
                let Some(b) = &block.buffer else { continue };
                if std::mem::take(&mut block.fresh) {
                    gpu.write(b, &block.data);
                }
                let b = [Some(b.clone())];
                if vertex { ctx.VSSetConstantBuffers(0, Some(&b)) } else { ctx.PSSetConstantBuffers(0, Some(&b)) }
            }
            ctx.VSSetShader(&self.program.vs, None);
            ctx.PSSetShader(&self.program.ps, None);
            for &s in &self.program.pixel.textures {
                let t = textures.get(s).and_then(Option::as_ref);
                ctx.PSSetShaderResources(s as u32, Some(&[t.map(|t| t.srv.clone())]));
                ctx.PSSetSamplers(s as u32, Some(&[Some(gpu.sampler(t.map(|t| t.sampling).unwrap_or_default()))]));
            }
            for &s in &self.program.vertex.textures {
                let t = textures.get(s).and_then(Option::as_ref);
                ctx.VSSetShaderResources(s as u32, Some(&[t.map(|t| t.srv.clone())]));
                ctx.VSSetSamplers(s as u32, Some(&[Some(gpu.sampler(t.map(|t| t.sampling).unwrap_or_default()))]));
            }
        }
        gpu.set_states(self.blend, self.cull, self.depth);
        changed
    }

    /// Recomputes constants without drawing, so an unchanged pass can be skipped.
    pub fn update(&mut self, frame: &Frame, draw: &Draw, textures: &[Option<Bound>; SLOTS]) -> bool {
        let mut changed = false;
        for (block, stage) in [(&mut self.vertex, &self.program.vertex), (&mut self.pixel, &self.program.pixel)] {
            let mut next = std::mem::take(&mut block.data);
            let before = next.clone();
            for (i, feed) in &block.feeds {
                let var = &stage.vars[*i];
                match feed {
                    Feed::Constant(c) => var.write(&mut next, &self.constants[*c].value, var.cols),
                    Feed::Engine(s) => engine_value(*s, frame, draw, textures, &mut |v, stride| var.write(&mut next, v, stride)),
                }
            }
            if next != before {
                block.fresh = true;
                changed = true;
            }
            block.data = next;
        }
        for &s in self.program.pixel.textures.iter().chain(&self.program.vertex.textures).filter(|s| **s < SLOTS) {
            let same = |a: &Bound, b: &Bound| a.version == b.version && a.srv == b.srv;
            changed |= match (&self.seen[s], &textures[s]) {
                (Some(a), Some(b)) => !same(a, b),
                (None, None) => false,
                _ => true,
            };
            self.seen[s] = textures[s].clone();
        }
        changed
    }
}

fn engine_value(s: Sys, f: &Frame, d: &Draw, tex: &[Option<Bound>; SLOTS], out: &mut dyn FnMut(&[f32], usize)) {
    let size = |i: usize| tex.get(i).and_then(Option::as_ref).map_or([1.0; 4], |t| t.size);
    let color = [d.color[0], d.color[1], d.color[2]];
    match s {
        Sys::Time => out(&[f.time], 1),
        Sys::FrameTime => out(&[f.dt], 1),
        Sys::DayTime => out(&[f.daytime], 1),
        Sys::Pointer => out(&f.pointer, 2),
        Sys::PointerLast => out(&f.pointer_last, 2),
        Sys::PointerState => out(&f.pointer_state, 4),
        Sys::Parallax => out(&f.parallax, 2),
        Sys::Screen => out(&f.screen, 3),
        Sys::Eye => out(&f.cameras[d.deep as usize].1, 3),
        Sys::ViewRight => out(&f.right, 3),
        Sys::ViewUp => out(&f.up, 3),
        Sys::ViewForward => out(&f.forward, 3),
        Sys::OrientRight => out(&d.orient.map_or(f.right, |o| o[0]), 3),
        Sys::OrientUp => out(&d.orient.map_or(f.up, |o| o[1]), 3),
        Sys::OrientForward => out(&d.orient.map_or(f.forward, |o| o[2]), 3),
        Sys::ViewProj => out(&f.cameras[d.deep as usize].0.0, 4),
        Sys::Ambient => out(&f.ambient, 3),
        Sys::Skylight => out(&f.skylight, 3),
        Sys::Spectrum16(c) => out(&f.spectrum.look().b16[c], 1),
        Sys::Spectrum32(c) => out(&f.spectrum.look().b32[c], 1),
        Sys::Spectrum64(c) => out(&f.spectrum.look().b64[c], 1),
        Sys::Model => out(&d.model.0, 4),
        Sys::ModelInv => out(&d.model.inverse().0, 4),
        Sys::Mvp => out(&d.mvp.0, 4),
        Sys::MvpInv => out(&d.mvp.inverse().0, 4),
        Sys::NormalModel => {
            // Inverse transpose, so non-uniform scale keeps normals perpendicular.
            let i = d.model.inverse().0;
            out(&[i[0], i[4], i[8], i[1], i[5], i[9], i[2], i[6], i[10]], 3)
        }
        Sys::EffectMvp => out(&d.effect_mvp.0, 4),
        Sys::EffectModel => out(&d.model.0, 4),
        Sys::EffectProj => out(&d.effect_proj.0, 4),
        Sys::EffectProjInv => out(&d.effect_proj.inverse().0, 4),
        Sys::Color => out(&color, 3),
        Sys::Color4 => out(&d.color, 4),
        Sys::Alpha => out(&[d.color[3]], 1),
        Sys::Brightness => out(&[1.0], 1),
        Sys::Texel => out(&[1.0 / f.screen[0], 1.0 / f.screen[1]], 2),
        Sys::TexelHalf => out(&[0.5 / f.screen[0], 0.5 / f.screen[1]], 2),
        Sys::Size(i) => out(&size(i), 4),
        Sys::SizeTexel(i) => {
            let s = size(i);
            out(&[1.0 / s[0], 1.0 / s[1], s[0], s[1]], 4)
        }
        Sys::SheetAxes(i) => out(&tex.get(i).and_then(Option::as_ref).and_then(|t| t.sheet).map_or([1.0, 0.0, 0.0, 1.0], |s| s.1), 4),
        Sys::SheetOffset(i) => out(&tex.get(i).and_then(Option::as_ref).and_then(|t| t.sheet).map_or([0.0; 2], |s| s.0), 2),
        Sys::Mips(i) => out(&[tex.get(i).and_then(Option::as_ref).map_or(0.0, |t| t.mips as f32 - 1.0)], 1),
        Sys::Bones => out(d.bones, 4),
        Sys::BoneAlpha => out(d.bone_alpha, 1),
        Sys::Var(i) => out(&d.vars[i], 4),
        Sys::LightPosition => out(&f.lights.position, 3),
        Sys::LightPremultiplied => out(&f.lights.premultiplied, 4),
        Sys::LightColorRadius => out(&f.lights.color_radius, 4),
        Sys::Lights(field) => out(f.lights.field(field), 4),
    }
}
