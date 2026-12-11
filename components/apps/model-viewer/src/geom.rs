//! Plain triangle meshes and the few vector operations the viewer needs. Nothing here
//! knows about the host: the app turns a `Model` into the WIT mesh at the last step.

pub type V3 = [f32; 3];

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

/// `a` scaled to unit length, or +Y when it has none, so a normal is never NaN.
pub fn normalize(a: V3) -> V3 {
    let l = length(a);
    if l > 1e-12 {
        scale(a, 1.0 / l)
    } else {
        [0.0, 1.0, 0.0]
    }
}

/// A color from hue (turns, 0..1), saturation and value, all 0..1.
pub fn hsv(h: f32, s: f32, v: f32) -> [u8; 4] {
    let h = h.rem_euclid(1.0) * 6.0;
    let f = |n: f32| {
        let k = (n + h) % 6.0;
        v - v * s * k.min(4.0 - k).clamp(0.0, 1.0)
    };
    let c = |x: f32| (x * 255.0).round() as u8;
    [c(f(5.0)), c(f(3.0)), c(f(1.0)), 255]
}

/// An indexed triangle mesh with one normal and one color per vertex.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Model {
    pub positions: Vec<V3>,
    pub normals: Vec<V3>,
    pub colors: Vec<[u8; 4]>,
    pub indices: Vec<u32>,
}

impl Model {
    pub fn triangles(&self) -> usize {
        self.indices.len() / 3
    }

    fn corners(&self, t: usize) -> [usize; 3] {
        let i = &self.indices[t * 3..t * 3 + 3];
        [i[0] as usize, i[1] as usize, i[2] as usize]
    }

    /// Unnormalized face normal of triangle `t`: its length is twice the area.
    fn face_normal(&self, t: usize) -> V3 {
        let [a, b, c] = self.corners(t).map(|i| self.positions[i]);
        cross(sub(b, a), sub(c, a))
    }

    /// Recomputes every normal as the area-weighted mean of the faces around the vertex.
    pub fn smooth_normals(&mut self) {
        let mut n = vec![[0.0; 3]; self.positions.len()];
        for t in 0..self.triangles() {
            let f = self.face_normal(t);
            for i in self.corners(t) {
                n[i] = add(n[i], f);
            }
        }
        self.normals = n.into_iter().map(normalize).collect();
    }

    /// The same surface with every triangle given its own three vertices and its face
    /// normal, so it reads as facets. Each corner keeps its color.
    pub fn flat(&self) -> Model {
        let mut m = Model::default();
        for t in 0..self.triangles() {
            let n = normalize(self.face_normal(t));
            for i in self.corners(t) {
                m.indices.push(m.positions.len() as u32);
                m.positions.push(self.positions[i]);
                m.normals.push(n);
                m.colors.push(self.colors[i]);
            }
        }
        m
    }

