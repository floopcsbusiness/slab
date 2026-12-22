//! Small random and noise helpers for particles and scripts.

#[derive(Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }
    pub fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 32) as u32
    }
    /// 0..1
    pub fn unit(&mut self) -> f32 {
        (self.next() >> 8) as f32 / (1 << 24) as f32
    }
    pub fn range(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.unit()
    }
}

fn mix(mut h: u32) -> u32 {
    h ^= h >> 16;
    h = h.wrapping_mul(0x7FEB_352D);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846C_A68B);
    h ^ (h >> 16)
}

/// A fixed random number (0..1) belonging to a seed, so particles need not store one per effect.
pub fn fixed(seed: u32, n: u32) -> f32 {
    (mix(seed ^ mix(n.wrapping_mul(0x9E37_79B9) ^ 0x5bd1)) >> 8) as f32 / (1 << 24) as f32
}

/// Ken Perlin's usual shuffled table.
const TABLE: [u8; 256] = [
    151, 160, 137, 91, 90, 15, 131, 13, 201, 95, 96, 53, 194, 233, 7, 225, 140, 36, 103, 30, 69, 142, 8, 99, 37, 240, 21, 10, 23, 190, 6, 148,
    247, 120, 234, 75, 0, 26, 197, 62, 94, 252, 219, 203, 117, 35, 11, 32, 57, 177, 33, 88, 237, 149, 56, 87, 174, 20, 125, 136, 171, 168, 68, 175,
    74, 165, 71, 134, 139, 48, 27, 166, 77, 146, 158, 231, 83, 111, 229, 122, 60, 211, 133, 230, 220, 105, 92, 41, 55, 46, 245, 40, 244, 102, 143, 54,
    65, 25, 63, 161, 1, 216, 80, 73, 209, 76, 132, 187, 208, 89, 18, 169, 200, 196, 135, 130, 116, 188, 159, 86, 164, 100, 109, 198, 173, 186, 3, 64,
    52, 217, 226, 250, 124, 123, 5, 202, 38, 147, 118, 126, 255, 82, 85, 212, 207, 206, 59, 227, 47, 16, 58, 17, 182, 189, 28, 42, 223, 183, 170, 213,
    119, 248, 152, 2, 44, 154, 163, 70, 221, 153, 101, 155, 167, 43, 172, 9, 129, 22, 39, 253, 19, 98, 108, 110, 79, 113, 224, 232, 178, 185, 112, 104,
    218, 246, 97, 228, 251, 34, 242, 193, 238, 210, 144, 12, 191, 179, 162, 241, 81, 51, 145, 235, 249, 14, 239, 107, 49, 192, 214, 31, 181, 199, 106, 157,
    184, 84, 204, 176, 115, 121, 50, 45, 127, 4, 150, 254, 138, 236, 205, 93, 222, 114, 67, 29, 24, 72, 243, 141, 128, 195, 78, 66, 215, 61, 156, 180,
];

fn table(i: i32) -> i32 {
    TABLE[(i & 255) as usize] as i32
}

/// Stefan Gustavson's public domain simplex noise along a line, roughly -1..1.
pub fn simplex1(x: f32) -> f32 {
    let i = x.floor();
    let one = |i: i32, x: f32| {
        let h = table(i) & 15;
        let slope = (1 + (h & 7)) as f32 * if h & 8 != 0 { -1.0 } else { 1.0 };
        (1.0 - x * x).powi(4) * slope * x
    };
    0.395 * (one(i as i32, x - i) + one(i as i32 + 1, x - i - 1.0))
}

/// The same in space.
pub fn simplex3([x, y, z]: [f32; 3]) -> f32 {
    const EDGES: [[f32; 3]; 12] = [
        [1.0, 1.0, 0.0], [-1.0, 1.0, 0.0], [1.0, -1.0, 0.0], [-1.0, -1.0, 0.0], [1.0, 0.0, 1.0], [-1.0, 0.0, 1.0],
        [1.0, 0.0, -1.0], [-1.0, 0.0, -1.0], [0.0, 1.0, 1.0], [0.0, -1.0, 1.0], [0.0, 1.0, -1.0], [0.0, -1.0, -1.0],
    ];
    let s = (x + y + z) / 3.0;
    let cell = [x + s, y + s, z + s].map(|v| v.floor() as i32);
    let t = (cell[0] + cell[1] + cell[2]) as f32 / 6.0;
    let d = [x - cell[0] as f32 + t, y - cell[1] as f32 + t, z - cell[2] as f32 + t];
    let (a, b) = match (d[0] >= d[1], d[1] >= d[2], d[0] >= d[2]) {
        (true, true, _) => ([1, 0, 0], [1, 1, 0]),
        (true, false, true) => ([1, 0, 0], [1, 0, 1]),
        (true, false, false) => ([0, 0, 1], [1, 0, 1]),
        (false, false, _) => ([0, 0, 1], [0, 1, 1]),
        (false, true, false) => ([0, 1, 0], [0, 1, 1]),
        (false, true, true) => ([0, 1, 0], [1, 1, 0]),
    };
    let mut sum = 0.0;
    for (n, o) in [[0, 0, 0], a, b, [1, 1, 1]].into_iter().enumerate() {
        let r: [f32; 3] = std::array::from_fn(|k| d[k] - o[k] as f32 + n as f32 / 6.0);
        let near = 0.6 - r[0] * r[0] - r[1] * r[1] - r[2] * r[2];
        if near > 0.0 {
            // The original hashes the last corner without stepping its third index. Particles only drift alike if this does too.
            let last = if n == 3 { 0 } else { o[2] };
            let g = EDGES[table(cell[0] + o[0] + table(cell[1] + o[1] + table(cell[2] + last))) as usize % 12];
            sum += near.powi(4) * (g[0] * r[0] + g[1] * r[1] + g[2] * r[2]);
        }
    }
    32.0 * sum
}

/// Three channels, taken from the same noise with its axes turned.
pub fn simplex_v3([x, y, z]: [f32; 3]) -> [f32; 3] {
    [simplex3([x, y, z]), simplex3([z, x, y]), simplex3([y, z, x])]
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Values checked against several hundred recorded particle paths of the original.
    #[test]
    fn matches_the_original() {
        for (p, want) in [([0.30, 0.15, 0.00], 0.8340), ([-1.70, 2.20, 0.40], -0.0789), ([5.31, -3.30, -9.80], 0.0426), ([0.90, 0.90, 0.90], -0.6809), ([-0.20, -0.40, -0.70], 0.2335)] {
            assert!((simplex3(p) - want).abs() < 2e-3, "{p:?} {} {want}", simplex3(p));
        }
        for (x, want) in [(0.1, 0.3031), (1.1, 0.0389), (2.1, -0.0740), (3.1, -0.1504), (-4.35, -0.5701), (77.7, -0.6372)] {
            assert!((simplex1(x) - want).abs() < 2e-3, "{x} {} {want}", simplex1(x));
        }
    }
    #[test]
    fn random_is_even() {
        let mut r = Rng::new(3);
        let mean = (0..10000).map(|_| r.unit()).sum::<f32>() / 1e4;
        assert!((mean - 0.5).abs() < 0.02);
        assert!(((0..2000).map(|i| fixed(i, 3)).sum::<f32>() / 2000.0 - 0.5).abs() < 0.03);
    }
}
