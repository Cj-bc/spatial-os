//! Window-management policy: placement, hit testing, pointer capture, focus and draw order.
//! The host hands in a surface snapshot and ordered input each frame and gets back
//! draw commands and per-surface deliveries. No browser APIs are reachable from here.

use std::cell::RefCell;
use std::collections::BTreeMap;

use exports::spatial::system::compositor::{Cursor, Delivery, FrameResult, Guest};
use spatial::system::types::{
    PointerEvent, PointerPhase, Quad, Ray, SpatialEvent, SurfaceInfo, Vec3,
};

wit_bindgen::generate!({ world: "compositor-component", path: "../../wit" });

/// Length of a ray drawn when it hits nothing.
const MISS_LENGTH: f32 = 3.0;

/// Placement policy. The default build puts panels side by side; the `vertical`
/// build is the replacement compositor that stacks them.
fn layout(surfaces: &[SurfaceInfo]) -> Vec<Quad> {
    const PANEL_WIDTH: f32 = 0.8;
    const GAP: f32 = 0.2;
    let n = surfaces.len() as f32;
    surfaces
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let width = PANEL_WIDTH;
            let height = PANEL_WIDTH * s.height as f32 / s.width as f32;
            let offset = (i as f32 - (n - 1.0) / 2.0) * (PANEL_WIDTH + GAP);
            let center = if cfg!(feature = "vertical") {
                Vec3 {
                    x: 0.0,
                    y: -offset,
                    z: -1.6,
                }
            } else {
                Vec3 {
                    x: offset,
                    y: 0.0,
                    z: -2.0,
                }
            };
            Quad {
                surface_id: s.id,
                center,
                width,
                height,
            }
        })
        .collect()
}

struct Hit {
    surface_id: u32,
    t: f32,
    point: Vec3,
    x: f32,
    y: f32,
}

/// Intersects a ray with a quad's plane. `bounded` rejects points outside the panel,
/// which is how hit testing works; captured pointers keep mapping outside it.
fn intersect(quad: &Quad, surface: &SurfaceInfo, ray: &Ray, bounded: bool) -> Option<Hit> {
    let d = &ray.direction;
    let o = &ray.origin;
    if d.z == 0.0 {
        return None;
    }
    let t = (quad.center.z - o.z) / d.z;
    if !(t > 0.0 && t.is_finite()) {
        return None;
    }
    let point = Vec3 {
        x: o.x + t * d.x,
        y: o.y + t * d.y,
        z: quad.center.z,
    };
    let left = quad.center.x - quad.width / 2.0;
    let top = quad.center.y + quad.height / 2.0;
    let u = (point.x - left) / quad.width;
    let v = (top - point.y) / quad.height;
    if bounded && !((0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v)) {
        return None;
    }
    Some(Hit {
        surface_id: quad.surface_id,
        t,
        point,
        x: u * surface.width as f32,
        y: v * surface.height as f32,
    })
}

fn nearest_hit(quads: &[Quad], surfaces: &[SurfaceInfo], ray: &Ray) -> Option<Hit> {
    quads
        .iter()
        .zip(surfaces)
        .filter_map(|(q, s)| intersect(q, s, ray, true))
        .min_by(|a, b| a.t.total_cmp(&b.t))
}

fn at(ray: &Ray, t: f32) -> Vec3 {
    let (o, d) = (&ray.origin, &ray.direction);
    let len = (d.x * d.x + d.y * d.y + d.z * d.z).sqrt();
    let s = if len > 0.0 { t / len } else { 0.0 };
    Vec3 {
        x: o.x + s * d.x,
        y: o.y + s * d.y,
        z: o.z + s * d.z,
    }
}

/// A pointer is either hovering or captured by the surface it went down on.
#[derive(Clone, Copy)]
enum Grip {
    Free,
    Captured { surface_id: u32, x: f32, y: f32 },
}

struct Pointer {
    ray: Option<Ray>,
    grip: Grip,
}

#[derive(Default)]
struct State {
    pointers: BTreeMap<u32, Pointer>,
    focus: Option<u32>,
}

