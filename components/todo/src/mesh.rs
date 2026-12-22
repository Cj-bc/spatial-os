//! A triangle mesh built up from boxes, spheres, flat bands and dotted text, in the form a
//! volume takes. Triangles run counterclockwise seen from the side their normal faces.

use gfx::text_dots;

pub type V3 = [f32; 3];

pub fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
pub fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub fn scale(a: V3, k: f32) -> V3 {
    [a[0] * k, a[1] * k, a[2] * k]
}
pub fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// Where a ray from `origin` along `direction` meets the plane through `point` with normal
/// `normal`, if it does in front of the origin.
pub fn ray_plane(origin: V3, direction: V3, point: V3, normal: V3) -> Option<V3> {
    let d = dot(direction, normal);
    if d.abs() < 1e-6 {
        return None;
    }
    let t = dot(sub(point, origin), normal) / d;
    (t >= 0.0).then(|| add(origin, scale(direction, t)))
}

/// Dots of the 3x5 font, `pitch` apart.
pub const FONT_ROWS: f32 = 5.0;

/// Width of `text` with dots `pitch` apart.
pub fn text_width(text: &str, pitch: f32) -> f32 {
    (text.chars().count() * 4).saturating_sub(1) as f32 * pitch
}

/// `text` cut to `max` characters, with `..` at the end if it was longer.
pub fn fit(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_string()
    } else {
        let mut s: String = text.chars().take(max.saturating_sub(2)).collect();
        s.push_str("..");
        s
    }
}

#[derive(Default, Debug)]
pub struct MeshData {
    pub positions: Vec<f32>,
    pub normals: Vec<f32>,
    pub colors: Vec<u8>,
    pub indices: Vec<u32>,
}

impl MeshData {
    fn vertex(&mut self, p: V3, n: V3, color: [u8; 4]) -> u32 {
        let i = (self.positions.len() / 3) as u32;
        self.positions.extend(p);
        self.normals.extend(n);
        self.colors.extend(color);
        i
    }

    /// A flat quad with corners counterclockwise seen from the side `normal` faces. A zero
    /// normal makes it unlit.
    pub fn quad(&mut self, corners: [V3; 4], normal: V3, color: [u8; 4]) {
        let i = corners.map(|c| self.vertex(c, normal, color));
        self.indices.extend([i[0], i[1], i[2], i[0], i[2], i[3]]);
    }

    /// A box between two corners, lit, with every face outward.
    pub fn cuboid(&mut self, lo: V3, hi: V3, color: [u8; 4]) {
        let [x0, y0, z0] = lo;
        let [x1, y1, z1] = hi;
        let faces: [([V3; 4], V3); 6] = [
            (
                [[x0, y0, z1], [x1, y0, z1], [x1, y1, z1], [x0, y1, z1]],
                [0.0, 0.0, 1.0],
            ),
            (
                [[x1, y0, z0], [x0, y0, z0], [x0, y1, z0], [x1, y1, z0]],
                [0.0, 0.0, -1.0],
            ),
            (
                [[x1, y0, z1], [x1, y0, z0], [x1, y1, z0], [x1, y1, z1]],
                [1.0, 0.0, 0.0],
            ),
            (
                [[x0, y0, z0], [x0, y0, z1], [x0, y1, z1], [x0, y1, z0]],
                [-1.0, 0.0, 0.0],
            ),
            (
                [[x0, y1, z1], [x1, y1, z1], [x1, y1, z0], [x0, y1, z0]],
                [0.0, 1.0, 0.0],
            ),
            (
                [[x0, y0, z0], [x1, y0, z0], [x1, y0, z1], [x0, y0, z1]],
                [0.0, -1.0, 0.0],
            ),
        ];
        for (corners, normal) in faces {
            self.quad(corners, normal, color);
        }
    }

    /// A lit sphere of `stacks` bands and `slices` segments.
    pub fn sphere(&mut self, center: V3, radius: f32, color: [u8; 4], stacks: u32, slices: u32) {
        use std::f32::consts::{PI, TAU};
        let base = (self.positions.len() / 3) as u32;
        for i in 0..=stacks {
            let phi = PI * i as f32 / stacks as f32;
            for j in 0..=slices {
                let theta = TAU * j as f32 / slices as f32;
                let n = [phi.sin() * theta.cos(), phi.cos(), phi.sin() * theta.sin()];
                self.vertex(add(center, scale(n, radius)), n, color);
            }
        }
        let row = slices + 1;
        for i in 0..stacks {
            for j in 0..slices {
                let a = base + i * row + j;
                let b = a + row;
                self.indices.extend([a, a + 1, b, a + 1, b + 1, b]);
            }
        }
    }

