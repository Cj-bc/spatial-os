//! The tap: a brass spout that floats in the volume. Dragging it moves it, and clicking it
//! opens or closes it. Its place is in the volume's own coordinates.

use contact::{V3, add, dot, len, scale, sub};

use crate::spatial::system::types::{Collider, PointerPhase, Vec3, VolumePointerEvent};

/// Its outline from the spout up to the wheel, as distances from its axis and heights.
pub const BODY: [(f32, f32); 8] = [
    (0.0, -0.06),
    (0.012, -0.06),
    (0.012, -0.03),
    (0.022, -0.015),
    (0.022, 0.02),
    (0.008, 0.028),
    (0.008, 0.045),
    (0.0, 0.045),
];
pub const WHEEL: [(f32, f32); 4] = [(0.0, 0.043), (0.036, 0.043), (0.036, 0.052), (0.0, 0.052)];
/// Half the size of the box that can be pointed at, a little larger than the tap.
const GRIP: V3 = [0.05, 0.075, 0.05];
/// How far a pointer has to move the tap before that is a drag and not a click.
const CLICK: f32 = 0.02;

pub struct Tap {
    pub at: V3,
    pub open: bool,
    held: Option<Held>,
}

/// A pointer that went down on the tap.
struct Held {
    pointer: u32,
    /// How far along the pointer's ray it holds the tap, in lengths of the ray's direction.
    range: f32,
    /// From the point it holds to the tap.
    offset: V3,
    /// Where the tap was when it went down.
    from: V3,
    dragged: bool,
}

fn v3(v: Vec3) -> V3 {
    [v.x, v.y, v.z]
}

impl Tap {
    pub fn new(at: V3) -> Tap {
        Tap {
            at,
            open: true,
            held: None,
        }
    }

    /// Where the water comes out.
    pub fn spout(&self) -> V3 {
        add(self.at, [0.0, BODY[0].1, 0.0])
    }

    /// Follows a pointer. The tap stays inside a box of `half` to each side. Returns whether
    /// it looks different or has moved.
    pub fn handle(&mut self, event: &VolumePointerEvent, half: f32) -> bool {
        let (origin, direction) = (v3(event.ray.origin), v3(event.ray.direction));
        if event.phase == PointerPhase::Down {
            // The first hand on it keeps it.
            if let (None, Some(point)) = (&self.held, event.point.map(v3)) {
                self.held = Some(Held {
                    pointer: event.pointer_id,
                    range: dot(sub(point, origin), direction) / dot(direction, direction),
                    offset: sub(self.at, point),
                    from: self.at,
                    dragged: false,
                });
            }
            return false;
        }
        let Some(held) = self.held.as_mut().filter(|h| h.pointer == event.pointer_id) else {
            return false;
        };
        match event.phase {
            PointerPhase::Move => {
                let to = add(add(origin, scale(direction, held.range)), held.offset);
                held.dragged |= len(sub(to, held.from)) > CLICK;
                if held.dragged {
                    self.at = [0, 1, 2].map(|k| to[k].clamp(GRIP[k] - half, half - GRIP[k]));
                }
                held.dragged
            }
            PointerPhase::Up => {
                let clicked = !held.dragged;
                self.open ^= clicked;
                self.held = None;
                clicked
            }
            PointerPhase::Cancel => {
                self.held = None;
                false
            }
            PointerPhase::Down => unreachable!("handled above"),
        }
    }

