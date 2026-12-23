//! Thin Direct3D 11 layer: device, textures, render targets and cached state objects.
use formats::Result;
use crate::shader::SLOTS;
use crate::video::{From, Video};
use formats::tex::{self, Format, Tex};
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::core::{Interface, w};

pub fn err<T>(what: &'static str) -> impl FnOnce(windows::core::Error) -> Result<T> {
    move |e| Err(format!("{what}: {e}"))
}

macro_rules! dx {
    ($what:literal, $e:expr) => {
        $e.map_err(|e| format!("{}: {e}", $what))
    };
}
pub(crate) use dx;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Blend {
    /// Overwrites the target.
    Normal,
    Translucent,
    Additive,
    /// Premultiplied source, used for text and the interface.
    Premultiplied,
    Multiply,
    Screen,
}

/// How texture lookups behave; `Rc` identity is not needed because samplers are cached by key.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Sampling {
    pub point: bool,
    pub clamp: bool,
    pub border: bool,
    /// Ignore smaller versions of the picture, which keeps shrunken layers crisp.
    pub top: bool,
}

impl Sampling {
    fn number(self) -> usize {
        self.point as usize | (self.clamp as usize) << 1 | (self.border as usize) << 2 | (self.top as usize) << 3
    }
}

pub struct Texture {
    pub srv: ID3D11ShaderResourceView,
    /// Texture width/height, then the used image width/height.
    pub size: [f32; 4],
    pub sampling: Sampling,
    pub format: Format,
    /// One bit for each channel that a combined map uses.
    pub channels: u8,
    pub mips: u32,
    /// Sprite sheet animation, if any.
    pub sheet: Option<Sheet>,
    pub video: Option<Video>,
    pub bytes: usize,
}

pub struct Sheet {
    pub pages: Vec<(ID3D11ShaderResourceView, [f32; 2])>,
    pub frames: Vec<tex::Frame>,
    pub frame_size: [u32; 2],
    pub duration: f32,
}

impl Sheet {
    /// Frame index for a time in seconds.
    pub fn at(&self, time: f32) -> usize {
        if self.duration <= 0.0 {
            return 0;
        }
        let mut t = time.rem_euclid(self.duration);
        for (i, f) in self.frames.iter().enumerate() {
            t -= f.time;
            if t < 0.0 {
                return i;
            }
        }
        self.frames.len() - 1
    }
}

pub struct Target {
    pub tex: ID3D11Texture2D,
    pub srv: ID3D11ShaderResourceView,
    pub rtv: ID3D11RenderTargetView,
    pub w: u32,
    pub h: u32,
    pub format: DXGI_FORMAT,
    pub mips: bool,
}

const UNKNOWN: usize = usize::MAX;

/// Places something can be bound to. The context keeps what is bound alive, so addresses stay unique.
struct Slot;
impl Slot {
    const STATES: usize = 0;
    const TARGET: usize = 1;
    const DEPTH: usize = 2;
    const LAYOUT: usize = 3;
    const TOPOLOGY: usize = 4;
    const VERTICES: usize = 5;
    const VS: usize = 6;
    const PS: usize = 7;
    const VS_CONSTANTS: usize = 8;
    const PS_CONSTANTS: usize = 9;
    /// Textures of both shaders, then their samplers.
    const TEXTURES: usize = 10;
    const SAMPLERS: usize = Self::TEXTURES + 2 * SLOTS;
    const END: usize = Self::SAMPLERS + 2 * SLOTS;
}

pub struct Gpu {
    pub dev: ID3D11Device,
    pub ctx: ID3D11DeviceContext,
    blends: RefCell<HashMap<(Blend, bool), ID3D11BlendState>>,
    /// Drawing leaves the target's alpha alone. The frame has to stay opaque, because layers read it back.
    pub keep_alpha: Cell<bool>,
    rasters: RefCell<HashMap<(bool, bool), ID3D11RasterizerState>>,
    depths: RefCell<HashMap<(bool, bool), ID3D11DepthStencilState>>,
    samplers: [OnceCell<ID3D11SamplerState>; 16],
    /// Free scratch targets and when they were last used.
    pool: RefCell<HashMap<(u32, u32, i32), Vec<(Rc<Target>, u64)>>>,
    tick: Cell<u64>,
    /// What is bound now, so binding it again costs nothing.
    now: [Cell<usize>; Slot::END],
    /// Bytes of textures and targets created and still alive is not tracked; this counts uploads for reports.
    pub uploaded: Cell<usize>,
}

