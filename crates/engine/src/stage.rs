//! Puts finished pictures on the screen, and lets the previous wallpaper leave it.
use crate::gfx::{Blend, Gpu, Sampling, Target, dx};
use crate::look::Look;
use crate::shader::Cache;
use formats::Result;
use std::cell::OnceCell;
use std::rc::Rc;
use windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP;
use windows::Win32::Graphics::Direct3D11::*;
use windows::core::s;

/// Ways for the previous wallpaper to leave; the position is the number the shader uses.
pub const TRANSITIONS: [&str; 27] = [
    "Fade", "Mosaic", "Dissolve", "Slide", "Slide up", "Wipe", "Wipe down", "Clouds", "Burnt paper", "Circle", "Zipper", "Doors", "Lines", "Zoom",
    "Drip", "Pixelate", "Bricks", "Paint", "Twister", "Black hole", "Old TV", "Clock", "Glass", "Bullets", "Ice", "Boil over", "Through black",
];

pub struct Stage {
    gpu: Rc<Gpu>,
    cache: Cache,
    vs: ID3D11VertexShader,
    show: ID3D11PixelShader,
    leave: OnceCell<ID3D11PixelShader>,
    settings: ID3D11Buffer,
}

impl Stage {
    pub fn new(gpu: &Rc<Gpu>, cache: Cache) -> Result<Self> {
        let code = cache.compile(include_str!("show.vs.hlsl"), s!("vs_5_0"))?;
        let mut vs = None;
        dx!("screen shader", unsafe { gpu.dev.CreateVertexShader(&code, None, Some(&mut vs)) })?;
        Ok(Self {
            show: pixel(gpu, &cache, include_str!("show.hlsl"))?,
            vs: vs.ok_or("no screen shader")?,
            leave: OnceCell::new(),
            settings: gpu.dynamic_buffer(48, D3D11_BIND_CONSTANT_BUFFER)?,
            cache,
            gpu: gpu.clone(),
        })
    }

    /// Prepares for `leave`, which takes a moment the first time.
    pub fn warm(&self) -> Result<()> {
        if self.leave.get().is_none() {
            let _ = self.leave.set(pixel(&self.gpu, &self.cache, include_str!("leave.hlsl"))?);
        }
        Ok(())
    }

    /// Draws a picture of any size at `rect` (in pixels of `onto`), with black around it.
    pub fn show(&self, onto: &Target, picture: &ID3D11ShaderResourceView, rect: [f32; 4], look: &Look) {
        let size = [onto.w as f32, onto.h as f32];
        unsafe {
            if rect[0] > 0.0 || rect[1] > 0.0 || rect[0] + rect[2] < size[0] || rect[1] + rect[3] < size[1] {
                self.gpu.ctx.ClearRenderTargetView(&onto.rtv, &[0.0, 0.0, 0.0, 1.0]);
            }
        }
        let r = [rect[0] / size[0], rect[1] / size[1], rect[2] / size[0], rect[3] / size[1]];
        self.quad(onto, picture, &self.show, Blend::Normal, [r, look.tint, [look.flip as u8 as f32, 0.0, 0.0, 0.0]]);
    }

    /// Draws what is left of the previous picture at `t` (0..1) over what is already there.
    pub fn leave(&self, onto: &Target, old: &ID3D11ShaderResourceView, kind: usize, t: f32, seed: f32) {
        let Some(ps) = self.leave.get() else { return };
        let (w, h) = (onto.w as f32, onto.h as f32);
        self.quad(onto, old, ps, Blend::Premultiplied, [[0.0, 0.0, 1.0, 1.0], [t, kind as f32, seed, w / h], [0.0, w, h, 0.0]]);
    }

    fn quad(&self, onto: &Target, picture: &ID3D11ShaderResourceView, ps: &ID3D11PixelShader, blend: Blend, settings: [[f32; 4]; 3]) {
        let (gpu, c) = (&self.gpu, &self.gpu.ctx);
        gpu.write(&self.settings, &settings);
        gpu.unbind_textures();
        gpu.bind_target(onto, None);
        gpu.set_states(blend, false, (false, false));
        unsafe {
            c.IASetInputLayout(None);
            c.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            c.VSSetShader(&self.vs, None);
            c.VSSetConstantBuffers(0, Some(&[Some(self.settings.clone())]));
            c.PSSetShader(ps, None);
            c.PSSetConstantBuffers(0, Some(&[Some(self.settings.clone())]));
            c.PSSetShaderResources(0, Some(&[Some(picture.clone())]));
            c.PSSetSamplers(0, Some(&[Some(gpu.sampler(Sampling { clamp: true, ..Default::default() }))]));
            c.Draw(4, 0);
        }
        gpu.unbind_textures();
        gpu.forget();
    }
}

fn pixel(gpu: &Gpu, cache: &Cache, code: &str) -> Result<ID3D11PixelShader> {
    let code = cache.compile(code, s!("ps_5_0"))?;
    let mut ps = None;
    dx!("screen shader", unsafe { gpu.dev.CreatePixelShader(&code, None, Some(&mut ps)) })?;
    Ok(ps.ok_or("no screen shader")?)
}
