//! Window-management policy: placement, hit testing, pointer capture, focus and draw order.
//! The host hands in a surface snapshot and ordered input each frame and gets back
//! draw commands and per-surface deliveries. No browser APIs are reachable from here.

use std::cell::RefCell;
use std::collections::BTreeMap;

use exports::spatial::system::compositor::{
    Cursor, Decoration, DecorationKind, Delivery, FrameResult, Guest, VolumeDelivery,
};
use spatial::system::types::{
    FrameContext, Plane, PlaneKind, PointerEvent, PointerPhase, Quad, Quat, Ray, SpatialEvent,
    SurfaceInfo, Vec3, VolumeInfo, VolumePlacement, VolumePointerEvent,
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

/// Each corner of a panel's frame, and of a volume's plate, is a resize handle: an L that
/// runs this far along both edges from the outer corner and is as thick as the frame.
const CORNER_ARM: f32 = 0.1;

/// Resizing keeps a panel's longest side between these, in metres.
const MIN_PANEL_SIDE: f32 = 0.2;
const MAX_PANEL_SIDE: f32 = 4.0;

/// Resizing keeps the longest side of a volume's box between these, in metres.
const MIN_VOLUME_SIDE: f32 = 0.1;
const MAX_VOLUME_SIDE: f32 = 3.0;

/// A highlighted corner is drawn this far in front of the frame or plate under it, so the
/// two do not fight for depth.
const CORNER_LIFT: f32 = 0.002;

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

/// A panel stuck to a wall slides along it while dragged, and comes off as soon as the
/// drag would take its center further than this from the wall. Being smaller than
/// SNAP_DISTANCE, a panel just pulled off still offers to stick again: it is free while
/// dragged, but releasing it within SNAP_DISTANCE puts it back on the wall.
const DETACH_DISTANCE: f32 = 0.03;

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

/// A plane counts as level when its normal is within about 18° of straight up or down.
const LEVEL_COS: f32 = 0.95;

/// Whether a volume can rest on `plane`: a floor, or an unnamed surface such as a table,
/// that lies level. Ceilings are left out, since a volume would rest on their far side.
fn is_level_surface(plane: &Plane) -> bool {
    matches!(plane.kind, PlaneKind::Floor | PlaneKind::Other)
        && basis_of(&plane.orientation).normal.y.abs() >= LEVEL_COS
}

/// The bottom of a volume centered at `c` with box `size`: the underside of its plate.
fn underside(c: Vec3, size: Vec3) -> Vec3 {
    sub(c, v3(0.0, size.y / 2.0 + PLATE_GAP, 0.0))
}

/// Where a volume centered at `c` would rest on `surface`: straight above or below `c`,
/// with its plate WALL_GAP above the surface. `None` if `c` is not over the surface itself.
/// The box stays upright, so only its center moves.
fn rest_on(surface: &Plane, c: Vec3, size: Vec3) -> Option<Vec3> {
    let b = basis_of(&surface.orientation);
    let rel = sub(c, surface.center);
    let (x, y) = (dot(rel, b.right), dot(rel, b.up));
    if !(x.abs() <= surface.width / 2.0 && y.abs() <= surface.height / 2.0) {
        return None;
    }
    // How far the underside is above the surface, measured straight up.
    let drop = dot(sub(underside(c, size), surface.center), b.normal) / b.normal.y;
    let on = sub(c, v3(0.0, drop - WALL_GAP, 0.0));
    (on.x.is_finite() && on.y.is_finite() && on.z.is_finite()).then_some(on)
}

/// The surface a volume centered at `c` would rest on if released now: the nearest level
/// one within SNAP_DISTANCE of its underside that it is over or under.
fn snap_surface(planes: &[Plane], c: Vec3, size: Vec3) -> Option<Plane> {
    let bottom = underside(c, size);
    planes
        .iter()
        .filter(|p| is_level_surface(p))
        .filter(|p| distance_to(p, bottom) <= SNAP_DISTANCE && rest_on(p, c, size).is_some())
        .min_by(|a, b| distance_to(a, bottom).total_cmp(&distance_to(b, bottom)))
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

/// Where a panel or volume that appears now goes: its layout slot, unless another one is
/// already there. The others have kept their own positions, so the slots the layout gives
/// for the new count can fall on top of them. Then it takes the nearest free spot on a
/// grid `pitch` apart, first along `along`, alternating sides, then on the rows beside it
/// along `across`. `taken` are the centers of the others of its kind.
fn free_spot(slot: Vec3, taken: &[Vec3], pitch: f32, (along, across): (Vec3, Vec3)) -> Vec3 {
    // Enough steps to get past every panel or volume the host can hold, on either side.
    const REACH: i32 = 8;
    let clear = |c: Vec3| taken.iter().all(|t| len(sub(c, *t)) >= pitch * 0.9);
    let steps = || (0..=2 * REACH).map(|k| if k % 2 == 1 { k / 2 + 1 } else { -k / 2 });
    let mut grid: Vec<(i32, i32)> = steps().flat_map(|j| steps().map(move |i| (i, j))).collect();
    // Stable, so equal distances keep the line-first, alternating order.
    grid.sort_by_key(|&(i, j)| i * i + j * j);
    grid.into_iter()
        .map(|(i, j)| {
            add(
                slot,
                add(
                    scale(along, i as f32 * pitch),
                    scale(across, j as f32 * pitch),
                ),
            )
        })
        .map(clamp_reach)
        .find(|&c| clear(c))
        .unwrap_or(slot)
}

/// A panel's width and height at `scale`: PANEL_WIDTH wide at 1, as tall as its surface's
/// aspect makes it.
fn panel_size(surface: &SurfaceInfo, scale: f32) -> (f32, f32) {
    let width = PANEL_WIDTH * scale;
    (width, width * surface.height as f32 / surface.width as f32)
}

/// `s` kept so that a side of `longest` metres at scale 1 ends up between `min` and `max`.
/// A box too small to reach `min` at any allowed scale is held at the largest one.
fn clamp_scale(s: f32, longest: f32, min: f32, max: f32) -> f32 {
    let (lo, hi) = (min / longest, max / longest);
    s.clamp(lo.min(hi), hi)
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
            let (width, height) = panel_size(s, 1.0);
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

/// The width and height of a panel's frame at its outer edge.
fn outer_size(quad: &Quad) -> (f32, f32) {
    (
        quad.width + 2.0 * FRAME_WIDTH,
        quad.height + 2.0 * FRAME_WIDTH,
    )
}

/// Where a ray lands on a panel's frame: inside the frame's outer edge, outside the content.
fn frame_hit(quad: &Quad, ray: &Ray) -> Option<PlaneHit> {
    let (ow, oh) = outer_size(quad);
    let h = plane_hit(quad.center, &quad.orientation, ow, oh, ray).filter(inside)?;
    // Back to the content's own 0..1 coordinates, to tell the ring from the content.
    let u = (h.u * ow - FRAME_WIDTH) / quad.width;
    let v = (h.v * oh - FRAME_WIDTH) / quad.height;
    let on_content = (0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v);
    (!on_content).then_some(h)
}

/// A corner of a rectangular handle, as the signs of its offset from the handle's center
/// along the handle's right and up axes.
type Corner = (f32, f32);

/// How far the L at each corner of a `w` by `h` handle reaches along its edges: CORNER_ARM,
/// shortened on a small handle so the corners leave some of each edge for dragging, but
/// never so short that the L is no longer an L.
fn corner_arm(w: f32, h: f32) -> f32 {
    CORNER_ARM.min(w.min(h) / 3.0).max(1.5 * FRAME_WIDTH)
}

/// The corner of a `w` by `h` handle that a hit on it is at, if it lands on the L there:
/// within the arm's reach of the corner along both edges, and within FRAME_WIDTH of one.
fn corner_of(hit: &PlaneHit, w: f32, h: f32) -> Option<Corner> {
    let (x, y) = ((hit.u - 0.5) * w, (0.5 - hit.v) * h);
    let (from_side, from_end) = (w / 2.0 - x.abs(), h / 2.0 - y.abs());
    let arm = corner_arm(w, h);
    let on_l = from_side <= arm
        && from_end <= arm
        && (from_side <= FRAME_WIDTH || from_end <= FRAME_WIDTH);
    on_l.then(|| (x.signum(), y.signum()))
}

/// The two strips of the L at `corner` of a `w` by `h` handle centered at `center` in the
/// plane of `b`: one along the top or bottom edge, and one down the side that stops where
/// the first begins, so the two do not overlap.
fn corner_strips(
    center: Vec3,
    b: &Basis,
    w: f32,
    h: f32,
    (sx, sy): Corner,
) -> [(Vec3, f32, f32); 2] {
    let (arm, f) = (corner_arm(w, h), FRAME_WIDTH);
    let at = |dx: f32, dy: f32| add(center, add(scale(b.right, dx), scale(b.up, dy)));
    [
        (at(sx * (w - arm) / 2.0, sy * (h - f) / 2.0), arm, f),
        (
            at(sx * (w - f) / 2.0, sy * (h / 2.0 - f - (arm - f) / 2.0)),
            f,
            arm - f,
        ),
    ]
}

/// What a ray points at first: a panel's content, the corners of its frame, which resize
/// it, or the rest of the frame, which is the drag handle.
enum Target {
    Content(Hit),
    Handle {
        /// A panel's surface ID or a volume's ID: they share one space.
        id: u32,
        t: f32,
        point: Vec3,
    },
    Corner {
        /// A panel's surface ID or a volume's ID, as for a handle.
        id: u32,
        t: f32,
        point: Vec3,
        corner: Corner,
    },
}

impl Target {
    fn t(&self) -> f32 {
        match self {
            Target::Content(h) => h.t,
            Target::Handle { t, .. } | Target::Corner { t, .. } => *t,
        }
    }

    /// A handle or corner on `id`, whichever the hit `h` on a `w` by `h` handle lands on.
    fn on_handle(id: u32, hit: &PlaneHit, w: f32, h: f32) -> Target {
        match corner_of(hit, w, h) {
            Some(corner) => Target::Corner {
                id,
                t: hit.t,
                point: hit.point,
                corner,
            },
            None => Target::Handle {
                id,
                t: hit.t,
                point: hit.point,
            },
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
        let (w, h) = outer_size(q);
        Some(Target::on_handle(q.surface_id, &hit, w, h))
    });
    content
        .chain(handles)
        .min_by(|a, b| a.t().total_cmp(&b.t()))
}

/// Where `ray` meets the plane through `on` with the unit `normal`, ahead of the ray's
/// origin and on either side of the plane. `None` if it runs parallel or points away.
fn plane_point(on: Vec3, normal: Vec3, ray: &Ray) -> Option<Vec3> {
    let denom = dot(ray.direction, normal);
    let t = dot(sub(on, ray.origin), normal) / denom;
    let p = add(ray.origin, scale(ray.direction, t));
    (denom.abs() > 1e-6 && t > 0.0 && p.x.is_finite() && p.y.is_finite() && p.z.is_finite())
        .then_some(p)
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

// ---- Volumes: boxes of 3D content, hit-tested through the coarse collider their app gives. ----

/// The gap between a volume's box and the plate under it, which is what a drag grabs.
const PLATE_GAP: f32 = 0.01;

/// The upright basis of a volume at `center`: its front turns toward the origin about the
/// vertical only, so the box never tips. Straight above or below the origin it faces +Z.
fn level_facing_origin(center: Vec3) -> Basis {
    upright(normalize(v3(-center.x, 0.0, -center.z)).unwrap_or(v3(0.0, 0.0, 1.0)))
}

/// Space between volumes in their initial layout.
const VOLUME_GAP: f32 = 0.3;

/// Direction in which `volume_layout` lines volumes up, and the one to move to when that
/// line is full: back, away from the viewer, in the default build, and out to the side
/// in the `vertical` one.
fn volume_layout_axes() -> (Vec3, Vec3) {
    if cfg!(feature = "vertical") {
        (v3(0.0, 1.0, 0.0), v3(1.0, 0.0, 0.0))
    } else {
        (v3(1.0, 0.0, 0.0), v3(0.0, 0.0, -1.0))
    }
}

/// Initial placement of volumes: side by side, in front of and below the panels. A volume
/// that has been dragged keeps its own position; see `State::placements`.
fn volume_layout(volumes: &[VolumeInfo]) -> Vec<VolumePlacement> {
    const GAP: f32 = VOLUME_GAP;
    let total: f32 = volumes.iter().map(|v| v.size.x).sum::<f32>()
        + GAP * volumes.len().saturating_sub(1) as f32;
    let mut x = -total / 2.0;
    volumes
        .iter()
        .map(|v| {
            let center = if cfg!(feature = "vertical") {
                v3(0.9, x + v.size.x / 2.0, -1.4)
            } else {
                v3(x + v.size.x / 2.0, -0.55, -1.4)
            };
            x += v.size.x + GAP;
            VolumePlacement {
                volume_id: v.id,
                center,
                orientation: quat_from(level_facing_origin(center)),
                scale: 1.0,
            }
        })
        .collect()
}

fn conjugate(q: &Quat) -> Quat {
    Quat {
        x: -q.x,
        y: -q.y,
        z: -q.z,
        w: q.w,
    }
}

/// `ray` in the volume's own coordinates: shifted, turned and shrunk by the volume's scale.
/// Origin and direction shrink alike, so a point at `t` times the direction along one ray is
/// the same point as at `t` along the other.
fn to_local(v: &VolumePlacement, ray: &Ray) -> Ray {
    let inv = conjugate(&v.orientation);
    let shrink = 1.0 / v.scale;
    Ray {
        origin: scale(rotate(&inv, sub(ray.origin, v.center)), shrink),
        direction: scale(rotate(&inv, ray.direction), shrink),
    }
}

/// The box of a volume of `size` as it is drawn at `v`'s scale.
fn scaled(v: &VolumePlacement, size: Vec3) -> Vec3 {
    scale(size, v.scale)
}

/// Where a ray meets a triangle, as a multiple of its direction. Both faces count, since a
/// coarse collider need not be wound consistently.
fn ray_triangle(ray: &Ray, a: Vec3, b: Vec3, c: Vec3) -> Option<f32> {
    let (e1, e2) = (sub(b, a), sub(c, a));
    let p = cross(ray.direction, e2);
    let det = dot(e1, p);
    if !(det.abs() > 1e-12 && det.is_finite()) {
        return None;
    }
    let inv = 1.0 / det;
    let s = sub(ray.origin, a);
    let u = dot(s, p) * inv;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = cross(s, e1);
    let w = dot(ray.direction, q) * inv;
    if !(w >= 0.0 && u + w <= 1.0) {
        return None;
    }
    let t = dot(e2, q) * inv;
    (t > 0.0 && t.is_finite()).then_some(t)
}

/// Where a ray meets a volume's collider, if it does.
struct VolumeHit {
    volume_id: u32,
    t: f32,
    point: Vec3,
    /// The ray and the hit point in the volume's own coordinates, as the app is told them.
    local_ray: Ray,
    local_point: Vec3,
}

fn collider_hit(info: &VolumeInfo, v: &VolumePlacement, ray: &Ray) -> Option<VolumeHit> {
    let local = to_local(v, ray);
    let p = &info.collider.positions;
    let vertex = |i: u32| {
        let i = i as usize * 3;
        Some(v3(*p.get(i)?, *p.get(i + 1)?, *p.get(i + 2)?))
    };
    let t = info
        .collider
        .indices
        .as_chunks::<3>()
        .0
        .iter()
        .filter_map(|&[a, b, c]| ray_triangle(&local, vertex(a)?, vertex(b)?, vertex(c)?))
        .min_by(f32::total_cmp)?;
    Some(VolumeHit {
        volume_id: v.volume_id,
        t,
        point: add(ray.origin, scale(ray.direction, t)),
        local_ray: local,
        local_point: add(local.origin, scale(local.direction, t)),
    })
}

/// Center, basis, width and depth of the plate under a volume, which is its drag handle.
/// It lies flat, just below the box, and is a frame's width larger on every side. `size`
/// is the box as drawn, scale included.
fn plate(v: &VolumePlacement, size: Vec3) -> (Vec3, Basis, f32, f32) {
    let b = basis_of(&v.orientation);
    let center = sub(v.center, scale(b.up, size.y / 2.0 + PLATE_GAP));
    let flat = Basis {
        right: b.right,
        up: scale(b.normal, -1.0),
        normal: b.up,
    };
    (
        center,
        flat,
        size.x + 2.0 * FRAME_WIDTH,
        size.z + 2.0 * FRAME_WIDTH,
    )
}

fn plate_hit(v: &VolumePlacement, size: Vec3, ray: &Ray) -> Option<PlaneHit> {
    let (center, basis, w, d) = plate(v, size);
    plane_hit(center, &quat_from(basis), w, d, ray).filter(inside)
}

// ---- Grabbing with the hand: a press with the hand at a panel's frame or a volume. ----

/// How far from a panel's frame, or from a volume's box and plate, a hand can be and still
/// grab it.
const GRAB_REACH: f32 = 0.05;

/// How far `p` is from the box centered at `center` with axes `b` and half extents `half`
/// along right, up and normal; 0 inside it.
fn box_distance(p: Vec3, center: Vec3, b: &Basis, half: Vec3) -> f32 {
    let d = sub(p, center);
    let out = |along: Vec3, h: f32| (dot(d, along).abs() - h).max(0.0);
    len(v3(
        out(b.right, half.x),
        out(b.up, half.y),
        out(b.normal, half.z),
    ))
}

/// How far a hand at `hand` is from the frame of panel `q`, if it can grab it there. Over
/// the content it cannot: there a press still points at the app.
fn panel_reach(q: &Quad, hand: Vec3) -> Option<f32> {
    let b = basis_of(&q.orientation);
    let d = sub(hand, q.center);
    if dot(d, b.right).abs() < q.width / 2.0 && dot(d, b.up).abs() < q.height / 2.0 {
        return None;
    }
    let (ow, oh) = outer_size(q);
    let dist = box_distance(hand, q.center, &b, v3(ow / 2.0, oh / 2.0, 0.0));
    (dist <= GRAB_REACH).then_some(dist)
}

/// How far a hand at `hand` is from volume `v`, whose box as drawn is `size`, if it can grab
/// it: anywhere in or near the box or the plate under it.
fn volume_reach(v: &VolumePlacement, size: Vec3, hand: Vec3) -> Option<f32> {
    let b = basis_of(&v.orientation);
    // The box and the plate together: the plate is a frame wider on every side and lies
    // PLATE_GAP below the box.
    let center = sub(v.center, scale(b.up, PLATE_GAP / 2.0));
    let half = v3(
        size.x / 2.0 + FRAME_WIDTH,
        (size.y + PLATE_GAP) / 2.0,
        size.z / 2.0 + FRAME_WIDTH,
    );
    let dist = box_distance(hand, center, &b, half);
    (dist <= GRAB_REACH).then_some(dist)
}

/// What a ray points at first among panels, volumes and their handles.
enum AnyTarget {
    Panel(Target),
    Volume(VolumeHit),
}

impl AnyTarget {
    fn t(&self) -> f32 {
        match self {
            AnyTarget::Panel(t) => t.t(),
            AnyTarget::Volume(h) => h.t,
        }
    }

    fn point(&self) -> Vec3 {
        match self {
            AnyTarget::Panel(Target::Content(h)) => h.point,
            AnyTarget::Panel(Target::Handle { point, .. } | Target::Corner { point, .. }) => *point,
            AnyTarget::Volume(h) => h.point,
        }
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
    /// Held by the volume it went down on. Keeps the last thing the app was told, to
    /// cancel with, and how far along the ray the press was, to draw the ray that long
    /// when it leaves the collider.
    Holding {
        volume_id: u32,
        ray: Ray,
        point: Option<Vec3>,
        range: f32,
    },
    /// Dragging a panel or a volume by its handle. `id` names either.
    Dragging {
        id: u32,
        offset: Vec3,
        /// The ray the handle was grabbed with; turns are measured from its direction.
        grab: Ray,
        /// How far the grabbed point is from the hand now, and the ray it was last
        /// updated with; pushes and pulls are added up frame by frame.
        range: f32,
        last: Ray,
        /// The wall the panel would stick to, or the level surface the volume would
        /// rest on, if released now.
        snap: Option<Plane>,
    },
    /// Resizing a panel or a volume by a corner of its frame or plate. `pivot` stays put:
    /// a panel's center, or the middle of a volume's plate, so a volume resting on a table
    /// stays on it. The ray is followed where it meets the handle's plane as it was
    /// grabbed, measured along `toward`, the direction from `pivot` to the grabbed point.
    /// The content's corner moves out as far as the ray does, and the frame, which does
    /// not scale, keeps the grabbed point under the ray.
    Resizing {
        id: u32,
        corner: Corner,
        pivot: Vec3,
        normal: Vec3,
        toward: Vec3,
        /// How far along `toward` the grabbed point and the content's corner were.
        grabbed: f32,
        content: f32,
        /// The scale when the corner was grabbed.
        from: f32,
    },
    /// Held directly by the hand, which carries it one to one: the panel or volume keeps
    /// the offset from the hand to its center that it had when grabbed. As with a drag, it
    /// can stick to a wall or rest on a surface, and the app is told nothing.
    Grabbing {
        id: u32,
        /// From the hand to the center.
        offset: Vec3,
        snap: Option<Plane>,
    },
    /// One of two pointers holding the same volume, which scales and moves it together;
    /// see `Pinch`. Each hand's point rides `range` along its own ray, or, for a hand that
    /// grabbed it directly, is the hand itself (`None`).
    Pinching {
        id: u32,
        range: Option<f32>,
    },
}

impl Grip {
    /// The panel or volume this grip holds.
    fn id(self) -> Option<u32> {
        match self {
            Grip::Free => None,
            Grip::Captured { surface_id, .. } => Some(surface_id),
            Grip::Holding { volume_id, .. } => Some(volume_id),
            Grip::Dragging { id, .. }
            | Grip::Resizing { id, .. }
            | Grip::Grabbing { id, .. }
            | Grip::Pinching { id, .. } => Some(id),
        }
    }

    /// Whether this grip moves or resizes what it holds rather than pressing an app.
    fn handles(self) -> bool {
        matches!(
            self,
            Grip::Dragging { .. }
                | Grip::Resizing { .. }
                | Grip::Grabbing { .. }
                | Grip::Pinching { .. }
        )
    }
}

/// A volume held by its plate with two pointers, as with two hands. The distance between
/// the two held points scales it, and the point halfway between them carries it: the box
/// keeps its offset from that point, scaled with it, so each hand stays on the spot of the
/// plate it took.
#[derive(Clone, Copy)]
struct Pinch {
    /// The scale, and the distance between the two points, when the second hand took hold.
    from: f32,
    apart: f32,
    /// From the point halfway between the hands to the volume's center, at `from`.
    offset: Vec3,
}

struct Pointer {
    ray: Option<Ray>,
    /// Where the hand holding the pointer grabs, if the backend tracks it.
    hand: Option<Vec3>,
    grip: Grip,
}

impl Pointer {
    /// Where this pointer holds what it moves or resizes, given its ray and hand now.
    fn handle_point(&self) -> Option<Vec3> {
        match self.grip {
            Grip::Dragging { grab, range, .. } => drag_point(&grab, range, &self.ray?),
            Grip::Resizing { pivot, normal, .. } => plane_point(pivot, normal, &self.ray?),
            Grip::Grabbing { .. } | Grip::Pinching { range: None, .. } => self.hand,
            Grip::Pinching {
                range: Some(range), ..
            } => Some(at(&self.ray?, range)),
            _ => None,
        }
    }
}

#[derive(Default)]
struct State {
    pointers: BTreeMap<u32, Pointer>,
    focus: Option<u32>,
    /// Where each live panel's center is. A panel gets its slot from `layout` when it
    /// first appears and keeps it, or wherever the user dragged it, until it goes away.
    placements: BTreeMap<u32, Vec3>,
    /// How each live panel and volume is turned. It faces the origin from where it first
    /// appears and keeps that turn when moved: only sticking to a wall, or sliding along
    /// one, turns a panel, to lie flat against it. Volumes stay upright.
    turns: BTreeMap<u32, Quat>,
    /// How much each panel or volume the user resized is enlarged. Missing means 1: a
    /// panel PANEL_WIDTH wide, or a volume at the size its app asked for.
    scales: BTreeMap<u32, f32>,
    /// Panels stuck to a wall and volumes resting on a level surface, and the plane as it
    /// was when they snapped. A stuck panel lies flat against its wall instead of facing
    /// the origin; a resting volume stays upright and turns as before.
    stuck: BTreeMap<u32, Plane>,
    /// Volumes held with two pointers, by volume ID.
    pinches: BTreeMap<u32, Pinch>,
    /// The room's surfaces as the backend last reported them.
    planes: Vec<Plane>,
    /// The volumes as the host last reported them, in ID order.
    volumes: Vec<VolumeInfo>,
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
        let volumes = &self.volumes;
        self.placements.retain(|id, _| {
            surfaces.iter().any(|s| s.id == *id) || volumes.iter().any(|v| v.id == *id)
        });
        self.stuck.retain(|id, _| {
            surfaces.iter().any(|s| s.id == *id) || volumes.iter().any(|v| v.id == *id)
        });
        self.turns.retain(|id, _| {
            surfaces.iter().any(|s| s.id == *id) || volumes.iter().any(|v| v.id == *id)
        });
        self.scales.retain(|id, _| {
            surfaces.iter().any(|s| s.id == *id) || volumes.iter().any(|v| v.id == *id)
        });
        for slot in &slots {
            if !self.placements.contains_key(&slot.surface_id) {
                // Panels make room for panels only; volumes have a layout of their own.
                let taken: Vec<Vec3> = surfaces
                    .iter()
                    .filter_map(|s| self.placements.get(&s.id).copied())
                    .collect();
                let spot = free_spot(slot.center, &taken, PITCH, layout_axes());
                self.placements.insert(slot.surface_id, spot);
                self.turns
                    .insert(slot.surface_id, quat_from(facing_origin(spot)));
            }
        }
        slots
            .into_iter()
            .zip(surfaces)
            .map(|(slot, s)| {
                let center = self.placements[&slot.surface_id];
                let (width, height) = panel_size(s, self.scale_of(s.id));
                Quad {
                    center,
                    orientation: self.turn_of(slot.surface_id, center),
                    width,
                    height,
                    ..slot
                }
            })
            .collect()
    }

    /// Volumes in ID order at their current positions and turns.
    fn place_volumes(&mut self) -> Vec<VolumePlacement> {
        let slots = volume_layout(&self.volumes);
        for (slot, v) in slots.iter().zip(&self.volumes) {
            if !self.placements.contains_key(&slot.volume_id) {
                let taken: Vec<Vec3> = self
                    .volumes
                    .iter()
                    .filter_map(|v| self.placements.get(&v.id).copied())
                    .collect();
                let pitch = v.size.x + VOLUME_GAP;
                let spot = free_spot(slot.center, &taken, pitch, volume_layout_axes());
                self.placements.insert(slot.volume_id, spot);
                self.turns
                    .insert(slot.volume_id, quat_from(level_facing_origin(spot)));
            }
        }
        slots
            .into_iter()
            .map(|slot| {
                let center = self.placements[&slot.volume_id];
                VolumePlacement {
                    center,
                    orientation: self.turn_of(slot.volume_id, center),
                    scale: self.scale_of(slot.volume_id),
                    ..slot
                }
            })
            .collect()
    }

    fn volume_info(&self, id: u32) -> Option<&VolumeInfo> {
        self.volumes.iter().find(|v| v.id == id)
    }

    fn scale_of(&self, id: u32) -> f32 {
        self.scales.get(&id).copied().unwrap_or(1.0)
    }

    /// A volume's box as drawn, scale included.
    fn volume_size(&self, id: u32) -> Option<Vec3> {
        Some(scale(self.volume_info(id)?.size, self.scale_of(id)))
    }

    /// How a press at `point` on `corner` of `id` resizes it, or `None` if `id` is gone.
    fn start_resize(
        &self,
        quads: &[Quad],
        vols: &[VolumePlacement],
        id: u32,
        point: Vec3,
        corner: Corner,
    ) -> Option<Grip> {
        // What stays still, the plane the corner moves in, and the content's half extents
        // along that plane's axes: a panel's own, or a volume's box seen from above.
        let (pivot, b, (half_w, half_h)) = match quads.iter().find(|q| q.surface_id == id) {
            Some(q) => (
                q.center,
                basis_of(&q.orientation),
                (q.width / 2.0, q.height / 2.0),
            ),
            None => {
                let v = vols.iter().find(|v| v.volume_id == id)?;
                let size = self.volume_size(id)?;
                let (center, b, ..) = plate(v, size);
                (center, b, (size.x / 2.0, size.z / 2.0))
            }
        };
        let offset = sub(point, pivot);
        let toward = normalize(sub(offset, scale(b.normal, dot(offset, b.normal))))?;
        let (sx, sy) = corner;
        let content_corner = add(scale(b.right, sx * half_w), scale(b.up, sy * half_h));
        Some(Grip::Resizing {
            id,
            corner,
            pivot,
            normal: b.normal,
            toward,
            grabbed: dot(offset, toward),
            content: dot(content_corner, toward),
            from: self.scale_of(id),
        })
    }

    /// Starts holding volume `id` with two pointers, if pointer `second`, taking hold of it
    /// at `point`, joins another pointer that drags, resizes or grabs it. Returns whether it
    /// did. `range` is how far along its ray `second` holds, or `None` if it grabs with the
    /// hand. A pointer on a ray then rides along it at the distance it holds at now, without
    /// a drag's amplification, so the two stay comparable; a hand holds where it is.
    fn start_pinch(
        &mut self,
        vols: &[VolumePlacement],
        second: u32,
        range: Option<f32>,
        id: u32,
        point: Vec3,
    ) -> bool {
        let Some(v) = vols.iter().find(|v| v.volume_id == id) else {
            return false;
        };
        let first = self.pointers.iter().find_map(|(&pid, p)| {
            let held = matches!(
                p.grip,
                Grip::Dragging { .. } | Grip::Resizing { .. } | Grip::Grabbing { .. }
            );
            if pid == second || !held || p.grip.id() != Some(id) {
                return None;
            }
            let a = p.handle_point()?;
            let range = match p.grip {
                Grip::Grabbing { .. } => None,
                _ => Some(len(sub(a, p.ray?.origin))),
            };
            Some((pid, range, a))
        });
        let Some((first, first_range, a)) = first else {
            return false;
        };
        let apart = len(sub(point, a));
        if apart.is_nan() || apart <= 1e-3 {
            return false;
        }
        let middle = scale(add(a, point), 0.5);
        self.pinches.insert(
            id,
            Pinch {
                from: self.scale_of(id),
                apart,
                offset: sub(v.center, middle),
            },
        );
        let pinching = |range: Option<f32>| Grip::Pinching { id, range };
        self.pointers.get_mut(&first).expect("found above").grip = pinching(first_range);
        self.pointers
            .get_mut(&second)
            .expect("pressed this frame")
            .grip = pinching(range);
        true
    }

    /// Scales and carries each volume held with two pointers, from where they point now.
    /// Once only one of them still holds it, that one drags it on from where it holds it.
    /// A volume resting on a surface stays on it, sliding along it, while it is over it.
    fn update_pinches(&mut self, vols: &mut [VolumePlacement]) {
        let ids: Vec<u32> = self.pinches.keys().copied().collect();
        for id in ids {
            let pinch = self.pinches[&id];
            let hands: Vec<(u32, Option<f32>, Vec3)> = self
                .pointers
                .iter()
                .filter_map(|(&pid, p)| match p.grip {
                    Grip::Pinching { id: held, range } if held == id => {
                        Some((pid, range, p.handle_point()?))
                    }
                    _ => None,
                })
                .collect();
            let Some(v) = vols.iter_mut().find(|v| v.volume_id == id) else {
                self.pinches.remove(&id);
                continue;
            };
            let [(_, _, a), (_, _, b)] = hands[..] else {
                self.pinches.remove(&id);
                for (pid, range, point) in hands {
                    let p = self.pointers.get_mut(&pid).expect("listed above");
                    p.grip = match (range, p.ray) {
                        (Some(_), Some(ray)) => Grip::Dragging {
                            id,
                            offset: sub(point, v.center),
                            grab: ray,
                            range: len(sub(point, ray.origin)),
                            last: ray,
                            snap: None,
                        },
                        _ => Grip::Grabbing {
                            id,
                            offset: sub(v.center, point),
                            snap: None,
                        },
                    };
                }
                continue;
            };
            let Some(size) = self.volume_info(id).map(|i| i.size) else {
                continue;
            };
            let wanted = pinch.from * len(sub(a, b)) / pinch.apart;
            let s = clamp_scale(
                wanted,
                size.x.max(size.y).max(size.z),
                MIN_VOLUME_SIDE,
                MAX_VOLUME_SIDE,
            );
            let middle = scale(add(a, b), 0.5);
            let mut center = clamp_reach(add(middle, scale(pinch.offset, s / pinch.from)));
            if let Some(surface) = self.stuck.get(&id) {
                match rest_on(surface, center, scale(size, s)) {
                    Some(on) => center = on,
                    None => {
                        self.stuck.remove(&id);
                    }
                }
            }
            if !(s.is_finite()
                && center.x.is_finite()
                && center.y.is_finite()
                && center.z.is_finite())
            {
                continue;
            }
            v.center = center;
            v.scale = s;
            self.placements.insert(id, center);
            self.scales.insert(id, s);
        }
    }

    /// Sets the scale of panel or volume `id`, within its limits, and applies it to this
    /// frame's quad or placement. A panel keeps its center. A volume grows up from its
    /// plate, whose middle is `pivot` and whose normal is `normal`.
    fn resize(
        &mut self,
        id: u32,
        s: f32,
        (quads, surfaces): (&mut [Quad], &[SurfaceInfo]),
        vols: &mut [VolumePlacement],
        (pivot, normal): (Vec3, Vec3),
    ) {
        if !s.is_finite() {
            return;
        }
        if let Some(q) = quads.iter_mut().find(|q| q.surface_id == id)
            && let Some(surface) = surfaces.iter().find(|s| s.id == id)
        {
            let (w, h) = panel_size(surface, 1.0);
            let s = clamp_scale(s, w.max(h), MIN_PANEL_SIDE, MAX_PANEL_SIDE);
            (q.width, q.height) = panel_size(surface, s);
            self.scales.insert(id, s);
        } else if let Some(v) = vols.iter_mut().find(|v| v.volume_id == id)
            && let Some(size) = self.volume_info(id).map(|i| i.size)
        {
            let s = clamp_scale(
                s,
                size.x.max(size.y).max(size.z),
                MIN_VOLUME_SIDE,
                MAX_VOLUME_SIDE,
            );
            let center = add(pivot, scale(normal, PLATE_GAP + s * size.y / 2.0));
            v.center = center;
            v.scale = s;
            self.placements.insert(id, center);
            self.scales.insert(id, s);
        }
    }

    /// The nearest thing a ray points at: a panel's content or frame, a volume's collider,
    /// or the plate under a volume.
    fn target(
        &self,
        quads: &[Quad],
        surfaces: &[SurfaceInfo],
        vols: &[VolumePlacement],
        ray: &Ray,
    ) -> Option<AnyTarget> {
        let panel = nearest_target(quads, surfaces, ray).map(AnyTarget::Panel);
        let volumes = vols.iter().filter_map(|v| {
            let info = self.volume_info(v.volume_id)?;
            let content = collider_hit(info, v, ray).map(AnyTarget::Volume);
            let (.., w, d) = plate(v, scaled(v, info.size));
            let handle = plate_hit(v, scaled(v, info.size), ray)
                .map(|h| AnyTarget::Panel(Target::on_handle(v.volume_id, &h, w, d)));
            [content, handle]
                .into_iter()
                .flatten()
                .min_by(|a, b| a.t().total_cmp(&b.t()))
        });
        panel
            .into_iter()
            .chain(volumes)
            .min_by(|a, b| a.t().total_cmp(&b.t()))
    }

    /// The panel or volume a hand at `hand` can grab, the nearest if it can grab several.
    fn grab_target(&self, quads: &[Quad], vols: &[VolumePlacement], hand: Vec3) -> Option<u32> {
        let panels = quads
            .iter()
            .filter_map(|q| Some((q.surface_id, panel_reach(q, hand)?)));
        let volumes = vols.iter().filter_map(|v| {
            let size = self.volume_size(v.volume_id)?;
            Some((v.volume_id, volume_reach(v, size, hand)?))
        });
        panels
            .chain(volumes)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(id, _)| id)
    }

    /// Moves panel or volume `held`, dragged or grabbed, to `center`, within reach. Returns
    /// the wall it would stick to, or the level surface it would rest on, if let go now. A
    /// stuck panel or resting volume slides along its plane until it is taken too far off.
    /// `snap` is what it would have snapped to before; a non-finite `center` keeps it.
    fn carry(
        &mut self,
        held: u32,
        center: Vec3,
        snap: Option<Plane>,
        quads: &mut [Quad],
        vols: &mut [VolumePlacement],
    ) -> Option<Plane> {
        if !(center.x.is_finite() && center.y.is_finite() && center.z.is_finite()) {
            return snap;
        }
        let center = clamp_reach(center);
        let mut snap = snap;
        if let Some(v) = vols.iter_mut().find(|v| v.volume_id == held) {
            // Volumes do not stick to walls but rest on level surfaces.
            let size = self.volume_size(held).unwrap_or(v3(0.0, 0.0, 0.0));
            let slid = self.stuck.get(&held).and_then(|surface| {
                (distance_to(surface, underside(center, size)) <= DETACH_DISTANCE)
                    .then(|| rest_on(surface, center, size))
                    .flatten()
            });
            let center = match slid {
                Some(on) => on,
                None => {
                    self.stuck.remove(&held);
                    snap = snap_surface(&self.planes, center, size);
                    center
                }
            };
            v.center = center;
            self.placements.insert(held, center);
        } else if let Some(q) = quads.iter_mut().find(|q| q.surface_id == held) {
            let slid = self.stuck.get(&held).and_then(|wall| {
                (distance_to(wall, center) <= DETACH_DISTANCE)
                    .then(|| spot_on(wall, center))
                    .flatten()
            });
            let center = match slid {
                Some((on, flat)) => {
                    q.orientation = quat_from(flat);
                    self.turns.insert(held, q.orientation);
                    on
                }
                // Taken off its wall, it keeps the turn it had there.
                None => {
                    self.stuck.remove(&held);
                    snap = snap_wall(&self.planes, center);
                    center
                }
            };
            q.center = center;
            self.placements.insert(held, center);
        }
        snap
    }

    /// Lets go of panel or volume `held`. If a guide showed, it goes where the guide was:
    /// a panel onto its wall, a volume onto its surface.
    fn set_down(
        &mut self,
        held: u32,
        snap: Option<Plane>,
        quads: &mut [Quad],
        vols: &mut [VolumePlacement],
    ) {
        let Some(plane) = snap else { return };
        if let Some(q) = quads.iter_mut().find(|q| q.surface_id == held)
            && let Some((on, flat)) = spot_on(&plane, q.center)
        {
            q.center = on;
            q.orientation = quat_from(flat);
            self.placements.insert(held, on);
            self.turns.insert(held, q.orientation);
            self.stuck.insert(held, plane);
        } else if let Some(size) = self.volume_size(held)
            && let Some(v) = vols.iter_mut().find(|v| v.volume_id == held)
            && let Some(on) = rest_on(&plane, v.center, size)
        {
            v.center = on;
            self.placements.insert(held, on);
            self.stuck.insert(held, plane);
        }
    }

    /// How panel or volume `id` at `center` is turned: as it was last turned, or toward the
    /// origin if it never was (a test that places it by hand, say).
    fn turn_of(&self, id: u32, center: Vec3) -> Quat {
        let is_volume = self.volumes.iter().any(|v| v.id == id);
        self.turns.get(&id).copied().unwrap_or_else(|| {
            quat_from(if is_volume {
                level_facing_origin(center)
            } else {
                facing_origin(center)
            })
        })
    }

    fn frame(&mut self, mut surfaces: Vec<SurfaceInfo>, events: Vec<SpatialEvent>) -> FrameResult {
        surfaces.sort_by_key(|s| s.id);
        self.volumes.sort_by_key(|v| v.id);
        let mut quads = self.place(&surfaces);
        let mut vols = self.place_volumes();
        let alive = |quads: &[Quad], vols: &[VolumePlacement], id: u32| {
            find(quads, &surfaces, id).is_some() || vols.iter().any(|v| v.volume_id == id)
        };

        // A surface or volume that went away releases its captures, drags and focus.
        for p in self.pointers.values_mut() {
            if let Some(id) = p.grip.id()
                && !alive(&quads, &vols, id)
            {
                p.grip = Grip::Free;
            }
        }
        if self.focus.is_some_and(|f| !alive(&quads, &vols, f)) {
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
        let mut volume_deliveries = Vec::new();
        let mut deliver_volume = |volume_id: u32,
                                  pointer_id: u32,
                                  phase: PointerPhase,
                                  ray: Ray,
                                  point: Option<Vec3>| {
            volume_deliveries.push(VolumeDelivery {
                volume_id,
                event: VolumePointerEvent {
                    pointer_id,
                    phase,
                    ray,
                    point,
                },
            });
        };

        for ev in events {
            let id = ev.pointer_id;
            if ev.phase == PointerPhase::Cancel {
                match self.pointers.remove(&id).map(|p| p.grip) {
                    Some(Grip::Captured { surface_id, x, y }) => {
                        deliver(surface_id, id, PointerPhase::Cancel, x, y)
                    }
                    Some(Grip::Holding {
                        volume_id,
                        ray,
                        point,
                        ..
                    }) => deliver_volume(volume_id, id, PointerPhase::Cancel, ray, point),
                    _ => {}
                }
                continue;
            }
            let pointer = self.pointers.entry(id).or_insert(Pointer {
                ray: None,
                hand: None,
                grip: Grip::Free,
            });
            if ev.target_ray.is_some() {
                pointer.ray = ev.target_ray;
            }
            if ev.hand.is_some() {
                pointer.hand = ev.hand;
            }
            match (ev.phase, pointer.grip) {
                (PointerPhase::Down, grip) => {
                    // A second down without an up supersedes the first press or drag.
                    match grip {
                        Grip::Captured { surface_id, x, y } => {
                            deliver(surface_id, id, PointerPhase::Cancel, x, y)
                        }
                        Grip::Holding {
                            volume_id,
                            ray,
                            point,
                            ..
                        } => deliver_volume(volume_id, id, PointerPhase::Cancel, ray, point),
                        _ => {}
                    }
                    pointer.grip = Grip::Free;
                    // A hand within reach of a panel's frame or a volume grabs it, rather
                    // than pointing past it. A second hand on a held volume holds it with both.
                    if let Some(hand) = ev.hand
                        && let Some(held) = self.grab_target(&quads, &vols, hand)
                    {
                        if !self.start_pinch(&vols, id, None, held, hand) {
                            let center = find(&quads, &surfaces, held)
                                .map(|(q, _)| q.center)
                                .or_else(|| {
                                    vols.iter().find(|v| v.volume_id == held).map(|v| v.center)
                                })
                                .expect("grab targets are live panels and volumes");
                            self.pointers.get_mut(&id).expect("inserted above").grip =
                                Grip::Grabbing {
                                    id: held,
                                    offset: sub(center, hand),
                                    snap: None,
                                };
                        }
                        self.focus = Some(held);
                        continue;
                    }
                    let Some(ray) = &ev.target_ray else { continue };
                    // `self.target` borrows all of `self`, so look before touching the pointer.
                    let target = self.target(&quads, &surfaces, &vols, ray);
                    let resize = match &target {
                        Some(AnyTarget::Panel(Target::Corner {
                            id: held,
                            point,
                            corner,
                            ..
                        })) => self.start_resize(&quads, &vols, *held, *point, *corner),
                        _ => None,
                    };
                    // A press on the plate of a volume another pointer already drags or
                    // resizes takes hold of it with both.
                    if let Some(AnyTarget::Panel(
                        Target::Handle {
                            id: held, point, ..
                        }
                        | Target::Corner {
                            id: held, point, ..
                        },
                    )) = &target
                        && self.start_pinch(
                            &vols,
                            id,
                            Some(len(sub(*point, ray.origin))),
                            *held,
                            *point,
                        )
                    {
                        self.focus = Some(*held);
                        continue;
                    }
                    let pointer = self.pointers.get_mut(&id).expect("inserted above");
                    match target {
                        Some(AnyTarget::Panel(Target::Content(h))) => {
                            pointer.grip = Grip::Captured {
                                surface_id: h.surface_id,
                                x: h.x,
                                y: h.y,
                            };
                            self.focus = Some(h.surface_id);
                            deliver(h.surface_id, id, PointerPhase::Down, h.x, h.y);
                        }
                        Some(AnyTarget::Volume(h)) => {
                            pointer.grip = Grip::Holding {
                                volume_id: h.volume_id,
                                ray: h.local_ray,
                                point: Some(h.local_point),
                                range: len(sub(h.point, ray.origin)),
                            };
                            self.focus = Some(h.volume_id);
                            deliver_volume(
                                h.volume_id,
                                id,
                                PointerPhase::Down,
                                h.local_ray,
                                Some(h.local_point),
                            );
                        }
                        // The handle belongs to the compositor: the app is told nothing.
                        Some(AnyTarget::Panel(Target::Handle {
                            id: held, point, ..
                        })) => {
                            let center = find(&quads, &surfaces, held)
                                .map(|(q, _)| q.center)
                                .or_else(|| {
                                    vols.iter().find(|v| v.volume_id == held).map(|v| v.center)
                                })
                                .expect("handles belong to live panels and volumes");
                            pointer.grip = Grip::Dragging {
                                id: held,
                                offset: sub(point, center),
                                grab: *ray,
                                range: len(sub(point, ray.origin)),
                                last: *ray,
                                snap: None,
                            };
                            self.focus = Some(held);
                        }
                        // So does a corner, which resizes instead.
                        Some(AnyTarget::Panel(Target::Corner { id: held, .. })) => {
                            // A corner pressed exactly at the pivot has no direction to
                            // resize in and is ignored.
                            if let Some(grip) = resize {
                                pointer.grip = grip;
                                self.focus = Some(held);
                            }
                        }
                        None => {}
                    }
                }
                (
                    PointerPhase::Move | PointerPhase::Up,
                    Grip::Resizing {
                        id: held,
                        pivot,
                        normal,
                        toward,
                        grabbed,
                        content,
                        from,
                        ..
                    },
                ) => {
                    if ev.phase == PointerPhase::Up {
                        pointer.grip = Grip::Free;
                    } else if let Some(ray) = &ev.target_ray
                        && let Some(hit) = plane_point(pivot, normal, ray)
                        && content > 1e-4
                    {
                        // The content's corner moves as far along `toward` as the ray did.
                        let moved = dot(sub(hit, pivot), toward) - grabbed;
                        self.resize(
                            held,
                            from * (content + moved) / content,
                            (&mut quads, &surfaces),
                            &mut vols,
                            (pivot, normal),
                        );
                    }
                }
                (
                    PointerPhase::Move | PointerPhase::Up,
                    Grip::Dragging {
                        id: held,
                        offset,
                        grab,
                        range,
                        last,
                        snap,
                    },
                ) => {
                    if ev.phase == PointerPhase::Up {
                        pointer.grip = Grip::Free;
                        self.set_down(held, snap, &mut quads, &mut vols);
                    } else if let Some(ray) = &ev.target_ray
                        && let range = pushed(range, &last, ray)
                        && let Some(point) = drag_point(&grab, range, ray)
                    {
                        // Push beyond reach is dropped rather than kept, so pulling back
                        // takes effect at once.
                        let range = (range - (len(point) - MAX_DISTANCE).max(0.0)).max(0.0);
                        let snap =
                            self.carry(held, sub(point, offset), snap, &mut quads, &mut vols);
                        let pointer = self.pointers.get_mut(&id).expect("inserted above");
                        pointer.grip = Grip::Dragging {
                            id: held,
                            offset,
                            grab,
                            range,
                            last: *ray,
                            snap,
                        };
                    }
                }
                (
                    PointerPhase::Move | PointerPhase::Up,
                    Grip::Grabbing {
                        id: held,
                        offset,
                        snap,
                    },
                ) => {
                    if ev.phase == PointerPhase::Up {
                        pointer.grip = Grip::Free;
                        self.set_down(held, snap, &mut quads, &mut vols);
                    } else if let Some(hand) = ev.hand {
                        let snap = self.carry(held, add(hand, offset), snap, &mut quads, &mut vols);
                        let pointer = self.pointers.get_mut(&id).expect("inserted above");
                        pointer.grip = Grip::Grabbing {
                            id: held,
                            offset,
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
                (
                    PointerPhase::Move | PointerPhase::Up,
                    Grip::Holding {
                        volume_id,
                        ray: last_ray,
                        point: last_point,
                        range,
                    },
                ) => {
                    // A held volume keeps getting the ray even off its collider, with no point.
                    let v = vols
                        .iter()
                        .find(|v| v.volume_id == volume_id)
                        .expect("holds on vanished volumes were released");
                    let (ray, point) = match &ev.target_ray {
                        Some(ray) => match self
                            .volume_info(volume_id)
                            .and_then(|i| collider_hit(i, v, ray))
                        {
                            Some(h) => (h.local_ray, Some(h.local_point)),
                            None => (to_local(v, ray), None),
                        },
                        None => (last_ray, last_point),
                    };
                    let pointer = self.pointers.get_mut(&id).expect("inserted above");
                    pointer.grip = if ev.phase == PointerPhase::Up {
                        Grip::Free
                    } else {
                        Grip::Holding {
                            volume_id,
                            ray,
                            point,
                            range,
                        }
                    };
                    deliver_volume(volume_id, id, ev.phase, ray, point);
                }
                // The other hand carries on alone; see `update_pinches`.
                (PointerPhase::Up, Grip::Pinching { .. }) => pointer.grip = Grip::Free,
                // Hover moves and ups with no matching down are not delivered.
                _ => {}
            }
        }
        self.update_pinches(&mut vols);

        let cursors = self
            .pointers
            .iter()
            .filter_map(|(&pointer_id, p)| {
                let ray = p.ray?;
                // Where the ray ends. A held pointer keeps following what it holds: a press
                // on content maps onto the panel's plane even outside its edges, a press on
                // a volume ends on its collider or at the distance it pressed, and a drag
                // rides at the distance it grabbed.
                // A grab ends at the hand, and so does a free ray whose hand could grab
                // something, as a sign that a press there grabs rather than points.
                let end = match p.grip {
                    _ if p.grip.handles() => p.handle_point(),
                    Grip::Captured { surface_id, .. } => find(&quads, &surfaces, surface_id)
                        .and_then(|(q, s)| intersect(q, s, &ray, false))
                        .map(|h| h.point),
                    Grip::Holding {
                        volume_id, range, ..
                    } => vols
                        .iter()
                        .find(|v| v.volume_id == volume_id)
                        .and_then(|v| collider_hit(self.volume_info(volume_id)?, v, &ray))
                        .map(|h| h.point)
                        .or(Some(at(&ray, range))),
                    Grip::Free => match p.hand {
                        Some(hand) if self.grab_target(&quads, &vols, hand).is_some() => Some(hand),
                        _ => self
                            .target(&quads, &surfaces, &vols, &ray)
                            .map(|t| t.point()),
                    },
                    // Matched by the first arm.
                    Grip::Dragging { .. }
                    | Grip::Resizing { .. }
                    | Grip::Grabbing { .. }
                    | Grip::Pinching { .. } => None,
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

        // Corners being resized, and corners a free pointer rests on, light up. Worked out
        // before the focused panel moves to the end, as `target` pairs quads with surfaces.
        let hot: Vec<(u32, Corner)> = self
            .pointers
            .values()
            .filter_map(|p| match p.grip {
                Grip::Resizing { id, corner, .. } => Some((id, corner)),
                // Not where the hand would grab instead.
                Grip::Free
                    if p.hand
                        .and_then(|h| self.grab_target(&quads, &vols, h))
                        .is_some() =>
                {
                    None
                }
                Grip::Free => match self.target(&quads, &surfaces, &vols, &p.ray?) {
                    Some(AnyTarget::Panel(Target::Corner { id, corner, .. })) => Some((id, corner)),
                    _ => None,
                },
                _ => None,
            })
            .collect();

        let mut quads = quads;
        if let Some(f) = self.focus
            && let Some(i) = quads.iter().position(|q| q.surface_id == f)
        {
            let focused = quads.remove(i);
            quads.push(focused);
        }

        // What is held, and what a free hand is close enough to grab, lights up.
        let dragged: Vec<u32> = self
            .pointers
            .values()
            .filter_map(|p| match p.grip {
                grip if grip.handles() => grip.id(),
                Grip::Free => self.grab_target(&quads, &vols, p.hand?),
                _ => None,
            })
            .collect();
        let kind_of = |id: u32| {
            if dragged.contains(&id) {
                DecorationKind::HandleActive
            } else {
                DecorationKind::Handle
            }
        };
        let guides: Vec<Decoration> = self
            .pointers
            .values()
            .filter_map(|p| match p.grip {
                Grip::Dragging {
                    id,
                    snap: Some(wall),
                    ..
                }
                | Grip::Grabbing {
                    id,
                    snap: Some(wall),
                    ..
                } => Some((id, wall)),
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
        // A volume's guide is its plate where it would rest.
        let volume_guides: Vec<Decoration> = self
            .pointers
            .values()
            .filter_map(|p| match p.grip {
                Grip::Dragging {
                    id,
                    snap: Some(surface),
                    ..
                }
                | Grip::Grabbing {
                    id,
                    snap: Some(surface),
                    ..
                } => Some((id, surface)),
                _ => None,
            })
            .filter_map(|(id, surface)| {
                let v = vols.iter().find(|v| v.volume_id == id)?;
                let size = self.volume_size(id)?;
                let on = rest_on(&surface, v.center, size)?;
                let resting = VolumePlacement { center: on, ..*v };
                let (center, basis, width, height) = plate(&resting, size);
                Some(Decoration {
                    center,
                    orientation: quat_from(basis),
                    width,
                    height,
                    kind: DecorationKind::SnapGuide,
                })
            })
            .collect();
        let plates: Vec<Decoration> = vols
            .iter()
            .filter_map(|v| {
                let (center, basis, width, height) = plate(v, self.volume_size(v.volume_id)?);
                Some(Decoration {
                    center,
                    orientation: quat_from(basis),
                    width,
                    height,
                    kind: kind_of(v.volume_id),
                })
            })
            .collect();
        let corners: Vec<Decoration> =
            hot.iter()
                .filter_map(|&(id, corner)| {
                    let (center, basis, w, h) = match quads.iter().find(|q| q.surface_id == id) {
                        Some(q) => {
                            let (w, h) = outer_size(q);
                            (q.center, basis_of(&q.orientation), w, h)
                        }
                        None => {
                            let v = vols.iter().find(|v| v.volume_id == id)?;
                            plate(v, self.volume_size(id)?)
                        }
                    };
                    let lifted = add(center, scale(basis.normal, CORNER_LIFT));
                    Some(corner_strips(lifted, &basis, w, h, corner).map(
                        |(center, width, height)| Decoration {
                            center,
                            orientation: quat_from(basis),
                            width,
                            height,
                            kind: DecorationKind::HandleActive,
                        },
                    ))
                })
                .flatten()
                .collect();
        let decorations = quads
            .iter()
            .flat_map(|q| {
                let kind = kind_of(q.surface_id);
                frame_strips(q).map(|(center, width, height)| Decoration {
                    center,
                    orientation: q.orientation,
                    width,
                    height,
                    kind,
                })
            })
            .chain(plates)
            .chain(guides)
            .chain(volume_guides)
            .chain(corners)
            .collect();

        FrameResult {
            quads,
            deliveries,
            cursors,
            focus: self.focus,
            decorations,
            volumes: vols,
            volume_deliveries,
            // Apps are closed from the page here, not by a gesture.
            dismissals: Vec::new(),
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
        volumes: Vec<VolumeInfo>,
        events: Vec<SpatialEvent>,
        planes: Vec<Plane>,
        // This compositor places things in the room, not on a flat screen, and its
        // motion follows the hand rather than a clock.
        _context: FrameContext,
    ) -> FrameResult {
        STATE.with_borrow_mut(|s| {
            s.planes = planes;
            s.volumes = volumes;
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
            hand: None,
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
    fn pressing_any_side_of_the_frame_drags_without_telling_the_app() {
        let q = layout(&surfaces())[0].clone();
        let (x, y) = (
            q.width / 2.0 + FRAME_WIDTH / 2.0,
            q.height / 2.0 + FRAME_WIDTH / 2.0,
        );
        for (dx, dy) in [(0.0, y), (0.0, -y), (-x, 0.0), (x, 0.0)] {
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

    // ---- Resizing a panel by a corner of its frame. ----

    /// The middle of the frame's corner at signs (sx, sy), on the frame's diagonal.
    fn corner_point(q: &Quad, (sx, sy): Corner) -> (f32, f32) {
        (
            sx * (q.width / 2.0 + FRAME_WIDTH / 2.0),
            sy * (q.height / 2.0 + FRAME_WIDTH / 2.0),
        )
    }

    /// Where the middle of the frame's corner would be if the content were `k` times as large.
    fn grown(q: &Quad, k: f32, (sx, sy): Corner) -> (f32, f32) {
        (
            sx * (k * q.width / 2.0 + FRAME_WIDTH / 2.0),
            sy * (k * q.height / 2.0 + FRAME_WIDTH / 2.0),
        )
    }

    fn grip_of(st: &State, pointer: u32) -> Grip {
        st.pointers[&pointer].grip
    }

    #[test]
    fn the_corners_of_the_frame_resize_and_the_rest_of_it_drags() {
        let q = layout(&surfaces())[0];
        let (ow, oh) = outer_size(&q);
        let arm = corner_arm(ow, oh);
        let edge = q.height / 2.0 + FRAME_WIDTH / 2.0;
        // Along the top strip: inside the arm's reach of a corner is a corner, past it is not.
        let cases = [
            (ow / 2.0 - arm + 0.01, edge, true),
            (ow / 2.0 - arm - 0.01, edge, false),
            (-(ow / 2.0 - arm + 0.01), edge, true),
            (0.0, edge, false),
            // Down the side strip likewise.
            (
                q.width / 2.0 + FRAME_WIDTH / 2.0,
                -(oh / 2.0 - arm + 0.01),
                true,
            ),
            (q.width / 2.0 + FRAME_WIDTH / 2.0, 0.0, false),
        ];
        for (dx, dy, corner) in cases {
            let mut st = State::default();
            st.frame(
                surfaces(),
                vec![ev(1, PointerPhase::Down, Some(aim_at(&q, dx, dy)))],
            );
            let resizing = matches!(grip_of(&st, 1), Grip::Resizing { id: 1, .. });
            let dragging = matches!(grip_of(&st, 1), Grip::Dragging { id: 1, .. });
            assert_eq!(resizing, corner, "at ({dx}, {dy}) resizing");
            assert_eq!(dragging, !corner, "at ({dx}, {dy}) dragging");
        }
    }

    #[test]
    fn pulling_a_corner_outward_enlarges_the_panel_about_its_center_without_telling_the_app() {
        let mut st = State::default();
        let q = quad_of(&st.frame(surfaces(), vec![]), 1);
        let (x, y) = corner_point(&q, (1.0, 1.0));
        let r = st.frame(
            surfaces(),
            vec![ev(1, PointerPhase::Down, Some(aim_at(&q, x, y)))],
        );
        assert!(r.deliveries.is_empty());
        assert_eq!(r.focus, Some(1));
        // The corner of the frame taken to where it would be at twice the size.
        let (gx, gy) = grown(&q, 2.0, (1.0, 1.0));
        let to = aim_at(&q, gx, gy);
        let r = st.frame(surfaces(), vec![ev(1, PointerPhase::Move, Some(to))]);
        let big = quad_of(&r, 1);
        assert!(
            (big.width - 2.0 * q.width).abs() < 1e-3,
            "{} wide",
            big.width
        );
        assert!((big.height - 2.0 * q.height).abs() < 1e-3);
        assert!(near(big.center, q.center), "the center stays put");
        assert!(r.deliveries.is_empty());
        let r = st.frame(surfaces(), vec![ev(1, PointerPhase::Up, Some(to))]);
        assert!(matches!(grip_of(&st, 1), Grip::Free));
        assert!(
            (quad_of(&r, 1).width - big.width).abs() < 1e-6,
            "it keeps its size"
        );
        // The grabbed corner is still under the ray, so it can be taken again from there.
        let r = st.frame(surfaces(), vec![ev(1, PointerPhase::Down, Some(to))]);
        assert!(matches!(grip_of(&st, 1), Grip::Resizing { id: 1, .. }));
        assert!(r.deliveries.is_empty());
    }

    #[test]
    fn a_resized_panel_maps_presses_over_its_whole_new_area() {
        let mut st = State::default();
        let q = quad_of(&st.frame(surfaces(), vec![]), 1);
        let (x, y) = corner_point(&q, (-1.0, -1.0));
        st.frame(
            surfaces(),
            vec![ev(1, PointerPhase::Down, Some(aim_at(&q, x, y)))],
        );
        let (gx, gy) = grown(&q, 1.5, (-1.0, -1.0));
        let to = aim_at(&q, gx, gy);
        st.frame(surfaces(), vec![ev(1, PointerPhase::Move, Some(to))]);
        let r = st.frame(surfaces(), vec![ev(1, PointerPhase::Up, Some(to))]);
        let big = quad_of(&r, 1);
        // Just inside the bottom-right corner of the content is its last pixel.
        let r = st.frame(
            surfaces(),
            vec![ev(
                2,
                PointerPhase::Down,
                Some(aim_at(
                    &big,
                    big.width / 2.0 - 0.001,
                    -big.height / 2.0 + 0.001,
                )),
            )],
        );
        let d = &r.deliveries[0];
        assert_eq!(d.surface_id, 1);
        assert!(
            d.event.x > 255.0 && d.event.y > 255.0,
            "{:?}",
            (d.event.x, d.event.y)
        );
    }

    #[test]
    fn resizing_stops_at_the_smallest_and_largest_sizes() {
        let mut st = State::default();
        let q = quad_of(&st.frame(surfaces(), vec![]), 1);
        let (x, y) = corner_point(&q, (1.0, -1.0));
        st.frame(
            surfaces(),
            vec![ev(1, PointerPhase::Down, Some(aim_at(&q, x, y)))],
        );
        // Past the center to the other side: as small as allowed.
        let r = st.frame(
            surfaces(),
            vec![ev(1, PointerPhase::Move, Some(aim_at(&q, -x, -y)))],
        );
        assert!((quad_of(&r, 1).width - MIN_PANEL_SIDE).abs() < 1e-4);
        // Far out: as large as allowed.
        let r = st.frame(
            surfaces(),
            vec![ev(
                1,
                PointerPhase::Move,
                Some(aim_at(&q, 20.0 * x, 20.0 * y)),
            )],
        );
        assert!((quad_of(&r, 1).width - MAX_PANEL_SIDE).abs() < 1e-4);
        // A ray that runs along the panel's plane changes nothing.
        let along = Ray {
            origin: q.center,
            direction: basis_of(&q.orientation).right,
        };
        let r = st.frame(surfaces(), vec![ev(1, PointerPhase::Move, Some(along))]);
        assert!((quad_of(&r, 1).width - MAX_PANEL_SIDE).abs() < 1e-4);
    }

    #[test]
    fn a_tall_panel_is_limited_by_its_height() {
        let tall = vec![SurfaceInfo {
            id: 1,
            width: 128,
            height: 512,
        }];
        let mut st = State::default();
        let q = quad_of(&st.frame(tall.clone(), vec![]), 1);
        let (x, y) = corner_point(&q, (1.0, 1.0));
        st.frame(
            tall.clone(),
            vec![ev(1, PointerPhase::Down, Some(aim_at(&q, x, y)))],
        );
        let r = st.frame(
            tall,
            vec![ev(
                1,
                PointerPhase::Move,
                Some(aim_at(&q, 20.0 * x, 20.0 * y)),
            )],
        );
        let big = quad_of(&r, 1);
        assert!((big.height - MAX_PANEL_SIDE).abs() < 1e-4, "{}", big.height);
        assert!((big.width - MAX_PANEL_SIDE / 4.0).abs() < 1e-4);
    }

    #[test]
    fn a_cancel_while_resizing_keeps_the_size_reached() {
        let mut st = State::default();
        let q = quad_of(&st.frame(surfaces(), vec![]), 1);
        let (x, y) = corner_point(&q, (1.0, 1.0));
        st.frame(
            surfaces(),
            vec![ev(1, PointerPhase::Down, Some(aim_at(&q, x, y)))],
        );
        let (gx, gy) = grown(&q, 1.5, (1.0, 1.0));
        st.frame(
            surfaces(),
            vec![ev(1, PointerPhase::Move, Some(aim_at(&q, gx, gy)))],
        );
        let r = st.frame(surfaces(), vec![ev(1, PointerPhase::Cancel, None)]);
        assert!((quad_of(&r, 1).width - 1.5 * q.width).abs() < 1e-3);
        assert!(r.deliveries.is_empty());
    }

    #[test]
    fn a_resized_panel_keeps_its_size_when_dragged_and_stuck_to_a_wall() {
        let mut st = State {
            planes: vec![wall_ahead()],
            ..State::default()
        };
        let q = quad_of(&st.frame(surfaces(), vec![]), 1);
        let (x, y) = corner_point(&q, (1.0, 1.0));
        st.frame(
            surfaces(),
            vec![ev(1, PointerPhase::Down, Some(aim_at(&q, x, y)))],
        );
        let (gx, gy) = grown(&q, 1.25, (1.0, 1.0));
        let to = aim_at(&q, gx, gy);
        st.frame(surfaces(), vec![ev(1, PointerPhase::Move, Some(to))]);
        st.frame(surfaces(), vec![ev(1, PointerPhase::Up, Some(to))]);
        let (_, r) = hold_panel_one_at(&mut st, v3(0.0, 0.0, -3.0));
        let held = quad_of(&r, 1);
        assert!((held.width - 1.25 * q.width).abs() < 1e-3);
        // The snap guide is the frame of the panel at its new size.
        let widest = guides(&r).iter().map(|d| d.width).fold(0.0, f32::max);
        assert!((widest - (held.width + 2.0 * FRAME_WIDTH)).abs() < 1e-3);
    }

    #[test]
    fn a_corner_lights_up_while_a_free_pointer_rests_on_it_and_while_it_is_resized() {
        let mut st = State::default();
        let q = quad_of(&st.frame(surfaces(), vec![]), 1);
        let lit = |r: &FrameResult| {
            r.decorations
                .iter()
                .filter(|d| d.kind == DecorationKind::HandleActive)
                .count()
        };
        let (x, y) = corner_point(&q, (1.0, 1.0));
        let r = st.frame(
            surfaces(),
            vec![ev(1, PointerPhase::Move, Some(aim_at(&q, x, y)))],
        );
        assert_eq!(lit(&r), 2, "the two strips of the corner's L");
        // They sit just in front of the frame, inside its corner.
        let b = basis_of(&q.orientation);
        for d in r
            .decorations
            .iter()
            .filter(|d| d.kind == DecorationKind::HandleActive)
        {
            let rel = sub(d.center, q.center);
            assert!((dot(rel, b.normal) - CORNER_LIFT).abs() < 1e-4);
            assert!(dot(rel, b.right) > 0.0 && dot(rel, b.up) > 0.0);
        }
        // Resting on the middle of the top strip lights nothing.
        let r = st.frame(
            surfaces(),
            vec![ev(1, PointerPhase::Move, Some(aim_at(&q, 0.0, y)))],
        );
        assert_eq!(lit(&r), 0);
        // While resizing, the whole frame is active as in a drag, plus the corner.
        st.frame(
            surfaces(),
            vec![ev(1, PointerPhase::Down, Some(aim_at(&q, x, y)))],
        );
        let r = st.frame(
            surfaces(),
            vec![ev(
                1,
                PointerPhase::Move,
                Some(aim_at(&q, 3.0 * x, 3.0 * y)),
            )],
        );
        assert_eq!(lit(&r), 4 + 2);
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
    fn a_dragged_panel_keeps_its_turn_instead_of_turning_to_the_origin() {
        let d = a_drag();
        let q = quad_of(&d.after, 1);
        assert!(
            !near(q.center, d.before.center),
            "the panel should have moved"
        );
        let (b, was) = (basis_of(&q.orientation), basis_of(&d.before.orientation));
        assert!(
            near(b.normal, was.normal) && near(b.up, was.up),
            "not turned"
        );
        assert!(
            !near(b.normal, normalize(scale(q.center, -1.0)).unwrap()),
            "it no longer faces the origin from its new place"
        );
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
        let free_spot = |slot, taken: &[Vec3]| free_spot(slot, taken, PITCH, layout_axes());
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
        // The panel is pulled in by DEPTH_GAIN + 1 times the hand's movement: 2 cm here.
        let (q, _) = drag_stuck(&mut st, pulled(0.004));
        assert!(
            (q.center.z - (-3.0 + WALL_GAP)).abs() < 1e-4,
            "{:?}",
            dbg3(q.center)
        );
    }

    #[test]
    fn a_panel_pulled_just_off_its_wall_comes_free_but_offers_to_stick_again() {
        let (mut st, _) = stuck_state();
        // 10 cm off: past DETACH_DISTANCE, within SNAP_DISTANCE.
        let (q, r) = drag_stuck(&mut st, pulled(0.02));
        assert!(
            q.center.z > -2.95,
            "came off the wall: {:?}",
            dbg3(q.center)
        );
        assert!(
            near(basis_of(&q.orientation).normal, v3(0.0, 0.0, 1.0)),
            "keeps lying as it did on the wall while free"
        );
        assert_eq!(guides(&r).len(), 4, "the guide shows again");
        st.frame(surfaces(), vec![ev(1, PointerPhase::Up, None)]);
        let q = quad_of(&st.frame(surfaces(), vec![]), 1);
        assert!(
            (q.center.z - (-3.0 + WALL_GAP)).abs() < 1e-4,
            "released within reach of the wall, it goes back: {:?}",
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
            near(b.normal, v3(0.0, 0.0, 1.0)) && near(b.up, v3(0.0, 1.0, 0.0)),
            "keeps the turn it had on the wall"
        );
        st.frame(surfaces(), vec![ev(1, PointerPhase::Up, None)]);
        let q = quad_of(&st.frame(surfaces(), vec![]), 1);
        assert!(q.center.z > -2.7, "and stays off it after release");
        let b = basis_of(&q.orientation);
        assert!(
            near(b.normal, v3(0.0, 0.0, 1.0)),
            "still turned as on the wall"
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

#[cfg(test)]
mod volume_tests {
    use super::*;

    const CUBE: f32 = 0.3;

    /// A cube of side `side` with a 12-triangle collider that fills its box.
    fn cube(id: u32, side: f32) -> VolumeInfo {
        let h = side / 2.0;
        let mut positions = Vec::new();
        for i in 0..8 {
            let s = |bit: u32| if i & bit == 0 { -h } else { h };
            positions.extend([s(1), s(2), s(4)]);
        }
        // Two triangles per face; vertex i has x from bit 1, y from bit 2, z from bit 4.
        let faces = [
            [0, 2, 6, 4],
            [1, 3, 7, 5],
            [0, 1, 5, 4],
            [2, 3, 7, 6],
            [0, 1, 3, 2],
            [4, 5, 7, 6],
        ];
        let indices = faces
            .iter()
            .flat_map(|[a, b, c, d]| [*a, *b, *c, *a, *c, *d])
            .collect();
        VolumeInfo {
            id,
            size: v3(side, side, side),
            collider: Collider { positions, indices },
        }
    }

    use spatial::system::types::Collider;

    fn ev(pointer_id: u32, phase: PointerPhase, ray: Option<Ray>) -> SpatialEvent {
        SpatialEvent {
            pointer_id,
            phase,
            target_ray: ray,
            hand: None,
        }
    }

    fn panels() -> Vec<SurfaceInfo> {
        vec![SurfaceInfo {
            id: 1,
            width: 256,
            height: 256,
        }]
    }

    fn with_cube() -> State {
        State {
            volumes: vec![cube(7, CUBE)],
            ..State::default()
        }
    }

    fn placed(r: &FrameResult, id: u32) -> VolumePlacement {
        *r.volumes.iter().find(|v| v.volume_id == id).unwrap()
    }

    fn from_origin_to(p: Vec3) -> Ray {
        Ray {
            origin: v3(0.0, 0.0, 0.0),
            direction: p,
        }
    }

    fn near(a: Vec3, b: Vec3) -> bool {
        len(sub(a, b)) < 1e-3
    }

    #[test]
    fn a_volume_added_later_does_not_land_on_an_existing_one() {
        let mut st = with_cube();
        let first = placed(&st.frame(panels(), vec![]), 7).center;
        st.volumes = vec![cube(7, CUBE), cube(8, CUBE)];
        let r = st.frame(panels(), vec![]);
        assert!(near(placed(&r, 7).center, first), "the old volume stays");
        let gap = len(sub(placed(&r, 8).center, first));
        assert!(gap >= (CUBE + VOLUME_GAP) * 0.9, "only {gap} m apart");
    }

    #[test]
    fn panels_and_volumes_added_later_only_make_room_for_their_own_kind() {
        let mut st = with_cube();
        let r0 = st.frame(panels(), vec![]);
        let quad =
            |r: &FrameResult, id| r.quads.iter().find(|q| q.surface_id == id).unwrap().center;
        assert!(
            near(quad(&r0, 1), layout(&panels())[0].center),
            "a cube does not push a panel"
        );
        let two = vec![
            panels()[0],
            SurfaceInfo {
                id: 2,
                ..panels()[0]
            },
        ];
        let r = st.frame(two, vec![]);
        assert!(len(sub(quad(&r, 2), quad(&r, 1))) >= PITCH * 0.9);
        assert!(
            near(placed(&r, 7).center, placed(&r0, 7).center),
            "the cube stays"
        );
    }

    #[test]
    fn a_ray_meets_a_triangle_from_either_side_and_misses_beside_it() {
        let (a, b, c) = (v3(-1.0, -1.0, 0.0), v3(1.0, -1.0, 0.0), v3(0.0, 1.0, 0.0));
        let front = Ray {
            origin: v3(0.0, 0.0, 2.0),
            direction: v3(0.0, 0.0, -1.0),
        };
        let back = Ray {
            origin: v3(0.0, 0.0, -2.0),
            direction: v3(0.0, 0.0, 1.0),
        };
        assert_eq!(ray_triangle(&front, a, b, c), Some(2.0));
        assert_eq!(ray_triangle(&back, a, b, c), Some(2.0));
        let beside = Ray {
            origin: v3(3.0, 0.0, 2.0),
            ..front
        };
        assert_eq!(ray_triangle(&beside, a, b, c), None);
        let away = Ray {
            direction: v3(0.0, 0.0, 1.0),
            ..front
        };
        assert_eq!(ray_triangle(&away, a, b, c), None);
    }

    #[test]
    fn a_volume_is_placed_level_and_faces_the_origin() {
        let r = with_cube().frame(panels(), vec![]);
        let v = placed(&r, 7);
        let b = basis_of(&v.orientation);
        assert!(
            b.right.y.abs() < 1e-5 && b.normal.y.abs() < 1e-5,
            "the box tips"
        );
        let toward = normalize(v3(-v.center.x, 0.0, -v.center.z)).unwrap();
        assert!(near(b.normal, toward));
    }

    #[test]
    fn a_press_on_the_collider_goes_to_the_volume_in_its_own_coordinates() {
        let mut st = with_cube();
        let v = placed(&st.frame(panels(), vec![]), 7);
        let r = st.frame(
            panels(),
            vec![ev(1, PointerPhase::Down, Some(from_origin_to(v.center)))],
        );
        assert!(r.deliveries.is_empty());
        assert_eq!(r.focus, Some(7));
        let [d] = r.volume_deliveries.as_slice() else {
            panic!("expected one delivery, got {}", r.volume_deliveries.len())
        };
        assert_eq!((d.volume_id, d.event.phase), (7, PointerPhase::Down));
        // The cube turns toward the origin about the vertical only and sits below eye
        // level, so a ray through its center comes down onto its front face, above the
        // middle and not to either side.
        let p = d.event.point.expect("the press hit the collider");
        assert!((p.z - CUBE / 2.0).abs() < 1e-4, "{:?}", (p.x, p.y, p.z));
        assert!(p.x.abs() < 1e-4 && p.y > 0.0, "{:?}", (p.x, p.y, p.z));
        // The local ray runs through that point and on through the box's center.
        let dir = normalize(d.event.ray.direction).unwrap();
        assert!(near(normalize(scale(p, -1.0)).unwrap(), dir));
    }

    #[test]
    fn a_volume_without_a_collider_cannot_be_pointed_at() {
        let mut st = State {
            volumes: vec![VolumeInfo {
                collider: Collider {
                    positions: vec![],
                    indices: vec![],
                },
                ..cube(7, CUBE)
            }],
            ..State::default()
        };
        let v = placed(&st.frame(panels(), vec![]), 7);
        let r = st.frame(
            panels(),
            vec![ev(1, PointerPhase::Down, Some(from_origin_to(v.center)))],
        );
        assert!(r.volume_deliveries.is_empty());
        assert_eq!(r.focus, None);
    }

    #[test]
    fn the_nearer_of_a_volume_and_a_panel_gets_the_press() {
        // Put the panel straight behind the cube, on the same line from the origin.
        let mut st = with_cube();
        let v = placed(&st.frame(panels(), vec![]), 7);
        st.placements.insert(1, scale(v.center, 2.0));
        let ray = from_origin_to(v.center);
        let r = st.frame(panels(), vec![ev(1, PointerPhase::Down, Some(ray))]);
        assert_eq!(r.volume_deliveries.len(), 1);
        assert!(r.deliveries.is_empty());
        // Without the cube's collider the same ray reaches the panel.
        st.volumes[0].collider.indices.clear();
        st.pointers.clear();
        let r = st.frame(panels(), vec![ev(1, PointerPhase::Down, Some(ray))]);
        assert!(r.volume_deliveries.is_empty());
        assert_eq!(r.deliveries.len(), 1);
    }

    #[test]
    fn a_held_volume_keeps_getting_the_ray_off_its_collider_and_a_cancel_repeats_the_last() {
        let mut st = with_cube();
        let v = placed(&st.frame(panels(), vec![]), 7);
        st.frame(
            panels(),
            vec![ev(1, PointerPhase::Down, Some(from_origin_to(v.center)))],
        );
        let off = from_origin_to(add(v.center, v3(1.0, 0.0, 0.0)));
        let r = st.frame(panels(), vec![ev(1, PointerPhase::Move, Some(off))]);
        let [d] = r.volume_deliveries.as_slice() else {
            panic!()
        };
        assert_eq!(d.event.phase, PointerPhase::Move);
        assert!(d.event.point.is_none());
        let r = st.frame(panels(), vec![ev(1, PointerPhase::Cancel, None)]);
        let [c] = r.volume_deliveries.as_slice() else {
            panic!()
        };
        assert_eq!(c.event.phase, PointerPhase::Cancel);
        assert!(c.event.point.is_none());
        assert!(near(c.event.ray.direction, d.event.ray.direction));
    }

    #[test]
    fn dragging_the_plate_moves_the_volume_and_its_app_sees_nothing() {
        let mut st = with_cube();
        let v = placed(&st.frame(panels(), vec![]), 7);
        let (plate_center, ..) = plate(&v, v3(CUBE, CUBE, CUBE));
        // The plate is under the box; aim just in front of the box's front edge on it.
        let front = basis_of(&v.orientation).normal;
        let grab = from_origin_to(add(plate_center, scale(front, CUBE / 2.0 + 0.02)));
        let r = st.frame(panels(), vec![ev(1, PointerPhase::Down, Some(grab))]);
        assert!(
            r.volume_deliveries.is_empty(),
            "the plate is the compositor's"
        );
        assert_eq!(r.focus, Some(7));
        let to = Ray {
            direction: add(grab.direction, v3(0.3, 0.0, 0.0)),
            ..grab
        };
        let r = st.frame(panels(), vec![ev(1, PointerPhase::Move, Some(to))]);
        let moved = placed(&r, 7);
        assert!(
            moved.center.x > v.center.x + 0.1,
            "the volume did not follow"
        );
        assert!(r.volume_deliveries.is_empty());
        // It is still level and facing the origin where it ended up.
        let b = basis_of(&moved.orientation);
        assert!(b.normal.y.abs() < 1e-5);
        let r = st.frame(panels(), vec![ev(1, PointerPhase::Up, Some(to))]);
        assert!(
            near(placed(&r, 7).center, moved.center),
            "it stays where dropped"
        );
    }

    /// A ray from the origin to the middle of the rim at the front-right corner of the
    /// plate of a cube of `side`, as it would be if the cube were `k` times as large.
    fn to_plate_corner_grown(v: &VolumePlacement, side: f32, k: f32) -> Ray {
        let (center, b, ..) = plate(v, v3(side, side, side));
        let out = k * side / 2.0 + FRAME_WIDTH / 2.0;
        // The plate's up axis points away from the front, so the front corners are at -up.
        from_origin_to(add(center, add(scale(b.right, out), scale(b.up, -out))))
    }

    fn to_plate_corner(v: &VolumePlacement, side: f32) -> Ray {
        to_plate_corner_grown(v, side, 1.0)
    }

    /// `ray` turned to meet the plane of `v`'s plate at `k` times its offset from the
    /// plate's middle.
    fn further_on_plate(v: &VolumePlacement, side: f32, ray: &Ray, k: f32) -> Ray {
        let (center, b, ..) = plate(v, v3(side, side, side));
        let hit = plane_point(center, b.normal, ray).unwrap();
        from_origin_to(add(center, scale(sub(hit, center), k)))
    }

    #[test]
    fn pulling_a_plate_corner_outward_scales_the_volume_up_from_its_plate() {
        let mut st = with_cube();
        let v = placed(&st.frame(panels(), vec![]), 7);
        assert_eq!(v.scale, 1.0);
        let grab = to_plate_corner(&v, CUBE);
        let r = st.frame(panels(), vec![ev(1, PointerPhase::Down, Some(grab))]);
        assert!(matches!(st.pointers[&1].grip, Grip::Resizing { id: 7, .. }));
        assert!(
            r.volume_deliveries.is_empty(),
            "the plate is the compositor's"
        );
        assert_eq!(r.focus, Some(7));
        let to = to_plate_corner_grown(&v, CUBE, 2.0);
        let r = st.frame(panels(), vec![ev(1, PointerPhase::Move, Some(to))]);
        let big = placed(&r, 7);
        assert!((big.scale - 2.0).abs() < 1e-3, "scale {}", big.scale);
        // The plate's middle stays put, so the box grows up from where it stood.
        let (before, ..) = plate(&v, v3(CUBE, CUBE, CUBE));
        let (after, ..) = plate(&big, scale(v3(CUBE, CUBE, CUBE), big.scale));
        assert!(near(before, after), "{:?} {:?}", dbg3(before), dbg3(after));
        assert!((big.center.y - (v.center.y + CUBE / 2.0)).abs() < 1e-3);
        assert!(r.volume_deliveries.is_empty());
        st.frame(panels(), vec![ev(1, PointerPhase::Up, Some(to))]);
        let r = st.frame(panels(), vec![]);
        assert!(
            (placed(&r, 7).scale - big.scale).abs() < 1e-6,
            "it keeps its size"
        );
    }

    fn dbg3(a: Vec3) -> (f32, f32, f32) {
        (a.x, a.y, a.z)
    }

    #[test]
    fn a_scaled_volume_is_hit_where_it_is_drawn_and_its_app_sees_its_own_coordinates() {
        let mut st = with_cube();
        let v = placed(&st.frame(panels(), vec![]), 7);
        let grab = to_plate_corner(&v, CUBE);
        st.frame(panels(), vec![ev(1, PointerPhase::Down, Some(grab))]);
        let to = to_plate_corner_grown(&v, CUBE, 2.0);
        st.frame(panels(), vec![ev(1, PointerPhase::Move, Some(to))]);
        let r = st.frame(panels(), vec![ev(1, PointerPhase::Up, Some(to))]);
        let big = placed(&r, 7);
        // Aim at the front face, at a spot above where the unscaled box ended.
        let b = basis_of(&big.orientation);
        let spot = add(
            big.center,
            add(scale(b.normal, big.scale * CUBE / 2.0), scale(b.up, 0.2)),
        );
        let r = st.frame(
            panels(),
            vec![ev(2, PointerPhase::Down, Some(from_origin_to(spot)))],
        );
        let d = &r.volume_deliveries[0];
        assert_eq!(d.volume_id, 7);
        let p = d.event.point.expect("on the collider");
        // In the app's own coordinates the front face is still at CUBE / 2, and the spot is
        // 0.2 m up in the room, which is 0.2 / scale in the box.
        assert!((p.z - CUBE / 2.0).abs() < 1e-3, "{:?}", dbg3(p));
        assert!((p.y - 0.2 / big.scale).abs() < 1e-3, "{:?}", dbg3(p));
        // The delivered ray reaches the delivered point.
        let local = d.event.ray;
        let t = (p.z - local.origin.z) / local.direction.z;
        assert!(near(add(local.origin, scale(local.direction, t)), p));
    }

    #[test]
    fn a_volume_resting_on_a_table_stays_on_it_while_scaled() {
        let (mut st, _) = resting_state();
        let v = placed(&st.frame(panels(), vec![]), 7);
        let grab = to_plate_corner(&v, CUBE);
        st.frame(panels(), vec![ev(1, PointerPhase::Down, Some(grab))]);
        let to = to_plate_corner_grown(&v, CUBE, 0.5);
        let r = st.frame(panels(), vec![ev(1, PointerPhase::Move, Some(to))]);
        let small = placed(&r, 7);
        assert!((small.scale - 0.5).abs() < 1e-3, "scale {}", small.scale);
        let bottom = underside(small.center, scale(v3(CUBE, CUBE, CUBE), small.scale));
        assert!(
            (bottom.y - (TABLE_Y + WALL_GAP)).abs() < 1e-3,
            "{}",
            bottom.y
        );
        assert!(st.stuck.contains_key(&7), "still resting");
    }

    #[test]
    fn a_volume_scales_no_smaller_or_larger_than_allowed() {
        let mut st = with_cube();
        let v = placed(&st.frame(panels(), vec![]), 7);
        let grab = to_plate_corner(&v, CUBE);
        st.frame(panels(), vec![ev(1, PointerPhase::Down, Some(grab))]);
        let r = st.frame(
            panels(),
            vec![ev(
                1,
                PointerPhase::Move,
                Some(further_on_plate(&v, CUBE, &grab, 0.01)),
            )],
        );
        assert!((placed(&r, 7).scale * CUBE - MIN_VOLUME_SIDE).abs() < 1e-4);
        let r = st.frame(
            panels(),
            vec![ev(
                1,
                PointerPhase::Move,
                Some(further_on_plate(&v, CUBE, &grab, 50.0)),
            )],
        );
        assert!((placed(&r, 7).scale * CUBE - MAX_VOLUME_SIDE).abs() < 1e-4);
    }

    // ---- Holding a volume's plate with two hands. ----

    /// A hand at `hand`, pointing at `p`.
    fn hand_toward(hand: Vec3, p: Vec3) -> Ray {
        Ray {
            origin: hand,
            direction: sub(p, hand),
        }
    }

    /// `ray` with its origin moved by `by`, as when the hand moves without turning.
    fn moved(ray: &Ray, by: Vec3) -> Ray {
        Ray {
            origin: add(ray.origin, by),
            ..*ray
        }
    }

    /// Two hands, one on the middle of the plate's front edge and one on its left front
    /// corner, after both have pressed. Returns the state, the placement, the two rays and
    /// the points they hold.
    fn pinched(mut st: State) -> (State, VolumePlacement, [Ray; 2], [Vec3; 2]) {
        let v = placed(&st.frame(panels(), vec![]), 7);
        let (center, b, ..) = plate(&v, scale(v3(CUBE, CUBE, CUBE), v.scale));
        let out = v.scale * CUBE / 2.0 + FRAME_WIDTH / 2.0;
        let front = scale(b.up, -out);
        let points = [
            add(center, front),
            add(center, add(front, scale(b.right, -out))),
        ];
        let rays = [
            hand_toward(v3(0.2, -0.3, -0.4), points[0]),
            hand_toward(v3(-0.2, -0.3, -0.4), points[1]),
        ];
        st.frame(panels(), vec![ev(1, PointerPhase::Down, Some(rays[0]))]);
        assert!(matches!(st.pointers[&1].grip, Grip::Dragging { id: 7, .. }));
        let r = st.frame(panels(), vec![ev(2, PointerPhase::Down, Some(rays[1]))]);
        assert!(
            r.volume_deliveries.is_empty(),
            "the plate is the compositor's"
        );
        assert!(
            near(placed(&r, 7).center, v.center),
            "taking hold moves nothing"
        );
        (st, v, rays, points)
    }

    /// The two rays with both hands moved apart, or together, so the points they hold end
    /// up `k` times as far apart about the same middle.
    fn spread(rays: &[Ray; 2], points: &[Vec3; 2], k: f32) -> [Ray; 2] {
        let middle = scale(add(points[0], points[1]), 0.5);
        [0, 1].map(|i| moved(&rays[i], scale(sub(points[i], middle), k - 1.0)))
    }

    #[test]
    fn a_second_hand_on_the_plate_holds_the_volume_with_both() {
        let (st, ..) = pinched(with_cube());
        for id in [1, 2] {
            assert!(
                matches!(st.pointers[&id].grip, Grip::Pinching { id: 7, .. }),
                "pointer {id}"
            );
        }
    }

    #[test]
    fn moving_two_hands_apart_scales_the_volume_and_keeps_each_hand_on_its_spot() {
        let (mut st, v, rays, points) = pinched(with_cube());
        let to = spread(&rays, &points, 2.0);
        let r = st.frame(
            panels(),
            vec![
                ev(1, PointerPhase::Move, Some(to[0])),
                ev(2, PointerPhase::Move, Some(to[1])),
            ],
        );
        let big = placed(&r, 7);
        assert!((big.scale - 2.0).abs() < 1e-3, "scale {}", big.scale);
        assert!(r.volume_deliveries.is_empty());
        // Both hands are still on the plate where they took it: its middle and its corner
        // have spread with the hands.
        let middle = scale(add(points[0], points[1]), 0.5);
        let expected = add(middle, scale(sub(v.center, middle), 2.0));
        assert!(
            near(big.center, expected),
            "{:?} {:?}",
            dbg3(big.center),
            dbg3(expected)
        );
        // Moving them back together shrinks it again.
        let r = st.frame(
            panels(),
            vec![
                ev(1, PointerPhase::Move, Some(rays[0])),
                ev(2, PointerPhase::Move, Some(rays[1])),
            ],
        );
        let back = placed(&r, 7);
        assert!((back.scale - 1.0).abs() < 1e-3, "scale {}", back.scale);
        assert!(near(back.center, v.center));
    }

    #[test]
    fn moving_two_hands_together_carries_the_volume() {
        let (mut st, v, rays, _) = pinched(with_cube());
        let by = v3(0.3, 0.1, 0.0);
        let r = st.frame(
            panels(),
            vec![
                ev(1, PointerPhase::Move, Some(moved(&rays[0], by))),
                ev(2, PointerPhase::Move, Some(moved(&rays[1], by))),
            ],
        );
        let now = placed(&r, 7);
        assert!((now.scale - 1.0).abs() < 1e-4);
        assert!(near(now.center, add(v.center, by)));
        // Still level and facing the origin from its new place.
        assert!(basis_of(&now.orientation).normal.y.abs() < 1e-5);
    }

    #[test]
    fn letting_go_with_one_hand_leaves_the_other_dragging_at_the_new_size() {
        let (mut st, _, rays, points) = pinched(with_cube());
        let to = spread(&rays, &points, 1.5);
        st.frame(
            panels(),
            vec![
                ev(1, PointerPhase::Move, Some(to[0])),
                ev(2, PointerPhase::Move, Some(to[1])),
            ],
        );
        let r = st.frame(panels(), vec![ev(2, PointerPhase::Up, Some(to[1]))]);
        let at_release = placed(&r, 7);
        assert!(matches!(st.pointers[&1].grip, Grip::Dragging { id: 7, .. }));
        assert!(st.pinches.is_empty());
        // The volume does not jump when the other hand takes over, and then follows it.
        let r = st.frame(panels(), vec![ev(1, PointerPhase::Move, Some(to[0]))]);
        assert!(near(placed(&r, 7).center, at_release.center));
        let r = st.frame(
            panels(),
            vec![ev(
                1,
                PointerPhase::Move,
                Some(moved(&to[0], v3(0.2, 0.0, 0.0))),
            )],
        );
        let dragged = placed(&r, 7);
        assert!(dragged.center.x > at_release.center.x + 0.1);
        assert!((dragged.scale - 1.5).abs() < 1e-3, "keeps its size");
    }

    #[test]
    fn a_cancelled_hand_ends_the_pinch_too() {
        let (mut st, ..) = pinched(with_cube());
        st.frame(panels(), vec![ev(1, PointerPhase::Cancel, None)]);
        assert!(st.pinches.is_empty());
        assert!(matches!(st.pointers[&2].grip, Grip::Dragging { id: 7, .. }));
    }

    #[test]
    fn two_hands_scale_a_volume_no_further_than_allowed() {
        let (mut st, _, rays, points) = pinched(with_cube());
        let to = spread(&rays, &points, 100.0);
        let r = st.frame(
            panels(),
            vec![
                ev(1, PointerPhase::Move, Some(to[0])),
                ev(2, PointerPhase::Move, Some(to[1])),
            ],
        );
        assert!((placed(&r, 7).scale * CUBE - MAX_VOLUME_SIDE).abs() < 1e-4);
    }

    #[test]
    fn a_volume_resting_on_a_table_stays_on_it_while_two_hands_scale_it() {
        let (st, _) = resting_state();
        let (mut st, _, rays, points) = pinched(st);
        let to = spread(&rays, &points, 1.5);
        let r = st.frame(
            panels(),
            vec![
                ev(1, PointerPhase::Move, Some(to[0])),
                ev(2, PointerPhase::Move, Some(to[1])),
            ],
        );
        let v = placed(&r, 7);
        assert!((v.scale - 1.5).abs() < 1e-3, "scale {}", v.scale);
        let bottom = underside(v.center, scale(v3(CUBE, CUBE, CUBE), v.scale));
        assert!(
            (bottom.y - (TABLE_Y + WALL_GAP)).abs() < 1e-3,
            "{}",
            bottom.y
        );
        assert!(st.stuck.contains_key(&7));
    }

    #[test]
    fn a_second_pointer_on_a_panels_frame_drags_it_on_its_own() {
        let mut st = with_cube();
        let r = st.frame(panels(), vec![]);
        let q = *r.quads.iter().find(|q| q.surface_id == 1).unwrap();
        let top = add(
            q.center,
            scale(
                basis_of(&q.orientation).up,
                q.height / 2.0 + FRAME_WIDTH / 2.0,
            ),
        );
        st.frame(
            panels(),
            vec![ev(1, PointerPhase::Down, Some(from_origin_to(top)))],
        );
        let beside = add(top, scale(basis_of(&q.orientation).right, 0.1));
        st.frame(
            panels(),
            vec![ev(2, PointerPhase::Down, Some(from_origin_to(beside)))],
        );
        assert!(
            st.pinches.is_empty(),
            "only volumes are held with two hands"
        );
        assert!(matches!(st.pointers[&2].grip, Grip::Dragging { id: 1, .. }));
    }

    #[test]
    fn a_volume_that_goes_away_releases_its_hold_focus_and_placement() {
        let mut st = with_cube();
        let v = placed(&st.frame(panels(), vec![]), 7);
        st.frame(
            panels(),
            vec![ev(1, PointerPhase::Down, Some(from_origin_to(v.center)))],
        );
        st.volumes.clear();
        let r = st.frame(
            panels(),
            vec![ev(1, PointerPhase::Up, Some(from_origin_to(v.center)))],
        );
        assert!(r.volume_deliveries.is_empty());
        assert!(r.volumes.is_empty());
        assert_eq!(r.focus, None);
        assert!(!st.placements.contains_key(&7));
    }

    // Resting on level surfaces: near a floor or table a dragged volume shows its plate
    // where it would rest, releasing there sets it down, and it slides along the surface
    // until pulled well away. Walls and ceilings do not take volumes.

    /// A level plane at height `y` under the default cube spot, 2 m wide and 1 m deep,
    /// facing up.
    fn level(kind: PlaneKind, y: f32) -> Plane {
        let h = std::f32::consts::FRAC_1_SQRT_2;
        Plane {
            id: 3,
            kind,
            center: v3(0.0, y, -1.4),
            orientation: Quat {
                x: -h,
                y: 0.0,
                z: 0.0,
                w: h,
            },
            width: 2.0,
            height: 1.0,
        }
    }

    const TABLE_Y: f32 = -0.65;

    /// Where the cube's center ends up resting on a surface at TABLE_Y.
    const RESTING_Y: f32 = TABLE_Y + WALL_GAP + PLATE_GAP + CUBE / 2.0;

    /// Puts cube 7 at `at` with `planes`, grabs its plate from the origin and holds still
    /// for a frame. Returns the grab ray and the frame after the hold.
    fn hold_cube_at(st: &mut State, at: Vec3) -> (Ray, FrameResult) {
        st.placements.insert(7, at);
        let v = placed(&st.frame(panels(), vec![]), 7);
        let (plate_center, ..) = plate(&v, v3(CUBE, CUBE, CUBE));
        let front = basis_of(&v.orientation).normal;
        let grab = from_origin_to(add(plate_center, scale(front, CUBE / 2.0 + 0.02)));
        st.frame(panels(), vec![ev(1, PointerPhase::Down, Some(grab))]);
        let r = st.frame(panels(), vec![ev(1, PointerPhase::Move, Some(grab))]);
        (grab, r)
    }

    fn with_cube_over(plane: Plane) -> State {
        State {
            planes: vec![plane],
            ..with_cube()
        }
    }

    fn guides(r: &FrameResult) -> Vec<&Decoration> {
        r.decorations
            .iter()
            .filter(|d| matches!(d.kind, DecorationKind::SnapGuide))
            .collect()
    }

    /// The cube is put just above a table, so its underside is 6 cm over it.
    const JUST_ABOVE: Vec3 = v3(0.2, -0.55, -1.4);

    #[test]
    fn dragging_a_volume_near_a_level_surface_shows_its_plate_resting_there() {
        for kind in [PlaneKind::Floor, PlaneKind::Other] {
            let mut st = with_cube_over(level(kind, TABLE_Y));
            let (_, r) = hold_cube_at(&mut st, JUST_ABOVE);
            assert!(
                near(placed(&r, 7).center, JUST_ABOVE),
                "the volume itself still follows the drag"
            );
            let got = guides(&r);
            let [g] = got.as_slice() else {
                panic!("expected one guide for {kind:?}, got {}", got.len())
            };
            assert!(
                near(g.center, v3(JUST_ABOVE.x, TABLE_Y + WALL_GAP, JUST_ABOVE.z)),
                "{:?}",
                (g.center.x, g.center.y, g.center.z)
            );
            assert!(near(basis_of(&g.orientation).normal, v3(0.0, 1.0, 0.0)));
        }
    }

    #[test]
    fn a_volume_far_from_or_beside_a_surface_shows_no_guide() {
        let mut st = with_cube_over(level(PlaneKind::Floor, -1.6));
        let (_, r) = hold_cube_at(&mut st, JUST_ABOVE);
        assert!(guides(&r).is_empty(), "too far above the floor");
        let mut st = with_cube_over(level(PlaneKind::Other, TABLE_Y));
        let (_, r) = hold_cube_at(&mut st, v3(1.3, -0.55, -1.4));
        assert!(guides(&r).is_empty(), "past the table's edge");
    }

    #[test]
    fn walls_ceilings_and_tilted_planes_do_not_take_volumes() {
        let mut tilted = level(PlaneKind::Other, TABLE_Y);
        // Tipped 45° from level.
        let (s, c) = (std::f32::consts::PI / 8.0).sin_cos();
        tilted.orientation = Quat {
            x: -s,
            y: 0.0,
            z: 0.0,
            w: c,
        };
        let planes = [
            level(PlaneKind::Wall, TABLE_Y),
            level(PlaneKind::Ceiling, TABLE_Y),
            tilted,
        ];
        for plane in planes {
            let mut st = with_cube_over(plane);
            let (grab, r) = hold_cube_at(&mut st, JUST_ABOVE);
            assert!(guides(&r).is_empty(), "{:?}", plane.kind);
            let r = st.frame(panels(), vec![ev(1, PointerPhase::Up, Some(grab))]);
            assert!(near(placed(&r, 7).center, JUST_ABOVE));
        }
    }

    fn resting_state() -> (State, Ray) {
        let mut st = with_cube_over(level(PlaneKind::Other, TABLE_Y));
        let (grab, _) = hold_cube_at(&mut st, JUST_ABOVE);
        st.frame(panels(), vec![ev(1, PointerPhase::Up, Some(grab))]);
        (st, grab)
    }

    #[test]
    fn releasing_while_a_guide_shows_sets_the_volume_down_on_the_surface() {
        let (mut st, _) = resting_state();
        let r = st.frame(panels(), vec![]);
        let v = placed(&r, 7);
        assert!(
            near(v.center, v3(JUST_ABOVE.x, RESTING_Y, JUST_ABOVE.z)),
            "{:?}",
            (v.center.x, v.center.y, v.center.z)
        );
        let b = basis_of(&v.orientation);
        assert!(
            b.normal.y.abs() < 1e-5 && near(b.up, v3(0.0, 1.0, 0.0)),
            "still level"
        );
        assert!(guides(&r).is_empty(), "the guide goes away");
    }

    #[test]
    fn cancelling_near_a_surface_does_not_set_the_volume_down() {
        let mut st = with_cube_over(level(PlaneKind::Other, TABLE_Y));
        hold_cube_at(&mut st, JUST_ABOVE);
        st.frame(panels(), vec![ev(1, PointerPhase::Cancel, None)]);
        let r = st.frame(panels(), vec![]);
        assert!(near(placed(&r, 7).center, JUST_ABOVE));
        assert!(guides(&r).is_empty());
    }

    /// Grabs resting cube 7's plate from the origin, then moves to what `to` makes of
    /// the grab ray. Returns the volume after the move.
    fn drag_resting(st: &mut State, to: impl Fn(Ray) -> Ray) -> (VolumePlacement, FrameResult) {
        let v = placed(&st.frame(panels(), vec![]), 7);
        let (plate_center, ..) = plate(&v, v3(CUBE, CUBE, CUBE));
        let front = basis_of(&v.orientation).normal;
        let grab = from_origin_to(add(plate_center, scale(front, CUBE / 2.0 + 0.02)));
        st.frame(panels(), vec![ev(1, PointerPhase::Down, Some(grab))]);
        let r = st.frame(panels(), vec![ev(1, PointerPhase::Move, Some(to(grab)))]);
        (placed(&r, 7), r)
    }

    #[test]
    fn dragging_a_resting_volume_slides_it_along_the_surface() {
        let (mut st, _) = resting_state();
        let (v, r) = drag_resting(&mut st, |g| Ray {
            // A drag swings the volume about the hand, which lifts it as it goes sideways:
            // keep the move short enough to stay within DETACH_DISTANCE.
            direction: add(g.direction, v3(0.08, 0.0, 0.0)),
            ..g
        });
        assert!((v.center.y - RESTING_Y).abs() < 1e-4, "{:?}", v.center.y);
        assert!(
            v.center.x > JUST_ABOVE.x + 0.05,
            "it moved: {:?}",
            v.center.x
        );
        assert!(
            guides(&r).is_empty(),
            "no guide while it already rests there"
        );
    }

    #[test]
    fn lifting_a_resting_volume_well_away_takes_it_off_the_surface() {
        let (mut st, _) = resting_state();
        let (v, _) = drag_resting(&mut st, |g| Ray {
            direction: add(g.direction, v3(0.0, 0.4, 0.0)),
            ..g
        });
        assert!(v.center.y > RESTING_Y + 0.3, "came off: {:?}", v.center.y);
        st.frame(panels(), vec![ev(1, PointerPhase::Up, None)]);
        let after = placed(&st.frame(panels(), vec![]), 7);
        assert!(
            near(after.center, v.center),
            "and stays off it after release"
        );
        assert!(!st.stuck.contains_key(&7));
    }

    #[test]
    fn a_resting_volume_stays_put_when_its_surface_is_no_longer_reported() {
        let (mut st, _) = resting_state();
        st.planes.clear();
        let v = placed(&st.frame(panels(), vec![]), 7);
        assert!(near(v.center, v3(JUST_ABOVE.x, RESTING_Y, JUST_ABOVE.z)));
    }

    #[test]
    fn panels_and_volumes_each_get_a_handle() {
        let r = with_cube().frame(panels(), vec![]);
        // Four frame strips for the panel and one plate for the volume.
        assert_eq!(r.decorations.len(), 5);
    }

    // ---- Grabbing with the hand ----

    fn hand_ev(pointer_id: u32, phase: PointerPhase, ray: Option<Ray>, hand: Vec3) -> SpatialEvent {
        SpatialEvent {
            pointer_id,
            phase,
            target_ray: ray,
            hand: Some(hand),
        }
    }

    fn quad_in(r: &FrameResult, id: u32) -> Quad {
        *r.quads.iter().find(|q| q.surface_id == id).unwrap()
    }

    /// The middle of the top strip of panel `q`'s frame.
    fn top_of_frame(q: &Quad) -> Vec3 {
        let b = basis_of(&q.orientation);
        add(q.center, scale(b.up, (q.height + FRAME_WIDTH) / 2.0))
    }

    fn lit(r: &FrameResult) -> usize {
        r.decorations
            .iter()
            .filter(|d| matches!(d.kind, DecorationKind::HandleActive))
            .count()
    }

    #[test]
    fn a_hand_on_a_panels_frame_grabs_it_and_carries_it_one_to_one() {
        let mut st = with_cube();
        let q = quad_in(&st.frame(panels(), vec![]), 1);
        let hand = top_of_frame(&q);
        // The ray points at the content, but the hand is on the frame: the hand wins.
        let ray = from_origin_to(q.center);
        let r = st.frame(
            panels(),
            vec![hand_ev(1, PointerPhase::Down, Some(ray), hand)],
        );
        assert!(matches!(st.pointers[&1].grip, Grip::Grabbing { id: 1, .. }));
        assert!(r.deliveries.is_empty(), "the frame is the compositor's");
        let by = v3(0.3, 0.1, 0.2);
        let r = st.frame(
            panels(),
            vec![hand_ev(1, PointerPhase::Move, Some(ray), add(hand, by))],
        );
        let moved = quad_in(&r, 1);
        assert!(
            near(moved.center, add(q.center, by)),
            "{:?}",
            dbg3(moved.center)
        );
        assert!(
            near(
                basis_of(&moved.orientation).normal,
                basis_of(&q.orientation).normal
            ),
            "it is held as it was grabbed, not turned to the origin"
        );
        assert!(r.deliveries.is_empty());
        let r = st.frame(
            panels(),
            vec![hand_ev(1, PointerPhase::Up, Some(ray), add(hand, by))],
        );
        assert!(matches!(st.pointers[&1].grip, Grip::Free));
        assert!(
            near(quad_in(&r, 1).center, add(q.center, by)),
            "it stays where it was let go"
        );
    }

    #[test]
    fn a_hand_just_off_the_frame_grabs_and_one_further_off_points() {
        let mut st = with_cube();
        let q = quad_in(&st.frame(panels(), vec![]), 1);
        let front = basis_of(&q.orientation).normal;
        let ray = from_origin_to(top_of_frame(&q));
        let close = add(top_of_frame(&q), scale(front, GRAB_REACH * 0.8));
        st.frame(
            panels(),
            vec![hand_ev(1, PointerPhase::Down, Some(ray), close)],
        );
        assert!(matches!(st.pointers[&1].grip, Grip::Grabbing { id: 1, .. }));
        let far = add(top_of_frame(&q), scale(front, GRAB_REACH * 1.5));
        st.frame(
            panels(),
            vec![hand_ev(2, PointerPhase::Down, Some(ray), far)],
        );
        assert!(
            matches!(st.pointers[&2].grip, Grip::Dragging { id: 1, .. }),
            "out of reach, the ray drags the frame it points at, as before"
        );
    }

    #[test]
    fn a_hand_over_a_panels_content_still_presses_the_app() {
        let mut st = with_cube();
        let q = quad_in(&st.frame(panels(), vec![]), 1);
        let ray = from_origin_to(q.center);
        let r = st.frame(
            panels(),
            vec![hand_ev(1, PointerPhase::Down, Some(ray), q.center)],
        );
        assert!(matches!(
            st.pointers[&1].grip,
            Grip::Captured { surface_id: 1, .. }
        ));
        assert_eq!(r.deliveries.len(), 1);
    }

    #[test]
    fn a_hand_in_a_volume_grabs_it_and_its_app_sees_nothing() {
        let mut st = with_cube();
        let v = placed(&st.frame(panels(), vec![]), 7);
        // The ray would press the cube's collider.
        let ray = from_origin_to(v.center);
        let r = st.frame(
            panels(),
            vec![hand_ev(1, PointerPhase::Down, Some(ray), v.center)],
        );
        assert!(matches!(st.pointers[&1].grip, Grip::Grabbing { id: 7, .. }));
        assert!(r.volume_deliveries.is_empty());
        let by = v3(-0.2, 0.3, 0.1);
        let r = st.frame(
            panels(),
            vec![hand_ev(1, PointerPhase::Move, Some(ray), add(v.center, by))],
        );
        let moved = placed(&r, 7);
        assert!(
            near(moved.center, add(v.center, by)),
            "{:?}",
            dbg3(moved.center)
        );
        let (b, was) = (basis_of(&moved.orientation), basis_of(&v.orientation));
        assert!(
            near(b.normal, was.normal) && near(b.up, v3(0.0, 1.0, 0.0)),
            "held as it was grabbed, upright, not turned to the origin"
        );
        assert!(r.volume_deliveries.is_empty());
    }

    #[test]
    fn a_hand_under_a_volume_grabs_it_by_its_plate() {
        let mut st = with_cube();
        let v = placed(&st.frame(panels(), vec![]), 7);
        let (plate_center, ..) = plate(&v, v3(CUBE, CUBE, CUBE));
        let hand = sub(plate_center, v3(0.0, GRAB_REACH * 0.8, 0.0));
        st.frame(panels(), vec![hand_ev(1, PointerPhase::Down, None, hand)]);
        assert!(matches!(st.pointers[&1].grip, Grip::Grabbing { id: 7, .. }));
    }

    #[test]
    fn a_free_hand_within_reach_lights_up_what_it_would_grab_and_the_cursor_ends_at_it() {
        let mut st = with_cube();
        let q = quad_in(&st.frame(panels(), vec![]), 1);
        let hand = top_of_frame(&q);
        let ray = from_origin_to(q.center);
        let r = st.frame(
            panels(),
            vec![hand_ev(1, PointerPhase::Move, Some(ray), hand)],
        );
        assert_eq!(lit(&r), 4, "the panel's four frame strips");
        let c = r.cursors.iter().find(|c| c.pointer_id == 1).unwrap();
        assert!(c.hit && near(c.end, hand));
        let away = add(hand, v3(0.0, 0.5, 0.0));
        let r = st.frame(
            panels(),
            vec![hand_ev(1, PointerPhase::Move, Some(ray), away)],
        );
        assert_eq!(lit(&r), 0);
        let c = r.cursors.iter().find(|c| c.pointer_id == 1).unwrap();
        assert!(
            near(c.end, q.center),
            "out of reach the cursor follows the ray again"
        );
    }

    #[test]
    fn two_hands_in_a_volume_scale_it_and_one_letting_go_leaves_the_other_carrying() {
        let mut st = with_cube();
        let v = placed(&st.frame(panels(), vec![]), 7);
        let right = basis_of(&v.orientation).right;
        let a = sub(v.center, scale(right, 0.1));
        let b = add(v.center, scale(right, 0.1));
        st.frame(panels(), vec![hand_ev(1, PointerPhase::Down, None, a)]);
        st.frame(panels(), vec![hand_ev(2, PointerPhase::Down, None, b)]);
        for id in [1, 2] {
            assert!(
                matches!(st.pointers[&id].grip, Grip::Pinching { id: 7, range: None }),
                "hand {id}"
            );
        }
        // Spread from 0.2 m apart to 0.4 m about the same middle.
        let (a2, b2) = (sub(a, scale(right, 0.1)), add(b, scale(right, 0.1)));
        let r = st.frame(
            panels(),
            vec![
                hand_ev(1, PointerPhase::Move, None, a2),
                hand_ev(2, PointerPhase::Move, None, b2),
            ],
        );
        let big = placed(&r, 7);
        assert!((big.scale - 2.0).abs() < 1e-3, "scale {}", big.scale);
        assert!(near(big.center, v.center), "{:?}", dbg3(big.center));
        st.frame(panels(), vec![hand_ev(2, PointerPhase::Up, None, b2)]);
        assert!(matches!(st.pointers[&1].grip, Grip::Grabbing { id: 7, .. }));
        let by = v3(0.0, 0.2, 0.0);
        let r = st.frame(
            panels(),
            vec![hand_ev(1, PointerPhase::Move, None, add(a2, by))],
        );
        let carried = placed(&r, 7);
        assert!(
            near(carried.center, add(big.center, by)),
            "{:?}",
            dbg3(carried.center)
        );
        assert!(
            (carried.scale - 2.0).abs() < 1e-3,
            "the size reached is kept"
        );
    }

    #[test]
    fn a_hand_joins_a_ray_dragging_a_volume_and_both_hold_it() {
        let mut st = with_cube();
        let (_, r) = hold_cube_at(&mut st, v3(0.0, -0.55, -1.4));
        let v = placed(&r, 7);
        st.frame(
            panels(),
            vec![hand_ev(2, PointerPhase::Down, None, v.center)],
        );
        assert!(matches!(
            st.pointers[&1].grip,
            Grip::Pinching {
                id: 7,
                range: Some(_)
            }
        ));
        assert!(matches!(
            st.pointers[&2].grip,
            Grip::Pinching { id: 7, range: None }
        ));
    }

    #[test]
    fn a_grabbed_volume_let_go_just_above_a_table_rests_on_it() {
        let mut st = with_cube_over(level(PlaneKind::Other, TABLE_Y));
        let v = placed(&st.frame(panels(), vec![]), 7);
        st.frame(
            panels(),
            vec![hand_ev(1, PointerPhase::Down, None, v.center)],
        );
        let hand = add(v.center, sub(JUST_ABOVE, v.center));
        let r = st.frame(panels(), vec![hand_ev(1, PointerPhase::Move, None, hand)]);
        assert_eq!(guides(&r).len(), 1, "the guide shows as for a drag");
        let r = st.frame(panels(), vec![hand_ev(1, PointerPhase::Up, None, hand)]);
        let rest = placed(&r, 7);
        assert!(
            near(rest.center, v3(JUST_ABOVE.x, RESTING_Y, JUST_ABOVE.z)),
            "{:?}",
            dbg3(rest.center)
        );
        assert!(st.stuck.contains_key(&7));
    }

    #[test]
    fn a_cancel_while_grabbing_keeps_the_panel_where_it_was_carried() {
        let mut st = with_cube();
        let q = quad_in(&st.frame(panels(), vec![]), 1);
        let hand = top_of_frame(&q);
        st.frame(panels(), vec![hand_ev(1, PointerPhase::Down, None, hand)]);
        let by = v3(0.1, 0.0, 0.0);
        st.frame(
            panels(),
            vec![hand_ev(1, PointerPhase::Move, None, add(hand, by))],
        );
        let r = st.frame(panels(), vec![ev(1, PointerPhase::Cancel, None)]);
        assert!(!st.pointers.contains_key(&1));
        assert!(near(quad_in(&r, 1).center, add(q.center, by)));
    }
}