impl Gpu {
    pub fn new() -> Result<Rc<Self>> {
        unsafe {
            // Needed for WIC image decoding; harmless if already initialised.
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let (mut dev, mut ctx) = (None, None);
            // The driver's helper threads cost more than twice the processor time they save us.
            let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS;
            // Cards without a video decoder still draw everything else.
            let hw = [flags | D3D11_CREATE_DEVICE_VIDEO_SUPPORT, flags].into_iter().any(|flags| {
                let level = Some(&[D3D_FEATURE_LEVEL_11_0][..]);
                D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), flags, level, D3D11_SDK_VERSION, Some(&mut dev), None, Some(&mut ctx)).is_ok()
            });
            if !hw {
                dx!(
                    "no Direct3D 11 device",
                    D3D11CreateDevice(None, D3D_DRIVER_TYPE_WARP, HMODULE::default(), flags, None, D3D11_SDK_VERSION, Some(&mut dev), None, Some(&mut ctx))
                )?;
            }
            Ok(Self::wrap(dev.unwrap(), ctx.unwrap()))
        }
    }

    pub fn wrap(dev: ID3D11Device, ctx: ID3D11DeviceContext) -> Rc<Self> {
        if let Ok(d) = dev.cast::<IDXGIDevice1>() {
            let _ = unsafe { d.SetMaximumFrameLatency(1) };
        }
        Rc::new(Self {
            dev,
            ctx,
            blends: Default::default(),
            keep_alpha: Cell::new(false),
            rasters: Default::default(),
            depths: Default::default(),
            samplers: Default::default(),
            pool: Default::default(),
            tick: Cell::new(0),
            now: [const { Cell::new(UNKNOWN) }; Slot::END],
            uploaded: Cell::new(0),
        })
    }

    /// `Some` with a reason once the GPU was reset or its driver updated.
    pub fn lost(&self) -> bool {
        unsafe { self.dev.GetDeviceRemovedReason().is_err() }
    }

    pub fn texture(&self, w: u32, h: u32, format: DXGI_FORMAT, mips: &[(&[u8], u32)]) -> Result<ID3D11ShaderResourceView> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: mips.len() as u32,
            ArraySize: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_IMMUTABLE,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            ..Default::default()
        };
        let data: Vec<_> = mips
            .iter()
            .map(|(b, pitch)| D3D11_SUBRESOURCE_DATA { pSysMem: b.as_ptr().cast(), SysMemPitch: *pitch, SysMemSlicePitch: 0 })
            .collect();
        self.uploaded.set(self.uploaded.get() + mips.iter().map(|m| m.0.len()).sum::<usize>());
        unsafe {
            let mut t = None;
            dx!("create texture", self.dev.CreateTexture2D(&desc, Some(data.as_ptr()), Some(&mut t)))?;
            self.srv(&t.unwrap())
        }
    }

    pub fn srv(&self, t: &ID3D11Texture2D) -> Result<ID3D11ShaderResourceView> {
        let mut v = None;
        dx!("create texture view", unsafe { self.dev.CreateShaderResourceView(t, None, Some(&mut v)) })?;
        Ok(v.unwrap())
    }

    /// Uploads RGBA pixels and builds a full mip chain on the GPU.
    /// A picture without smaller versions.
    pub fn rgba(&self, w: u32, h: u32, data: &[u8]) -> Result<ID3D11ShaderResourceView> {
        self.texture(w, h, DXGI_FORMAT_R8G8B8A8_UNORM, &[(data, w * 4)])
    }

    pub fn rgba_mipped(&self, w: u32, h: u32, data: &[u8]) -> Result<ID3D11ShaderResourceView> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 0,
            ArraySize: 1,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
            MiscFlags: D3D11_RESOURCE_MISC_GENERATE_MIPS.0 as u32,
            ..Default::default()
        };
        self.uploaded.set(self.uploaded.get() + data.len());
        unsafe {
            let mut t = None;
            dx!("create texture", self.dev.CreateTexture2D(&desc, None, Some(&mut t)))?;
            let t = t.unwrap();
            self.ctx.UpdateSubresource(&t, 0, None, data.as_ptr().cast(), w * 4, 0);
            let srv = self.srv(&t)?;
            self.ctx.GenerateMips(&srv);
            Ok(srv)
        }
    }

    pub fn target(&self, w: u32, h: u32, format: DXGI_FORMAT, mips: bool) -> Result<Target> {
        let (w, h) = (w.clamp(1, 16384), h.clamp(1, 16384));
        let desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: if mips { 0 } else { 1 },
            ArraySize: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
            MiscFlags: if mips { D3D11_RESOURCE_MISC_GENERATE_MIPS.0 as u32 } else { 0 },
            ..Default::default()
        };
        unsafe {
            let mut t = None;
            dx!("create render target", self.dev.CreateTexture2D(&desc, None, Some(&mut t)))?;
            self.wrap_target(t.unwrap(), mips)
        }
    }

    pub fn depth_target(&self, w: u32, h: u32) -> Result<ID3D11DepthStencilView> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: w.max(1),
            Height: h.max(1),
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_D32_FLOAT,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_DEPTH_STENCIL.0 as u32,
            ..Default::default()
        };
        unsafe {
            let (mut t, mut v) = (None, None);
            dx!("create depth buffer", self.dev.CreateTexture2D(&desc, None, Some(&mut t)))?;
            dx!("create depth view", self.dev.CreateDepthStencilView(&t.unwrap(), None, Some(&mut v)))?;
            Ok(v.unwrap())
        }
    }

    pub fn wrap_target(&self, tex: ID3D11Texture2D, mips: bool) -> Result<Target> {
        unsafe {
            let mut d = Default::default();
            tex.GetDesc(&mut d);
            let mut rtv = None;
            dx!("create target view", self.dev.CreateRenderTargetView(&tex, None, Some(&mut rtv)))?;
            Ok(Target { srv: self.srv(&tex)?, rtv: rtv.unwrap(), tex, w: d.Width, h: d.Height, format: d.Format, mips })
        }
    }

    /// Borrows a scratch target; give it back with `release` so other layers can reuse the memory.
    pub fn acquire(&self, w: u32, h: u32, format: DXGI_FORMAT) -> Result<Rc<Target>> {
        if let Some(t) = self.pool.borrow_mut().get_mut(&(w, h, format.0)).and_then(Vec::pop) {
            return Ok(t.0);
        }
        Ok(Rc::new(self.target(w, h, format, false)?))
    }

    pub fn release(&self, t: Rc<Target>) {
        if Rc::strong_count(&t) == 1 {
            self.pool.borrow_mut().entry((t.w, t.h, t.format.0)).or_default().push((t, self.tick.get()));
        }
    }

    /// Call once per frame: scratch targets nobody needed for a few seconds are freed.
    pub fn tick(&self) {
        let now = self.tick.get() + 1;
        self.tick.set(now);
        if now % 64 == 0 {
            self.pool.borrow_mut().retain(|_, v| {
                v.retain(|(_, used)| now - used < 128);
                !v.is_empty()
            });
        }
    }

    /// Gives back all memory nobody holds on to any more.
    pub fn trim(&self) {
        self.clear_pool();
        unsafe {
            self.ctx.ClearState();
            self.ctx.Flush();
        }
        self.forget();
        if let Ok(d) = self.dev.cast::<IDXGIDevice3>() {
            unsafe { d.Trim() };
        }
    }

    pub fn clear_pool(&self) {
        self.pool.borrow_mut().clear();
    }

    pub fn dynamic_buffer(&self, size: usize, bind: D3D11_BIND_FLAG) -> Result<ID3D11Buffer> {
        let desc = D3D11_BUFFER_DESC {
            ByteWidth: size.next_multiple_of(16) as u32,
            Usage: D3D11_USAGE_DYNAMIC,
            BindFlags: bind.0 as u32,
            CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
            ..Default::default()
        };
        let mut b = None;
        dx!("create buffer", unsafe { self.dev.CreateBuffer(&desc, None, Some(&mut b)) })?;
        Ok(b.unwrap())
    }

    pub fn static_buffer<T: Copy>(&self, data: &[T], bind: D3D11_BIND_FLAG) -> Result<ID3D11Buffer> {
        let desc = D3D11_BUFFER_DESC {
            ByteWidth: size_of_val(data) as u32,
            Usage: D3D11_USAGE_IMMUTABLE,
            BindFlags: bind.0 as u32,
            ..Default::default()
        };
        let init = D3D11_SUBRESOURCE_DATA { pSysMem: data.as_ptr().cast(), ..Default::default() };
        let mut b = None;
        dx!("create buffer", unsafe { self.dev.CreateBuffer(&desc, Some(&init), Some(&mut b)) })?;
        Ok(b.unwrap())
    }

    pub fn write<T: Copy>(&self, buffer: &ID3D11Buffer, data: &[T]) {
        unsafe {
            let mut m = Default::default();
            if self.ctx.Map(buffer, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut m)).is_ok() {
                std::ptr::copy_nonoverlapping(data.as_ptr().cast::<u8>(), m.pData.cast(), size_of_val(data));
                self.ctx.Unmap(buffer, 0);
            }
        }
    }

    fn differs(&self, slot: usize, value: usize) -> bool {
        self.now[slot].replace(value) != value
    }

    /// Call after anything else used the context, and after presenting, which unbinds the target.
    pub fn forget(&self) {
        self.now.iter().for_each(|c| c.set(UNKNOWN));
    }

    pub fn bind_program(&self, vs: &ID3D11VertexShader, ps: &ID3D11PixelShader, constants: [Option<&ID3D11Buffer>; 2]) {
        unsafe {
            if self.differs(Slot::VS, vs.as_raw() as usize) {
                self.ctx.VSSetShader(vs, None);
            }
            if self.differs(Slot::PS, ps.as_raw() as usize) {
                self.ctx.PSSetShader(ps, None);
            }
            if let Some(b) = constants[0].filter(|b| self.differs(Slot::VS_CONSTANTS, b.as_raw() as usize)) {
                self.ctx.VSSetConstantBuffers(0, Some(&[Some(b.clone())]));
            }
            if let Some(b) = constants[1].filter(|b| self.differs(Slot::PS_CONSTANTS, b.as_raw() as usize)) {
                self.ctx.PSSetConstantBuffers(0, Some(&[Some(b.clone())]));
            }
        }
    }

    pub fn bind_texture(&self, vertex: bool, slot: usize, srv: Option<&ID3D11ShaderResourceView>, s: Sampling) {
        let at = slot + vertex as usize * SLOTS;
        unsafe {
            if self.differs(Slot::TEXTURES + at, srv.map_or(0, |t| t.as_raw() as usize)) {
                let v = [srv.cloned()];
                if vertex { self.ctx.VSSetShaderResources(slot as u32, Some(&v)) } else { self.ctx.PSSetShaderResources(slot as u32, Some(&v)) }
            }
            if self.differs(Slot::SAMPLERS + at, s.number()) {
                let v = [Some(self.sampler(s))];
                if vertex { self.ctx.VSSetSamplers(slot as u32, Some(&v)) } else { self.ctx.PSSetSamplers(slot as u32, Some(&v)) }
            }
        }
    }

    /// `buffers` are the corners and what stands in for missing attributes. `Slot::VERTICES` goes by the first alone.
    pub fn bind_shape(&self, layout: &ID3D11InputLayout, topology: D3D_PRIMITIVE_TOPOLOGY, buffers: [&ID3D11Buffer; 2], stride: u32) {
        unsafe {
            if self.differs(Slot::LAYOUT, layout.as_raw() as usize) {
                self.ctx.IASetInputLayout(layout);
            }
            if self.differs(Slot::TOPOLOGY, topology.0 as usize) {
                self.ctx.IASetPrimitiveTopology(topology);
            }
            if self.differs(Slot::VERTICES, buffers[0].as_raw() as usize) {
                let (b, s, o) = (buffers.map(|b| Some(b.clone())), [stride, 0], [0u32, 0]);
                self.ctx.IASetVertexBuffers(0, 2, Some(b.as_ptr()), Some(s.as_ptr()), Some(o.as_ptr()));
            }
        }
    }

    pub fn set_states(&self, blend: Blend, cull: bool, depth: (bool, bool)) {
        let all = (blend as usize) << 4 | (self.keep_alpha.get() as usize) << 3 | (cull as usize) << 2 | (depth.0 as usize) << 1 | depth.1 as usize;
        if !self.differs(Slot::STATES, all) {
            return;
        }
        unsafe {
            self.ctx.OMSetBlendState(&self.blend(blend, !self.keep_alpha.get()), None, u32::MAX);
            self.ctx.RSSetState(&self.raster(cull, false));
            self.ctx.OMSetDepthStencilState(&self.depth(depth), 0);
        }
    }

    fn blend(&self, blend: Blend, write_alpha: bool) -> ID3D11BlendState {
        let make = || unsafe {
            use D3D11_BLEND as B;
            let (on, src, dst): (bool, B, B) = match blend {
                Blend::Normal => (false, D3D11_BLEND_ONE, D3D11_BLEND_ZERO),
                Blend::Translucent => (true, D3D11_BLEND_SRC_ALPHA, D3D11_BLEND_INV_SRC_ALPHA),
                Blend::Additive => (true, D3D11_BLEND_SRC_ALPHA, D3D11_BLEND_ONE),
                Blend::Premultiplied => (true, D3D11_BLEND_ONE, D3D11_BLEND_INV_SRC_ALPHA),
                Blend::Multiply => (true, D3D11_BLEND_DEST_COLOR, D3D11_BLEND_INV_SRC_ALPHA),
                Blend::Screen => (true, D3D11_BLEND_ONE, D3D11_BLEND_INV_SRC_COLOR),
            };
            let mut d = D3D11_BLEND_DESC::default();
            d.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
                BlendEnable: on.into(),
                SrcBlend: src,
                DestBlend: dst,
                BlendOp: D3D11_BLEND_OP_ADD,
                // Alpha is weighted by itself too, which effects on translucent layers rely on.
                SrcBlendAlpha: if matches!(blend, Blend::Translucent | Blend::Additive) { D3D11_BLEND_SRC_ALPHA } else { D3D11_BLEND_ONE },
                DestBlendAlpha: if blend == Blend::Additive { D3D11_BLEND_ONE } else { D3D11_BLEND_INV_SRC_ALPHA },
                BlendOpAlpha: D3D11_BLEND_OP_ADD,
                RenderTargetWriteMask: if write_alpha { 15 } else { 7 },
            };
            let mut s = None;
            let _ = self.dev.CreateBlendState(&d, Some(&mut s));
            s.expect("blend state")
        };
        self.blends.borrow_mut().entry((blend, write_alpha)).or_insert_with(make).clone()
    }

    pub fn raster(&self, cull: bool, scissor: bool) -> ID3D11RasterizerState {
        let make = || unsafe {
            let d = D3D11_RASTERIZER_DESC {
                FillMode: D3D11_FILL_SOLID,
                CullMode: if cull { D3D11_CULL_BACK } else { D3D11_CULL_NONE },
                FrontCounterClockwise: true.into(),
                ScissorEnable: scissor.into(),
                ..Default::default()
            };
            let mut s = None;
            let _ = self.dev.CreateRasterizerState(&d, Some(&mut s));
            s.expect("raster state")
        };
        self.rasters.borrow_mut().entry((cull, scissor)).or_insert_with(make).clone()
    }

    fn depth(&self, (test, write): (bool, bool)) -> ID3D11DepthStencilState {
        let make = || unsafe {
            let d = D3D11_DEPTH_STENCIL_DESC {
                DepthEnable: (test || write).into(),
                DepthWriteMask: if write { D3D11_DEPTH_WRITE_MASK_ALL } else { D3D11_DEPTH_WRITE_MASK_ZERO },
                DepthFunc: if test { D3D11_COMPARISON_LESS_EQUAL } else { D3D11_COMPARISON_ALWAYS },
                ..Default::default()
            };
            let mut s = None;
            let _ = self.dev.CreateDepthStencilState(&d, Some(&mut s));
            s.expect("depth state")
        };
        self.depths.borrow_mut().entry((test, write)).or_insert_with(make).clone()
    }

    pub fn sampler(&self, s: Sampling) -> ID3D11SamplerState {
        let make = || unsafe {
            let mode = match (s.border, s.clamp) {
                (true, _) => D3D11_TEXTURE_ADDRESS_BORDER,
                (_, true) => D3D11_TEXTURE_ADDRESS_CLAMP,
                _ => D3D11_TEXTURE_ADDRESS_WRAP,
            };
            let d = D3D11_SAMPLER_DESC {
                Filter: if s.point { D3D11_FILTER_MIN_MAG_MIP_POINT } else { D3D11_FILTER_MIN_MAG_MIP_LINEAR },
                AddressU: mode,
                AddressV: mode,
                AddressW: mode,
                MaxAnisotropy: 1,
                ComparisonFunc: D3D11_COMPARISON_LESS_EQUAL,
                MaxLOD: if s.top { 0.0 } else { f32::MAX },
                ..Default::default()
            };
            let mut o = None;
            let _ = self.dev.CreateSamplerState(&d, Some(&mut o));
            o.expect("sampler state")
        };
        self.samplers[s.number()].get_or_init(make).clone()
    }

    pub fn bind_target(&self, t: &Target, depth: Option<&ID3D11DepthStencilView>) {
        self.keep_alpha.set(false);
        let moved = self.differs(Slot::TARGET, t.rtv.as_raw() as usize);
        if !self.differs(Slot::DEPTH, depth.map_or(0, |d| d.as_raw() as usize)) && !moved {
            return;
        }
        // Direct3D takes a texture away from shaders once it is drawn to.
        self.now[Slot::TEXTURES..Slot::SAMPLERS].iter().for_each(|c| c.set(UNKNOWN));
        unsafe {
            self.ctx.OMSetRenderTargets(Some(&[Some(t.rtv.clone())]), depth);
            self.ctx.RSSetViewports(Some(&[D3D11_VIEWPORT { Width: t.w as f32, Height: t.h as f32, MaxDepth: 1.0, ..Default::default() }]));
        }
    }

    pub fn unbind_textures(&self) {
        self.now[Slot::TEXTURES..Slot::SAMPLERS].iter().for_each(|c| c.set(UNKNOWN));
        unsafe { self.ctx.PSSetShaderResources(0, Some(&[const { None }; 9])) };
    }

    /// Reads a target back as tightly packed RGBA (16-bit floats for HDR targets). Used by thumbnails, tests and the lock screen picture.
    pub fn read(&self, t: &Target) -> Result<Vec<u8>> {
        unsafe {
            let mut d = Default::default();
            t.tex.GetDesc(&mut d);
            (d.Usage, d.BindFlags, d.CPUAccessFlags, d.MiscFlags) = (D3D11_USAGE_STAGING, 0, D3D11_CPU_ACCESS_READ.0 as u32, 0);
            (d.MipLevels, d.ArraySize) = (1, 1);
            let mut s = None;
            dx!("create readback", self.dev.CreateTexture2D(&d, None, Some(&mut s)))?;
            let s = s.unwrap();
            self.ctx.CopySubresourceRegion(&s, 0, 0, 0, 0, &t.tex, 0, None);
            let mut m = Default::default();
            dx!("map readback", self.ctx.Map(&s, 0, D3D11_MAP_READ, 0, Some(&mut m)))?;
            let pixel = if t.format == DXGI_FORMAT_R16G16B16A16_FLOAT { 8 } else { 4 };
            let mut out = Vec::with_capacity(t.w as usize * t.h as usize * pixel);
            for y in 0..t.h as usize {
                let row = std::slice::from_raw_parts(m.pData.cast::<u8>().add(y * m.RowPitch as usize), t.w as usize * pixel);
                if t.format == DXGI_FORMAT_B8G8R8A8_UNORM {
                    out.extend(row.as_chunks::<4>().0.iter().flat_map(|&[b, g, r, a]| [r, g, b, a]));
                } else {
                    out.extend_from_slice(row);
                }
            }
            self.ctx.Unmap(&s, 0);
            Ok(out)
        }
    }

    /// Loads a wallpaper texture file.
    pub fn load_tex(&self, data: &[u8]) -> Result<Texture> {
        let t = Tex::parse(data)?;
        if t.video {
            let [w, h] = [0, 1].map(|i| if t.image[i] > 0 { t.image[i] } else { t.texture[i] } as u32);
            let bytes = t.images.first().and_then(|m| m.first()).ok_or("texture has no video")?.bytes()?;
            let video = Video::open(self, From::Memory(&bytes), false)?.sized(self, w, h)?;
            let srv = video.target().ok_or("texture has no video")?.srv.clone();
            let (w, h) = (w as f32, h as f32);
            return Ok(Texture { srv, size: [w, h, w, h], sampling: Sampling { clamp: true, ..Default::default() }, format: Format::Rgba8, channels: 0, mips: 1, sheet: None, video: Some(video), bytes: 0 });
        }
        let mut pages = Vec::new();
        let mut mips = 1;
        for image in &t.images {
            let page = if t.encoded {
                let (w, h, px) = decode_image(&image[0].bytes()?)?;
                mips = 32 - w.max(h).leading_zeros();
                (self.rgba_mipped(w, h, &px)?, [w as f32, h as f32])
            } else {
                let bytes = image.iter().map(|m| m.bytes()).collect::<Result<Vec<_>>>()?;
                // Block-compressed textures need a top level in multiples of four; smaller mips are padded by the format.
                let mut levels = Vec::new();
                for (m, b) in image.iter().zip(&bytes) {
                    let need = t.format.size(m.width, m.height);
                    let (ew, eh) = ((image[0].width >> levels.len()).max(1), (image[0].height >> levels.len()).max(1));
                    if b.len() < need || (m.width, m.height) != (ew, eh) {
                        break;
                    }
                    levels.push((&b[..need], t.format.pitch(m.width) as u32));
                }
                if levels.is_empty() {
                    return Err("texture has no usable image data".into());
                }
                mips = levels.len() as u32;
                let (w, h) = (image[0].width, image[0].height);
                (self.texture(w, h, dxgi_format(t.format), &levels)?, [w as f32, h as f32])
            };
            pages.push(page);
        }
        let first = pages.first().ok_or("texture has no images")?.clone();
        let [w, h] = first.1;
        let used = used_size([w, h], t.image.map(|v| v as f32), t.texture.map(|v| v.max(1) as f32));
        let duration = t.frames.iter().map(|f| f.time).sum();
        Ok(Texture {
            size: [w, h, used[0], used[1]],
            sampling: Sampling {
                point: t.flags & tex::FLAG_POINT != 0,
                clamp: t.flags & tex::FLAG_CLAMP != 0,
                border: t.flags & tex::FLAG_CLAMP_BORDER != 0,
                top: false,
            },
            format: t.format,
            channels: (t.flags >> tex::CHANNELS_SHIFT & 15) as u8,
            mips,
            bytes: 0,
            video: None,
            sheet: (!t.frames.is_empty()).then(|| Sheet { pages, frames: t.frames.clone(), frame_size: t.frame_size, duration }),
            srv: first.0,
        })
    }

    /// Loads an ordinary picture file.
    pub fn load_image(&self, data: &[u8]) -> Result<Texture> {
        let (w, h, px) = decode_image(data)?;
        let (w32, h32) = (w as f32, h as f32);
        Ok(Texture {
            srv: self.rgba_mipped(w, h, &px)?,
            size: [w32, h32, w32, h32],
            sampling: Sampling { clamp: true, ..Default::default() },
            format: Format::Rgba8,
            channels: 0,
            mips: 32 - w.max(h).leading_zeros(),
            sheet: None,
            video: None,
            bytes: 0,
        })
    }

    /// Opens a video file as a picture that moves. Waits for its first frame, which tells the size.
    pub fn load_film(&self, path: &std::path::Path) -> Result<Texture> {
        let video = Video::open(self, From::File(path), false)?;
        video.play(true);
        let since = std::time::Instant::now();
        while !video.update(self)? {
            if since.elapsed().as_secs() > 5 {
                return Err("the video does not start".into());
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let (srv, size) = video.target().map(|t| (t.srv.clone(), [t.w as f32, t.h as f32, t.w as f32, t.h as f32])).ok_or("no picture")?;
        Ok(Texture { srv, size, sampling: Sampling { clamp: true, ..Default::default() }, format: Format::Rgba8, channels: 0, mips: 1, sheet: None, video: Some(video), bytes: 0 })
    }

    pub fn solid(&self, rgba: [u8; 4]) -> Result<Texture> {
        let srv = self.texture(1, 1, DXGI_FORMAT_R8G8B8A8_UNORM, &[(&rgba, 4)])?;
        Ok(Texture { srv, size: [1.0; 4], sampling: Sampling::default(), format: Format::Rgba8, channels: 0, mips: 1, sheet: None, video: None, bytes: 4 })
    }
}

/// Encodes RGBA pixels as PNG.
pub fn encode_png(w: u32, h: u32, rgba: &[u8]) -> Result<Vec<u8>> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let wic: IWICImagingFactory = dx!("image codecs", CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER))?;
        let stream = SHCreateMemStream(None).ok_or("out of memory")?;
        let enc = dx!("png encoder", wic.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null()))?;
        dx!("png encoder", enc.Initialize(&stream, WICBitmapEncoderNoCache))?;
        let (mut frame, mut options) = (None, None);
        dx!("png encoder", enc.CreateNewFrame(&mut frame, &mut options))?;
        let frame = frame.ok_or("png encoder")?;
        dx!("png encoder", frame.Initialize(options.as_ref()))?;
        dx!("png encoder", frame.SetSize(w, h))?;
        let mut format = GUID_WICPixelFormat32bppBGRA;
        dx!("png encoder", frame.SetPixelFormat(&mut format))?;
        let bgra: Vec<u8> = rgba.as_chunks::<4>().0.iter().flat_map(|&[r, g, b, a]| [b, g, r, a]).collect();
        dx!("png encoder", frame.WritePixels(h, w * 4, &bgra))?;
        dx!("png encoder", frame.Commit())?;
        dx!("png encoder", enc.Commit())?;
        let mut stat = Default::default();
        dx!("png encoder", stream.Stat(&mut stat, STATFLAG_NONAME))?;
        let mut out = vec![0u8; stat.cbSize as usize];
        dx!("png encoder", stream.Seek(0, STREAM_SEEK_SET, None))?;
        dx!("png encoder", stream.Read(out.as_mut_ptr().cast(), out.len() as u32, None).ok())?;
        Ok(out)
    }
}

