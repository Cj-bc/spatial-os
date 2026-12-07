//! Window-management policy: placement, hit testing, pointer capture, focus and draw order.
//! The host hands in a surface snapshot and ordered input each frame and gets back
//! draw commands and per-surface deliveries. No browser APIs are reachable from here.

use std::cell::RefCell;
use std::collections::BTreeMap;

use exports::spatial::system::compositor::{
    Cursor, Decoration, DecorationKind, Delivery, FrameResult, Guest,
};
use spatial::system::types::{
    Plane, PlaneKind, PointerEvent, PointerPhase, Quad, Quat, Ray, SpatialEvent, SurfaceInfo, Vec3,
};

wit_bindgen::generate!({ world: "compositor-component", path: "../../wit" });

const fn v3(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3 { x, y, z }
}

fn add(a: Vec3, b: Vec3) -> Vec3 {
    v3(a.x + b.x, a.y + b.y, a.z + b.z)
}

fn sub(a: Vec3, b: Vec3) -> Vec3 {
    v3(a.x - b.x, a.y - b.y, a.z - b.z)
}

fn scale(a: Vec3, s: f32) -> Vec3 {
    v3(a.x * s, a.y * s, a.z * s)
}

fn dot(a: Vec3, b: Vec3) -> f32 {
    a.x * b.x + a.y * b.y + a.z * b.z
}

fn cross(a: Vec3, b: Vec3) -> Vec3 {
    v3(
        a.y * b.z - a.z * b.y,
        a.z * b.x - a.x * b.z,
        a.x * b.y - a.y * b.x,
    )
}

fn len(a: Vec3) -> f32 {
    dot(a, a).sqrt()
}

fn normalize(a: Vec3) -> Option<Vec3> {
    let l = len(a);
    (l > 1e-6 && l.is_finite()).then(|| scale(a, 1.0 / l))
}

/// A panel's axes in reference space. `right` and `up` lie in its plane and `normal`
/// points out of its front.
#[derive(Clone, Copy)]
struct Basis {
    right: Vec3,
    up: Vec3,
    normal: Vec3,
}

/// Rotates `v` by the unit quaternion `q`: v + 2 * cross(q.xyz, cross(q.xyz, v) + w * v).
fn rotate(q: &Quat, v: Vec3) -> Vec3 {
    let u = v3(q.x, q.y, q.z);
    add(v, scale(cross(u, add(cross(u, v), scale(v, q.w))), 2.0))
}

fn basis_of(q: &Quat) -> Basis {
    Basis {
        right: rotate(q, v3(1.0, 0.0, 0.0)),
        up: rotate(q, v3(0.0, 1.0, 0.0)),
        normal: rotate(q, v3(0.0, 0.0, 1.0)),
    }
}

/// The upright basis of a panel at `center` that faces the reference origin, which is
/// where the viewer started. "Upright" means its right axis stays horizontal, so the
/// panel never rolls. Directly above or below the origin there is no horizontal, and
/// the right axis falls back to +X.
fn facing_origin(center: Vec3) -> Basis {
    upright(normalize(scale(center, -1.0)).unwrap_or(v3(0.0, 0.0, 1.0)))
}

/// The basis of a panel whose front faces along the unit vector `normal`, turned so its
/// right axis is horizontal, or +X when `normal` is straight up or down.
fn upright(normal: Vec3) -> Basis {
    let right = normalize(cross(v3(0.0, 1.0, 0.0), normal)).unwrap_or(v3(1.0, 0.0, 0.0));
    Basis {
        right,
        up: cross(normal, right),
        normal,
    }
}

/// The rotation whose matrix has the basis vectors as its columns. Picks the largest
/// diagonal term to divide by, which keeps it stable for every orientation.
fn quat_from(b: Basis) -> Quat {
    let (m00, m10, m20) = (b.right.x, b.right.y, b.right.z);
    let (m01, m11, m21) = (b.up.x, b.up.y, b.up.z);
    let (m02, m12, m22) = (b.normal.x, b.normal.y, b.normal.z);
    let trace = m00 + m11 + m22;
    let (x, y, z, w) = if trace > 0.0 {
        let s = (trace + 1.0).sqrt() * 2.0;
        ((m21 - m12) / s, (m02 - m20) / s, (m10 - m01) / s, s / 4.0)
    } else if m00 > m11 && m00 > m22 {
        let s = (1.0 + m00 - m11 - m22).sqrt() * 2.0;
        (s / 4.0, (m01 + m10) / s, (m02 + m20) / s, (m21 - m12) / s)
    } else if m11 > m22 {
        let s = (1.0 + m11 - m00 - m22).sqrt() * 2.0;
        ((m01 + m10) / s, s / 4.0, (m12 + m21) / s, (m02 - m20) / s)
    } else {
        let s = (1.0 + m22 - m00 - m11).sqrt() * 2.0;
        ((m02 + m20) / s, (m12 + m21) / s, s / 4.0, (m10 - m01) / s)
    };
    Quat { x, y, z, w }
}

/// Length of a ray drawn when it hits nothing.
const MISS_LENGTH: f32 = 3.0;

/// Each panel is surrounded by a frame this wide, which is what a drag grabs.
const FRAME_WIDTH: f32 = 0.04;

/// Dragging keeps a panel between these distances from the reference origin: not so far
/// that a stray ray throws it out of reach, not so near that it ends up on the viewer.
const MAX_DISTANCE: f32 = 6.0;
const MIN_DISTANCE: f32 = 0.5;

/// A drag is amplified so a small movement of the hand goes a long way. Turning the ray
/// swings the grabbed point by ANGLE_GAIN times the angle; moving the hand along the ray
/// changes the grabbed point's distance by DEPTH_GAIN times that movement.
const ANGLE_GAIN: f32 = 1.5;
const DEPTH_GAIN: f32 = 4.0;

/// A panel stuck to a wall sits this far in front of it, so the two do not fight for depth.
const WALL_GAP: f32 = 0.01;

/// A dragged panel whose center comes this close to a wall offers to stick to it.
const SNAP_DISTANCE: f32 = 0.15;

/// A panel stuck to a wall slides along it while dragged, and comes off only when the
/// drag would take its center further than this from the wall. Being larger than
/// SNAP_DISTANCE, a panel just pulled off does not offer to stick again at once.
const DETACH_DISTANCE: f32 = 0.3;

/// Where a panel centered at `c` would sit on `wall`: straight across from `c`, just off
/// the wall on the side the origin is on, flat against the wall and upright. `None` if
/// `c` is not across from the wall itself, or the wall has no usable plane.
fn spot_on(wall: &Plane, c: Vec3) -> Option<(Vec3, Basis)> {
    let b = basis_of(&wall.orientation);
    let rel = sub(c, wall.center);
    let (x, y) = (dot(rel, b.right), dot(rel, b.up));
    if !(x.abs() <= wall.width / 2.0 && y.abs() <= wall.height / 2.0) {
        return None;
    }
    let flat = room_side(wall)?;
    let on = add(
        sub(c, scale(b.normal, dot(rel, b.normal))),
        scale(flat.normal, WALL_GAP),
    );
    Some((on, flat))
}

/// The upright basis of a panel flat against `wall`, facing the room. The room is the
/// side of the wall the viewer started on.
fn room_side(wall: &Plane) -> Option<Basis> {
    let n = basis_of(&wall.orientation).normal;
    let room = if dot(scale(wall.center, -1.0), n) < 0.0 {
        scale(n, -1.0)
    } else {
        n
    };
    Some(upright(normalize(room)?))
}

/// How far `c` is from the plane of `wall`, on either side.
fn distance_to(wall: &Plane, c: Vec3) -> f32 {
    dot(sub(c, wall.center), basis_of(&wall.orientation).normal).abs()
}

/// The wall a panel centered at `c` would stick to if released now: the nearest one
/// within SNAP_DISTANCE that it is across from.
fn snap_wall(planes: &[Plane], c: Vec3) -> Option<Plane> {
    planes
        .iter()
        .filter(|p| p.kind == PlaneKind::Wall)
        .filter(|p| distance_to(p, c) <= SNAP_DISTANCE && spot_on(p, c).is_some())
        .min_by(|a, b| distance_to(a, c).total_cmp(&distance_to(b, c)))
        .copied()
}

