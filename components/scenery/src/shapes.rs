//! Shapes with their light baked in: spheres, puffy clouds, rain and snow, glowing balls,
//! lightning, shaded boxes and cones, soft shadows and glowing dot text.

use crate::noise::{fbm, value};
use crate::{
    Builder, Light, Linear, Rng, V3, add, cross, dot, mix, normalize, scale, srgb, sub, to_srgb,
};

type Sphere = (Vec<V3>, Vec<[u32; 3]>);

thread_local! {
    /// Each level is split once and kept: the finer ones take a while to make.
    static SPHERES: std::cell::RefCell<Vec<Option<std::rc::Rc<Sphere>>>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// A unit icosphere split `level` times: its points and its triangles, counterclockwise
/// seen from outside.
pub fn icosphere(level: u32) -> std::rc::Rc<Sphere> {
    SPHERES.with_borrow_mut(|cache| {
        let i = level as usize;
        if cache.len() <= i {
            cache.resize(i + 1, None);
        }
        cache[i]
            .get_or_insert_with(|| std::rc::Rc::new(split_icosphere(level)))
            .clone()
    })
}

fn split_icosphere(level: u32) -> Sphere {
    let t = (1.0 + 5f32.sqrt()) / 2.0;
    let mut points: Vec<V3> = [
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
    for _ in 0..level {
        let mut cache = std::collections::HashMap::new();
        let mut mid = |a: u32, b: u32, points: &mut Vec<V3>| -> u32 {
            let key = (a.min(b), a.max(b));
            *cache.entry(key).or_insert_with(|| {
                let p = normalize(scale(add(points[a as usize], points[b as usize]), 0.5));
                points.push(p);
                (points.len() - 1) as u32
            })
        };
        let mut next = Vec::with_capacity(faces.len() * 4);
        for [a, b, c] in faces {
            let ab = mid(a, b, &mut points);
            let bc = mid(b, c, &mut points);
            let ca = mid(c, a, &mut points);
            next.extend([[a, ab, ca], [b, bc, ab], [c, ca, bc], [ab, bc, ca]]);
        }
        faces = next;
    }
    (points, faces)
}

/// Adds an ellipsoid, or any shape made by moving the points of a unit sphere. `shape`
/// takes a unit direction and gives the surface point; `paint` takes the direction, the
/// point and the outward normal and gives the vertex colour.
pub fn blob(
    b: &mut Builder,
    level: u32,
    shape: impl Fn(V3) -> V3,
    paint: impl Fn(V3, V3, V3) -> [u8; 4],
) {
    let sphere = icosphere(level);
    let (dirs, faces) = (&sphere.0, &sphere.1);
    let pts: Vec<V3> = dirs.iter().map(|&d| shape(d)).collect();
    // Smooth normals from the moved surface, so bumps catch the light.
    let mut normals = vec![[0.0f32; 3]; pts.len()];
    for f in faces {
        let [a, b2, c] = f.map(|i| pts[i as usize]);
        let n = cross(sub(b2, a), sub(c, a));
        for &i in f {
            normals[i as usize] = add(normals[i as usize], n);
        }
    }
    let base = b.vertex_count();
    for i in 0..pts.len() {
        let n = normalize(normals[i]);
        let n = if length2(n) > 0.0 { n } else { dirs[i] };
        b.vertex(pts[i], paint(dirs[i], pts[i], n));
    }
    for &[x, y, z] in faces {
        b.triangle(base + x, base + y, base + z);
    }
}

fn length2(v: V3) -> f32 {
    dot(v, v)
}

/// An ellipsoid of radii `r` at `c`, matte, lit by `light`.
pub fn ellipsoid(b: &mut Builder, c: V3, r: V3, level: u32, light: &Light, albedo: Linear) {
    blob(
        b,
        level,
        |d| add(c, [d[0] * r[0], d[1] * r[1], d[2] * r[2]]),
        |_, _, n| to_srgb(light.shade(n, albedo, 0.0, 0.0), 1.0),
    );
}

/// A cumulus-like cloud filling roughly the box of half extents `half` around `c`: a
/// flat-bottomed heap of lumpy puffs, bright where the light falls and grey beneath.
/// `gloom` from 0 to 1 darkens it toward a storm cloud. A thin see-through skin around
/// every puff softens its edges.
pub fn cloud(b: &mut Builder, c: V3, half: V3, seed: u64, light: &Light, gloom: f32) {
    let mut rng = Rng::new(seed);
    let base_y = c[1] - half[1];
    let mut puffs: Vec<(V3, V3)> = Vec::new();
    // A broad base, then smaller puffs heaped higher toward the middle.
    let n = 7 + (rng.unit() * 4.0) as usize;
    for i in 0..n {
        let t = i as f32 / (n - 1) as f32;
        let x = c[0] + (t * 2.0 - 1.0) * half[0] * 0.72 + rng.range(-0.08, 0.08) * half[0];
        let z = c[2] + rng.range(-0.45, 0.45) * half[2];
        let centrality = 1.0 - (t * 2.0 - 1.0).abs();
        let r = half[1] * (0.48 + 0.42 * centrality + rng.range(0.0, 0.18));
        let y = base_y + r * 0.62 + centrality * half[1] * rng.range(0.15, 0.55);
        puffs.push(([x, y, z], [r * 1.12, r, r * 0.95]));
    }
    for _ in 0..3 {
        let x = c[0] + rng.range(-0.35, 0.35) * half[0];
        let r = half[1] * rng.range(0.42, 0.6);
        puffs.push((
            [
                x,
                base_y + half[1] * 1.15,
                c[2] + rng.range(-0.25, 0.25) * half[2],
            ],
            [r; 3],
        ));
    }
    let white = srgb(250, 251, 253);
    let grey = mix(srgb(150, 156, 168), srgb(52, 56, 66), gloom);
    let top = c[1] + half[1];
    let paint = |p: V3, n: V3, alpha: f32| {
        let height = ((p[1] - base_y) / (top - base_y)).clamp(0.0, 1.0);
        let albedo = mix(grey, white, height.powf(0.7 + gloom));
        // Light scatters through the cloud: the side away from the sun is not black.
        let wrap = normalize(add(n, scale(light.sun_dir, 0.45)));
        let mut col = light.shade(wrap, albedo, (1.0 - height) * 0.6, gloom * 0.5);
        let rim = (1.0 - dot(n, light.sun_dir).abs()).powf(3.0) * 0.12 * (1.0 - gloom);
        col = add(col, scale(light.sun, rim));
        to_srgb(col, alpha)
    };
    for (i, &(pc, pr)) in puffs.iter().enumerate() {
        let s = seed as u32 ^ (i as u32 * 7919);
        let lump = move |d: V3| {
            let k = 1.0 + 0.16 * (fbm(scale(d, 2.3), 3, s) - 0.5) * 2.0;
            // Flatten the underside so the cloud sits on a level base.
            let y = pc[1] + d[1] * pr[1] * k;
            [
                pc[0] + d[0] * pr[0] * k,
                y.max(base_y),
                pc[2] + d[2] * pr[2] * k,
            ]
        };
        blob(b, 2, lump, |_, p, n| paint(p, n, 1.0));
    }
    for (i, &(pc, pr)) in puffs.iter().enumerate() {
        let s = seed as u32 ^ (i as u32 * 7919);
        blob(
            b,
            1,
            move |d| {
                let k = 1.13 + 0.1 * value(scale(d, 2.0), s);
                let y = pc[1] + d[1] * pr[1] * k;
                [
                    pc[0] + d[0] * pr[0] * k,
                    y.max(base_y - pr[1] * 0.05),
                    pc[2] + d[2] * pr[2] * k,
                ]
            },
            |_, p, n| paint(p, n, 0.22),
        );
    }
}

/// A thin, double-sided ribbon from `a` to `b`, `width` wide, facing roughly `facing`,
/// with its own colour at each end.
pub fn ribbon(b: &mut Builder, a: V3, c: V3, width: f32, facing: V3, ca: [u8; 4], cc: [u8; 4]) {
    let along = normalize(sub(c, a));
    let side = scale(normalize(cross(along, facing)), width / 2.0);
    let v = [
        b.vertex(sub(a, side), ca),
        b.vertex(add(a, side), ca),
        b.vertex(add(c, side), cc),
        b.vertex(sub(c, side), cc),
    ];
    b.quad(v[0], v[1], v[2], v[3]);
    b.quad(v[3], v[2], v[1], v[0]);
}

/// Two ribbons crossed at right angles, so a streak is seen from any side.
pub fn streak(b: &mut Builder, a: V3, c: V3, width: f32, ca: [u8; 4], cc: [u8; 4]) {
    let along = normalize(sub(c, a));
    let any = if along[0].abs() < 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 0.0, 1.0]
    };
    let f1 = normalize(cross(along, any));
    let f2 = cross(along, f1);
    ribbon(b, a, c, width, f1, ca, cc);
    ribbon(b, a, c, width, f2, ca, cc);
}