/// How much of the stored pixels is picture. Files declare a padded size, but many store the picture
/// without its padding, and some store a smaller version of either.
fn used_size(stored: [f32; 2], image: [f32; 2], padded: [f32; 2]) -> [f32; 2] {
    let aspect = |s: [f32; 2]| s[0] / s[1].max(1.0);
    let like = |s: [f32; 2]| (aspect(stored) - aspect(s)).abs();
    if stored != padded && like(image) <= like(padded) {
        return stored;
    }
    [image[0] / padded[0] * stored[0], image[1] / padded[1] * stored[1]]
}

pub fn dxgi_format(f: Format) -> DXGI_FORMAT {
    match f {
        Format::Rgba8 => DXGI_FORMAT_R8G8B8A8_UNORM,
        Format::Rg8 => DXGI_FORMAT_R8G8_UNORM,
        Format::R8 => DXGI_FORMAT_R8_UNORM,
        Format::Bc1 => DXGI_FORMAT_BC1_UNORM,
        Format::Bc2 => DXGI_FORMAT_BC2_UNORM,
        Format::Bc3 => DXGI_FORMAT_BC3_UNORM,
        Format::Bc7 => DXGI_FORMAT_BC7_UNORM,
        Format::Rgba16F => DXGI_FORMAT_R16G16B16A16_FLOAT,
        Format::Rg16F => DXGI_FORMAT_R16G16_FLOAT,
        Format::R16F => DXGI_FORMAT_R16_FLOAT,
        Format::Rgb10A2 => DXGI_FORMAT_R10G10B10A2_UNORM,
    }
}

