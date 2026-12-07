//! Window-management policy: placement, hit testing, pointer capture, focus and draw order.
//! The host hands in a surface snapshot and ordered input each frame and gets back
//! draw commands and per-surface deliveries. No browser APIs are reachable from here.

use std::cell::RefCell;
use std::collections::BTreeMap;

use exports::spatial::system::compositor::{
    Cursor, Decoration, DecorationKind, Delivery, FrameResult, Guest,
};
use spatial::system::types::{
    PointerEvent, PointerPhase, Quad, Ray, SpatialEvent, SurfaceInfo, Vec3,
};

wit_bindgen::generate!({ world: "compositor-component", path: "../../wit" });

/// Length of a ray drawn when it hits nothing.
const MISS_LENGTH: f32 = 3.0;

/// The drag handle is a bar just above each panel, as wide as the panel.
const HANDLE_HEIGHT: f32 = 0.07;
const HANDLE_GAP: f32 = 0.01;

/// Dragging cannot take a panel farther than this from the reference origin, so a
/// stray ray cannot throw a panel out of reach.
const MAX_DISTANCE: f32 = 6.0;

/// Initial placement policy. The default build puts panels side by side; the `vertical`
/// build is the replacement compositor that stacks them. A panel that has been dragged
/// keeps its own position; see `State::placements`.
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

/// Where a ray meets the plane of an axis-aligned rectangle. `u` and `v` run from 0 to 1
/// from the rectangle's top-left corner.
struct PlaneHit {
    t: f32,
    point: Vec3,
    u: f32,
    v: f32,
}

fn plane_hit(center: &Vec3, width: f32, height: f32, ray: &Ray) -> Option<PlaneHit> {
    let d = &ray.direction;
    let o = &ray.origin;
    if d.z == 0.0 {
        return None;
    }
    let t = (center.z - o.z) / d.z;
    if !(t > 0.0 && t.is_finite()) {
        return None;
    }
    let point = Vec3 {
        x: o.x + t * d.x,
        y: o.y + t * d.y,
        z: center.z,
    };
    if !(point.x.is_finite() && point.y.is_finite()) {
        return None;
    }
    Some(PlaneHit {
        t,
        point,
        u: (point.x - (center.x - width / 2.0)) / width,
        v: ((center.y + height / 2.0) - point.y) / height,
    })
}

fn inside(h: &PlaneHit) -> bool {
    (0.0..=1.0).contains(&h.u) && (0.0..=1.0).contains(&h.v)
}

/// Intersects a ray with a quad's plane. `bounded` rejects points outside the panel,
/// which is how hit testing works; captured pointers keep mapping outside it.
fn intersect(quad: &Quad, surface: &SurfaceInfo, ray: &Ray, bounded: bool) -> Option<Hit> {
    let h = plane_hit(&quad.center, quad.width, quad.height, ray)?;
    if bounded && !inside(&h) {
        return None;
    }
    Some(Hit {
        surface_id: quad.surface_id,
        t: h.t,
        point: h.point,
        x: h.u * surface.width as f32,
        y: h.v * surface.height as f32,
    })
}

/// Center, width and height of the drag handle belonging to a panel.
fn handle_rect(quad: &Quad) -> (Vec3, f32, f32) {
    (
        Vec3 {
            x: quad.center.x,
            y: quad.center.y + quad.height / 2.0 + HANDLE_GAP + HANDLE_HEIGHT / 2.0,
            z: quad.center.z,
        },
        quad.width,
        HANDLE_HEIGHT,
    )
}

/// What a ray points at first: a panel's content or its drag handle.
enum Target {
    Content(Hit),
    Handle {
        surface_id: u32,
        t: f32,
        point: Vec3,
    },
}

impl Target {
    fn t(&self) -> f32 {
        match self {
            Target::Content(h) => h.t,
            Target::Handle { t, .. } => *t,
        }
    }
}