/// The region rain or snow falls through: its corners and the height it lands at.
#[derive(Clone, Copy)]
pub struct Fallzone {
    pub min: V3,
    pub max: V3,
}

impl Fallzone {
    fn pick(&self, rng: &mut Rng) -> V3 {
        [
            rng.range(self.min[0], self.max[0]),
            rng.range(self.min[1], self.max[1]),
            rng.range(self.min[2], self.max[2]),
        ]
    }
}

/// Rain: `count` streaks scattered through `zone`, drawn as drops caught mid-fall, each
/// fading in at its top. `drift` is how far a drop moves sideways per metre it falls.
/// `frame` picks a new scatter, so the rain moves each time it changes.
pub fn rain(
    b: &mut Builder,
    zone: Fallzone,
    count: usize,
    length: f32,
    drift: V3,
    tint: Linear,
    frame: u64,
) {
    let mut rng = Rng::new(frame.wrapping_mul(31).wrapping_add(17));
    let fall = normalize([drift[0], -1.0, drift[2]]);
    for _ in 0..count {
        let top = zone.pick(&mut rng);
        let len = length * rng.range(0.7, 1.3);
        let bottom = add(top, scale(fall, len));
        let a = rng.range(0.35, 0.65);
        streak(b, top, bottom, 0.0009, to_srgb(tint, 0.0), to_srgb(tint, a));
    }
}