/// Decodes PNG, JPEG, GIF (first frame), BMP or WebP to RGBA using Windows' own codecs.
pub fn decode_image(data: &[u8]) -> Result<(u32, u32, Vec<u8>)> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let wic: IWICImagingFactory = dx!("image codecs", CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER))?;
        let stream = SHCreateMemStream(Some(data)).ok_or("out of memory")?;
        let dec = dx!("unreadable image", wic.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand))?;
        let frame = dx!("unreadable image", dec.GetFrame(0))?;
        let conv = dx!("image converter", wic.CreateFormatConverter())?;
        dx!("image converter", conv.Initialize(&frame, &GUID_WICPixelFormat32bppRGBA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom))?;
        let (mut w, mut h) = (0, 0);
        dx!("image size", conv.GetSize(&mut w, &mut h))?;
        if w == 0 || h == 0 || w > 16384 || h > 16384 {
            return Err(format!("unsupported image size {w}x{h}"));
        }
        let mut px = vec![0u8; w as usize * h as usize * 4];
        dx!("decode image", conv.CopyPixels(std::ptr::null(), w * 4, &mut px))?;
        Ok((w, h, px))
    }
}

/// A picture file the right way up.
pub struct Photo {
    /// How large it is in the file.
    pub own: [u32; 2],
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
    /// The file has it lying on its side or mirrored.
    pub turned: bool,
}

