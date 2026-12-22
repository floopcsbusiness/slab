//! Scene lights and the lighting function shaders ask for with `#require LightingV1`.
use crate::math::{V3, scale};

const MAX: usize = 8;

/// Runs over all lights with the per-light formulas from the shared shader headers.
pub const SHADER: &str = "
uniform vec4 g_SlabLights[32];
uniform float g_SlabLightCount;
vec3 PerformLighting_V1(vec3 p, vec3 albedo, vec3 n, vec3 v, vec3 tint, vec3 f0, float roughness, float metallic) {
	vec3 sum = CAST3(0.0);
	for (int i = 0; i < int(g_SlabLightCount); i++) {
		vec4 a = g_SlabLights[i * 4];
		vec4 c = g_SlabLights[i * 4 + 1];
		vec4 d = g_SlabLights[i * 4 + 2];
		vec4 e = g_SlabLights[i * 4 + 3];
		if (a.w == 2.0) {
			sum += ComputePBRLightShadowInfinite(n, -d.xyz, v, albedo, c.rgb, tint, f0, roughness, metallic, 1.0);
			continue;
		}
		vec3 l = a.w == 3.0 ? PointSegmentDelta(p, a.xyz, e.xyz) : a.xyz - p;
		float cone = a.w == 1.0 ? smoothstep(e.y, e.x, dot(normalize(-l), d.xyz)) : 1.0;
		sum += ComputePBRLightShadow(n, l, v, albedo, c.rgb * cone, c.w, d.w, tint, f0, roughness, metallic, 1.0);
	}
	return sum;
}
vec3 PerformLighting_V1(vec3 p, vec3 shadowPos, float bias, vec3 albedo, vec3 n, vec3 v, vec3 tint, vec3 f0, float roughness, float metallic) {
	return PerformLighting_V1(p, albedo, n, v, tint, f0, roughness, metallic);
}
";

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Point,
    Spot,
    Directional,
    Tube,
}

pub struct Light {
    /// `None` for lights from older scenes, which only four-light shaders see.
    pub kind: Option<Kind>,
    pub position: V3,
    pub end: V3,
    pub direction: V3,
    pub color: V3,
    pub intensity: f32,
    pub radius: f32,
    pub exponent: f32,
    /// Inner and outer cone angles in degrees.
    pub cone: [f32; 2],
}

/// Light values in the layouts shaders expect.
#[derive(Default)]
pub struct Lights {
    pub position: [f32; 12],
    pub color_radius: [f32; 16],
    pub premultiplied: [f32; 12],
    all: Vec<f32>,
    count: [f32; 1],
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Field {
    All,
    Count,
}

impl Field {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "g_SlabLights" => Some(Self::All),
            "g_SlabLightCount" => Some(Self::Count),
            _ => None,
        }
    }
}

impl Lights {
    pub fn new(lights: &[Light]) -> Self {
        let mut o = Self::default();
        for (i, l) in lights.iter().filter(|l| l.kind.is_none()).take(4).enumerate() {
            let c = scale(l.color, l.intensity);
            o.position[i * 3..i * 3 + 3].copy_from_slice(&l.position);
            o.color_radius[i * 4..i * 4 + 3].copy_from_slice(&c);
            o.color_radius[i * 4 + 3] = l.radius;
            // These shaders divide by the squared distance, so the radius sets where a light reaches full strength.
            let c = scale(c, l.radius * l.radius);
            for (k, v) in c.into_iter().enumerate() {
                // The fourth light is spread over the unused components of the first three.
                o.premultiplied[if i < 3 { i * 4 + k } else { k * 4 + 3 }] = v;
            }
        }
        for (l, kind) in lights.iter().filter_map(|l| Some((l, l.kind?))).take(MAX) {
            let c = scale(l.color, l.intensity);
            let cos = |deg: f32| (deg * 0.5).to_radians().cos();
            o.all.extend([l.position[0], l.position[1], l.position[2], kind as u8 as f32]);
            o.all.extend([c[0], c[1], c[2], l.radius.max(1e-3)]);
            o.all.extend([l.direction[0], l.direction[1], l.direction[2], l.exponent]);
            o.all.extend(if kind == Kind::Tube { [l.end[0], l.end[1], l.end[2], 0.0] } else { [cos(l.cone[0]), cos(l.cone[1]), 0.0, 0.0] });
            o.count[0] += 1.0;
        }
        o
    }

    pub fn field(&self, f: Field) -> &[f32] {
        match f {
            Field::All => &self.all,
            Field::Count => &self.count,
        }
    }
}