/// Little splashes where rain lands on a level surface at height `y`: thin rings.
pub fn splashes(b: &mut Builder, zone: Fallzone, y: f32, count: usize, tint: Linear, frame: u64) {
    let mut rng = Rng::new(frame ^ 0x5eed);
    for _ in 0..count {
        let p = zone.pick(&mut rng);
        let r = rng.range(0.002, 0.005);
        let segs = 8;
        let base = b.vertex_count();
        for i in 0..segs {
            let a = i as f32 / segs as f32 * std::f32::consts::TAU;
            let (s, c) = a.sin_cos();
            b.vertex([p[0] + c * r, y, p[2] + s * r], to_srgb(tint, 0.45));
            b.vertex(
                [p[0] + c * r * 0.6, y, p[2] + s * r * 0.6],
                to_srgb(tint, 0.0),
            );
        }
        for i in 0..segs {
            let j = (i + 1) % segs;
            let (o0, i0, o1, i1) = (
                base + 2 * i,
                base + 2 * i + 1,
                base + 2 * j,
                base + 2 * j + 1,
            );
            b.quad(o0, i0, i1, o1);
            b.quad(o1, i1, i0, o0);
        }
    }
}

/// Snow: `count` small flakes in `zone`. Each is a tiny octahedron, lit by the sky.
pub fn snow(b: &mut Builder, zone: Fallzone, count: usize, size: f32, light: &Light, frame: u64) {
    let mut rng = Rng::new(frame.wrapping_mul(131).wrapping_add(7));
    let albedo = srgb(250, 252, 255);
    for _ in 0..count {
        let p = zone.pick(&mut rng);
        let s = size * rng.range(0.6, 1.3);
        let axes: [V3; 6] = [
            [s, 0.0, 0.0],
            [-s, 0.0, 0.0],
            [0.0, s, 0.0],
            [0.0, -s, 0.0],
            [0.0, 0.0, s],
            [0.0, 0.0, -s],
        ];
        let base = b.vertex_count();
        for a in axes {
            let c = light.shade(normalize(a), albedo, 0.0, 0.0);
            // Flakes are small and bright; lift them so they read against a grey sky.
            b.vertex(add(p, a), to_srgb(add(c, [0.08; 3]), 1.0));
        }
        for [x, y, z] in [
            [0, 2, 4],
            [4, 2, 1],
            [1, 2, 5],
            [5, 2, 0],
            [4, 3, 0],
            [1, 3, 4],
            [5, 3, 1],
            [0, 3, 5],
        ] {
            b.triangle(base + x, base + y, base + z);
        }
    }
}