/// Decodes a picture that may be huge and that a camera may have saved on its side.
/// `scale` gets its size and says how much of that is needed; it is never made larger.
pub fn decode_photo(data: &[u8], scale: impl FnOnce([u32; 2]) -> f32) -> Result<Photo> {
    use windows::Win32::System::Com::StructuredStorage::{PROPVARIANT, PropVariantToUInt32WithDefault};
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let wic: IWICImagingFactory = dx!("image codecs", CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER))?;
        let stream = SHCreateMemStream(Some(data)).ok_or("out of memory")?;
        let dec = dx!("unreadable image", wic.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand))?;
        let frame = dx!("unreadable image", dec.GetFrame(0))?;
        let (mut w, mut h) = (0, 0);
        dx!("image size", frame.GetSize(&mut w, &mut h))?;
        if w == 0 || h == 0 || w as u64 * h as u64 > 500_000_000 {
            return Err(format!("unsupported image size {w}x{h}"));
        }
        let mut v = PROPVARIANT::default();
        let way = frame.GetMetadataQueryReader().ok().filter(|m| m.GetMetadataByName(w!("/app1/ifd/{ushort=274}"), &mut v).is_ok()).map_or(1, |_| PropVariantToUInt32WithDefault(&v, 1));
        let own = if (5..=8).contains(&way) { [h, w] } else { [w, h] };
        let f = scale(own).min(16384.0 / w.max(h) as f32);
        let smaller = |s: IWICBitmapSource| -> Result<IWICBitmapSource> {
            if f >= 1.0 {
                return Ok(s);
            }
            let c = dx!("image size", wic.CreateBitmapScaler())?;
            let size = |v: u32| ((v as f32 * f).round() as u32).max(1);
            dx!("image size", c.Initialize(&s, size(w), size(h), WICBitmapInterpolationModeFant))?;
            Ok(c.into())
        };
        // The JPEG decoder is much faster when it may leave out detail itself. Others can have formats that cannot be scaled.
        let jpeg = data.starts_with(&[0xFF, 0xD8]);
        let colors = |s: IWICBitmapSource| -> Result<IWICBitmapSource> {
            let c = dx!("image converter", wic.CreateFormatConverter())?;
            dx!("image converter", c.Initialize(&s, &GUID_WICPixelFormat32bppRGBA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom))?;
            Ok(c.into())
        };
        let source = if jpeg { frame.into() } else { colors(frame.into())? };
        // Once more, because the scaler may hand out red and blue the other way round.
        let source = colors(smaller(source)?)?;
        dx!("image size", source.GetSize(&mut w, &mut h))?;
        let mut px = vec![0u8; w as usize * h as usize * 4];
        dx!("decode image", source.CopyPixels(std::ptr::null(), w * 4, &mut px))?;
        let (w, h, rgba) = upright(w, h, px, way);
        Ok(Photo { own, w, h, rgba, turned: (2..=8).contains(&way) })
    }
}