impl State {
    fn frame(&mut self, mut surfaces: Vec<SurfaceInfo>, events: Vec<SpatialEvent>) -> FrameResult {
        surfaces.sort_by_key(|s| s.id);
        let quads = layout(&surfaces);
        let find = |id: u32| {
            quads
                .iter()
                .zip(&surfaces)
                .find(|(q, _)| q.surface_id == id)
        };

        // A surface that went away releases its captures and focus.
        for p in self.pointers.values_mut() {
            if let Grip::Captured { surface_id, .. } = p.grip
                && find(surface_id).is_none()
            {
                p.grip = Grip::Free;
            }
        }
        if self.focus.is_some_and(|f| find(f).is_none()) {
            self.focus = None;
        }

        let mut deliveries = Vec::new();
        let mut deliver =
            |surface_id: u32, pointer_id: u32, phase: PointerPhase, x: f32, y: f32| {
                deliveries.push(Delivery {
                    surface_id,
                    event: PointerEvent {
                        pointer_id,
                        phase,
                        x,
                        y,
                    },
                });
            };

        for ev in events {
            let id = ev.pointer_id;
            if ev.phase == PointerPhase::Cancel {
                if let Some(Pointer {
                    grip: Grip::Captured { surface_id, x, y },
                    ..
                }) = self.pointers.remove(&id)
                {
                    deliver(surface_id, id, PointerPhase::Cancel, x, y);
                }
                continue;
            }
            let pointer = self.pointers.entry(id).or_insert(Pointer {
                ray: None,
                grip: Grip::Free,
            });
            if ev.target_ray.is_some() {
                pointer.ray = ev.target_ray;
            }
            match (ev.phase, pointer.grip) {
                (PointerPhase::Down, grip) => {
                    // A second down without an up supersedes the first press.
                    if let Grip::Captured { surface_id, x, y } = grip {
                        deliver(surface_id, id, PointerPhase::Cancel, x, y);
                        pointer.grip = Grip::Free;
                    }
                    let Some(ray) = &ev.target_ray else { continue };
                    if let Some(h) = nearest_hit(&quads, &surfaces, ray) {
                        pointer.grip = Grip::Captured {
                            surface_id: h.surface_id,
                            x: h.x,
                            y: h.y,
                        };
                        self.focus = Some(h.surface_id);
                        deliver(h.surface_id, id, PointerPhase::Down, h.x, h.y);
                    }
                }
                (PointerPhase::Move | PointerPhase::Up, Grip::Captured { surface_id, x, y }) => {
                    let (q, s) =
                        find(surface_id).expect("captures on vanished surfaces were released");
                    let (x, y) = match &ev.target_ray {
                        Some(ray) => intersect(q, s, ray, false).map_or((x, y), |h| (h.x, h.y)),
                        None => (x, y),
                    };
                    if ev.phase == PointerPhase::Up {
                        pointer.grip = Grip::Free;
                    } else {
                        pointer.grip = Grip::Captured { surface_id, x, y };
                    }
                    deliver(surface_id, id, ev.phase, x, y);
                }
                // Hover moves and ups with no matching down are not delivered.
                _ => {}
            }
        }

        let cursors = self
            .pointers
            .iter()
            .filter_map(|(&pointer_id, p)| {
                let ray = p.ray?;
                let hit = match p.grip {
                    Grip::Captured { surface_id, .. } => {
                        find(surface_id).and_then(|(q, s)| intersect(q, s, &ray, false))
                    }
                    Grip::Free => nearest_hit(&quads, &surfaces, &ray),
                };
                let (end, hit) = match hit {
                    Some(h) => (h.point, true),
                    None => (at(&ray, MISS_LENGTH), false),
                };
                Some(Cursor {
                    pointer_id,
                    ray,
                    end,
                    hit,
                })
            })
            .collect();

        let mut quads = quads;
        if let Some(f) = self.focus
            && let Some(i) = quads.iter().position(|q| q.surface_id == f)
        {
            let focused = quads.remove(i);
            quads.push(focused);
        }

        FrameResult {
            quads,
            deliveries,
            cursors,
            focus: self.focus,
        }
    }
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

struct Component;

impl Guest for Component {
    fn frame(surfaces: Vec<SurfaceInfo>, events: Vec<SpatialEvent>) -> FrameResult {
        STATE.with_borrow_mut(|s| s.frame(surfaces, events))
    }
}

export!(Component);

#[cfg(test)]
mod tests {
    use super::*;

