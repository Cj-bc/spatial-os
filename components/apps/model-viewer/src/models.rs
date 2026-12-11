//! The models built into the app: a few made from formulas and one read from an OBJ file
//! bundled with it. Every one is fitted into the unit sphere before it is shown.

use std::f32::consts::TAU;

use crate::geom::{Model, V3, add, cross, dot, hsv, normalize, scale, sub};
use crate::obj;

pub struct Entry {
    pub name: &'static str,
    /// Whether it starts with flat shading. Models made of boxes look wrong smoothed.
    pub flat: bool,
    build: fn() -> Model,
}

impl Entry {
    /// The model, fitted into the unit sphere.
    pub fn build(&self) -> Model {
        let mut m = (self.build)();
        m.fit_unit();
        m
    }
}

pub const MODELS: &[Entry] = &[
    Entry {
        name: "KNOT",
        flat: false,
        build: knot,
    },
    Entry {
        name: "HOUSE",
        flat: true,
        build: house,
    },
    Entry {
        name: "TORUS",
        flat: false,
        build: torus,
    },
    Entry {
        name: "SPHERE",
        flat: false,
        build: sphere,
    },
    Entry {
        name: "SPRING",
        flat: false,
        build: spring,
    },
];

fn house() -> Model {
    obj::parse(include_str!("../models/house.obj")).expect("the bundled house is valid OBJ")
}

/// An icosahedron split three times and pushed out onto the sphere.
fn sphere() -> Model {
    let t = (1.0 + 5f32.sqrt()) / 2.0;
    let mut positions: Vec<V3> = [
        [-1.0, t, 0.0],
        [1.0, t, 0.0],
        [-1.0, -t, 0.0],
        [1.0, -t, 0.0],
        [0.0, -1.0, t],
        [0.0, 1.0, t],
        [0.0, -1.0, -t],
        [0.0, 1.0, -t],
        [t, 0.0, -1.0],
        [t, 0.0, 1.0],
        [-t, 0.0, -1.0],
        [-t, 0.0, 1.0],
    ]
    .map(normalize)
    .to_vec();
    let mut faces: Vec<[u32; 3]> = vec![
        [0, 11, 5],
        [0, 5, 1],
        [0, 1, 7],
        [0, 7, 10],
        [0, 10, 11],
        [1, 5, 9],
        [5, 11, 4],
        [11, 10, 2],
        [10, 7, 6],
        [7, 1, 8],
        [3, 9, 4],
        [3, 4, 2],
        [3, 2, 6],
        [3, 6, 8],
        [3, 8, 9],
        [4, 9, 5],
        [2, 4, 11],
        [6, 2, 10],
        [8, 6, 7],
        [9, 8, 1],
    ];
    for _ in 0..3 {
        let mut middle = std::collections::HashMap::new();
        let mut mid = |a: u32, b: u32| {
            *middle.entry((a.min(b), a.max(b))).or_insert_with(|| {
                let p = normalize(add(positions[a as usize], positions[b as usize]));
                positions.push(p);
                positions.len() as u32 - 1
            })
        };
        faces = faces
            .iter()
            .flat_map(|&[a, b, c]| {
                let (ab, bc, ca) = (mid(a, b), mid(b, c), mid(c, a));
                [[a, ab, ca], [b, bc, ab], [c, ca, bc], [ab, bc, ca]]
            })
            .collect();
    }
    Model {
        normals: positions.clone(),
        colors: positions
            .iter()
            .map(|p| hsv(0.6 - 0.1 * p[1], 0.55, 0.95))
            .collect(),
        positions,
        indices: faces.concat(),
    }
}

/// A ring standing upright, facing the viewer.
fn torus() -> Model {
    let (big, small) = (1.0, 0.4);
    let (rows, cols) = (64, 24);
    grid(rows, cols, true, |i, j| {
        let (su, cu) = (TAU * i as f32 / rows as f32).sin_cos();
        let (sv, cv) = (TAU * j as f32 / cols as f32).sin_cos();
        let n = [cv * cu, cv * su, sv];
        let p = [(big + small * cv) * cu, (big + small * cv) * su, small * sv];
        (p, n, hsv(i as f32 / rows as f32, 0.6, 0.95))
    })
}

/// The trefoil: a tube that winds twice around and three times through a ring.
fn knot() -> Model {
    let curve = |t: f32| {
        let r = 2.0 + (3.0 * t).cos();
        [r * (2.0 * t).cos(), r * (2.0 * t).sin(), (3.0 * t).sin()]
    };
    tube(curve, TAU, true, 256, 16, 0.4, |s| hsv(s, 0.7, 0.95))
}

/// A coil of five turns around the vertical.
fn spring() -> Model {
    let turns = 5.0;
    let curve = |t: f32| [t.cos(), (t / (turns * TAU) - 0.5) * 2.4, t.sin()];
    tube(curve, turns * TAU, false, 320, 12, 0.13, |s| {
        hsv(0.08, 0.15 + 0.5 * s, 0.9)
    })
}