/// Turns a picture the right way up. `way` is how EXIF numbers the eight ways to hold a camera.
fn upright(w: u32, h: u32, px: Vec<u8>, way: u32) -> (u32, u32, Vec<u8>) {
    let from = |x: u32, y: u32| match way {
        2 => (w - 1 - x, y),
        3 => (w - 1 - x, h - 1 - y),
        4 => (x, h - 1 - y),
        5 => (y, x),
        6 => (y, h - 1 - x),
        7 => (w - 1 - y, h - 1 - x),
        _ => (w - 1 - y, x),
    };
    let (tw, th) = match way {
        2..=4 => (w, h),
        5..=8 => (h, w),
        _ => return (w, h, px),
    };
    let old = px.as_chunks::<4>().0;
    let mut out = Vec::with_capacity(px.len());
    for y in 0..th {
        for x in 0..tw {
            let (sx, sy) = from(x, y);
            out.extend_from_slice(&old[sy as usize * w as usize + sx as usize]);
        }
    }
    (tw, th, out)
}

/// Makes a picture smaller until it fits, averaging what falls together.
pub fn shrink(w: u32, h: u32, px: Vec<u8>, most: u32) -> (u32, u32, Vec<u8>) {
    let f = most as f32 / w.max(h) as f32;
    if f >= 1.0 {
        return (w, h, px);
    }
    let size = |v: u32| ((v as f32 * f).round() as u32).max(1);
    let (tw, th) = (size(w), size(h));
    let span = |i: u32, from: u32, to: u32| (i as u64 * from as u64 / to as u64) as u32..(((i as u64 + 1) * from as u64).div_ceil(to as u64) as u32).min(from);
    let mut out = Vec::with_capacity((tw * th * 4) as usize);
    for y in 0..th {
        for x in 0..tw {
            let (mut sum, mut n) = ([0u32; 4], 0);
            for sy in span(y, h, th) {
                let row = (sy * w) as usize * 4;
                for p in px[row + span(x, w, tw).start as usize * 4..row + span(x, w, tw).end as usize * 4].chunks_exact(4) {
                    // See-through pixels have no colour to add.
                    (0..3).for_each(|i| sum[i] += p[i] as u32 * p[3] as u32);
                    sum[3] += p[3] as u32;
                    n += 1;
                }
            }
            let a = sum[3].max(1);
            out.extend([(sum[0] / a) as u8, (sum[1] / a) as u8, (sum[2] / a) as u8, (sum[3] / n) as u8]);
        }
    }
    (tw, th, out)
}