    /// The box round it as twelve triangles.
    pub fn collider(&self) -> Collider {
        let mut positions = Vec::with_capacity(24);
        for i in 0..8 {
            for k in 0..3 {
                let side = if i >> k & 1 == 0 { -GRIP[k] } else { GRIP[k] };
                positions.push(self.at[k] + side);
            }
        }
        // Corner i is on the far side along x, y and z where its bits 1, 2 and 4 are set.
        let faces = [
            [0, 4, 6, 2],
            [1, 3, 7, 5],
            [0, 1, 5, 4],
            [2, 6, 7, 3],
            [0, 2, 3, 1],
            [4, 5, 7, 6],
        ];
        Collider {
            positions,
            indices: faces
                .iter()
                .flat_map(|f| [f[0], f[1], f[2], f[0], f[2], f[3]])
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spatial::system::types::Ray;

    /// Pointer `id` at (x, y), looking along -Z from 2 m in front of the tap's plane.
    fn event(id: u32, phase: PointerPhase, x: f32, y: f32, hit: bool) -> VolumePointerEvent {
        let at = |z| Vec3 { x, y, z };
        VolumePointerEvent {
            pointer_id: id,
            phase,
            ray: Ray {
                origin: at(2.0),
                direction: Vec3 {
                    x: 0.0,
                    y: 0.0,
                    z: -1.0,
                },
            },
            point: hit.then(|| at(GRIP[2])),
        }
    }
    fn near(a: V3, b: V3) -> bool {
        len(sub(a, b)) < 1e-5
    }

    #[test]
    fn a_click_opens_and_closes_it_even_if_the_hand_shakes() {
        let mut tap = Tap::new([0.0; 3]);
        assert!(!tap.handle(&event(1, PointerPhase::Down, 0.01, 0.0, true), 1.0));
        assert!(!tap.handle(&event(1, PointerPhase::Move, 0.02, 0.01, true), 1.0));
        assert!(tap.handle(&event(1, PointerPhase::Up, 0.02, 0.01, true), 1.0));
        assert!(!tap.open && near(tap.at, [0.0; 3]));
        tap.handle(&event(1, PointerPhase::Down, 0.0, 0.0, true), 1.0);
        tap.handle(&event(1, PointerPhase::Up, 0.0, 0.0, true), 1.0);
        assert!(tap.open);
    }

    #[test]
    fn a_drag_moves_it_as_far_as_the_pointer_and_not_out_of_the_box() {
        let mut tap = Tap::new([0.1, 0.0, 0.0]);
        tap.handle(&event(1, PointerPhase::Down, 0.12, 0.01, true), 1.0);
        assert!(tap.handle(&event(1, PointerPhase::Move, 0.42, -0.19, false), 1.0));
        assert!(near(tap.at, [0.4, -0.2, 0.0]), "{:?}", tap.at);
        tap.handle(&event(1, PointerPhase::Move, 5.0, 5.0, false), 1.0);
        assert!(near(tap.at, [0.95, 0.925, 0.0]), "{:?}", tap.at);
        // Back where it started, it was still a drag.
        tap.handle(&event(1, PointerPhase::Move, 0.12, 0.01, false), 1.0);
        assert!(!tap.handle(&event(1, PointerPhase::Up, 0.12, 0.01, true), 1.0));
        assert!(tap.open);
    }

    #[test]
    fn only_the_pointer_that_took_it_moves_it_and_a_miss_or_cancel_does_nothing() {
        let mut tap = Tap::new([0.0; 3]);
        tap.handle(&event(1, PointerPhase::Down, 0.0, 0.0, false), 1.0);
        assert!(!tap.handle(&event(1, PointerPhase::Up, 0.0, 0.0, true), 1.0));
        tap.handle(&event(1, PointerPhase::Down, 0.0, 0.0, true), 1.0);
        tap.handle(&event(2, PointerPhase::Down, 0.0, 0.0, true), 1.0);
        assert!(!tap.handle(&event(2, PointerPhase::Move, 0.5, 0.0, true), 1.0));
        assert!(!tap.handle(&event(2, PointerPhase::Up, 0.5, 0.0, true), 1.0));
        assert!(!tap.handle(&event(1, PointerPhase::Cancel, 0.0, 0.0, true), 1.0));
        assert!(!tap.handle(&event(1, PointerPhase::Up, 0.0, 0.0, true), 1.0));
        assert!(tap.open && near(tap.at, [0.0; 3]));
    }
}
