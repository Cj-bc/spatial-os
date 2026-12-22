//! Realistic-looking weather scenery for volume apps: smooth meshes whose light is baked
//! into their vertex colours, so they look the same on every host whether or not it
//! lights volumes. Every vertex this crate writes is unlit (its normal is zero).
//!
//! Colours are worked out in linear light and stored as sRGB. Nothing here knows about
//! WIT: the apps turn a [`Builder`] into their `mesh` record.

pub mod noise;
pub mod shapes;
pub mod sky;
pub mod sun;
pub mod weather;

pub use shapes::*;
pub use weather::{Condition, Weather};

pub type V3 = [f32; 3];
/// A colour in linear light, components from 0 up (above 1 is brighter than white).
pub type Linear = [f32; 3];

pub fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
pub fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub fn scale(a: V3, s: f32) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}
pub fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
pub fn length(a: V3) -> f32 {
    dot(a, a).sqrt()
}
pub fn normalize(a: V3) -> V3 {
    let l = length(a);
    if l > 0.0 { scale(a, 1.0 / l) } else { a }
}
pub fn mix(a: Linear, b: Linear, t: f32) -> Linear {
    let t = t.clamp(0.0, 1.0);
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}
pub fn mul(a: Linear, b: Linear) -> Linear {
    [a[0] * b[0], a[1] * b[1], a[2] * b[2]]
}

/// An sRGB byte colour, as artists pick them, in linear light.
pub fn srgb(r: u8, g: u8, b: u8) -> Linear {
    [r, g, b].map(|c| {
        let c = f32::from(c) / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    })
}

/// Linear light back to sRGB bytes. Bright light rolls off gently instead of clipping,
/// so a lit cloud keeps a little shape.
pub fn to_srgb(c: Linear, alpha: f32) -> [u8; 4] {
    let tone = |x: f32| {
        let x = x.max(0.0);
        // Linear up to 0.8, then a soft shoulder that never quite reaches 1.
        let x = if x < 0.8 {
            x
        } else {
            0.8 + 0.2 * (1.0 - (-(x - 0.8) / 0.6).exp())
        };
        let s = if x <= 0.003_130_8 {
            x * 12.92
        } else {
            1.055 * x.powf(1.0 / 2.4) - 0.055
        };
        (s * 255.0).round().clamp(0.0, 255.0) as u8
    };
    [
        tone(c[0]),
        tone(c[1]),
        tone(c[2]),
        (alpha * 255.0).round().clamp(0.0, 255.0) as u8,
    ]
}

/// The light a scene is lit by: a sun (or moon) from a direction, the sky's light from
/// above, and light bounced off the ground from below.
#[derive(Clone, Copy, Debug)]
pub struct Light {
    /// Toward the sun, unit length.
    pub sun_dir: V3,
    pub sun: Linear,
    pub sky: Linear,
    pub ground: Linear,
}

impl Light {
    /// The colour of a matte surface of colour `albedo` facing `normal`, with
    /// `occlusion` from 0 (open) to 1 (fully shut in) and `shadow` from 0 (in full sun)
    /// to 1 (in shade).
    pub fn shade(&self, normal: V3, albedo: Linear, occlusion: f32, shadow: f32) -> Linear {
        let n = normalize(normal);
        let direct = dot(n, self.sun_dir).max(0.0) * (1.0 - shadow);
        let up = n[1] * 0.5 + 0.5;
        let ambient = mix(self.ground, self.sky, up);
        let open = 1.0 - occlusion * 0.75;
        let light = [0, 1, 2].map(|i| self.sun[i] * direct + ambient[i] * open);
        mul(albedo, light)
    }
}

/// A mesh built up from triangles, with baked colours. It keeps opaque triangles and
/// see-through ones apart and puts the see-through ones last, in the order they were
/// added, which is how hosts draw them.
#[derive(Default, Clone)]
pub struct Builder {
    pub positions: Vec<f32>,
    pub colors: Vec<u8>,
    pub indices: Vec<u32>,
    clear: Vec<u32>,
    /// The box every vertex must stay in, as half extents. None: no limit.
    pub bounds: Option<V3>,
}

impl Builder {
    pub fn new(bounds: V3) -> Self {
        Self {
            bounds: Some(bounds),
            ..Self::default()
        }
    }

    pub fn vertex_count(&self) -> u32 {
        (self.positions.len() / 3) as u32
    }

    /// Adds a vertex and returns its index. A point outside the box is pulled in.
    pub fn vertex(&mut self, p: V3, color: [u8; 4]) -> u32 {
        let p = match self.bounds {
            Some(b) => [0, 1, 2].map(|i| p[i].clamp(-b[i], b[i])),
            None => p,
        };
        self.positions.extend(p);
        self.colors.extend(color);
        self.vertex_count() - 1
    }

    /// Adds a triangle, counterclockwise seen from its front. It is see-through if any
    /// of its corners is.
    pub fn triangle(&mut self, a: u32, b: u32, c: u32) {
        let alpha = |i: u32| self.colors[i as usize * 4 + 3];
        if alpha(a) < 255 || alpha(b) < 255 || alpha(c) < 255 {
            // A triangle nobody can see is left out.
            if alpha(a) == 0 && alpha(b) == 0 && alpha(c) == 0 {
                return;
            }
            self.clear.extend([a, b, c]);
        } else {
            self.indices.extend([a, b, c]);
        }
    }