fn nearest_target(quads: &[Quad], surfaces: &[SurfaceInfo], ray: &Ray) -> Option<Target> {
    let content = quads
        .iter()
        .zip(surfaces)
        .filter_map(|(q, s)| intersect(q, s, ray, true))
        .map(Target::Content);
    let handles = quads.iter().filter_map(|q| {
        let (c, w, h) = handle_rect(q);
        let hit = plane_hit(&c, w, h, ray).filter(inside)?;
        Some(Target::Handle {
            surface_id: q.surface_id,
            t: hit.t,
            point: hit.point,
        })
    });
    content
        .chain(handles)
        .min_by(|a, b| a.t().total_cmp(&b.t()))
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

/// A pointer is hovering, captured by the surface it went down on, or dragging a
/// panel by its handle. A drag keeps the offset from the panel's center to the point
/// that was grabbed, so the panel does not jump to the ray.
#[derive(Clone, Copy)]
enum Grip {
    Free,
    Captured { surface_id: u32, x: f32, y: f32 },
    Dragging { surface_id: u32, dx: f32, dy: f32 },
}

impl Grip {
    fn surface_id(self) -> Option<u32> {
        match self {
            Grip::Free => None,
            Grip::Captured { surface_id, .. } | Grip::Dragging { surface_id, .. } => {
                Some(surface_id)
            }
        }
    }
}

struct Pointer {
    ray: Option<Ray>,
    grip: Grip,
}

#[derive(Default)]
struct State {
    pointers: BTreeMap<u32, Pointer>,
    focus: Option<u32>,
    /// Where each live panel's center is. A panel gets its slot from `layout` when it
    /// first appears and keeps it, or wherever the user dragged it, until it goes away.
    placements: BTreeMap<u32, Vec3>,
}

fn find<'a>(
    quads: &'a [Quad],
    surfaces: &'a [SurfaceInfo],
    id: u32,
) -> Option<(&'a Quad, &'a SurfaceInfo)> {
    quads.iter().zip(surfaces).find(|(q, _)| q.surface_id == id)
}

impl State {
    /// Panels in surface-ID order at their current positions.
    fn place(&mut self, surfaces: &[SurfaceInfo]) -> Vec<Quad> {
        let slots = layout(surfaces);
        self.placements
            .retain(|id, _| surfaces.iter().any(|s| s.id == *id));
        slots
            .into_iter()
            .map(|slot| {
                let center = *self
                    .placements
                    .entry(slot.surface_id)
                    .or_insert(slot.center);
                Quad { center, ..slot }
            })
            .collect()
    }