/// Pictures of a GIF with the milliseconds each stays, all the same size and no larger than `most`.
pub fn decode_gif(data: &[u8], most: u32, frames: usize) -> Result<(u32, u32, Vec<(Vec<u8>, u32)>)> {
    use windows::Win32::System::Com::StructuredStorage::{PROPVARIANT, PropVariantToUInt32WithDefault};
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let wic: IWICImagingFactory = dx!("image codecs", CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER))?;
        let stream = SHCreateMemStream(Some(data)).ok_or("out of memory")?;
        let dec = dx!("unreadable image", wic.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand))?;
        let read = |m: windows::core::Result<IWICMetadataQueryReader>, name: windows::core::PCWSTR| {
            let mut v = PROPVARIANT::default();
            m.ok().filter(|m| m.GetMetadataByName(name, &mut v).is_ok()).map_or(0, |_| PropVariantToUInt32WithDefault(&v, 0))
        };
        let (w, h) = (read(dec.GetMetadataQueryReader(), w!("/logscrdesc/Width")), read(dec.GetMetadataQueryReader(), w!("/logscrdesc/Height")));
        if w == 0 || h == 0 || w > 4096 || h > 4096 {
            return Err("not an animation".into());
        }
        let (mut out, mut size) = (Vec::new(), (w, h));
        let mut canvas = vec![0u8; (w * h * 4) as usize];
        for i in 0..dx!("unreadable image", dec.GetFrameCount())?.min(frames as u32) {
            let f = dx!("unreadable image", dec.GetFrame(i))?;
            let (x, y) = (read(f.GetMetadataQueryReader(), w!("/imgdesc/Left")), read(f.GetMetadataQueryReader(), w!("/imgdesc/Top")));
            let (delay, after) = (read(f.GetMetadataQueryReader(), w!("/grctlext/Delay")), read(f.GetMetadataQueryReader(), w!("/grctlext/Disposal")));
            let conv = dx!("image converter", wic.CreateFormatConverter())?;
            dx!("image converter", conv.Initialize(&f, &GUID_WICPixelFormat32bppRGBA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom))?;
            let (mut fw, mut fh) = (0, 0);
            dx!("image size", conv.GetSize(&mut fw, &mut fh))?;
            if fw > 4096 || fh > 4096 {
                return Err("unreadable image".into());
            }
            let mut px = vec![0u8; (fw * fh * 4) as usize];
            dx!("decode image", conv.CopyPixels(std::ptr::null(), fw * 4, &mut px))?;
            let before = (after == 3).then(|| canvas.clone());
            for r in 0..fh.min(h.saturating_sub(y)) {
                for c in 0..fw.min(w.saturating_sub(x)) {
                    let (a, b) = (((r * fw + c) * 4) as usize, (((r + y) * w + c + x) * 4) as usize);
                    if px[a + 3] > 0 {
                        canvas[b..b + 4].copy_from_slice(&px[a..a + 4]);
                    }
                }
            }
            let (tw, th, small) = shrink(w, h, canvas.clone(), most);
            size = (tw, th);
            // Browsers show very short delays as a tenth of a second.
            out.push((small, if delay < 2 { 100 } else { delay * 10 }));
            if let Some(b) = before {
                canvas = b;
            } else if after == 2 {
                for r in y..(y + fh).min(h) {
                    canvas[((r * w + x.min(w)) * 4) as usize..((r * w + (x + fw).min(w)) * 4) as usize].fill(0);
                }
            }
        }
        Ok((size.0, size.1, out))
    }
}

