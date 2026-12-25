//! What the water app draws: the tap, and every drop as a soft round spot on the surface it
//! is on, or as a streak along its way while it falls. The spots overlap into a puddle.

use contact::{Pose, V3, add, cross, len, scale, sub};

use crate::sim::{Drop, LIFE, RADIUS, RATE};
use crate::spatial::system::volumes::Mesh;
use crate::tap::{BODY, Tap, WHEEL};

type Rgb = [u8; 3];

const BRASS: Rgb = [205, 160, 75];
const OPEN: Rgb = [60, 150, 240];
const CLOSED: Rgb = [200, 70, 60];
const STILL_WATER: Rgb = [60, 155, 245];
const FAST_WATER: Rgb = [205, 232, 255];
/// The speed at which water looks its brightest, in m/s.
const BRIGHT_AT: f32 = 2.5;

/// Sides of the round parts of the tap and corners of a spot.
const TURNS: usize = 16;
const CORNERS: usize = 6;
/// How wide a spot is, and how far over its surface, in metres.
const SPOT: f32 = 0.034;
const LIFT: f32 = 0.002;
const SPOT_ALPHA: f32 = 120.0;
/// How thick a streak is in the middle, and its least length to each side.
const STREAK: f32 = 0.007;
const SHORT: f32 = 0.009;
const STREAK_ALPHA: f32 = 170.0;
/// How long before it dries up a drop starts to fade.
const FADE: f32 = 1.5;

fn empty() -> Mesh {
    Mesh {
        positions: vec![],
        normals: vec![],
        colors: vec![],
        indices: vec![],
    }
}

fn vertex(m: &mut Mesh, at: V3, normal: V3, [r, g, b]: Rgb, alpha: u8) -> u32 {
    m.positions.extend(at);
    m.normals.extend(normal);
    m.colors.extend([r, g, b, alpha]);
    (m.positions.len() / 3 - 1) as u32
}

/// Turns `outline`, distances from the axis and heights going up its outside, about the
/// vertical through `at`.
fn lathe(m: &mut Mesh, at: V3, outline: &[(f32, f32)], color: Rgb) {
    for pair in outline.windows(2) {
        let [(r0, y0), (r1, y1)] = [pair[0], pair[1]];
        let (out, up) = (y1 - y0, r0 - r1);
        let l = out.hypot(up);
        if l < 1e-6 {
            continue;
        }
        let mut around = [[0; 2]; TURNS + 1];
        for (k, ends) in around.iter_mut().enumerate() {
            let (sin, cos) = (std::f32::consts::TAU * k as f32 / TURNS as f32).sin_cos();
            let normal = [out / l * sin, up / l, out / l * cos];
            *ends = [(r0, y0), (r1, y1)]
                .map(|(r, y)| vertex(m, add(at, [r * sin, y, r * cos]), normal, color, 255));
        }
        for k in 0..TURNS {
            let ([a, b], [c, d]) = (around[k], around[k + 1]);
            m.indices.extend([a, c, d, a, d, b]);
        }
    }
}

/// Two directions across the unit vector `n`, so that `a`, `b` and `n` are right-handed.
fn across(n: V3) -> (V3, V3) {
    let other = if n[1].abs() < 0.9 {
        [0.0, 1.0, 0.0]
    } else {
        [0.0, 0.0, 1.0]
    };
    let a = cross(other, n);
    let a = scale(a, 1.0 / len(a));
    (a, cross(n, a))
}

fn water_color(speed: f32) -> Rgb {
    let t = (speed / BRIGHT_AT).min(1.0);
    [0, 1, 2].map(|k| (STILL_WATER[k] as f32 * (1.0 - t) + FAST_WATER[k] as f32 * t) as u8)
}