    pub fn quad(&mut self, a: u32, b: u32, c: u32, d: u32) {
        self.triangle(a, b, c);
        self.triangle(a, c, d);
    }

    /// Positions, colours and indices, opaque triangles first. Normals are all zero.
    pub fn finish(mut self) -> (Vec<f32>, Vec<f32>, Vec<u8>, Vec<u32>) {
        self.indices.append(&mut self.clear);
        let normals = vec![0.0; self.positions.len()];
        (self.positions, normals, self.colors, self.indices)
    }

    /// Adds everything in `other`, as if it had been drawn here. Lets an app keep the
    /// parts of a scene that rarely change and redraw only the rest.
    pub fn append(&mut self, other: &Builder) {
        let base = self.vertex_count();
        self.positions.extend_from_slice(&other.positions);
        self.colors.extend_from_slice(&other.colors);
        self.indices.extend(other.indices.iter().map(|i| i + base));
        self.clear.extend(other.clear.iter().map(|i| i + base));
    }

    /// The triangles added so far, opaque ones and see-through ones together.
    pub fn triangle_count(&self) -> usize {
        (self.indices.len() + self.clear.len()) / 3
    }
}

/// Small, deterministic pseudo-random numbers, so a scene drawn twice is the same.
#[derive(Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD1B5_4A32_D192_ED03)
    }
    pub fn next_u32(&mut self) -> u32 {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 32) as u32
    }
    /// Uniform in [0, 1).
    pub fn unit(&mut self) -> f32 {
        (self.next_u32() >> 8) as f32 / (1u32 << 24) as f32
    }
    /// Uniform in [lo, hi).
    pub fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.unit()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appending_keeps_triangles_and_their_kind() {
        let mut a = Builder::new([1.0; 3]);
        let v = [0.0, 1.0, 2.0].map(|x| a.vertex([x * 0.1, 0.0, 0.0], [9, 9, 9, 255]));
        a.triangle(v[0], v[1], v[2]);
        let mut b = Builder::new([1.0; 3]);
        let w = [0.0, 1.0, 2.0].map(|x| b.vertex([0.0, x * 0.1, 0.0], [1, 2, 3, 100]));
        b.triangle(w[0], w[1], w[2]);
        let mut c = Builder::new([1.0; 3]);
        c.append(&a);
        c.append(&b);
        let (p, _, col, idx) = c.finish();
        assert_eq!(p.len(), 18);
        assert_eq!(col[23], 100);
        assert_eq!(idx, vec![0, 1, 2, 3, 4, 5]);
    }

    #[test]
    fn srgb_round_trips() {
        for c in [0u8, 1, 10, 64, 128, 200, 225] {
            let lin = srgb(c, c, c);
            assert_eq!(to_srgb(lin, 1.0)[0], c, "{c}");
        }
    }

    #[test]
    fn bright_light_rolls_off_below_white() {
        let a = to_srgb([1.2; 3], 1.0)[0];
        let b = to_srgb([1.5; 3], 1.0)[0];
        assert!(a < b && b < 255, "{a} {b}");
    }

    #[test]
    fn see_through_triangles_come_last() {
        let mut b = Builder::new([1.0; 3]);
        let clear = b.vertex([0.0; 3], [0, 0, 0, 100]);
        let o = [0.1, 0.2, 0.3].map(|x| b.vertex([x, 0.0, 0.0], [9, 9, 9, 255]));
        b.triangle(clear, o[0], o[1]);
        b.triangle(o[0], o[1], o[2]);
        let (_, normals, _, idx) = b.finish();
        assert_eq!(idx, vec![1, 2, 3, 0, 1, 2]);
        assert!(normals.iter().all(|&n| n == 0.0));
    }

    #[test]
    fn invisible_triangles_are_dropped_and_points_are_kept_in_the_box() {
        let mut b = Builder::new([0.5; 3]);
        let v = [0.0, 1.0, 2.0].map(|x| b.vertex([x, -3.0, 0.0], [0, 0, 0, 0]));
        b.triangle(v[0], v[1], v[2]);
        assert_eq!(b.triangle_count(), 0);
        assert!(b.positions.iter().all(|p| p.abs() <= 0.5));
    }

    #[test]
    fn a_face_turned_to_the_sun_is_brighter() {
        let light = Light {
            sun_dir: [0.0, 1.0, 0.0],
            sun: [1.0; 3],
            sky: [0.2; 3],
            ground: [0.05; 3],
        };
        let up = light.shade([0.0, 1.0, 0.0], [0.5; 3], 0.0, 0.0);
        let down = light.shade([0.0, -1.0, 0.0], [0.5; 3], 0.0, 0.0);
        let shaded = light.shade([0.0, 1.0, 0.0], [0.5; 3], 0.0, 1.0);
        assert!(up[0] > shaded[0] && shaded[0] > down[0]);
    }

    #[test]
    fn rng_is_repeatable_and_in_range() {
        let mut a = Rng::new(7);
        let mut b = Rng::new(7);
        for _ in 0..100 {
            let x = a.unit();
            assert_eq!(x, b.unit());
            assert!((0.0..1.0).contains(&x));
        }
    }
}