/// A glowing ball, such as the sun: a bright core in layers of fading haze.
pub fn glow_ball(b: &mut Builder, c: V3, r: f32, core: Linear, glow: Linear, haze: f32) {
    blob(b, 2, |d| add(c, scale(d, r)), |_, _, _| to_srgb(core, 1.0));
    for (k, a) in [(1.35, 0.30), (1.9, 0.14), (2.8, 0.06)] {
        blob(
            b,
            2,
            |d| add(c, scale(d, r * k)),
            |_, _, _| to_srgb(glow, a * haze),
        );
    }
}

/// A fork of lightning from `from` down to `to`.
pub fn bolt(b: &mut Builder, from: V3, to: V3, seed: u64) {
    let mut rng = Rng::new(seed);
    let steps = 9;
    let mut points = vec![from];
    for i in 1..steps {
        let t = i as f32 / steps as f32;
        let p = add(from, scale(sub(to, from), t));
        let jag = 0.18 * crate::length(sub(to, from)) / steps as f32 * 2.0;
        points.push([
            p[0] + rng.range(-jag, jag),
            p[1],
            p[2] + rng.range(-jag, jag),
        ]);
    }
    points.push(to);
    let core = to_srgb(srgb(245, 245, 255), 1.0);
    let glow = to_srgb(srgb(170, 180, 255), 0.35);
    for w in points.windows(2) {
        streak(b, w[0], w[1], 0.0016, core, core);
    }
    for w in points.windows(2) {
        streak(b, w[0], w[1], 0.008, glow, glow);
    }
}

/// A box from `min` to `max`, each face split into cells about `cell` metres across so
/// that `albedo`, which takes a point on the surface, can vary over it.
pub fn shaded_box(
    b: &mut Builder,
    min: V3,
    max: V3,
    cell: f32,
    light: &Light,
    albedo: impl Fn(V3, V3) -> Linear,
    skip_bottom: bool,
) {
    // Each face: origin corner, two edge vectors (counterclockwise seen from outside), normal.
    let [x0, y0, z0] = min;
    let [x1, y1, z1] = max;
    let faces: [(V3, V3, V3, V3); 6] = [
        (
            [x0, y0, z1],
            [x1 - x0, 0.0, 0.0],
            [0.0, y1 - y0, 0.0],
            [0.0, 0.0, 1.0],
        ),
        (
            [x1, y0, z0],
            [x0 - x1, 0.0, 0.0],
            [0.0, y1 - y0, 0.0],
            [0.0, 0.0, -1.0],
        ),
        (
            [x1, y0, z1],
            [0.0, 0.0, z0 - z1],
            [0.0, y1 - y0, 0.0],
            [1.0, 0.0, 0.0],
        ),
        (
            [x0, y0, z0],
            [0.0, 0.0, z1 - z0],
            [0.0, y1 - y0, 0.0],
            [-1.0, 0.0, 0.0],
        ),
        (
            [x0, y1, z1],
            [x1 - x0, 0.0, 0.0],
            [0.0, 0.0, z0 - z1],
            [0.0, 1.0, 0.0],
        ),
        (
            [x0, y0, z0],
            [x1 - x0, 0.0, 0.0],
            [0.0, 0.0, z1 - z0],
            [0.0, -1.0, 0.0],
        ),
    ];
    for (k, &(o, u, v, n)) in faces.iter().enumerate() {
        if skip_bottom && k == 5 {
            continue;
        }
        let nu = ((crate::length(u) / cell).ceil() as u32).clamp(1, 64);
        let nv = ((crate::length(v) / cell).ceil() as u32).clamp(1, 64);
        let base = b.vertex_count();
        for j in 0..=nv {
            for i in 0..=nu {
                let p = add(
                    add(o, scale(u, i as f32 / nu as f32)),
                    scale(v, j as f32 / nv as f32),
                );
                // Corners and edges sit in a little shade of their own.
                let edge = |t: f32| (1.0 - (t * 2.0 - 1.0).abs()).min(0.12) / 0.12;
                let ao = 1.0 - edge(i as f32 / nu as f32).min(edge(j as f32 / nv as f32));
                b.vertex(
                    p,
                    to_srgb(light.shade(n, albedo(p, n), ao * 0.25, 0.0), 1.0),
                );
            }
        }
        for j in 0..nv {
            for i in 0..nu {
                let a = base + j * (nu + 1) + i;
                b.quad(a, a + 1, a + nu + 2, a + nu + 1);
            }
        }
    }
}