/// Everything in the volume's coordinates, none of it further than `half` from the middle.
/// Drops are drawn where they will be `ahead` seconds after their last step.
pub fn mesh(tap: &Tap, drops: &[Drop], pose: &Pose, ahead: f32, half: f32) -> Mesh {
    let mut m = empty();
    lathe(&mut m, tap.at, &BODY, BRASS);
    lathe(&mut m, tap.at, &WHEEL, if tap.open { OPEN } else { CLOSED });

    // Drops near a side of the box are cut flat there.
    let local = |p: V3| pose.to_local(p).map(|x| x.clamp(-half, half));
    for d in drops {
        let speed = len(d.velocity);
        let color = water_color(speed);
        let left = ((LIFE - d.age) / FADE).clamp(0.0, 1.0);
        let at = add(d.at, scale(d.velocity, ahead));
        if let Some(n) = d.on {
            let middle = sub(at, scale(n, RADIUS - LIFT));
            let normal = pose.turn_back(n);
            let (a, b) = across(n);
            let first = vertex(
                &mut m,
                local(middle),
                normal,
                color,
                (SPOT_ALPHA * left) as u8,
            );
            for k in 0..CORNERS {
                let (sin, cos) = (std::f32::consts::TAU * k as f32 / CORNERS as f32).sin_cos();
                let edge = add(scale(a, SPOT * left * cos), scale(b, SPOT * left * sin));
                vertex(&mut m, local(add(middle, edge)), normal, color, 0);
                let k = k as u32;
                let next = (k + 1) % CORNERS as u32;
                m.indices.extend([first, first + 1 + k, first + 1 + next]);
            }
        } else {
            let way = if speed > 1e-3 {
                scale(d.velocity, 1.0 / speed)
            } else {
                [0.0, -1.0, 0.0]
            };
            let (a, b) = across(way);
            // Long enough to reach the drops let out just before and after it.
            let long = scale(way, (speed / RATE).max(SHORT));
            let alpha = (STREAK_ALPHA * left) as u8;
            let ends = [add(at, long), sub(at, long)]
                .map(|p| vertex(&mut m, local(p), [0.0; 3], color, alpha));
            let ring = [a, b, scale(a, -1.0), scale(b, -1.0)].map(|o| {
                vertex(
                    &mut m,
                    local(add(at, scale(o, STREAK))),
                    [0.0; 3],
                    color,
                    alpha,
                )
            });
            for k in 0..4 {
                let (p, q) = (ring[k], ring[(k + 1) % 4]);
                m.indices.extend([ends[0], p, q, ends[1], q, p]);
            }
        }
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::Water;
    use contact::{Field, Side, dot};

    fn at(m: &Mesh, i: u32) -> V3 {
        let i = i as usize * 3;
        [m.positions[i], m.positions[i + 1], m.positions[i + 2]]
    }

    #[test]
    fn the_tap_faces_outward_all_round() {
        let tap = Tap::new([0.0; 3]);
        let m = mesh(&tap, &[], &Pose::HERE, 0.0, 1.0);
        for t in m.indices.as_chunks::<3>().0 {
            let [a, b, c] = t.map(|i| at(&m, i));
            let winds = cross(sub(b, a), sub(c, a));
            let i = t[0] as usize * 3;
            let normal = [m.normals[i], m.normals[i + 1], m.normals[i + 2]];
            assert!((len(normal) - 1.0).abs() < 1e-5);
            // Triangles on the axis have no area.
            assert!(dot(winds, normal) >= -1e-9);
        }
        assert!(m.colors.as_chunks::<4>().0.iter().all(|c| c[3] == 255));
    }

    #[test]
    fn water_at_the_sides_of_a_moved_volume_is_drawn_inside_it() {
        let mut field = Field::new([1.1; 3]);
        let y = -0.999;
        let floor = [-1.0, y, 1.0, 1.0, y, 1.0, 1.0, y, -1.0, -1.0, y, -1.0];
        field.add(&floor, &[0, 1, 2, 0, 2, 3], Side::Top);
        let tap = Tap::new([0.95, -0.9, 0.95]);
        let mut water = Water::default();
        let pose = Pose {
            position: [0.01, 0.0, -0.02],
            ..Pose::HERE
        };
        for _ in 0..120 {
            water.advance(1.0 / 60.0, &field, Some(pose.to_scan(tap.spout())));
        }
        assert!(water.drops().iter().any(|d| d.on.is_some()));
        let m = mesh(&tap, water.drops(), &pose, water.left, 1.0);
        assert!(m.positions.iter().all(|x| x.abs() <= 1.0));
        let count = m.positions.len() / 3;
        assert_eq!([m.normals.len(), m.colors.len()], [count * 3, count * 4]);
        assert!(m.indices.iter().all(|&i| (i as usize) < count));
    }
}
