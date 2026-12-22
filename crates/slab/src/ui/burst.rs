//! The change from one look to another: the window falls apart into particles, they gather in a glowing ball, and out of that comes the new window.
use egui::{Color32, Pos2, Rgba};
use engine::gfx::{Gpu, Sampling, Target};
use engine::shader::Cache;
use formats::Result;
use windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::core::s;

/// What can be chosen for how long it takes.
pub const SECONDS: std::ops::RangeInclusive<f64> = 0.4..=4.0;
/// All of it at its normal speed, in seconds, and when the ball bursts. The shaders know the second one.
const TIME: f32 = 1.4;
const BOOM: f32 = 0.72;
/// Particles that belong to nothing: they fill the ball and fly off.
const SPARKS: u32 = 14000;
/// More pieces than this would be too much for a small graphics chip.
const PIECES: f32 = 110000.0;

const SHARED: &str = "
cbuffer C : register(b0) { float4 size; float4 ball; float4 start; float4 old; float4 paper; float4 glow; float4 hot; };
// size: width, height, side of a piece, pieces in a row. ball: middle, radius, seconds. start: where it was clicked, pieces, pixels per point.
SamplerState smooth : register(s0); Texture2D before : register(t0); Texture2D after : register(t1);
static const float BOOM = 0.72;
struct Out { float4 at : SV_Position; float2 q : TEXCOORD0; float2 uv : TEXCOORD1; nointerpolation float4 color : COLOR0; nointerpolation float2 k : TEXCOORD2; };
";

const PIECE: &str = "
float rnd(uint i, uint k) {
    uint s = i * 747796405u + k * 2654435769u + 2891336453u;
    s = ((s >> ((s >> 28) + 4u)) ^ s) * 277803737u;
    return float((s >> 22) ^ s) / 4294967296.0;
}
Out main(uint v : SV_VertexID, uint i : SV_InstanceID) {
    Out o = (Out)0;
    float t = ball.w, px = start.w, wide = length(size.xy);
    bool early = t < BOOM, spark = i >= (uint)start.z;
    float2 corner = float2(v == 1 || v == 2 || v == 4, v == 2 || v == 4 || v == 5) * 2 - 1;
    float a = rnd(i, 1), b = rnd(i, 2), c = rnd(i, 3), d = rnd(i, 4), tint = rnd(i, 5);

    // Its place in the ball, which turns around a leaning axis and draws in before it bursts.
    float z = a * 2 - 1, turn = b * 6.2832 + t * (5 + 3 * c) + t * t * 3, flat = sqrt(1 - z * z);
    float3 dir = float3(flat * cos(turn), z, flat * sin(turn)) * pow(d, 0.4);
    dir.xy = float2(dir.x * 0.92 - dir.y * 0.39, dir.x * 0.39 + dir.y * 0.92);
    float tight = 1 + 0.06 * sin(t * 22) - 0.42 * smoothstep(0.58, BOOM, t);
    float2 there = ball.xy + dir.xy * ball.z * tight * (1 + 0.22 * dir.z);
    float near = 0.75 + 0.45 * dir.z;
    float dot = px * (0.8 + 1.1 * c * c), k = 0, light = 1;
    float2 pos, home = 0;
    float3 color;

    if (spark) {
        color = lerp(glow.rgb, hot.rgb, tint * 0.8);
        if (early) {
            float x = smoothstep(0.12 + 0.2 * b, 0.42 + 0.16 * b, t);
            pos = ball.xy + (there - ball.xy) * (1 + 3 * (1 - x) * (1 - x));
            light = x * near;
        } else {
            float u = t - BOOM;
            float2 way = normalize(there - ball.xy + (float2(c, d) - 0.5) * ball.z * 0.6 + 0.001);
            pos = there + way * wide * (0.02 + 0.6 * b) * (1 - exp(-5 * u)) + float2(0, 60 * px * u * u);
            light = 1 - smoothstep(0.12 + 0.2 * a, 0.35 + 0.25 * a, u);
            dot *= 1.3 * (0.4 + 0.6 * light);
        }
    } else {
        uint row = (uint)size.w;
        home = (float2(i % row, i / row) + 0.5) * size.z;
        float level = log2(size.z);
        float3 seen = early ? before.SampleLevel(smooth, home / size.xy, level).rgb : after.SampleLevel(smooth, home / size.xy, level).rgb;
        float3 under = early ? old.rgb : paper.rgb, off = seen - under;
        float strong = max(abs(off.r), max(abs(off.g), abs(off.b)));
        // Nothing but background.
        if (strong < 0.01) { o.at = float4(2, 2, 0, 1); return o; }
        // Thin lines and text would give pale dots.
        color = saturate(under + off * clamp(0.55 / strong, 1, 6));
        if (early) {
            float x = saturate((t - 0.17 * length(home - start.xy) / wide - 0.05 * a) / 0.36);
            float e = x * x * (3 - 2 * x);
            float2 rel = ball.xy - home;
            pos = lerp(home, there, e) + float2(-rel.y, rel.x) * sin(3.1416 * e) * (0.16 + 0.3 * b) + (float2(c, d) - 0.5) * 46 * px * sin(3.1416 * saturate(x * 1.6));
            k = 1 - smoothstep(0, 0.2, x);
            color = lerp(color, lerp(glow.rgb, hot.rgb, tint * 0.8), 0.92 * e * e);
            light = lerp(1, near, e);
        } else {
            float x = saturate((t - BOOM) / (0.4 + 0.12 * a + 0.12 * length(home - ball.xy) / wide));
            float u = 1 - pow(1 - x, 2.6);
            float2 way = normalize(there - ball.xy + (home - ball.xy) * 0.35 + 0.001);
            float2 out1 = ball.xy + way * wide * (0.12 + 0.42 * b);
            pos = lerp(lerp(there, out1, u), lerp(out1, home, u), u);
            k = smoothstep(0.72, 1, x);
            color = lerp(lerp(glow.rgb, hot.rgb, tint * 0.8), color, smoothstep(0.05, 0.6, x));
            light = lerp(near, 1, smoothstep(0, 0.4, x));
        }
    }
    float half1 = lerp(dot * 2.6, size.z / 2, k);
    pos += corner * half1;
    o.at = float4(pos.x / size.x * 2 - 1, 1 - pos.y / size.y * 2, 0, 1);
    o.q = corner; o.uv = (home + corner * size.z / 2) / size.xy; o.color = float4(color, light); o.k = float2(k, early);
    return o;
}";

