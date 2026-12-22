//! Draws what egui wants to show, with Direct3D 11.
use egui::epaint::{ImageDelta, Primitive, Vertex};
use egui::{ClippedPrimitive, ImageData, TextureFilter, TextureId};
use engine::gfx::{Gpu, Sampling, Target};
use engine::shader::Cache;
use formats::Result;
use std::collections::HashMap;
use std::rc::Rc;
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::s;

const VERTEX: &str = "
cbuffer Screen : register(b0) { float4 scale; };
void main(float2 p : POSITION, float2 uv : TEXCOORD0, float4 c : COLOR0, out float4 at : SV_Position, out float2 u : TEXCOORD0, out float4 k : COLOR0) {
    at = float4(p.x * scale.x - 1, 1 - p.y * scale.y, 0, 1); u = uv; k = c;
}";
const PIXEL: &str = "
Texture2D t : register(t0); SamplerState s : register(s0);
float4 main(float4 at : SV_Position, float2 u : TEXCOORD0, float4 k : COLOR0) : SV_Target { return k * t.Sample(s, u); }";

/// What is drawn with this takes away from all that lies below it, by as much as it is opaque. For a window that one can see through.
pub const FADE: TextureId = TextureId::User(u64::MAX);

struct Picture {
    tex: Option<ID3D11Texture2D>,
    srv: ID3D11ShaderResourceView,
    sharp: bool,
}

pub struct Painter {
    gpu: Rc<Gpu>,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    layout: ID3D11InputLayout,
    pub blend: ID3D11BlendState,
    fade: ID3D11BlendState,
    screen: ID3D11Buffer,
    vertices: (ID3D11Buffer, usize),
    indices: (ID3D11Buffer, usize),
    pictures: HashMap<TextureId, Picture>,
}