    fn surfaces() -> Vec<SurfaceInfo> {
        vec![
            SurfaceInfo {
                id: 1,
                width: 256,
                height: 256,
            },
            SurfaceInfo {
                id: 2,
                width: 256,
                height: 256,
            },
        ]
    }

    /// Ray from the origin toward the center of surface `id` under the current layout,
    /// offset by (dx, dy) metres on the panel plane.
    fn ray_to(id: u32, dx: f32, dy: f32) -> Ray {
        let q = layout(&surfaces())
            .into_iter()
            .find(|q| q.surface_id == id)
            .unwrap();
        Ray {
            origin: Vec3 {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            },
            direction: Vec3 {
                x: q.center.x + dx,
                y: q.center.y + dy,
                z: q.center.z,
            },
        }
    }

    fn ev(pointer_id: u32, phase: PointerPhase, ray: Option<Ray>) -> SpatialEvent {
        SpatialEvent {
            pointer_id,
            phase,
            target_ray: ray,
        }
    }

    fn summary(r: &FrameResult) -> Vec<(u32, u32, PointerPhase)> {
        r.deliveries
            .iter()
            .map(|d| (d.surface_id, d.event.pointer_id, d.event.phase))
            .collect()
    }

    #[test]
    fn panels_do_not_overlap_and_sit_about_two_metres_out() {
        let quads = layout(&surfaces());
        let (a, b) = (&quads[0], &quads[1]);
        let apart_x = (a.center.x - b.center.x).abs() >= (a.width + b.width) / 2.0;
        let apart_y = (a.center.y - b.center.y).abs() >= (a.height + b.height) / 2.0;
        assert!(apart_x || apart_y);
        assert!((-2.1..=-1.5).contains(&a.center.z));
    }

    #[test]
    fn hit_maps_to_top_left_pixels() {
        let s = &surfaces()[0];
        let q = &layout(&surfaces())[0];
        let h = |dx: f32, dy: f32| {
            let ray = ray_to(1, dx, dy);
            let hit = intersect(q, s, &ray, true).unwrap();
            (hit.x.round(), hit.y.round())
        };
        assert_eq!(h(0.0, 0.0), (128.0, 128.0));
        assert_eq!(h(-0.39, 0.39), (3.0, 3.0));
        assert_eq!(h(0.39, -0.39), (253.0, 253.0));
    }

    #[test]
    fn misses_behind_and_parallel_rays() {
        let s = &surfaces()[0];
        let q = &layout(&surfaces())[0];
        let mut behind = ray_to(1, 0.0, 0.0);
        behind.direction.z = -behind.direction.z;
        behind.direction.x = -behind.direction.x;
        assert!(intersect(q, s, &behind, true).is_none());
        let parallel = Ray {
            origin: Vec3 {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            },
            direction: Vec3 {
                x: 1.0,
                y: 0.0,
                z: 0.0,
            },
        };
        assert!(intersect(q, s, &parallel, true).is_none());
    }

    #[test]
    fn nearest_positive_intersection_wins() {
        let s = vec![
            SurfaceInfo {
                id: 1,
                width: 10,
                height: 10,
            },
            SurfaceInfo {
                id: 2,
                width: 10,
                height: 10,
            },
        ];
        let near = Quad {
            surface_id: 2,
            center: Vec3 {
                x: 0.0,
                y: 0.0,
                z: -1.0,
            },
            width: 1.0,
            height: 1.0,
        };
        let far = Quad {
            surface_id: 1,
            center: Vec3 {
                x: 0.0,
                y: 0.0,
                z: -3.0,
            },
            width: 1.0,
            height: 1.0,
        };
        let ray = Ray {
            origin: Vec3 {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            },
            direction: Vec3 {
                x: 0.0,
                y: 0.0,
                z: -1.0,
            },
        };
        assert_eq!(nearest_hit(&[far, near], &s, &ray).unwrap().surface_id, 2);
    }