const DOT: &str = "
float4 main(Out i) : SV_Target {
    // A small disc with a glow around it. At rest it is the piece of the picture itself.
    float r = length(i.q), disc = 1 - smoothstep(0.26, 0.46, r), halo = 0.3 * pow(saturate(1 - r), 2);
    float a = saturate(disc + halo) * i.color.a;
    float4 dots = float4(i.color.rgb * a, a * lerp(1, disc, hot.a));
    float3 own = i.k.y > 0.5 ? before.SampleLevel(smooth, i.uv, 0).rgb : after.SampleLevel(smooth, i.uv, 0).rgb;
    return lerp(dots, float4(own, 1), i.k.x);
}";

const FULL: &str = "
Out main(uint v : SV_VertexID) {
    Out o = (Out)0;
    o.at = float4(v == 1 ? 3 : -1, v == 2 ? -3 : 1, 0, 1);
    return o;
}";

/// What lies behind the particles: the background, which changes with the wave of the burst, and the light of the ball.
const SKY: &str = "
float4 main(Out i) : SV_Target {
    float t = ball.w, d = length(i.at.xy - ball.xy), wide = length(size.xy), u = saturate((t - BOOM) / 0.45);
    float wave = wide * 1.1 * (1 - pow(1 - u, 2.2)), soft = 26 * start.w;
    float3 c = t < BOOM ? old.rgb : lerp(paper.rgb, old.rgb, smoothstep(wave - soft, wave + soft, d) * (u < 1));
    float power = smoothstep(0.1, 0.58, t) * (1 + 0.6 * smoothstep(0.62, BOOM, t)) * (1 - smoothstep(BOOM, BOOM + 0.38, t));
    float big = ball.z * (1 + 2.2 * smoothstep(BOOM, BOOM + 0.3, t));
    float ring = t < BOOM ? 0 : exp(-pow((d - wave) / (soft * 1.6), 2)) * pow(1 - u, 1.5);
    c = lerp(c, glow.rgb, saturate(0.75 * power * exp(-d / (big * 0.9)) + 0.55 * ring));
    c = lerp(c, lerp(glow.rgb, 1, 0.85), saturate(0.72 * power * exp(-pow(d / (big * 0.6), 2))));
    // Without a little noise the soft light shows steps.
    float n = frac(sin(dot(i.at.xy, float2(12.9898, 78.233))) * 43758.5453) - 0.5;
    return float4(c + n / 255 * saturate(power + ring), 1);
}";

struct Program {
    piece: (ID3D11VertexShader, ID3D11PixelShader),
    sky: (ID3D11VertexShader, ID3D11PixelShader),
    numbers: ID3D11Buffer,
}

impl Program {
    fn new(gpu: &Gpu, cache: &Cache) -> Result<Self> {
        let pair = |v: &str, p: &str| -> Result<_> {
            let (v, p) = (cache.compile(&format!("{SHARED}{v}"), s!("vs_5_0"))?, cache.compile(&format!("{SHARED}{p}"), s!("ps_5_0"))?);
            let (mut vs, mut ps) = (None, None);
            unsafe {
                gpu.dev.CreateVertexShader(&v, None, Some(&mut vs)).map_err(|e| e.to_string())?;
                gpu.dev.CreatePixelShader(&p, None, Some(&mut ps)).map_err(|e| e.to_string())?;
            }
            Ok((vs.ok_or("particles")?, ps.ok_or("particles")?))
        };
        Ok(Self { piece: pair(PIECE, DOT)?, sky: pair(FULL, SKY)?, numbers: gpu.dynamic_buffer(7 * 16, D3D11_BIND_CONSTANT_BUFFER)? })
    }
}