    /// Moves the model's bounding box center to the origin and scales it so its furthest
    /// vertex is at distance 1. Any rotation then keeps it within the unit sphere.
    pub fn fit_unit(&mut self) {
        let Some(&first) = self.positions.first() else {
            return;
        };
        let (mut lo, mut hi) = (first, first);
        for p in &self.positions {
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
        let center = scale(add(lo, hi), 0.5);
        let radius = self
            .positions
            .iter()
            .map(|&p| length(sub(p, center)))
            .fold(0.0, f32::max);
        let s = if radius > 0.0 { 1.0 / radius } else { 1.0 };
        for p in &mut self.positions {
            *p = scale(sub(*p, center), s);
        }
    }

    /// The model with no more than `max_triangles` triangles and without vertices no
    /// triangle uses. A model over the limit is simplified by vertex clustering: the box
    /// around it is cut into a grid of cubes, the vertices in each cube merge into one at
    /// their mean, and triangles that lose a corner that way go. The grid is made as fine
    /// as the limit allows. Normals are worked out again from the merged surface.
    pub fn simplify(&self, max_triangles: usize) -> Model {
        if self.triangles() <= max_triangles {
            return self.compact();
        }
        let (lo, hi) = self.bounds();
        let extent = (0..3).map(|k| hi[k] - lo[k]).fold(0.0, f32::max).max(1e-12);
        // Triangles left grow about with the square of the cells along a side.
        let mut cells = 2.0 * (max_triangles as f32).sqrt();
        loop {
            let m = self.cluster(lo, extent / cells);
            if m.triangles() <= max_triangles || cells < 2.0 {
                return m;
            }
            let shrink = (max_triangles as f32 / m.triangles() as f32).sqrt();
            cells *= shrink.clamp(0.5, 0.95);
        }
    }

    fn bounds(&self) -> (V3, V3) {
        let mut lo = [f32::INFINITY; 3];
        let mut hi = [f32::NEG_INFINITY; 3];
        for p in &self.positions {
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
        (lo, hi)
    }

    /// Keeps only the vertices some triangle uses, in the order first used.
    fn compact(&self) -> Model {
        let mut map = vec![u32::MAX; self.positions.len()];
        let mut m = Model::default();
        for &i in &self.indices {
            let i = i as usize;
            if map[i] == u32::MAX {
                map[i] = m.positions.len() as u32;
                m.positions.push(self.positions[i]);
                m.normals.push(self.normals[i]);
                m.colors.push(self.colors[i]);
            }
            m.indices.push(map[i]);
        }
        m
    }

    /// Merges the vertices in each cube of side `cell`, counted from `lo`.
    fn cluster(&self, lo: V3, cell: f32) -> Model {
        use std::collections::HashMap;
        let key = |p: V3| [0, 1, 2].map(|k| ((p[k] - lo[k]) / cell) as i32);
        let mut clusters: HashMap<[i32; 3], u32> = HashMap::new();
        // Per cluster: sum of positions, sum of colors, count.
        let mut sums: Vec<(V3, [u32; 4], u32)> = vec![];
        let mut of_vertex = vec![u32::MAX; self.positions.len()];
        let mut indices = Vec::with_capacity(self.indices.len());
        let mut seen = std::collections::HashSet::new();
        for t in 0..self.triangles() {
            let corners = self.corners(t).map(|i| {
                if of_vertex[i] == u32::MAX {
                    let next = sums.len() as u32;
                    let c = *clusters.entry(key(self.positions[i])).or_insert(next);
                    if c == next {
                        sums.push(([0.0; 3], [0; 4], 0));
                    }
                    let s = &mut sums[c as usize];
                    s.0 = add(s.0, self.positions[i]);
                    for k in 0..4 {
                        s.1[k] += self.colors[i][k] as u32;
                    }
                    s.2 += 1;
                    of_vertex[i] = c;
                }
                of_vertex[i]
            });
            let [a, b, c] = corners;
            if a == b || b == c || c == a {
                continue;
            }
            // The same triangle turned around its corners is still the same triangle.
            let first = (0..3).min_by_key(|&k| corners[k]).unwrap_or(0);
            let turned = [0, 1, 2].map(|k| corners[(first + k) % 3]);
            if seen.insert(turned) {
                indices.extend(turned);
            }
        }
        let mut m = Model {
            positions: sums.iter().map(|s| scale(s.0, 1.0 / s.2 as f32)).collect(),
            normals: vec![],
            colors: sums.iter().map(|s| s.1.map(|c| (c / s.2) as u8)).collect(),
            indices,
        };
        m.smooth_normals();
        m.compact()
    }
}

/// How the model is turned: first `yaw` about +Y, then `pitch` about +X, in radians.
/// Positive yaw swings the front (+Z) toward +X; negative pitch tips it up.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rotation {
    pub yaw: f32,
    pub pitch: f32,
}

impl Rotation {
    pub fn apply(&self, v: V3) -> V3 {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        let x = v[0] * cy + v[2] * sy;
        let z = -v[0] * sy + v[2] * cy;
        [x, v[1] * cp - z * sp, v[1] * sp + z * cp]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: V3, b: V3) -> bool {
        length(sub(a, b)) < 1e-5
    }

    #[test]
    fn yaw_swings_the_front_toward_x_and_negative_pitch_tips_it_up() {
        let q = std::f32::consts::FRAC_PI_2;
        let front = [0.0, 0.0, 1.0];
        assert!(near(
            Rotation { yaw: q, pitch: 0.0 }.apply(front),
            [1.0, 0.0, 0.0]
        ));
        assert!(near(
            Rotation {
                yaw: 0.0,
                pitch: -q
            }
            .apply(front),
            [0.0, 1.0, 0.0]
        ));
        let r = Rotation {
            yaw: 0.7,
            pitch: -0.3,
        };
        assert!((length(r.apply([0.3, -0.5, 0.8])) - length([0.3, -0.5, 0.8])).abs() < 1e-5);
    }

    #[test]
    fn fitting_centers_the_box_and_puts_the_furthest_vertex_at_one() {
        let mut m = Model {
            positions: vec![[2.0, 2.0, 2.0], [4.0, 2.0, 2.0], [2.0, 6.0, 2.0]],
            ..Model::default()
        };
        m.fit_unit();
        let furthest = m.positions.iter().map(|&p| length(p)).fold(0.0, f32::max);
        assert!((furthest - 1.0).abs() < 1e-5);
        assert!(near(
            m.positions[0],
            scale([-1.0, -2.0, 0.0], 1.0 / 5f32.sqrt())
        ));
    }

    #[test]
    fn flat_gives_each_triangle_its_own_corners_and_face_normal() {
        let mut m = Model {
            positions: vec![
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [0.0, 0.0, 1.0],
            ],
            normals: vec![],
            colors: vec![[1, 2, 3, 4]; 4],
            indices: vec![0, 1, 2, 0, 3, 1],
        };
        m.smooth_normals();
        assert!(near(m.normals[2], [0.0, 0.0, 1.0]));
        assert!(near(m.normals[0], normalize([0.0, 1.0, 1.0])));
        let f = m.flat();
        assert_eq!(f.positions.len(), 6);
        assert_eq!(f.indices, vec![0, 1, 2, 3, 4, 5]);
        assert!(near(f.normals[0], [0.0, 0.0, 1.0]));
        assert!(near(f.normals[3], [0.0, 1.0, 0.0]));
    }

    #[test]
    fn hsv_hits_the_primaries() {
        assert_eq!(hsv(0.0, 1.0, 1.0), [255, 0, 0, 255]);
        assert_eq!(hsv(1.0 / 3.0, 1.0, 1.0), [0, 255, 0, 255]);
        assert_eq!(hsv(2.0 / 3.0, 1.0, 1.0), [0, 0, 255, 255]);
        assert_eq!(hsv(0.5, 0.0, 1.0), [255, 255, 255, 255]);
    }
}