#[cfg(test)]
mod tests {
    use super::{decode_photo, encode_png, shrink, upright, used_size};

    /// The letter F in all the ways a camera can save it.
    #[test]
    fn cameras_on_their_side() {
        let read = |s: &str| s.bytes().filter(|b| *b != b' ').flat_map(|b| [b; 4]).collect::<Vec<u8>>();
        let f = read("## #. #.");
        for (way, w, stored) in [(1, 2, "## #. #."), (2, 2, "## .# .#"), (3, 2, ".# .# ##"), (4, 2, "#. #. ##"), (5, 3, "### #.."), (6, 3, "#.. ###"), (7, 3, "..# ###"), (8, 3, "### ..#")] {
            assert_eq!(upright(w, 6 / w, read(stored), way), (2, 3, f.clone()), "{way}");
        }
    }

    #[test]
    fn photos() {
        // 24x16, red on the left half, and the note that it has to be turned to the right.
        let p = decode_photo(include_bytes!("turned.jpg"), |_| 1.0).unwrap();
        assert_eq!((p.own, p.w, p.h, p.turned), ([16, 24], 16, 24, true));
        let red = |y: usize| p.rgba[(y * 16 + 8) * 4] > 200;
        assert!(red(3) && !red(20));
        let png = encode_png(400, 200, &[200, 100, 50, 255].repeat(400 * 200)).unwrap();
        let p = decode_photo(&png, |[w, _]| 100.0 / w as f32).unwrap();
        assert_eq!((p.own, p.w, p.h, p.rgba.len(), p.turned), ([400, 200], 100, 50, 100 * 50 * 4, false));
        assert_eq!(p.rgba[..4], [200, 100, 50, 255]);
        assert_eq!(decode_photo(&png, |_| 9.0).unwrap().w, 400);
        assert!(decode_photo(&png[..60], |_| 1.0).is_err() && decode_photo(b"nothing", |_| 1.0).is_err());
    }

    #[test]
    fn smaller() {
        let px: Vec<u8> = (0..16).flat_map(|i| [if i % 4 < 2 { 200 } else { 100 }, 0, 0, 255]).collect();
        assert_eq!(shrink(4, 4, px.clone(), 2), (2, 2, [200u8, 0, 0, 255, 100, 0, 0, 255].repeat(2)));
        assert_eq!(shrink(4, 4, px.clone(), 4).2, px);
        assert_eq!(shrink(300, 7, vec![9; 300 * 7 * 4], 100).0, 100);
    }

    #[test]
    fn padding() {
        assert_eq!(used_size([4096.0, 2048.0], [2560.0, 1440.0], [4096.0, 2048.0]), [2560.0, 1440.0]);
        assert_eq!(used_size([2560.0, 1440.0], [2560.0, 1440.0], [4096.0, 2048.0]), [2560.0, 1440.0]);
        assert_eq!(used_size([1024.0, 1024.0], [512.0, 512.0], [1024.0, 1024.0]), [512.0, 512.0]);
        assert_eq!(used_size([2048.0, 1024.0], [2560.0, 1440.0], [4096.0, 2048.0]), [1280.0, 720.0]);
    }
}