/// `d0` turned toward `d1` by ANGLE_GAIN times the angle between them, in the plane of the
/// two, and no further than straight back. Directions are unit vectors.
fn swing(d0: Vec3, d1: Vec3) -> Vec3 {
    let angle = dot(d0, d1).clamp(-1.0, 1.0).acos();
    // The part of d1 that is perpendicular to d0 says which way to turn.
    let Some(side) = normalize(sub(d1, scale(d0, dot(d0, d1)))) else {
        return d1;
    };
    let a = (angle * ANGLE_GAIN).min(std::f32::consts::PI);
    add(scale(d0, a.cos()), scale(side, a.sin()))
}

/// The grabbed point's distance from the hand after the hand moves from `last` to `ray`.
/// Only movement along the ray counts, taken frame by frame along the direction halfway
/// between the two rays. A hand ray points from the shoulder through the hand, so an arm
/// swinging about the shoulder moves the hand across the ray, and that does not push or
/// pull. The distance stays within reach, so a push past the limit does not wind up.
fn pushed(range: f32, last: &Ray, ray: &Ray) -> f32 {
    let Some(mid) = normalize(last.direction)
        .zip(normalize(ray.direction))
        .and_then(|(a, b)| normalize(add(a, b)))
    else {
        return range;
    };
    let push = dot(sub(ray.origin, last.origin), mid);
    (range + DEPTH_GAIN * push).clamp(0.0, MAX_DISTANCE)
}

/// Where the grabbed point is, `range` along the grab direction swung by the turn from
/// `grab` to `ray`, from where the hand now is. `None` if the ray has no direction.
fn drag_point(grab: &Ray, range: f32, ray: &Ray) -> Option<Vec3> {
    let d0 = normalize(grab.direction)?;
    let d1 = normalize(ray.direction)?;
    let dir = swing(d0, d1);
    Some(at(
        &Ray {
            origin: ray.origin,
            direction: dir,
        },
        range,
    ))
}

/// Keeps a dragged panel's center within reach of the origin, along its own direction.
fn clamp_reach(c: Vec3) -> Vec3 {
    let l = len(c);
    if l > MAX_DISTANCE {
        scale(c, MAX_DISTANCE / l)
    } else if l < MIN_DISTANCE {
        // At the origin itself there is no direction to keep; put the panel in front.
        normalize(c).map_or(v3(0.0, 0.0, -MIN_DISTANCE), |d| scale(d, MIN_DISTANCE))
    } else {
        c
    }
}

const PANEL_WIDTH: f32 = 0.8;
const GAP: f32 = 0.2;
/// Distance between neighbouring slots of the initial layout.
const PITCH: f32 = PANEL_WIDTH + GAP;

/// Direction in which `layout` lines panels up: across in the default build, down in the
/// `vertical` one. The second axis is the one to move to when that line is full.
fn layout_axes() -> (Vec3, Vec3) {
    if cfg!(feature = "vertical") {
        (v3(0.0, -1.0, 0.0), v3(1.0, 0.0, 0.0))
    } else {
        (v3(1.0, 0.0, 0.0), v3(0.0, 1.0, 0.0))
    }
}

/// Where a panel that appears now goes: its layout slot, unless another panel is already
/// there. The other panels have kept their own positions, so the slots `layout` gives for
/// the new count can fall on top of them. Then it takes the nearest free spot on a grid
/// a pitch apart, first along the layout's line, alternating sides, then on the rows
/// beside it.
fn free_spot(slot: Vec3, taken: &[Vec3]) -> Vec3 {
    // Enough steps to get past every panel the host can hold, on either side.
    const REACH: i32 = 8;
    let clear = |c: Vec3| taken.iter().all(|t| len(sub(c, *t)) >= PITCH * 0.9);
    let (along, across) = layout_axes();
    let steps = || (0..=2 * REACH).map(|k| if k % 2 == 1 { k / 2 + 1 } else { -k / 2 });
    let mut grid: Vec<(i32, i32)> = steps().flat_map(|j| steps().map(move |i| (i, j))).collect();
    // Stable, so equal distances keep the line-first, alternating order.
    grid.sort_by_key(|&(i, j)| i * i + j * j);
    grid.into_iter()
        .map(|(i, j)| {
            add(
                slot,
                add(
                    scale(along, i as f32 * PITCH),
                    scale(across, j as f32 * PITCH),
                ),
            )
        })
        .map(clamp_reach)
        .find(|&c| clear(c))
        .unwrap_or(slot)
}