/// A tube of `radius` around `curve` for t in 0..`end`, with `segments` steps along it
/// and `sides` around it. `color` gets how far along the tube a ring is, 0..1.
fn tube(
    curve: impl Fn(f32) -> V3,
    end: f32,
    closed: bool,
    segments: usize,
    sides: usize,
    radius: f32,
    color: impl Fn(f32) -> [u8; 4],
) -> Model {
    grid(segments, sides, closed, |i, j| {
        let s = i as f32 / segments as f32;
        let t = s * end;
        let (p, q) = (curve(t), curve(t + 1e-3));
        let along = normalize(sub(q, p));
        // Any vector off the tangent gives a frame; the sum of two nearby points is one
        // for curves that wind around the origin, as these do.
        let side = normalize(cross(along, add(p, q)));
        let up = cross(side, along);
        let (sv, cv) = (TAU * j as f32 / sides as f32).sin_cos();
        let n = add(scale(up, cv), scale(side, sv));
        (add(p, scale(n, radius)), n, color(s))
    })
}

/// A surface from a grid of `rows` by `cols` cells that wraps around in `cols`, and in
/// `rows` too if `closed`. `at` gives each grid point's position, normal and color. The
/// triangles are wound so their face normals agree with those normals.
fn grid(
    rows: usize,
    cols: usize,
    closed: bool,
    at: impl Fn(usize, usize) -> (V3, V3, [u8; 4]),
) -> Model {
    let point_rows = if closed { rows } else { rows + 1 };
    let mut m = Model::default();
    for i in 0..point_rows {
        for j in 0..cols {
            let (p, n, c) = at(i, j);
            m.positions.push(p);
            m.normals.push(n);
            m.colors.push(c);
        }
    }
    let id = |i: usize, j: usize| ((i % point_rows) * cols + j % cols) as u32;
    for i in 0..rows {
        for j in 0..cols {
            let quad = [id(i, j), id(i + 1, j), id(i + 1, j + 1), id(i, j + 1)];
            for tri in [[quad[0], quad[1], quad[2]], [quad[0], quad[2], quad[3]]] {
                let [a, b, c] = tri.map(|k| k as usize);
                let face = cross(
                    sub(m.positions[b], m.positions[a]),
                    sub(m.positions[c], m.positions[a]),
                );
                let n = add(add(m.normals[a], m.normals[b]), m.normals[c]);
                let tri = if dot(face, n) < 0.0 {
                    [tri[0], tri[2], tri[1]]
                } else {
                    tri
                };
                m.indices.extend(tri);
            }
        }
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::length;

    #[test]
    fn every_model_fits_the_unit_sphere_and_is_well_formed() {
        for e in MODELS {
            let m = e.build();
            let n = m.positions.len();
            assert!(
                n > 0 && m.normals.len() == n && m.colors.len() == n,
                "{}",
                e.name
            );
            assert!(m.indices.iter().all(|&i| (i as usize) < n), "{}", e.name);
            let furthest = m.positions.iter().map(|&p| length(p)).fold(0.0, f32::max);
            assert!(
                (furthest - 1.0).abs() < 1e-4,
                "{} reaches {furthest}",
                e.name
            );
            assert!(
                m.normals.iter().all(|&v| (length(v) - 1.0).abs() < 1e-3),
                "{}",
                e.name
            );
            // The host takes at most 65536 vertices and triangles, flat or not.
            assert!(m.flat().positions.len() <= 65536, "{}", e.name);
        }
    }

    #[test]
    fn faces_are_wound_the_way_their_normals_point() {
        for e in MODELS {
            let m = e.build();
            let flat = m.flat();
            let agree = (0..m.triangles())
                .filter(|&t| {
                    let i = m.indices[t * 3] as usize;
                    dot(flat.normals[t * 3], m.normals[i]) > 0.0
                })
                .count();
            assert!(
                agree * 100 >= m.triangles() * 95,
                "{}: {agree} of {}",
                e.name,
                m.triangles()
            );
        }
    }

    #[test]
    fn every_part_of_the_house_faces_out() {
        // Each part is a closed solid of one color. Wound outward, the signed volume its
        // triangles enclose with the origin is positive.
        let m = house();
        let mut volumes: Vec<([u8; 4], f32)> = vec![];
        for t in 0..m.triangles() {
            let [a, b, c] = [0, 1, 2].map(|k| m.indices[t * 3 + k] as usize);
            let v = dot(m.positions[a], cross(m.positions[b], m.positions[c])) / 6.0;
            match volumes.iter_mut().find(|(color, _)| *color == m.colors[a]) {
                Some((_, sum)) => *sum += v,
                None => volumes.push((m.colors[a], v)),
            }
        }
        assert_eq!(
            volumes.len(),
            6,
            "ground, walls, chimney, roof, door and windows"
        );
        for (color, v) in volumes {
            assert!(v > 0.0, "the part colored {color:?} is turned inside out");
        }
    }
}