    /// An unlit flat band round `center` in the plane of the two directions `[e1, e2]`, from
    /// `radius - width / 2` to `radius + width / 2`, in `segments` pieces.
    pub fn ring(
        &mut self,
        center: V3,
        [e1, e2]: [V3; 2],
        radius: f32,
        width: f32,
        segments: u32,
        color: [u8; 4],
    ) {
        let at = |r: f32, a: f32| add(center, add(scale(e1, r * a.cos()), scale(e2, r * a.sin())));
        let (r0, r1) = (radius - width / 2.0, radius + width / 2.0);
        for k in 0..segments {
            let a0 = std::f32::consts::TAU * k as f32 / segments as f32;
            let a1 = std::f32::consts::TAU * (k + 1) as f32 / segments as f32;
            self.quad(
                [at(r0, a0), at(r1, a0), at(r1, a1), at(r0, a1)],
                [0.0; 3],
                color,
            );
        }
    }

    /// Unlit text in the font, its lower-left corner at `origin`, running along `right`
    /// with its rows along `up`, with dots `pitch` apart and `size` of the pitch across.
    pub fn text(
        &mut self,
        text: &str,
        origin: V3,
        [right, up]: [V3; 2],
        pitch: f32,
        size: f32,
        color: [u8; 4],
    ) {
        let h = pitch * size / 2.0;
        for (col, row) in text_dots(text) {
            let u = (col as f32 + 0.5) * pitch;
            let v = (FONT_ROWS - row as f32 - 0.5) * pitch;
            let c = add(origin, add(scale(right, u), scale(up, v)));
            let (r, t) = (scale(right, h), scale(up, h));
            self.quad(
                [
                    sub(sub(c, r), t),
                    sub(add(c, r), t),
                    add(add(c, r), t),
                    add(sub(c, r), t),
                ],
                [0.0; 3],
                color,
            );
        }
    }

    /// Makes every vertex from number `first` on unlit, so what was drawn since glows in
    /// its own colour whichever way it faces.
    pub fn unlit_from(&mut self, first: usize) {
        self.normals[first * 3..].fill(0.0);
    }

    /// Vertices so far, to pass to `unlit_from`.
    pub fn vertices(&self) -> usize {
        self.positions.len() / 3
    }

    /// Moves every vertex inside the box of half-extents `half`, which the host requires.
    pub fn clamp(&mut self, half: V3) {
        for (i, p) in self.positions.iter_mut().enumerate() {
            *p = p.clamp(-half[i % 3], half[i % 3]);
        }
    }

    pub fn triangles(&self) -> usize {
        self.indices.len() / 3
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shapes_have_whole_triangles_and_matching_attributes() {
        let mut m = MeshData::default();
        m.cuboid([-0.1, -0.1, -0.1], [0.1, 0.1, 0.1], [1, 2, 3, 255]);
        assert_eq!(m.triangles(), 12);
        m.sphere([0.0; 3], 0.1, [1, 2, 3, 255], 6, 8);
        m.ring(
            [0.0; 3],
            [[1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
            0.2,
            0.01,
            16,
            [9; 4],
        );
        m.text(
            "HI",
            [0.0; 3],
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            0.01,
            0.8,
            [9; 4],
        );
        let n = m.positions.len() / 3;
        assert_eq!(m.normals.len(), n * 3);
        assert_eq!(m.colors.len(), n * 4);
        assert!(m.indices.iter().all(|&i| (i as usize) < n));
        let lit = m.vertices();
        m.sphere([0.0; 3], 0.05, [1, 2, 3, 40], 4, 6);
        m.unlit_from(lit);
        assert!(m.normals[..lit * 3].iter().any(|&n| n != 0.0));
        assert!(m.normals[lit * 3..].iter().all(|&n| n == 0.0));
        m.clamp([0.15; 3]);
        assert!(m.positions.iter().all(|p| p.abs() <= 0.15));
    }

    #[test]
    fn the_front_face_of_a_box_winds_counterclockwise_toward_its_normal() {
        let mut m = MeshData::default();
        m.cuboid([0.0; 3], [1.0; 3], [0; 4]);
        let p = |i: u32| {
            let i = i as usize * 3;
            [m.positions[i], m.positions[i + 1], m.positions[i + 2]]
        };
        let (a, b, c) = (p(m.indices[0]), p(m.indices[1]), p(m.indices[2]));
        let (u, v) = (sub(b, a), sub(c, a));
        let cross = [
            u[1] * v[2] - u[2] * v[1],
            u[2] * v[0] - u[0] * v[2],
            u[0] * v[1] - u[1] * v[0],
        ];
        assert!(dot(cross, [0.0, 0.0, 1.0]) > 0.0);
    }

    #[test]
    fn rays_meet_planes_only_ahead() {
        let hit = ray_plane([0.0, 0.0, 1.0], [0.0, 0.0, -1.0], [0.0; 3], [0.0, 0.0, 1.0]);
        assert_eq!(hit, Some([0.0; 3]));
        assert_eq!(
            ray_plane([0.0, 0.0, 1.0], [0.0, 0.0, 1.0], [0.0; 3], [0.0, 0.0, 1.0]),
            None
        );
        assert_eq!(
            ray_plane([0.0; 3], [1.0, 0.0, 0.0], [0.0; 3], [0.0, 0.0, 1.0]),
            None
        );
        assert_eq!(fit("ABCDEFG", 5), "ABC..");
        assert_eq!(fit("ABC", 5), "ABC");
    }
}