/// A cone or cylinder from `base` up to `tip`, radius `r0` at the base and `r1` at the
/// top, closed at both ends.
#[allow(clippy::too_many_arguments)]
pub fn cone(
    b: &mut Builder,
    base: V3,
    tip: V3,
    r0: f32,
    r1: f32,
    segs: u32,
    light: &Light,
    albedo: Linear,
) {
    let axis = sub(tip, base);
    let up = normalize(axis);
    let any = if up[0].abs() < 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 0.0, 1.0]
    };
    let e1 = normalize(cross(up, any));
    let e2 = cross(up, e1);
    let slope = (r0 - r1) / crate::length(axis);
    let start = b.vertex_count();
    for i in 0..=segs {
        let a = i as f32 / segs as f32 * std::f32::consts::TAU;
        let (s, c) = a.sin_cos();
        let radial = add(scale(e1, c), scale(e2, s));
        let n = normalize(add(radial, scale(up, slope)));
        // The underside of a branch is in its own shade.
        let col = to_srgb(light.shade(n, albedo, 0.15, 0.0), 1.0);
        b.vertex(add(base, scale(radial, r0)), col);
        b.vertex(add(tip, scale(radial, r1)), col);
    }
    for i in 0..segs {
        let a = start + 2 * i;
        b.quad(a, a + 2, a + 3, a + 1);
    }
    for (center, r, n, flip) in [(base, r0, scale(up, -1.0), true), (tip, r1, up, false)] {
        if r <= 0.0 {
            continue;
        }
        let col = to_srgb(light.shade(n, albedo, 0.2, 0.0), 1.0);
        let mid = b.vertex(center, col);
        let first = b.vertex_count();
        for i in 0..segs {
            let a = i as f32 / segs as f32 * std::f32::consts::TAU;
            let (s, c) = a.sin_cos();
            b.vertex(add(center, scale(add(scale(e1, c), scale(e2, s)), r)), col);
        }
        for i in 0..segs {
            let (p, q) = (first + i, first + (i + 1) % segs);
            if flip {
                b.triangle(mid, q, p)
            } else {
                b.triangle(mid, p, q)
            }
        }
    }
}

/// A soft shadow on a level surface at height `y`: an ellipse of radii `rx`, `rz` that
/// is darkest in the middle and fades out at its edge.
pub fn soft_shadow(b: &mut Builder, c: V3, rx: f32, rz: f32, darkness: f32) {
    let segs = 24;
    let rings = [
        (0.0, darkness),
        (0.55, darkness * 0.85),
        (0.85, darkness * 0.4),
        (1.0, 0.0),
    ];
    let base = b.vertex_count();
    for &(k, a) in &rings {
        for i in 0..segs {
            let t = i as f32 / segs as f32 * std::f32::consts::TAU;
            b.vertex(
                [c[0] + t.cos() * rx * k, c[1], c[2] + t.sin() * rz * k],
                [0, 0, 0, (a * 255.0) as u8],
            );
        }
    }
    for r in 0..rings.len() as u32 - 1 {
        for i in 0..segs {
            let j = (i + 1) % segs;
            let (a, bb) = (base + r * segs + i, base + r * segs + j);
            let (c2, d) = (a + segs, bb + segs);
            // Counterclockwise seen from above.
            b.quad(a, c2, d, bb);
        }
    }
}