/// Initial placement policy. The default build puts panels side by side; the `vertical`
/// build is the replacement compositor that stacks them. A panel that has been dragged
/// keeps its own position; see `State::placements`.
fn layout(surfaces: &[SurfaceInfo]) -> Vec<Quad> {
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
                orientation: quat_from(facing_origin(center)),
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

fn plane_hit(
    center: Vec3,
    orientation: &Quat,
    width: f32,
    height: f32,
    ray: &Ray,
) -> Option<PlaneHit> {
    let b = basis_of(orientation);
    let (o, d) = (ray.origin, ray.direction);
    let denom = dot(d, b.normal);
    let dl = len(d);
    // A ray (nearly) parallel to the plane, or with no direction, never meets it.
    if !(dl > 0.0 && denom.abs() > 1e-6 * dl) {
        return None;
    }
    let t = dot(sub(center, o), b.normal) / denom;
    if !(t > 0.0 && t.is_finite()) {
        return None;
    }
    let point = add(o, scale(d, t));
    if !(point.x.is_finite() && point.y.is_finite() && point.z.is_finite()) {
        return None;
    }
    let rel = sub(point, center);
    Some(PlaneHit {
        t,
        point,
        u: (dot(rel, b.right) + width / 2.0) / width,
        v: (height / 2.0 - dot(rel, b.up)) / height,
    })
}

fn inside(h: &PlaneHit) -> bool {
    (0.0..=1.0).contains(&h.u) && (0.0..=1.0).contains(&h.v)
}

/// Intersects a ray with a quad's plane. `bounded` rejects points outside the panel,
/// which is how hit testing works; captured pointers keep mapping outside it.
fn intersect(quad: &Quad, surface: &SurfaceInfo, ray: &Ray, bounded: bool) -> Option<Hit> {
    let h = plane_hit(quad.center, &quad.orientation, quad.width, quad.height, ray)?;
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

/// Center, width and height of the four strips of a panel's frame: top, bottom, left and
/// right. They share the panel's orientation and plane. Top and bottom run the full outer
/// width, corners included; left and right fill the height between them.
fn frame_strips(quad: &Quad) -> [(Vec3, f32, f32); 4] {
    let b = basis_of(&quad.orientation);
    let (w, h, f) = (quad.width, quad.height, FRAME_WIDTH);
    let at = |dx: f32, dy: f32| add(quad.center, add(scale(b.right, dx), scale(b.up, dy)));
    let (x, y) = ((w + f) / 2.0, (h + f) / 2.0);
    [
        (at(0.0, y), w + 2.0 * f, f),
        (at(0.0, -y), w + 2.0 * f, f),
        (at(-x, 0.0), f, h),
        (at(x, 0.0), f, h),
    ]
}

/// Where a ray lands on a panel's frame: inside the frame's outer edge, outside the content.
fn frame_hit(quad: &Quad, ray: &Ray) -> Option<PlaneHit> {
    let (ow, oh) = (
        quad.width + 2.0 * FRAME_WIDTH,
        quad.height + 2.0 * FRAME_WIDTH,
    );
    let h = plane_hit(quad.center, &quad.orientation, ow, oh, ray).filter(inside)?;
    // Back to the content's own 0..1 coordinates, to tell the ring from the content.
    let u = (h.u * ow - FRAME_WIDTH) / quad.width;
    let v = (h.v * oh - FRAME_WIDTH) / quad.height;
    let on_content = (0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v);
    (!on_content).then_some(h)
}

/// What a ray points at first: a panel's content or its frame, which is the drag handle.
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
        let hit = frame_hit(q, ray)?;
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
/// panel by its handle. A drag remembers the offset from the panel's center to the
/// grabbed point and how far along the ray that point was, so the panel does not jump
/// to the ray and then follows where the ray points.
#[derive(Clone, Copy)]
enum Grip {
    Free,
    Captured {
        surface_id: u32,
        x: f32,
        y: f32,
    },
    Dragging {
        surface_id: u32,
        offset: Vec3,
        /// The ray the handle was grabbed with; turns are measured from its direction.
        grab: Ray,
        /// How far the grabbed point is from the hand now, and the ray it was last
        /// updated with; pushes and pulls are added up frame by frame.
        range: f32,
        last: Ray,
        /// The wall the panel would stick to if released now.
        snap: Option<Plane>,
    },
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
    /// Panels stuck to a wall, and the wall as it was when they stuck. A stuck panel
    /// lies flat against it instead of facing the origin.
    stuck: BTreeMap<u32, Plane>,
    /// The room's surfaces as the backend last reported them.
    planes: Vec<Plane>,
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
        self.stuck
            .retain(|id, _| surfaces.iter().any(|s| s.id == *id));
        for slot in &slots {
            if !self.placements.contains_key(&slot.surface_id) {
                let taken: Vec<Vec3> = self.placements.values().copied().collect();
                self.placements
                    .insert(slot.surface_id, free_spot(slot.center, &taken));
            }
        }
        slots
            .into_iter()
            .map(|slot| {
                let center = self.placements[&slot.surface_id];
                Quad {
                    center,
                    orientation: quat_from(self.facing(slot.surface_id, center)),
                    ..slot
                }
            })
            .collect()
    }

    /// How a panel at `center` is turned: flat on its wall if stuck, else toward the origin.
    fn facing(&self, id: u32, center: Vec3) -> Basis {
        self.stuck
            .get(&id)
            .and_then(room_side)
            .unwrap_or_else(|| facing_origin(center))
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
                                offset: sub(point, q.center),
                                grab: *ray,
                                range: len(sub(point, ray.origin)),
                                last: *ray,
                                snap: None,
                            };
                            self.focus = Some(surface_id);
                        }
                        None => {}
                    }
                }
                (
                    PointerPhase::Move | PointerPhase::Up,
                    Grip::Dragging {
                        surface_id,
                        offset,
                        grab,
                        range,
                        last,
                        snap,
                    },
                ) => {
                    if ev.phase == PointerPhase::Up {
                        pointer.grip = Grip::Free;
                        // Released while a guide showed: the panel goes where the guide was.
                        if let Some(wall) = snap
                            && let Some(q) = quads.iter_mut().find(|q| q.surface_id == surface_id)
                            && let Some((on, flat)) = spot_on(&wall, q.center)
                        {
                            q.center = on;
                            q.orientation = quat_from(flat);
                            self.placements.insert(surface_id, on);
                            self.stuck.insert(surface_id, wall);
                        }
                    } else if let Some(ray) = &ev.target_ray
                        && let Some(q) = quads.iter_mut().find(|q| q.surface_id == surface_id)
                        && let range = pushed(range, &last, ray)
                        && let Some(point) = drag_point(&grab, range, ray)
                    {
                        // Push beyond reach is dropped rather than kept, so pulling back
                        // takes effect at once.
                        let range = (range - (len(point) - MAX_DISTANCE).max(0.0)).max(0.0);
                        let center = sub(point, offset);
                        let mut snap = snap;
                        if center.x.is_finite() && center.y.is_finite() && center.z.is_finite() {
                            let center = clamp_reach(center);
                            // A stuck panel slides along its wall until the drag takes it
                            // too far off; a free one offers to stick to a wall nearby.
                            let slid = self.stuck.get(&surface_id).and_then(|wall| {
                                (distance_to(wall, center) <= DETACH_DISTANCE)
                                    .then(|| spot_on(wall, center))
                                    .flatten()
                            });
                            let (center, basis) = match slid {
                                Some(spot) => spot,
                                None => {
                                    self.stuck.remove(&surface_id);
                                    snap = snap_wall(&self.planes, center);
                                    (center, facing_origin(center))
                                }
                            };
                            q.center = center;
                            q.orientation = quat_from(basis);
                            self.placements.insert(surface_id, center);
                        }
                        pointer.grip = Grip::Dragging {
                            surface_id,
                            offset,
                            grab,
                            range,
                            last: *ray,
                            snap,
                        };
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
                // Where the ray ends. A held pointer keeps following its panel: a press on
                // content maps onto the panel's plane even outside its edges, and a drag
                // rides at the distance it grabbed.
                let end = match p.grip {
                    Grip::Dragging { grab, range, .. } => drag_point(&grab, range, &ray),
                    Grip::Captured { surface_id, .. } => find(&quads, &surfaces, surface_id)
                        .and_then(|(q, s)| intersect(q, s, &ray, false))
                        .map(|h| h.point),
                    Grip::Free => nearest_target(&quads, &surfaces, &ray).map(|t| match t {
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
        let guides: Vec<Decoration> = self
            .pointers
            .values()
            .filter_map(|p| match p.grip {
                Grip::Dragging {
                    surface_id,
                    snap: Some(wall),
                    ..
                } => Some((surface_id, wall)),
                _ => None,
            })
            .filter_map(|(id, wall)| {
                let q = quads.iter().find(|q| q.surface_id == id)?;
                let (center, basis) = spot_on(&wall, q.center)?;
                Some(Quad {
                    center,
                    orientation: quat_from(basis),
                    ..*q
                })
            })
            .flat_map(|q| {
                frame_strips(&q).map(|(center, width, height)| Decoration {
                    center,
                    orientation: q.orientation,
                    width,
                    height,
                    kind: DecorationKind::SnapGuide,
                })
            })
            .collect();
        let decorations = quads
            .iter()
            .flat_map(|q| {
                let kind = if dragged.contains(&q.surface_id) {
                    DecorationKind::HandleActive
                } else {
                    DecorationKind::Handle
                };
                frame_strips(q).map(|(center, width, height)| Decoration {
                    center,
                    orientation: q.orientation,
                    width,
                    height,
                    kind,
                })
            })
            .chain(guides)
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
    fn frame(
        surfaces: Vec<SurfaceInfo>,
        events: Vec<SpatialEvent>,
        planes: Vec<Plane>,
    ) -> FrameResult {
        STATE.with_borrow_mut(|s| {
            s.planes = planes;
            s.frame(surfaces, events)
        })
    }
}

export!(Component);

#[cfg(test)]
mod tests {
    use super::*;

    const NO_ROTATION: Quat = Quat {
        x: 0.0,
        y: 0.0,
        z: 0.0,
        w: 1.0,
    };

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
    /// Ray from the origin to the point (dx, dy) metres from the center of `q`, measured
    /// along the panel's own right and up axes, wherever the panel is turned.
    fn aim_at(q: &Quad, dx: f32, dy: f32) -> Ray {
        let b = basis_of(&q.orientation);
        Ray {
            origin: v3(0.0, 0.0, 0.0),
            direction: add(q.center, add(scale(b.right, dx), scale(b.up, dy))),
        }
    }

    fn ray_to(id: u32, dx: f32, dy: f32) -> Ray {
        let q = layout(&surfaces())
            .into_iter()
            .find(|q| q.surface_id == id)
            .unwrap();
        aim_at(&q, dx, dy)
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

    // ---- Orientation: panels face the origin (the viewer's starting position). ----

    fn near(a: Vec3, b: Vec3) -> bool {
        (a.x - b.x).abs() < 1e-4 && (a.y - b.y).abs() < 1e-4 && (a.z - b.z).abs() < 1e-4
    }

    // A. Reading axes out of a quaternion.

    #[test]
    fn the_identity_rotation_leaves_a_panel_facing_plus_z() {
        let b = basis_of(&NO_ROTATION);
        assert!(near(b.right, v3(1.0, 0.0, 0.0)));
        assert!(near(b.up, v3(0.0, 1.0, 0.0)));
        assert!(near(b.normal, v3(0.0, 0.0, 1.0)));
    }

    #[test]
    fn a_quarter_turn_about_y_swings_the_right_axis_to_minus_z() {
        let s = std::f32::consts::FRAC_1_SQRT_2;
        let b = basis_of(&Quat {
            x: 0.0,
            y: s,
            z: 0.0,
            w: s,
        });
        assert!(
            near(b.right, v3(0.0, 0.0, -1.0)),
            "right was {:?}",
            dbg3(b.right)
        );
        assert!(near(b.up, v3(0.0, 1.0, 0.0)));
        assert!(
            near(b.normal, v3(1.0, 0.0, 0.0)),
            "normal was {:?}",
            dbg3(b.normal)
        );
    }

    fn dbg3(a: Vec3) -> (f32, f32, f32) {
        (a.x, a.y, a.z)
    }

    // B. Where a panel is, it faces the origin and does not roll.

    #[test]
    fn every_panel_faces_the_origin_and_stays_upright() {
        let r = State::default().frame(surfaces(), vec![]);
        for q in &r.quads {
            let b = basis_of(&q.orientation);
            let to_origin = normalize(scale(q.center, -1.0)).unwrap();
            assert!(
                near(b.normal, to_origin),
                "panel {} normal {:?}",
                q.surface_id,
                dbg3(b.normal)
            );
            assert!(b.right.y.abs() < 1e-4, "right axis must stay horizontal");
            assert!(b.up.y > 0.0, "up must stay up");
        }
    }

    #[test]
    fn a_panel_straight_ahead_needs_no_rotation() {
        let one = vec![surfaces()[0]];
        let r = State::default().frame(one, vec![]);
        let o = r.quads[0].orientation;
        assert!(o.x.abs() < 1e-4 && o.y.abs() < 1e-4 && o.z.abs() < 1e-4);
        assert!((o.w.abs() - 1.0).abs() < 1e-4);
    }

    #[test]
    fn orientations_are_unit_quaternions_for_every_direction() {
        for dir in directions() {
            let q = quat_from(facing_origin(scale(dir, 2.0)));
            let norm = (q.x * q.x + q.y * q.y + q.z * q.z + q.w * q.w).sqrt();
            assert!(
                (norm - 1.0).abs() < 1e-4,
                "dir {:?}: |q| = {norm}",
                dbg3(dir)
            );
        }
    }

    #[test]
    fn quat_from_and_basis_of_agree_for_every_direction() {
        for dir in directions() {
            let want = facing_origin(scale(dir, 2.0));
            let got = basis_of(&quat_from(want));
            assert!(near(got.right, want.right), "dir {:?} right", dbg3(dir));
            assert!(near(got.up, want.up), "dir {:?} up", dbg3(dir));
            assert!(near(got.normal, want.normal), "dir {:?} normal", dbg3(dir));
        }
    }

    // C. Hit testing and the handle follow the panel's turn.

    /// Surface 1 placed up and to the left, so it is both turned and tilted. Returns its
    /// quad as the compositor draws it, and the other state with it.
    fn turned_panel() -> (Quad, SurfaceInfo, State) {
        let mut st = State::default();
        st.placements.insert(1, v3(-1.5, 1.0, -1.0));
        let r = st.frame(vec![surfaces()[0]], vec![]);
        let q = r.quads.into_iter().next().unwrap();
        (q, surfaces()[0], st)
    }

    #[test]
    fn a_panel_placed_elsewhere_faces_the_origin_from_there() {
        let (q, _, _) = turned_panel();
        let b = basis_of(&q.orientation);
        let to_origin = normalize(scale(q.center, -1.0)).unwrap();
        assert!(near(b.normal, to_origin), "normal {:?}", dbg3(b.normal));
        assert!(b.right.y.abs() < 1e-4 && b.up.y > 0.0, "upright");
        // Guard for the tests below: this panel really is turned and tilted.
        assert!(b.normal.x > 0.3 && b.normal.y < -0.3);
    }

    #[test]
    fn pixels_map_correctly_on_a_panel_that_is_turned_and_tilted() {
        let (q, s, _) = turned_panel();
        let px = |dx: f32, dy: f32| {
            let h = intersect(&q, &s, &aim_at(&q, dx, dy), true).expect("should hit");
            (h.x.round(), h.y.round())
        };
        assert_eq!(px(0.0, 0.0), (128.0, 128.0));
        assert_eq!(px(-0.39, 0.39), (3.0, 3.0));
        assert_eq!(px(0.39, -0.39), (253.0, 253.0));
    }

    #[test]
    fn just_outside_a_turned_panels_edge_is_a_miss() {
        let (q, s, _) = turned_panel();
        for (dx, dy) in [(0.41, 0.0), (-0.41, 0.0), (0.0, 0.41), (0.0, -0.41)] {
            assert!(
                intersect(&q, &s, &aim_at(&q, dx, dy), true).is_none(),
                "({dx}, {dy}) should miss"
            );
        }
    }

    #[test]
    fn a_ray_along_a_turned_panels_own_right_axis_is_parallel_and_misses() {
        let (q, s, _) = turned_panel();
        let right = basis_of(&q.orientation).right;
        let ray = Ray {
            origin: v3(0.0, 0.0, 0.0),
            direction: right,
        };
        assert!(intersect(&q, &s, &ray, false).is_none());
    }

    #[test]
    fn the_top_of_the_frame_sits_above_a_tilted_panel_along_its_own_up_axis() {
        let (q, _, _) = turned_panel();
        let b = basis_of(&q.orientation);
        let (c, w, h) = handle_rect(&q);
        let rel = sub(c, q.center);
        let lift = q.height / 2.0 + FRAME_WIDTH / 2.0;
        assert!((dot(rel, b.up) - lift).abs() < 1e-4, "lift along up");
        assert!(dot(rel, b.right).abs() < 1e-4, "no sideways drift");
        assert!(dot(rel, b.normal).abs() < 1e-4, "same plane as the panel");
        assert!((w - (q.width + 2.0 * FRAME_WIDTH)).abs() < 1e-6 && h == FRAME_WIDTH);
    }

    #[test]
    fn each_frame_is_drawn_with_its_panels_orientation() {
        let (_, _, mut st) = turned_panel();
        let r = st.frame(surfaces(), vec![]);
        for (strips, q) in r.decorations.chunks(4).zip(&r.quads) {
            for d in strips {
                let (a, b) = (basis_of(&d.orientation), basis_of(&q.orientation));
                assert!(near(a.right, b.right) && near(a.up, b.up) && near(a.normal, b.normal));
            }
        }
    }

    #[test]
    fn the_handle_of_a_tilted_panel_can_be_pressed_where_it_is_drawn() {
        let (q, _, mut st) = turned_panel();
        let (c, _, _) = handle_rect(&q);
        let aim = Ray {
            origin: v3(0.0, 0.0, 0.0),
            direction: c,
        };
        let r = st.frame(
            vec![surfaces()[0]],
            vec![ev(1, PointerPhase::Down, Some(aim))],
        );
        assert!(r.deliveries.is_empty(), "the app is told nothing");
        assert!(matches!(
            r.decorations[0].kind,
            DecorationKind::HandleActive
        ));
    }

    /// Straight ahead, sideways, behind, diagonal, and straight up and down, where
    /// "horizontal" is undefined.
    fn directions() -> Vec<Vec3> {
        vec![
            v3(0.0, 0.0, -1.0),
            v3(1.0, 0.0, 0.0),
            v3(-1.0, 0.0, 0.0),
            v3(0.0, 0.0, 1.0),
            v3(-1.0, 0.5, -1.0),
            v3(0.3, -0.7, -0.2),
            v3(0.0, 1.0, 0.0),
            v3(0.0, -1.0, 0.0),
        ]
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
            orientation: NO_ROTATION,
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
            orientation: NO_ROTATION,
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
        let right = basis_of(&q.orientation).right;
        Ray {
            origin: v3(0.0, 0.0, 0.0),
            direction: add(c, scale(right, dx)),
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

    /// The top strip of a panel's frame, which the drag tests grab.
    fn handle_rect(q: &Quad) -> (Vec3, f32, f32) {
        frame_strips(q)[0]
    }

    #[test]
    fn the_frame_is_four_strips_that_surround_the_panel_without_covering_it() {
        let r = State::default().frame(surfaces(), vec![]);
        assert_eq!(r.decorations.len(), 4 * r.quads.len());
        for (q, strips) in r.quads.iter().zip(r.decorations.chunks(4)) {
            let b = basis_of(&q.orientation);
            let mut area = 0.0;
            for d in strips {
                let rel = sub(d.center, q.center);
                let (x, y) = (dot(rel, b.right), dot(rel, b.up));
                assert!(dot(rel, b.normal).abs() < 1e-5, "in the panel's plane");
                let (hw, hh) = (d.width / 2.0, d.height / 2.0);
                // Inside the outer edge of the frame...
                assert!(x.abs() + hw <= q.width / 2.0 + FRAME_WIDTH + 1e-5);
                assert!(y.abs() + hh <= q.height / 2.0 + FRAME_WIDTH + 1e-5);
                // ...and clear of the content on at least one axis.
                assert!(
                    x.abs() - hw >= q.width / 2.0 - 1e-5 || y.abs() - hh >= q.height / 2.0 - 1e-5,
                    "a strip does not cover the content"
                );
                area += d.width * d.height;
            }
            let ring =
                (q.width + 2.0 * FRAME_WIDTH) * (q.height + 2.0 * FRAME_WIDTH) - q.width * q.height;
            assert!(
                (area - ring).abs() < 1e-5,
                "the strips fill the ring without overlap"
            );
        }
    }

    #[test]
    fn pressing_any_side_or_corner_of_the_frame_drags_without_telling_the_app() {
        let q = layout(&surfaces())[0].clone();
        let (x, y) = (
            q.width / 2.0 + FRAME_WIDTH / 2.0,
            q.height / 2.0 + FRAME_WIDTH / 2.0,
        );
        for (dx, dy) in [(0.0, y), (0.0, -y), (-x, 0.0), (x, 0.0), (x, y), (-x, -y)] {
            let mut st = State::default();
            let r = st.frame(
                surfaces(),
                vec![ev(1, PointerPhase::Down, Some(aim_at(&q, dx, dy)))],
            );
            assert!(
                r.deliveries.is_empty(),
                "at ({dx}, {dy}) the app is told nothing"
            );
            assert_eq!(r.focus, Some(1));
            assert!(
                r.decorations
                    .iter()
                    .any(|d| matches!(d.kind, DecorationKind::HandleActive)),
                "at ({dx}, {dy}) a drag starts"
            );
        }
    }

    #[test]
    fn just_inside_the_frame_is_content_and_just_outside_it_is_nothing() {
        let q = layout(&surfaces())[0].clone();
        let mut st = State::default();
        let r = st.frame(
            surfaces(),
            vec![ev(
                1,
                PointerPhase::Down,
                Some(aim_at(&q, -q.width / 2.0 + 0.005, 0.0)),
            )],
        );
        assert_eq!(summary(&r), vec![(1, 1, PointerPhase::Down)]);
        let mut st = State::default();
        let past = -q.width / 2.0 - FRAME_WIDTH - 0.005;
        let r = st.frame(
            surfaces(),
            vec![ev(1, PointerPhase::Down, Some(aim_at(&q, past, 0.0)))],
        );
        assert!(r.deliveries.is_empty());
        assert_eq!(r.focus, None);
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

    // D. Dragging: the grabbed point rides the ray at the distance it was grabbed, and
    // the panel turns to face the origin from wherever it ends up.

    /// The point on the handle of `q` that the `grab` ray lands on.
    fn grabbed_point(q: &Quad, grab: &Ray) -> Vec3 {
        let (c, w, h) = handle_rect(q);
        plane_hit(c, &q.orientation, w, h, grab)
            .expect("the grab ray should land on the handle")
            .point
    }

    fn quad_of(r: &FrameResult, id: u32) -> Quad {
        r.quads.iter().find(|q| q.surface_id == id).unwrap().clone()
    }

    /// One pointer grabs the handle of panel 1 with `grab`, then moves to `to`.
    struct Drag {
        state: State,
        before: Quad,
        /// From the panel's center to the point that was grabbed.
        offset: Vec3,
        /// How far from the origin the grabbed point was.
        range: f32,
        after: FrameResult,
        to: Ray,
    }

    fn drag_panel_one(grab: Ray, to: Ray) -> Drag {
        let mut state = State::default();
        let before = quad_of(&state.frame(surfaces(), vec![]), 1);
        let point = grabbed_point(&before, &grab);
        state.frame(surfaces(), vec![ev(1, PointerPhase::Down, Some(grab))]);
        let after = state.frame(surfaces(), vec![ev(1, PointerPhase::Move, Some(to))]);
        Drag {
            offset: sub(point, before.center),
            range: len(point),
            state,
            before,
            after,
            to,
        }
    }

    fn a_drag() -> Drag {
        let grab = ray_to_handle(1, 0.1);
        drag_panel_one(grab, shifted(grab, 0.5, 0.25))
    }

    /// `d0` turned toward `d1` by ANGLE_GAIN times the angle between them, in the plane of
    /// the two (Rodrigues' rotation about their normal), and no further than straight back.
    fn swung(d0: Vec3, d1: Vec3) -> Vec3 {
        let angle = dot(d0, d1).clamp(-1.0, 1.0).acos();
        let axis = normalize(cross(d0, d1)).unwrap();
        let a = (angle * ANGLE_GAIN).min(std::f32::consts::PI);
        add(
            add(scale(d0, a.cos()), scale(cross(axis, d0), a.sin())),
            scale(axis, dot(axis, d0) * (1.0 - a.cos())),
        )
    }

    /// A hand at `hand` aiming at the handle of panel 1.
    fn aim_from(hand: Vec3) -> Ray {
        let (c, _, _) = handle_rect(&layout(&surfaces())[0]);
        Ray {
            origin: hand,
            direction: sub(c, hand),
        }
    }

    /// Turns `v` by `deg` degrees about the vertical axis.
    fn yawed(v: Vec3, deg: f32) -> Vec3 {
        let (s, c) = deg.to_radians().sin_cos();
        v3(v.x * c + v.z * s, v.y, -v.x * s + v.z * c)
    }

    /// Grabs the handle of panel 1 with `grab`, moves through `path` one frame each, and
    /// returns the grabbed point's distance from the last ray's origin, and the distance it
    /// had from the grab ray's origin.
    fn range_after(grab: Ray, path: &[Ray]) -> (f32, f32) {
        let before = quad_of(&State::default().frame(surfaces(), vec![]), 1);
        let point = grabbed_point(&before, &grab);
        let offset = sub(point, before.center);
        let mut st = State::default();
        let mut r = st.frame(surfaces(), vec![ev(1, PointerPhase::Down, Some(grab))]);
        for ray in path {
            r = st.frame(surfaces(), vec![ev(1, PointerPhase::Move, Some(*ray))]);
        }
        let p = add(quad_of(&r, 1).center, offset);
        (
            len(sub(p, path.last().unwrap().origin)),
            len(sub(point, grab.origin)),
        )
    }

    #[test]
    fn swinging_an_arm_about_the_shoulder_keeps_the_panel_at_the_same_distance_from_the_hand() {
        // A hand ray points from the shoulder through the hand. Swinging the arm sideways,
        // across the body or away from it, moves the hand along an arc about the shoulder,
        // which also changes how far the hand is from the viewer's head.
        let shoulder = v3(0.2, -0.25, 0.0);
        let (c, _, _) = handle_rect(&layout(&surfaces())[0]);
        let arm = scale(normalize(sub(c, shoulder)).unwrap(), 0.45);
        let grab = Ray {
            origin: add(shoulder, arm),
            direction: arm,
        };
        for side in [1.0, -1.0] {
            let path: Vec<Ray> = (1..=30)
                .map(|i| {
                    let a = yawed(arm, side * 3.0 * i as f32);
                    Ray {
                        origin: add(shoulder, a),
                        direction: a,
                    }
                })
                .collect();
            let (got, want) = range_after(grab, &path);
            assert!((got - want).abs() < 1e-3, "side {side}: {got} vs {want}");
        }
    }

    #[test]
    fn a_push_far_past_reach_does_not_wind_up() {
        // Pushing well beyond the furthest a panel can go and then pulling back a little
        // brings the panel in at once; it does not first have to unwind the extra push.
        let grab = aim_from(v3(0.0, 0.0, -0.4));
        let along = normalize(grab.direction).unwrap();
        let mut st = State::default();
        st.frame(surfaces(), vec![ev(1, PointerPhase::Down, Some(grab))]);
        let mv = |st: &mut State, by: f32| {
            let r = st.frame(
                surfaces(),
                vec![ev(
                    1,
                    PointerPhase::Move,
                    Some(hand_moved(&grab, scale(along, by))),
                )],
            );
            len(center_of(&r, 1))
        };
        let far = mv(&mut st, 2.0);
        assert!(
            (far - MAX_DISTANCE).abs() < 1e-3,
            "pushed to the limit: {far}"
        );
        let pulled = mv(&mut st, 1.9);
        assert!(pulled < far - 0.2, "{pulled} vs {far}");
    }

    #[test]
    fn a_wide_swing_never_turns_the_grabbed_point_back_past_straight_behind() {
        let d0 = v3(0.0, 0.0, -1.0);
        let d1 = normalize(v3(1.0, 0.0, 0.2)).unwrap();
        // A hundred degrees or so of ray turns the point by 1.5 times that: past the side.
        let a = swung(d0, d1);
        assert!(a.x > 0.0 && a.z > 0.0, "{:?}", dbg3(a));
        let grab = Ray {
            origin: v3(0.0, 0.0, 0.0),
            direction: d0,
        };
        let to = Ray {
            origin: v3(0.0, 0.0, 0.0),
            direction: d1,
        };
        let got = normalize(drag_point(&grab, 3.0, &to).unwrap()).unwrap();
        assert!(near(got, a), "{:?} vs {:?}", dbg3(got), dbg3(a));
    }

    #[test]
    fn a_drag_swings_the_grabbed_point_further_than_the_ray_turns() {
        let d = a_drag();
        let p = add(quad_of(&d.after, 1).center, d.offset);
        let d0 = normalize(ray_to_handle(1, 0.1).direction).unwrap();
        let d1 = normalize(d.to.direction).unwrap();
        let want = swung(d0, d1);
        assert!(
            near(normalize(p).unwrap(), want),
            "grabbed point {:?}",
            dbg3(p)
        );
    }

    #[test]
    fn a_drag_that_does_not_move_the_ray_leaves_the_panel_where_it_is() {
        let grab = ray_to_handle(1, 0.1);
        let d = drag_panel_one(grab, grab);
        assert!(near(quad_of(&d.after, 1).center, d.before.center));
    }

    /// The grab ray with its origin moved by `by`, still pointing the same way.
    fn hand_moved(grab: &Ray, by: Vec3) -> Ray {
        Ray {
            origin: add(grab.origin, by),
            direction: grab.direction,
        }
    }

    #[test]
    fn pushing_the_hand_along_the_ray_sends_the_panel_further_away() {
        let grab = ray_to_handle(1, 0.0);
        let along = normalize(grab.direction).unwrap();
        let push = 0.2;
        let d = drag_panel_one(grab, hand_moved(&grab, scale(along, push)));
        let p = add(quad_of(&d.after, 1).center, d.offset);
        // The grabbed point is where the hand now is, plus the range grown by the gain.
        let want = push + DEPTH_GAIN * push + d.range;
        assert!((len(p) - want).abs() < 1e-3, "{} vs {}", len(p), want);
    }

    #[test]
    fn pulling_the_hand_back_toward_the_body_brings_the_panel_closer() {
        let grab = aim_from(v3(0.0, 0.0, -0.4));
        let along = normalize(grab.direction).unwrap();
        let (got, range) = range_after(grab, &[hand_moved(&grab, scale(along, -0.3))]);
        let want = range - DEPTH_GAIN * 0.3;
        assert!((got - want).abs() < 1e-3, "{got} vs {want}");
    }

    #[test]
    fn a_hand_pulled_in_far_never_puts_the_grabbed_point_behind_it() {
        let grab = aim_from(v3(0.0, 0.0, -0.4));
        let to = Ray {
            origin: v3(0.0, 0.0, 0.0),
            direction: grab.direction,
        };
        let d = drag_panel_one(grab, to);
        let c = quad_of(&d.after, 1).center;
        assert!(c.x.is_finite() && c.y.is_finite() && c.z.is_finite());
        assert!(len(c) >= MIN_DISTANCE - 1e-3);
    }

    #[test]
    fn a_drag_with_a_still_hand_keeps_the_grabbed_point_at_the_distance_it_was_grabbed() {
        let d = a_drag();
        let p = add(quad_of(&d.after, 1).center, d.offset);
        assert!((len(p) - d.range).abs() < 1e-3, "{} vs {}", len(p), d.range);
    }

    #[test]
    fn a_dragged_panel_turns_to_face_the_origin_from_its_new_place() {
        let d = a_drag();
        let q = quad_of(&d.after, 1);
        assert!(
            !near(q.center, d.before.center),
            "the panel should have moved"
        );
        let b = basis_of(&q.orientation);
        assert!(near(b.normal, normalize(scale(q.center, -1.0)).unwrap()));
        assert!(b.right.y.abs() < 1e-4 && b.up.y > 0.0, "upright");
        // Its frame follows, still drawn with the panel's orientation. The dragged panel
        // is drawn last, and its frame's top strip comes first of its four.
        let (hc, _, _) = handle_rect(&q);
        let handle = &d.after.decorations[d.after.decorations.len() - 4];
        assert!(near(handle.center, hc));
    }

    #[test]
    fn while_dragging_the_cursor_ends_on_the_grabbed_point() {
        let d = a_drag();
        let p = add(quad_of(&d.after, 1).center, d.offset);
        let cursor = &d.after.cursors[0];
        assert!(cursor.hit, "a held pointer is on its target");
        assert!(
            near(cursor.end, p),
            "cursor end {:?} vs {:?}",
            dbg3(cursor.end),
            dbg3(p)
        );
    }

    #[test]
    fn releasing_ends_the_drag_and_the_panel_stays_put() {
        let mut d = a_drag();
        let moved = quad_of(&d.after, 1).center;
        let up = ev(1, PointerPhase::Up, Some(d.to));
        let r = d.state.frame(surfaces(), vec![up]);
        assert!(
            r.decorations
                .iter()
                .all(|h| matches!(h.kind, DecorationKind::Handle)),
            "release ends the drag"
        );
        let r = d.state.frame(surfaces(), vec![]);
        assert!(
            near(center_of(&r, 1), moved),
            "panel stays where it was dropped"
        );
        assert!(
            near(center_of(&r, 2), layout(&surfaces())[1].center),
            "the other panel did not move"
        );
    }

    #[test]
    fn a_moved_panel_is_hit_at_its_new_place_and_not_the_old_one() {
        let mut d = a_drag();
        let now = quad_of(&d.after, 1);
        let r = d.state.frame(
            surfaces(),
            vec![ev(2, PointerPhase::Down, Some(aim_at(&now, 0.0, 0.0)))],
        );
        assert_eq!(summary(&r), vec![(1, 2, PointerPhase::Down)]);
        let r = d.state.frame(
            surfaces(),
            vec![ev(3, PointerPhase::Down, Some(ray_to(1, 0.0, 0.0)))],
        );
        assert!(r.deliveries.is_empty(), "its old spot now hits nothing");
    }

    #[test]
    fn cancel_stops_a_drag_and_keeps_the_panel_where_it_is() {
        let grab = ray_to_handle(1, 0.0);
        let to = shifted(grab, 0.3, 0.0);
        let mut d = drag_panel_one(grab, to);
        let moved = quad_of(&d.after, 1).center;
        let r = d.state.frame(
            surfaces(),
            vec![
                ev(1, PointerPhase::Cancel, None),
                ev(1, PointerPhase::Move, Some(shifted(grab, 2.0, 0.0))),
            ],
        );
        assert!(r.deliveries.is_empty());
        assert!(near(center_of(&r, 1), moved));
    }

    #[test]
    fn a_wild_drag_leaves_the_panel_finite_and_within_reach() {
        let grab = ray_to_handle(1, 0.0);
        for wild in [shifted(grab, 500.0, 500.0), shifted(grab, -9.0, 9.0)] {
            let c = quad_of(&drag_panel_one(grab, wild).after, 1).center;
            assert!(c.x.is_finite() && c.y.is_finite() && c.z.is_finite());
            assert!((MIN_DISTANCE - 1e-3..=MAX_DISTANCE + 1e-3).contains(&len(c)));
        }
    }

    #[test]
    fn a_degenerate_drag_ray_is_ignored() {
        let grab = ray_to_handle(1, 0.0);
        let still = Ray {
            origin: grab.origin,
            direction: v3(0.0, 0.0, 0.0),
        };
        let d = drag_panel_one(grab, still);
        assert!(near(quad_of(&d.after, 1).center, d.before.center));
    }

    #[test]
    fn clamp_reach_leaves_a_panel_alone_when_it_is_in_range() {
        let c = v3(1.0, 0.5, -2.0);
        assert!(near(clamp_reach(c), c));
    }

    #[test]
    fn clamp_reach_pulls_a_far_panel_back_along_its_direction() {
        let c = clamp_reach(v3(0.0, 0.0, -60.0));
        assert!(near(c, v3(0.0, 0.0, -MAX_DISTANCE)));
    }

    #[test]
    fn clamp_reach_pushes_a_near_panel_out_along_its_direction() {
        let c = clamp_reach(v3(0.0, 0.05, 0.0));
        assert!(near(c, v3(0.0, MIN_DISTANCE, 0.0)));
    }

    #[test]
    fn clamp_reach_puts_a_panel_at_the_origin_in_front_of_the_viewer() {
        assert!(near(
            clamp_reach(v3(0.0, 0.0, 0.0)),
            v3(0.0, 0.0, -MIN_DISTANCE)
        ));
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

    fn square(id: u32) -> SurfaceInfo {
        SurfaceInfo {
            id,
            width: 256,
            height: 256,
        }
    }

    /// No two panels are closer than the layout's pitch allows.
    fn apart(r: &FrameResult) -> bool {
        r.quads.iter().enumerate().all(|(i, a)| {
            r.quads[i + 1..]
                .iter()
                .all(|b| len(sub(a.center, b.center)) >= PITCH * 0.9)
        })
    }

    #[test]
    fn panels_that_appear_together_take_the_layout_slots() {
        let mut st = State::default();
        let r = st.frame(surfaces(), vec![]);
        for q in layout(&surfaces()) {
            assert!(near(center_of(&r, q.surface_id), q.center));
        }
    }

    #[test]
    fn a_panel_added_later_does_not_land_on_an_existing_one() {
        let mut st = State::default();
        let r0 = st.frame(surfaces(), vec![]);
        let r = st.frame(vec![square(1), square(2), square(3)], vec![]);
        assert!(apart(&r));
        assert!(near(center_of(&r, 1), center_of(&r0, 1)), "old panels stay");
        assert!(near(center_of(&r, 2), center_of(&r0, 2)), "old panels stay");
    }

    #[test]
    fn a_panel_added_after_one_closed_does_not_land_on_the_survivor() {
        let mut st = State::default();
        st.frame(surfaces(), vec![]);
        st.frame(vec![square(2)], vec![]);
        let r = st.frame(vec![square(2), square(3)], vec![]);
        assert!(apart(&r));
    }

    #[test]
    fn as_many_panels_as_the_host_allows_added_one_by_one_stay_apart_and_in_reach() {
        let mut st = State::default();
        let mut all = vec![];
        let mut r = st.frame(vec![], vec![]);
        for id in 1..=16 {
            all.push(square(id));
            r = st.frame(all.clone(), vec![]);
        }
        assert_eq!(r.quads.len(), 16);
        assert!(apart(&r));
        assert!(r.quads.iter().all(|q| len(q.center) <= MAX_DISTANCE + 1e-4));
    }

    #[test]
    fn free_spot_tries_the_layout_line_alternating_sides_then_the_next_row() {
        let slot = v3(0.0, 0.0, -2.0);
        assert!(near(free_spot(slot, &[]), slot));
        let (along, across) = layout_axes();
        let right = add(slot, scale(along, PITCH));
        let left = sub(slot, scale(along, PITCH));
        assert!(near(free_spot(slot, &[slot]), right));
        assert!(near(free_spot(slot, &[slot, right]), left));
        let above = add(slot, scale(across, PITCH));
        assert!(near(free_spot(slot, &[slot, right, left]), above));
    }

    #[test]
    fn two_pointers_drag_two_panels_independently() {
        let mut st = State::default();
        let r0 = st.frame(surfaces(), vec![]);
        let (q1, q2) = (quad_of(&r0, 1), quad_of(&r0, 2));
        let (g1, g2) = (ray_to_handle(1, 0.0), ray_to_handle(2, 0.0));
        let o1 = sub(grabbed_point(&q1, &g1), q1.center);
        let o2 = sub(grabbed_point(&q2, &g2), q2.center);
        st.frame(
            surfaces(),
            vec![
                ev(1, PointerPhase::Down, Some(g1)),
                ev(2, PointerPhase::Down, Some(g2)),
            ],
        );
        // Sideways as well as up and down: a turned panel's plane only differs from the
        // flat one when the ray moves sideways.
        let (t1, t2) = (shifted(g1, 0.4, 0.5), shifted(g2, -0.4, -0.5));
        let r = st.frame(
            surfaces(),
            vec![
                ev(1, PointerPhase::Move, Some(t1)),
                ev(2, PointerPhase::Move, Some(t2)),
            ],
        );
        for (id, o, g, t) in [(1, o1, g1, t1), (2, o2, g2, t2)] {
            let p = add(center_of(&r, id), o);
            let (d0, d1) = (
                normalize(g.direction).unwrap(),
                normalize(t.direction).unwrap(),
            );
            let want = swung(d0, d1);
            assert!(
                near(normalize(p).unwrap(), want),
                "panel {id} follows its own pointer"
            );
        }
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

    // E. Snapping to walls: near a wall a guide shows where the panel will go, releasing
    // there sticks it to the wall, and it slides along the wall until pulled well away.

    /// A wall 3 m ahead, 4 m wide and 3 m tall, facing the viewer.
    fn wall_ahead() -> Plane {
        Plane {
            id: 7,
            kind: PlaneKind::Wall,
            center: v3(0.0, 0.0, -3.0),
            orientation: NO_ROTATION,
            width: 4.0,
            height: 3.0,
        }
    }

    /// Puts panel 1 at `at`, grabs the top of its frame from the origin and holds still
    /// for a frame. Returns the ray it was grabbed with and the frame after the hold.
    fn hold_panel_one_at(st: &mut State, at: Vec3) -> (Ray, FrameResult) {
        st.placements.insert(1, at);
        let q = quad_of(&st.frame(surfaces(), vec![]), 1);
        let (c, _, _) = handle_rect(&q);
        let grab = Ray {
            origin: v3(0.0, 0.0, 0.0),
            direction: c,
        };
        st.frame(surfaces(), vec![ev(1, PointerPhase::Down, Some(grab))]);
        let r = st.frame(surfaces(), vec![ev(1, PointerPhase::Move, Some(grab))]);
        (grab, r)
    }

    fn guides(r: &FrameResult) -> Vec<&Decoration> {
        r.decorations
            .iter()
            .filter(|d| matches!(d.kind, DecorationKind::SnapGuide))
            .collect()
    }

    #[test]
    fn dragging_far_from_any_wall_shows_no_guide() {
        let mut st = State {
            planes: vec![wall_ahead()],
            ..State::default()
        };
        let (_, r) = hold_panel_one_at(&mut st, v3(-0.5, 0.0, -2.0));
        assert!(guides(&r).is_empty());
    }

    #[test]
    fn dragging_near_a_wall_shows_the_frame_the_panel_would_have_on_it() {
        let mut st = State {
            planes: vec![wall_ahead()],
            ..State::default()
        };
        let at = v3(-0.5, 0.2, -2.9);
        let (_, r) = hold_panel_one_at(&mut st, at);
        let q = quad_of(&r, 1);
        assert!(
            near(q.center, at),
            "the panel itself still follows the drag"
        );
        // Where it would go: on the wall in front of `at`, just off its surface, flat
        // against it and upright.
        let on_wall = Quad {
            center: v3(at.x, at.y, -3.0 + WALL_GAP),
            orientation: NO_ROTATION,
            ..q
        };
        let want = frame_strips(&on_wall);
        let got = guides(&r);
        assert_eq!(got.len(), 4);
        for (d, (c, w, h)) in got.iter().zip(want) {
            assert!(near(d.center, c), "{:?} vs {:?}", dbg3(d.center), dbg3(c));
            assert!((d.width - w).abs() < 1e-5 && (d.height - h).abs() < 1e-5);
            let b = basis_of(&d.orientation);
            assert!(near(b.normal, v3(0.0, 0.0, 1.0)) && near(b.up, v3(0.0, 1.0, 0.0)));
        }
    }

    #[test]
    fn beyond_the_edge_of_a_wall_shows_no_guide() {
        let mut st = State {
            planes: vec![wall_ahead()],
            ..State::default()
        };
        let (_, r) = hold_panel_one_at(&mut st, v3(2.5, 0.0, -2.9));
        assert!(guides(&r).is_empty());
    }

    #[test]
    fn floors_and_ceilings_show_no_guide() {
        for kind in [PlaneKind::Floor, PlaneKind::Ceiling, PlaneKind::Other] {
            let mut st = State {
                planes: vec![Plane {
                    kind,
                    ..wall_ahead()
                }],
                ..State::default()
            };
            let (_, r) = hold_panel_one_at(&mut st, v3(-0.5, 0.2, -2.9));
            assert!(guides(&r).is_empty());
        }
    }

    fn stuck_state() -> (State, Ray) {
        let mut st = State {
            planes: vec![wall_ahead()],
            ..State::default()
        };
        let (grab, _) = hold_panel_one_at(&mut st, v3(-0.5, 0.2, -2.9));
        st.frame(surfaces(), vec![ev(1, PointerPhase::Up, Some(grab))]);
        (st, grab)
    }

    #[test]
    fn releasing_while_a_guide_shows_sticks_the_panel_flat_on_the_wall() {
        let (mut st, _) = stuck_state();
        let r = st.frame(surfaces(), vec![]);
        let q = quad_of(&r, 1);
        assert!(
            near(q.center, v3(-0.5, 0.2, -3.0 + WALL_GAP)),
            "{:?}",
            dbg3(q.center)
        );
        let b = basis_of(&q.orientation);
        assert!(
            near(b.normal, v3(0.0, 0.0, 1.0)),
            "flat against the wall, not facing the origin"
        );
        assert!(near(b.up, v3(0.0, 1.0, 0.0)));
        assert!(guides(&r).is_empty(), "the guide goes away");
    }

    #[test]
    fn cancelling_near_a_wall_does_not_stick_the_panel() {
        let mut st = State {
            planes: vec![wall_ahead()],
            ..State::default()
        };
        let at = v3(-0.5, 0.2, -2.9);
        hold_panel_one_at(&mut st, at);
        st.frame(surfaces(), vec![ev(1, PointerPhase::Cancel, None)]);
        let r = st.frame(surfaces(), vec![]);
        let q = quad_of(&r, 1);
        assert!(near(q.center, at));
        assert!(near(
            basis_of(&q.orientation).normal,
            normalize(scale(at, -1.0)).unwrap()
        ));
        assert!(guides(&r).is_empty());
    }

    /// Grabs the top of stuck panel 1's frame from the origin, then moves to what
    /// `to` makes of the grab ray. Returns the panel after the move.
    fn drag_stuck(st: &mut State, to: impl Fn(Ray) -> Ray) -> (Quad, FrameResult) {
        let q = quad_of(&st.frame(surfaces(), vec![]), 1);
        let (c, _, _) = handle_rect(&q);
        let grab = Ray {
            origin: v3(0.0, 0.0, 0.0),
            direction: c,
        };
        st.frame(surfaces(), vec![ev(1, PointerPhase::Down, Some(grab))]);
        let r = st.frame(surfaces(), vec![ev(1, PointerPhase::Move, Some(to(grab)))]);
        (quad_of(&r, 1), r)
    }

    /// Pulls the hand back toward the body along the grab ray by `by` metres.
    fn pulled(by: f32) -> impl Fn(Ray) -> Ray {
        move |g| hand_moved(&g, scale(normalize(g.direction).unwrap(), -by))
    }

    #[test]
    fn dragging_a_stuck_panel_slides_it_along_the_wall() {
        let (mut st, _) = stuck_state();
        let (q, r) = drag_stuck(&mut st, |g| shifted(g, 0.3, 0.1));
        assert!(
            (q.center.z - (-3.0 + WALL_GAP)).abs() < 1e-4,
            "{:?}",
            dbg3(q.center)
        );
        assert!(
            q.center.x > -0.2 && q.center.y > 0.25,
            "it moved: {:?}",
            dbg3(q.center)
        );
        assert!(near(basis_of(&q.orientation).normal, v3(0.0, 0.0, 1.0)));
        assert!(
            guides(&r).is_empty(),
            "no guide while it is already on the wall"
        );
    }

    #[test]
    fn pulling_a_stuck_panel_a_little_keeps_it_on_the_wall() {
        let (mut st, _) = stuck_state();
        // The panel is pulled in by DEPTH_GAIN + 1 times the hand's movement.
        let (q, _) = drag_stuck(&mut st, pulled(0.04));
        assert!(
            (q.center.z - (-3.0 + WALL_GAP)).abs() < 1e-4,
            "{:?}",
            dbg3(q.center)
        );
    }

    #[test]
    fn pulling_a_stuck_panel_well_away_unsticks_it() {
        let (mut st, _) = stuck_state();
        let (q, _) = drag_stuck(&mut st, pulled(0.1));
        assert!(q.center.z > -2.7, "came off the wall: {:?}", dbg3(q.center));
        let b = basis_of(&q.orientation);
        assert!(
            near(b.normal, normalize(scale(q.center, -1.0)).unwrap()),
            "faces the origin again"
        );
        st.frame(surfaces(), vec![ev(1, PointerPhase::Up, None)]);
        let q = quad_of(&st.frame(surfaces(), vec![]), 1);
        assert!(q.center.z > -2.7, "and stays off it after release");
        let b = basis_of(&q.orientation);
        assert!(
            near(b.normal, normalize(scale(q.center, -1.0)).unwrap()),
            "still facing the origin"
        );
    }

    #[test]
    fn a_panel_sticks_facing_the_room_whichever_way_the_wall_is_reported() {
        // The same wall, reported facing away from the viewer.
        let away = Plane {
            orientation: Quat {
                x: 0.0,
                y: 1.0,
                z: 0.0,
                w: 0.0,
            },
            ..wall_ahead()
        };
        let mut st = State {
            planes: vec![away],
            ..State::default()
        };
        let (grab, _) = hold_panel_one_at(&mut st, v3(-0.5, 0.2, -2.9));
        st.frame(surfaces(), vec![ev(1, PointerPhase::Up, Some(grab))]);
        let q = quad_of(&st.frame(surfaces(), vec![]), 1);
        assert!(
            near(q.center, v3(-0.5, 0.2, -3.0 + WALL_GAP)),
            "{:?}",
            dbg3(q.center)
        );
        let b = basis_of(&q.orientation);
        assert!(near(b.normal, v3(0.0, 0.0, 1.0)) && near(b.up, v3(0.0, 1.0, 0.0)));
    }

    #[test]
    fn a_stuck_panel_stays_put_when_its_wall_is_no_longer_reported() {
        let (mut st, _) = stuck_state();
        st.planes.clear();
        let q = quad_of(&st.frame(surfaces(), vec![]), 1);
        assert!(near(q.center, v3(-0.5, 0.2, -3.0 + WALL_GAP)));
        assert!(near(basis_of(&q.orientation).normal, v3(0.0, 0.0, 1.0)));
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