    fn frame(&mut self, mut surfaces: Vec<SurfaceInfo>, events: Vec<SpatialEvent>) -> FrameResult {
        surfaces.sort_by_key(|s| s.id);
        let mut quads = self.place(&surfaces);

        // A surface that went away releases its captures, drags and focus.
        for p in self.pointers.values_mut() {
            if let Some(id) = p.grip.surface_id()
                && find(&quads, &surfaces, id).is_none()
            {
                p.grip = Grip::Free;
            }
        }
        if self
            .focus
            .is_some_and(|f| find(&quads, &surfaces, f).is_none())
        {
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
                    // A second down without an up supersedes the first press or drag.
                    if let Grip::Captured { surface_id, x, y } = grip {
                        deliver(surface_id, id, PointerPhase::Cancel, x, y);
                    }
                    pointer.grip = Grip::Free;
                    let Some(ray) = &ev.target_ray else { continue };
                    match nearest_target(&quads, &surfaces, ray) {
                        Some(Target::Content(h)) => {
                            pointer.grip = Grip::Captured {
                                surface_id: h.surface_id,
                                x: h.x,
                                y: h.y,
                            };
                            self.focus = Some(h.surface_id);
                            deliver(h.surface_id, id, PointerPhase::Down, h.x, h.y);
                        }
                        // The handle belongs to the compositor: the app is told nothing.
                        Some(Target::Handle {
                            surface_id, point, ..
                        }) => {
                            let (q, _) = find(&quads, &surfaces, surface_id)
                                .expect("handles belong to live panels");
                            pointer.grip = Grip::Dragging {
                                surface_id,
                                dx: point.x - q.center.x,
                                dy: point.y - q.center.y,
                            };
                            self.focus = Some(surface_id);
                        }
                        None => {}
                    }
                }
                (PointerPhase::Move | PointerPhase::Up, Grip::Dragging { surface_id, dx, dy }) => {
                    if ev.phase == PointerPhase::Up {
                        pointer.grip = Grip::Free;
                    } else if let Some(ray) = &ev.target_ray
                        && let Some(q) = quads.iter_mut().find(|q| q.surface_id == surface_id)
                        && let Some(h) = plane_hit(&q.center, q.width, q.height, ray)
                    {
                        let mut c = Vec3 {
                            x: h.point.x - dx,
                            y: h.point.y - dy,
                            z: q.center.z,
                        };
                        let len = (c.x * c.x + c.y * c.y + c.z * c.z).sqrt();
                        if len > MAX_DISTANCE {
                            let s = MAX_DISTANCE / len;
                            (c.x, c.y, c.z) = (c.x * s, c.y * s, c.z * s);
                        }
                        q.center = c;
                        self.placements.insert(surface_id, c);
                    }
                }
                (PointerPhase::Move | PointerPhase::Up, Grip::Captured { surface_id, x, y }) => {
                    let (q, s) = find(&quads, &surfaces, surface_id)
                        .expect("captures on vanished surfaces were released");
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
                // Where the ray ends. A held pointer keeps following its panel's plane.
                let end = match p.grip.surface_id() {
                    Some(id) => find(&quads, &surfaces, id)
                        .and_then(|(q, s)| intersect(q, s, &ray, false))
                        .map(|h| h.point),
                    None => nearest_target(&quads, &surfaces, &ray).map(|t| match t {
                        Target::Content(h) => h.point,
                        Target::Handle { point, .. } => point,
                    }),
                };
                let (end, hit) = match end {
                    Some(point) => (point, true),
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

        let dragged: Vec<u32> = self
            .pointers
            .values()
            .filter_map(|p| match p.grip {
                Grip::Dragging { surface_id, .. } => Some(surface_id),
                _ => None,
            })
            .collect();
        let decorations = quads
            .iter()
            .map(|q| {
                let (center, width, height) = handle_rect(q);
                let held = dragged.contains(&q.surface_id);
                Decoration {
                    center,
                    width,
                    height,
                    kind: if held {
                        DecorationKind::HandleActive
                    } else {
                        DecorationKind::Handle
                    },
                }
            })
            .collect();

        FrameResult {
            quads,
            deliveries,
            cursors,
            focus: self.focus,
            decorations,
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
        match nearest_target(&[far, near], &s, &ray) {
            Some(Target::Content(h)) => assert_eq!(h.surface_id, 2),
            _ => panic!("expected a content hit"),
        }
    }

    /// Ray from the origin toward the drag handle of surface `id` at its default
    /// position, offset by `dx` metres sideways.
    fn ray_to_handle(id: u32, dx: f32) -> Ray {
        let q = layout(&surfaces())
            .into_iter()
            .find(|q| q.surface_id == id)
            .unwrap();
        let (c, _, _) = handle_rect(&q);
        Ray {
            origin: Vec3 {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            },
            direction: Vec3 {
                x: c.x + dx,
                y: c.y,
                z: c.z,
            },
        }
    }

    fn center_of(r: &FrameResult, id: u32) -> Vec3 {
        r.quads.iter().find(|q| q.surface_id == id).unwrap().center
    }

    /// A ray along `base` that is shifted by (dx, dy) metres at the panel plane.
    fn shifted(base: Ray, dx: f32, dy: f32) -> Ray {
        Ray {
            origin: base.origin,
            direction: Vec3 {
                x: base.direction.x + dx,
                y: base.direction.y + dy,
                z: base.direction.z,
            },
        }
    }

    #[test]
    fn handle_sits_above_its_panel_and_is_not_content() {
        let r = State::default().frame(surfaces(), vec![]);
        for q in &r.quads {
            let d = r
                .decorations
                .iter()
                .find(|d| (d.center.x - q.center.x).abs() < 1e-6)
                .unwrap();
            assert!(d.center.y - d.height / 2.0 >= q.center.y + q.height / 2.0);
            assert_eq!(d.width, q.width);
        }
        assert_eq!(r.decorations.len(), 2);
    }

    #[test]
    fn pressing_a_handle_drags_without_telling_the_app() {
        let mut st = State::default();
        let r = st.frame(
            surfaces(),
            vec![ev(1, PointerPhase::Down, Some(ray_to_handle(1, 0.0)))],
        );
        assert!(r.deliveries.is_empty());
        assert_eq!(r.focus, Some(1));
        assert!(
            r.decorations
                .iter()
                .any(|d| matches!(d.kind, DecorationKind::HandleActive))
        );
        let before = center_of(&r, 1);
        let moved = shifted(ray_to_handle(1, 0.0), 0.0, 0.0);
        let r = st.frame(surfaces(), vec![ev(1, PointerPhase::Move, Some(moved))]);
        assert!(r.deliveries.is_empty());
        let after = center_of(&r, 1);
        assert!((after.x - before.x).abs() < 1e-4 && (after.y - before.y).abs() < 1e-4);
    }

    #[test]
    fn drag_keeps_the_grab_offset_and_survives_release() {
        let mut st = State::default();
        // Grab the handle 0.1 m right of its center.
        let grab = ray_to_handle(1, 0.1);
        let start = center_of(&st.frame(surfaces(), vec![]), 1);
        st.frame(surfaces(), vec![ev(1, PointerPhase::Down, Some(grab))]);
        // The ray moves 0.5 m right and 0.25 m up at the panel plane. Test rays are
        // unnormalized and point at the plane with t = 1, so a shift is in metres there.
        let r = st.frame(
            surfaces(),
            vec![
                ev(1, PointerPhase::Move, Some(shifted(grab, 0.5, 0.25))),
                ev(1, PointerPhase::Up, Some(shifted(grab, 0.5, 0.25))),
            ],
        );
        let c = center_of(&r, 1);
        assert!(
            (c.x - (start.x + 0.5)).abs() < 1e-3,
            "x {} vs {}",
            c.x,
            start.x
        );
        assert!(
            (c.y - (start.y + 0.25)).abs() < 1e-3,
            "y {} vs {}",
            c.y,
            start.y
        );
        assert_eq!(c.z, start.z);
        assert!(
            r.decorations
                .iter()
                .all(|d| matches!(d.kind, DecorationKind::Handle)),
            "release ends the drag"
        );
        // The panel stays where it was dropped, and the other one did not move.
        let r = st.frame(surfaces(), vec![]);
        assert_eq!(center_of(&r, 1).x, c.x);
        assert_eq!(center_of(&r, 2).x, layout(&surfaces())[1].center.x);
    }

    #[test]
    fn moved_panel_is_hit_at_its_new_place() {
        let mut st = State::default();
        let grab = ray_to_handle(1, 0.0);
        st.frame(surfaces(), vec![ev(1, PointerPhase::Down, Some(grab))]);
        st.frame(
            surfaces(),
            vec![
                ev(1, PointerPhase::Move, Some(shifted(grab, 0.0, -1.0))),
                ev(1, PointerPhase::Up, Some(shifted(grab, 0.0, -1.0))),
            ],
        );
        let c = center_of(&st.frame(surfaces(), vec![]), 1);
        let aim = Ray {
            origin: Vec3 {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            },
            direction: c,
        };
        let r = st.frame(surfaces(), vec![ev(2, PointerPhase::Down, Some(aim))]);
        assert_eq!(summary(&r), vec![(1, 2, PointerPhase::Down)]);
        // Its old spot now hits nothing.
        let old = ray_to(1, 0.0, 0.0);
        let r = st.frame(surfaces(), vec![ev(3, PointerPhase::Down, Some(old))]);
        assert!(r.deliveries.is_empty());
    }

    #[test]
    fn cancel_stops_a_drag_and_keeps_the_panel_where_it_is() {
        let mut st = State::default();
        let grab = ray_to_handle(1, 0.0);
        st.frame(surfaces(), vec![ev(1, PointerPhase::Down, Some(grab))]);
        let r = st.frame(
            surfaces(),
            vec![
                ev(1, PointerPhase::Move, Some(shifted(grab, 0.3, 0.0))),
                ev(1, PointerPhase::Cancel, None),
                ev(1, PointerPhase::Move, Some(shifted(grab, 2.0, 0.0))),
            ],
        );
        assert!(r.deliveries.is_empty());
        let x = center_of(&r, 1).x;
        assert!((x - (layout(&surfaces())[0].center.x + 0.3)).abs() < 1e-3);
    }

    #[test]
    fn a_drag_cannot_throw_a_panel_out_of_reach() {
        let mut st = State::default();
        let grab = ray_to_handle(1, 0.0);
        st.frame(surfaces(), vec![ev(1, PointerPhase::Down, Some(grab))]);
        let r = st.frame(
            surfaces(),
            vec![ev(1, PointerPhase::Move, Some(shifted(grab, 500.0, 500.0)))],
        );
        let c = center_of(&r, 1);
        assert!((c.x * c.x + c.y * c.y + c.z * c.z).sqrt() <= MAX_DISTANCE + 1e-3);
        assert!(c.x.is_finite() && c.y.is_finite() && c.z.is_finite());
    }

    #[test]
    fn closing_a_dragged_panel_ends_the_drag_and_forgets_its_place() {
        let mut st = State::default();
        let grab = ray_to_handle(1, 0.0);
        st.frame(surfaces(), vec![ev(1, PointerPhase::Down, Some(grab))]);
        let only_two = vec![SurfaceInfo {
            id: 2,
            width: 256,
            height: 256,
        }];
        let r = st.frame(
            only_two,
            vec![ev(1, PointerPhase::Move, Some(shifted(grab, 1.0, 0.0)))],
        );
        assert_eq!(r.focus, None);
        assert_eq!(r.quads.len(), 1);
        assert_eq!(st.placements.len(), 1);
    }

    #[test]
    fn two_pointers_drag_two_panels_independently() {
        let mut st = State::default();
        let (g1, g2) = (ray_to_handle(1, 0.0), ray_to_handle(2, 0.0));
        st.frame(
            surfaces(),
            vec![
                ev(1, PointerPhase::Down, Some(g1)),
                ev(2, PointerPhase::Down, Some(g2)),
            ],
        );
        let r = st.frame(
            surfaces(),
            vec![
                ev(1, PointerPhase::Move, Some(shifted(g1, 0.0, 0.5))),
                ev(2, PointerPhase::Move, Some(shifted(g2, 0.0, -0.5))),
            ],
        );
        let (a, b) = (center_of(&r, 1), center_of(&r, 2));
        let (da, db) = (
            &layout(&surfaces())[0].center,
            &layout(&surfaces())[1].center,
        );
        assert!((a.y - (da.y + 0.5)).abs() < 1e-3);
        assert!((b.y - (db.y - 0.5)).abs() < 1e-3);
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