/// Text in the 3x5 dot font, as glowing dots on the plane through `center` spanned by
/// `right` and `up` (unit vectors), facing `right` x `up`. `pitch` is the dot spacing.
pub fn dot_text(
    b: &mut Builder,
    center: V3,
    right: V3,
    up: V3,
    pitch: f32,
    text: &str,
    color: [u8; 4],
) {
    let cols = (text.chars().count() * 4).saturating_sub(1) as f32;
    let at = |u: f32, v: f32, lift: f32| {
        let n = cross(right, up);
        add(
            add(add(center, scale(right, u)), scale(up, v)),
            scale(n, lift),
        )
    };
    let dots: Vec<(f32, f32)> = gfx::text_dots(text)
        .map(|(col, row)| {
            (
                (col as f32 + 0.5 - cols / 2.0) * pitch,
                (2.5 - row as f32) * pitch,
            )
        })
        .collect();
    let square = |b: &mut Builder, u: f32, v: f32, side: f32, lift: f32, col: [u8; 4]| {
        let h = side / 2.0;
        let q = [
            b.vertex(at(u - h, v - h, lift), col),
            b.vertex(at(u + h, v - h, lift), col),
            b.vertex(at(u + h, v + h, lift), col),
            b.vertex(at(u - h, v + h, lift), col),
        ];
        b.quad(q[0], q[1], q[2], q[3]);
        b.quad(q[3], q[2], q[1], q[0]);
    };
    for &(u, v) in &dots {
        square(b, u, v, pitch * 0.8, 0.0, color);
    }
    let glow = [color[0], color[1], color[2], 48];
    for &(u, v) in &dots {
        square(b, u, v, pitch * 1.7, -0.0005, glow);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn light() -> Light {
        Light {
            sun_dir: normalize([0.3, 1.0, 0.4]),
            sun: [2.0; 3],
            sky: [0.3; 3],
            ground: [0.05; 3],
        }
    }

    #[test]
    fn icosphere_is_closed_and_faces_outward() {
        let (p, f) = &*icosphere(2);
        assert_eq!(p.len(), 162);
        assert_eq!(f.len(), 320);
        for &[a, b, c] in f {
            let [a, b, c] = [a, b, c].map(|i| p[i as usize]);
            let n = cross(sub(b, a), sub(c, a));
            assert!(dot(n, a) > 0.0);
        }
    }

    #[test]
    fn a_cloud_stays_in_its_box_and_has_a_soft_skin() {
        let half = [0.08, 0.03, 0.05];
        let mut b = Builder::new([0.081, 0.06, 0.051]);
        cloud(&mut b, [0.0, 0.0, 0.0], half, 3, &light(), 0.3);
        let (pos, _, colors, idx) = b.finish();
        assert!(pos.chunks(3).all(|p| p[1] >= -0.035));
        assert!(colors.chunks(4).any(|c| c[3] < 255));
        assert!(idx.len() / 3 > 1000);
    }

    #[test]
    fn storm_clouds_are_darker() {
        let mean = |gloom: f32| {
            let mut b = Builder::default();
            cloud(&mut b, [0.0; 3], [0.08, 0.03, 0.05], 3, &light(), gloom);
            let c = b.colors;
            c.chunks(4).map(|c| c[0] as f32).sum::<f32>() / (c.len() / 4) as f32
        };
        assert!(mean(0.9) < mean(0.1) - 20.0);
    }

    #[test]
    fn rain_changes_with_the_frame() {
        let zone = Fallzone {
            min: [-0.1, 0.0, -0.1],
            max: [0.1, 0.1, 0.1],
        };
        let draw = |frame| {
            let mut b = Builder::default();
            rain(&mut b, zone, 20, 0.02, [0.1, 0.0, 0.0], [0.8; 3], frame);
            b.positions
        };
        assert_ne!(draw(1), draw(2));
        assert_eq!(draw(1), draw(1));
    }

    #[test]
    fn text_has_dots_and_glow() {
        let mut b = Builder::default();
        dot_text(
            &mut b,
            [0.0; 3],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            0.01,
            "18°",
            [90, 235, 255, 255],
        );
        assert!(b.triangle_count() > 40);
    }
}
