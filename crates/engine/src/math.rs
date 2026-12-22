//! Row-vector math, matching how wallpaper shaders multiply: `mul(vector, matrix)`.

pub type V3 = [f32; 3];

/// Rows are contiguous; translation sits in elements 12..15.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct M4(pub [f32; 16]);

pub fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
pub fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub fn scale(a: V3, s: f32) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}
pub fn mul(a: V3, b: V3) -> V3 {
    [a[0] * b[0], a[1] * b[1], a[2] * b[2]]
}
pub fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
pub fn length(a: V3) -> f32 {
    dot(a, a).sqrt()
}
pub fn normalize(a: V3) -> V3 {
    let l = length(a);
    if l > 1e-12 { scale(a, 1.0 / l) } else { a }
}
pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}
pub fn lerp3(a: V3, b: V3, t: f32) -> V3 {
    [lerp(a[0], b[0], t), lerp(a[1], b[1], t), lerp(a[2], b[2], t)]
}

impl Default for M4 {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl M4 {
    pub const IDENTITY: Self = Self([1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.]);

    pub fn translate(t: V3) -> Self {
        let mut m = Self::IDENTITY;
        m.0[12..15].copy_from_slice(&t);
        m
    }

    pub fn scale(s: V3) -> Self {
        let mut m = Self::IDENTITY;
        (m.0[0], m.0[5], m.0[10]) = (s[0], s[1], s[2]);
        m
    }

    /// Rotation by Euler angles in radians, applied X, then Y, then Z.
    pub fn euler(a: V3) -> Self {
        let ((sx, cx), (sy, cy), (sz, cz)) = (a[0].sin_cos(), a[1].sin_cos(), a[2].sin_cos());
        let x = Self([1., 0., 0., 0., 0., cx, sx, 0., 0., -sx, cx, 0., 0., 0., 0., 1.]);
        let y = Self([cy, 0., -sy, 0., 0., 1., 0., 0., sy, 0., cy, 0., 0., 0., 0., 1.]);
        let z = Self([cz, sz, 0., 0., -sz, cz, 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.]);
        x.then(&y).then(&z)
    }

    pub fn trs(t: V3, angles: V3, s: V3) -> Self {
        let mut m = Self::euler(angles);
        for (row, s) in s.into_iter().enumerate() {
            for v in &mut m.0[row * 4..row * 4 + 3] {
                *v *= s;
            }
        }
        m.0[12..15].copy_from_slice(&t);
        m
    }

    /// Applies `self` first, then `next`.
    pub fn then(&self, next: &Self) -> Self {
        let (a, b) = (&self.0, &next.0);
        Self(std::array::from_fn(|i| {
            let (r, c) = (i / 4 * 4, i % 4);
            a[r] * b[c] + a[r + 1] * b[c + 4] + a[r + 2] * b[c + 8] + a[r + 3] * b[c + 12]
        }))
    }

    pub fn transform(&self, v: [f32; 4]) -> [f32; 4] {
        let m = &self.0;
        std::array::from_fn(|c| v[0] * m[c] + v[1] * m[c + 4] + v[2] * m[c + 8] + v[3] * m[c + 12])
    }

    pub fn point(&self, v: V3) -> V3 {
        let r = self.transform([v[0], v[1], v[2], 1.0]);
        [r[0], r[1], r[2]]
    }

    pub fn dir(&self, v: V3) -> V3 {
        let r = self.transform([v[0], v[1], v[2], 0.0]);
        [r[0], r[1], r[2]]
    }

    pub fn translation(&self) -> V3 {
        [self.0[12], self.0[13], self.0[14]]
    }

    pub fn row(&self, r: usize) -> V3 {
        [self.0[r * 4], self.0[r * 4 + 1], self.0[r * 4 + 2]]
    }

    pub fn inverse(&self) -> Self {
        // Gauss-Jordan with partial pivoting, in f64 because scene units reach the tens of thousands.
        let mut a = [[0f64; 8]; 4];
        for r in 0..4 {
            for c in 0..4 {
                a[r][c] = self.0[r * 4 + c] as f64;
            }
            a[r][4 + r] = 1.0;
        }
        for i in 0..4 {
            let p = (i..4).max_by(|&x, &y| a[x][i].abs().total_cmp(&a[y][i].abs())).unwrap();
            a.swap(i, p);
            let d = a[i][i];
            if d.abs() < 1e-20 {
                return Self::IDENTITY;
            }
            a[i].iter_mut().for_each(|v| *v /= d);
            for r in (0..4).filter(|&r| r != i) {
                let f = a[r][i];
                let row = a[i];
                a[r].iter_mut().zip(row).for_each(|(v, p)| *v -= f * p);
            }
        }
        Self(std::array::from_fn(|i| a[i / 4][4 + i % 4] as f32))
    }

    /// Orthographic projection to Direct3D clip space (y up, z 0..1).
    pub fn ortho(w: f32, h: f32, near: f32, far: f32) -> Self {
        let d = far - near;
        Self([2. / w, 0., 0., 0., 0., 2. / h, 0., 0., 0., 0., -1. / d, 0., 0., 0., -near / d, 1.])
    }

    pub fn perspective(fov_y: f32, aspect: f32, near: f32, far: f32) -> Self {
        let f = 1.0 / (fov_y * 0.5).tan();
        let q = far / (near - far);
        Self([f / aspect, 0., 0., 0., 0., f, 0., 0., 0., 0., q, -1., 0., 0., q * near, 0.])
    }

    /// Right-handed view matrix looking along -z of the camera.
    pub fn look_at(eye: V3, center: V3, up: V3) -> Self {
        let z = normalize(sub(eye, center));
        let x = normalize(cross(up, z));
        let y = cross(z, x);
        Self([
            x[0], y[0], z[0], 0., x[1], y[1], z[1], 0., x[2], y[2], z[2], 0., -dot(x, eye), -dot(y, eye), -dot(z, eye), 1.,
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inverse_and_order() {
        let m = M4::trs([1900.0, -40.0, 7.0], [0.3, -1.1, 2.0], [2.0, 0.5, 3.0]);
        let i = m.then(&m.inverse());
        assert!(i.0.iter().zip(M4::IDENTITY.0).all(|(a, b)| (a - b).abs() < 1e-3), "{i:?}");
        // Scale, then rotate 90 degrees around z, then move.
        let m = M4::trs([10.0, 0.0, 0.0], [0.0, 0.0, std::f32::consts::FRAC_PI_2], [2.0, 1.0, 1.0]);
        let p = m.point([1.0, 0.0, 0.0]);
        assert!((p[0] - 10.0).abs() < 1e-5 && (p[1] - 2.0).abs() < 1e-5, "{p:?}");
    }

    #[test]
    fn projections_keep_the_viewed_point_centred() {
        let v = M4::look_at([5.0, 6.0, 1.0], [5.0, 6.0, 0.0], [0.0, 1.0, 0.0]);
        let c = v.then(&M4::ortho(100.0, 50.0, -1000.0, 1000.0)).transform([55.0, 6.0, 0.0, 1.0]);
        assert!((c[0] - 1.0).abs() < 1e-4 && c[1].abs() < 1e-4 && (0.0..=1.0).contains(&c[2]), "{c:?}");
        let c = v.then(&M4::perspective(1.0, 2.0, 0.1, 100.0)).transform([5.0, 6.0, -9.0, 1.0]);
        assert!(c[0].abs() < 1e-4 && c[3] > 0.0 && (0.0..=1.0).contains(&(c[2] / c[3])), "{c:?}");
    }
}