impl Painter {
    pub fn new(gpu: &Rc<Gpu>, cache: &Cache) -> Result<Self> {
        let e = |e: windows::core::Error| format!("interface: {}", e.message());
        let (v, p) = (cache.compile(VERTEX, s!("vs_5_0"))?, cache.compile(PIXEL, s!("ps_5_0"))?);
        let (mut vs, mut ps, mut layout, mut blend, mut fade) = (None, None, None, None, None);
        let field = |name, format, at| D3D11_INPUT_ELEMENT_DESC { SemanticName: name, Format: format, AlignedByteOffset: at, ..Default::default() };
        let fields = [field(s!("POSITION"), DXGI_FORMAT_R32G32_FLOAT, 0), field(s!("TEXCOORD"), DXGI_FORMAT_R32G32_FLOAT, 8), field(s!("COLOR"), DXGI_FORMAT_R8G8B8A8_UNORM, 16)];
        let mut b = D3D11_BLEND_DESC::default();
        b.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
            BlendEnable: true.into(),
            SrcBlend: D3D11_BLEND_ONE,
            DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
            BlendOp: D3D11_BLEND_OP_ADD,
            SrcBlendAlpha: D3D11_BLEND_ONE,
            DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
            BlendOpAlpha: D3D11_BLEND_OP_ADD,
            RenderTargetWriteMask: 15,
        };
        unsafe {
            gpu.dev.CreateVertexShader(&v, None, Some(&mut vs)).map_err(e)?;
            gpu.dev.CreatePixelShader(&p, None, Some(&mut ps)).map_err(e)?;
            gpu.dev.CreateInputLayout(&fields, &v, Some(&mut layout)).map_err(e)?;
            gpu.dev.CreateBlendState(&b, Some(&mut blend)).map_err(e)?;
            (b.RenderTarget[0].SrcBlend, b.RenderTarget[0].SrcBlendAlpha) = (D3D11_BLEND_ZERO, D3D11_BLEND_ZERO);
            gpu.dev.CreateBlendState(&b, Some(&mut fade)).map_err(e)?;
        }
        Ok(Self {
            vs: vs.ok_or("interface")?,
            ps: ps.ok_or("interface")?,
            layout: layout.ok_or("interface")?,
            blend: blend.ok_or("interface")?,
            fade: fade.ok_or("interface")?,
            screen: gpu.dynamic_buffer(16, D3D11_BIND_CONSTANT_BUFFER)?,
            vertices: (gpu.dynamic_buffer(1 << 18, D3D11_BIND_VERTEX_BUFFER)?, 1 << 18),
            indices: (gpu.dynamic_buffer(1 << 17, D3D11_BIND_INDEX_BUFFER)?, 1 << 17),
            pictures: HashMap::new(),
            gpu: gpu.clone(),
        })
    }

    /// Makes a picture available to the interface.
    pub fn put(&mut self, id: TextureId, srv: ID3D11ShaderResourceView) {
        self.pictures.insert(id, Picture { tex: None, srv, sharp: false });
    }

    pub fn remove(&mut self, id: TextureId) {
        self.pictures.remove(&id);
    }

    fn update(&mut self, id: TextureId, d: &ImageDelta) -> Result<()> {
        let ImageData::Color(image) = &d.image;
        let [w, h] = image.resolution().map(|v| v as u32);
        let data = image.as_raw();
        if let Some([x, y]) = d.pos {
            if let Some(t) = self.pictures.get(&id).and_then(|p| p.tex.as_ref()) {
                let b = D3D11_BOX { left: x as u32, top: y as u32, front: 0, right: x as u32 + w, bottom: y as u32 + h, back: 1 };
                unsafe { self.gpu.ctx.UpdateSubresource(t, 0, Some(&b), data.as_ptr().cast(), w * 4, 0) };
            }
            return Ok(());
        }
        let desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            ..Default::default()
        };
        let first = D3D11_SUBRESOURCE_DATA { pSysMem: data.as_ptr().cast(), SysMemPitch: w * 4, SysMemSlicePitch: 0 };
        let mut t = None;
        unsafe { self.gpu.dev.CreateTexture2D(&desc, Some(&first), Some(&mut t)) }.map_err(|e| e.to_string())?;
        let t = t.ok_or("interface")?;
        let sharp = d.options.magnification == TextureFilter::Nearest;
        self.pictures.insert(id, Picture { srv: self.gpu.srv(&t)?, tex: Some(t), sharp });
        Ok(())
    }

    pub fn draw(&mut self, onto: &Target, shapes: &[ClippedPrimitive], mut changes: egui::TexturesDelta, scale: f32) -> Result<()> {
        for (id, deltas) in changes.set.drain() {
            deltas.iter().try_for_each(|d| self.update(id, d))?;
        }
        let meshes: Vec<_> = shapes.iter().filter_map(|p| if let Primitive::Mesh(m) = &p.primitive { Some((p.clip_rect, m)) } else { None }).collect();
        let vertices: Vec<Vertex> = meshes.iter().flat_map(|(_, m)| &m.vertices).copied().collect();
        let indices: Vec<u32> = meshes.iter().flat_map(|(_, m)| &m.indices).copied().collect();
        let grow = |b: &mut (ID3D11Buffer, usize), need: usize, bind| -> Result<()> {
            if need > b.1 {
                *b = (self.gpu.dynamic_buffer(need.next_power_of_two(), bind)?, need.next_power_of_two());
            }
            Ok(())
        };
        grow(&mut self.vertices, size_of_val(&vertices[..]), D3D11_BIND_VERTEX_BUFFER)?;
        grow(&mut self.indices, size_of_val(&indices[..]), D3D11_BIND_INDEX_BUFFER)?;
        self.gpu.write(&self.vertices.0, &vertices);
        self.gpu.write(&self.indices.0, &indices);
        self.gpu.write(&self.screen, &[2.0 * scale / onto.w as f32, 2.0 * scale / onto.h as f32, 0.0, 0.0]);
        let c = &self.gpu.ctx;
        self.gpu.forget();
        unsafe {
            self.gpu.bind_target(onto, None);
            c.IASetInputLayout(&self.layout);
            c.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            c.IASetVertexBuffers(0, 1, Some(&Some(self.vertices.0.clone())), Some(&(size_of::<Vertex>() as u32)), Some(&0));
            c.IASetIndexBuffer(&self.indices.0, DXGI_FORMAT_R32_UINT, 0);
            c.VSSetShader(&self.vs, None);
            c.VSSetConstantBuffers(0, Some(&[Some(self.screen.clone())]));
            c.PSSetShader(&self.ps, None);
            c.OMSetBlendState(&self.blend, None, u32::MAX);
            c.OMSetDepthStencilState(None, 0);
            c.RSSetState(&self.gpu.raster(false, true));
            let (mut v, mut i, mut last) = (0, 0, None);
            for (clip, m) in &meshes {
                if let Some(p) = self.pictures.get(if m.texture_id == FADE { &TextureId::Managed(0) } else { &m.texture_id }) {
                    if last != Some(m.texture_id) {
                        last = Some(m.texture_id);
                        c.OMSetBlendState(if m.texture_id == FADE { &self.fade } else { &self.blend }, None, u32::MAX);
                        c.PSSetShaderResources(0, Some(&[Some(p.srv.clone())]));
                        c.PSSetSamplers(0, Some(&[Some(self.gpu.sampler(Sampling { point: p.sharp, clamp: true, ..Default::default() }))]));
                    }
                    let px = |v: f32, most: u32| ((v * scale).round() as i32).clamp(0, most as i32);
                    let r = RECT { left: px(clip.min.x, onto.w), top: px(clip.min.y, onto.h), right: px(clip.max.x, onto.w), bottom: px(clip.max.y, onto.h) };
                    if r.right > r.left && r.bottom > r.top {
                        c.RSSetScissorRects(Some(&[r]));
                        c.DrawIndexed(m.indices.len() as u32, i, v);
                    }
                }
                v += m.vertices.len() as i32;
                i += m.indices.len() as u32;
            }
        }
        self.gpu.forget();
        changes.free.drain().for_each(|id| self.remove(id));
        Ok(())
    }
}