    #[test]
    fn capture_routes_move_and_up_outside_bounds() {
        let mut st = State::default();
        let r = st.frame(
            surfaces(),
            vec![ev(7, PointerPhase::Down, Some(ray_to(1, 0.0, 0.0)))],
        );
        assert_eq!(summary(&r), vec![(1, 7, PointerPhase::Down)]);
        assert_eq!(r.focus, Some(1));
        // Drag over surface 2 and release there: both still go to surface 1.
        let r = st.frame(
            surfaces(),
            vec![
                ev(7, PointerPhase::Move, Some(ray_to(2, 0.0, 0.0))),
                ev(7, PointerPhase::Up, Some(ray_to(2, 0.0, 0.0))),
            ],
        );
        assert_eq!(
            summary(&r),
            vec![(1, 7, PointerPhase::Move), (1, 7, PointerPhase::Up)]
        );
        assert!(
            r.deliveries[1].event.x > 256.0,
            "outside-bounds coordinates are preserved"
        );
    }

    #[test]
    fn down_and_up_in_one_frame_keep_order() {
        let mut st = State::default();
        let ray = Some(ray_to(2, 0.0, 0.0));
        let r = st.frame(
            surfaces(),
            vec![
                ev(1, PointerPhase::Down, ray),
                ev(1, PointerPhase::Up, ray),
                ev(1, PointerPhase::Down, ray),
            ],
        );
        assert_eq!(
            summary(&r),
            vec![
                (2, 1, PointerPhase::Down),
                (2, 1, PointerPhase::Up),
                (2, 1, PointerPhase::Down)
            ]
        );
    }

    #[test]
    fn cancel_releases_capture_and_suppresses_until_fresh_down() {
        let mut st = State::default();
        st.frame(
            surfaces(),
            vec![ev(3, PointerPhase::Down, Some(ray_to(1, 0.0, 0.0)))],
        );
        let r = st.frame(surfaces(), vec![ev(3, PointerPhase::Cancel, None)]);
        assert_eq!(summary(&r), vec![(1, 3, PointerPhase::Cancel)]);
        assert!(r.cursors.is_empty());
        let r = st.frame(
            surfaces(),
            vec![
                ev(3, PointerPhase::Move, Some(ray_to(1, 0.0, 0.0))),
                ev(3, PointerPhase::Up, Some(ray_to(1, 0.0, 0.0))),
            ],
        );
        assert!(r.deliveries.is_empty());
    }

    #[test]
    fn simultaneous_pointers_do_not_interfere() {
        let mut st = State::default();
        let r = st.frame(
            surfaces(),
            vec![
                ev(1, PointerPhase::Down, Some(ray_to(1, 0.0, 0.0))),
                ev(2, PointerPhase::Down, Some(ray_to(2, 0.0, 0.0))),
                ev(1, PointerPhase::Cancel, None),
                ev(2, PointerPhase::Up, Some(ray_to(2, 0.0, 0.0))),
            ],
        );
        assert_eq!(
            summary(&r),
            vec![
                (1, 1, PointerPhase::Down),
                (2, 2, PointerPhase::Down),
                (1, 1, PointerPhase::Cancel),
                (2, 2, PointerPhase::Up)
            ]
        );
        assert_eq!(r.focus, Some(2));
    }

    #[test]
    fn down_on_empty_space_captures_nothing() {
        let mut st = State::default();
        let miss = Ray {
            origin: Vec3 {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            },
            direction: Vec3 {
                x: 0.0,
                y: 1.0,
                z: -0.01,
            },
        };
        let r = st.frame(
            surfaces(),
            vec![
                ev(1, PointerPhase::Down, Some(miss)),
                ev(1, PointerPhase::Up, Some(miss)),
            ],
        );
        assert!(r.deliveries.is_empty());
        assert_eq!(r.cursors.len(), 1);
        assert!(!r.cursors[0].hit);
    }

    #[test]
    fn vanished_surface_releases_capture() {
        let mut st = State::default();
        st.frame(
            surfaces(),
            vec![ev(1, PointerPhase::Down, Some(ray_to(1, 0.0, 0.0)))],
        );
        let only_two = vec![SurfaceInfo {
            id: 2,
            width: 256,
            height: 256,
        }];
        let r = st.frame(
            only_two,
            vec![ev(1, PointerPhase::Up, Some(ray_to(1, 0.0, 0.0)))],
        );
        assert!(r.deliveries.is_empty());
        assert_eq!(r.focus, None);
    }

    #[test]
    fn focused_surface_draws_last() {
        let mut st = State::default();
        let r = st.frame(
            surfaces(),
            vec![ev(1, PointerPhase::Down, Some(ray_to(1, 0.0, 0.0)))],
        );
        assert_eq!(r.quads.last().unwrap().surface_id, 1);
    }
}