pub struct Burst {
    program: Program,
    before: Target,
    /// The new window is drawn here in the meantime.
    pub after: Target,
    paper: Color32,
    accent: Color32,
    click: Pos2,
    /// The first picture of a new look takes longest, so the time only runs from the one after it.
    began: Option<f64>,
    /// How much faster than normal.
    speed: f32,
    pictures: u32,
}

impl Burst {
    /// `shown` is the window as it is now.
    pub fn new(gpu: &Gpu, cache: &Cache, shown: &Target, paper: Color32, accent: Color32, click: Pos2, seconds: f32) -> Result<Self> {
        let speed = TIME / seconds.clamp(*SECONDS.start() as f32, *SECONDS.end() as f32);
        let make = || gpu.target(shown.w, shown.h, DXGI_FORMAT_B8G8R8A8_UNORM, true);
        let (program, before, after) = (Program::new(gpu, cache)?, make()?, make()?);
        unsafe {
            gpu.ctx.CopySubresourceRegion(&before.tex, 0, 0, 0, 0, &shown.tex, 0, None);
            gpu.ctx.GenerateMips(&before.srv);
        }
        Ok(Self { program, before, after, paper, accent, click, began: None, speed, pictures: 0 })
    }


    /// How far it is at a time, or nothing when it is over.
    pub fn at(&mut self, now: f64) -> Option<f32> {
        self.pictures += 1;
        if self.pictures == 1 {
            return Some(0.0);
        }
        let t = (now - *self.began.get_or_insert(now)) as f32 * self.speed;
        (t < TIME).then_some(t)
    }

    /// Whether the old window is still what one sees.
    pub fn old(t: f32) -> bool {
        t < BOOM
    }

    pub fn draw(&self, gpu: &Gpu, blend: &ID3D11BlendState, onto: &Target, t: f32, scale: f32, paper: Color32, accent: Color32) {
        let (w, h) = (onto.w as f32, onto.h as f32);
        let side = (w * h / PIECES).sqrt().max(4.0 * scale).ceil();
        let (row, rows) = ((w / side).ceil(), (h / side).ceil());
        let plain = |c: Color32| c.to_array().map(|v| v as f32 / 255.0);
        let glow = egui::lerp(Rgba::from(self.accent)..=Rgba::from(accent), (t / BOOM).clamp(0.0, 1.0));
        // On a light background light cannot be added, only colour.
        let dark = |c: Color32| super::kit::is_dark(c) as u8 as f32;
        let dark = egui::lerp(dark(self.paper)..=dark(paper), ((t - BOOM) / 0.14).clamp(0.0, 1.0));
        let most = |to: Rgba, share: f32| egui::lerp(glow..=to, share);
        let mut hot = plain(egui::lerp(most(Rgba::WHITE, 0.6)..=most(Rgba::WHITE, 0.75), dark).into());
        hot[3] = dark;
        let click = self.click * scale;
        let numbers = [[w, h, side, row], [w / 2.0, h / 2.0, w.min(h) * 0.25, t], [click.x, click.y, row * rows, scale], plain(self.paper), plain(paper), plain(glow.into()), hot];
        gpu.write(&self.program.numbers, &numbers);
        gpu.forget();
        let c = &gpu.ctx;
        unsafe {
            gpu.bind_target(onto, None);
            c.GenerateMips(&self.after.srv);
            c.IASetInputLayout(None);
            c.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            c.OMSetBlendState(blend, None, u32::MAX);
            c.OMSetDepthStencilState(None, 0);
            c.RSSetState(&gpu.raster(false, false));
            let numbers = [Some(self.program.numbers.clone())];
            c.VSSetConstantBuffers(0, Some(&numbers));
            c.PSSetConstantBuffers(0, Some(&numbers));
            let pictures = [Some(self.before.srv.clone()), Some(self.after.srv.clone())];
            let sampler = [Some(gpu.sampler(Sampling { clamp: true, ..Default::default() }))];
            c.VSSetShaderResources(0, Some(&pictures));
            c.PSSetShaderResources(0, Some(&pictures));
            c.VSSetSamplers(0, Some(&sampler));
            c.PSSetSamplers(0, Some(&sampler));
            c.VSSetShader(&self.program.sky.0, None);
            c.PSSetShader(&self.program.sky.1, None);
            c.Draw(3, 0);
            c.VSSetShader(&self.program.piece.0, None);
            c.PSSetShader(&self.program.piece.1, None);
            c.DrawInstanced(6, (row * rows) as u32 + SPARKS, 0, 0);
            // The new window is drawn to again before the next picture.
            c.VSSetShaderResources(0, Some(&[const { None }; 2]));
            c.PSSetShaderResources(0, Some(&[const { None }; 2]));
        }
        gpu.forget();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shaders_compile_and_agree() {
        assert!(SHARED.contains(&format!("BOOM = {BOOM};")) && BOOM < TIME);
        let cache = Cache { dir: None };
        for (code, target) in [(PIECE, s!("vs_5_0")), (FULL, s!("vs_5_0")), (DOT, s!("ps_5_0")), (SKY, s!("ps_5_0"))] {
            cache.compile(&format!("{SHARED}{code}"), target).unwrap();
        }
    }
}
