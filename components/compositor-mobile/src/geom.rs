//! Geometry: vectors, the flat screen the phone is drawn on, and ray tests for volumes.
//! Everything on screen is laid out in the screen's own pixels and turned into
//! reference-space quads only when the frame is written out.

use crate::spatial::system::types::{Collider, Quat, Ray, Screen as WitScreen, Vec3};

pub const fn v3(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3 { x, y, z }
}
pub fn add(a: Vec3, b: Vec3) -> Vec3 {
    v3(a.x + b.x, a.y + b.y, a.z + b.z)
}
pub fn sub(a: Vec3, b: Vec3) -> Vec3 {
    v3(a.x - b.x, a.y - b.y, a.z - b.z)
}
pub fn scale(a: Vec3, s: f32) -> Vec3 {
    v3(a.x * s, a.y * s, a.z * s)
}
pub fn dot(a: Vec3, b: Vec3) -> f32 {
    a.x * b.x + a.y * b.y + a.z * b.z
}
pub fn cross(a: Vec3, b: Vec3) -> Vec3 {
    v3(
        a.y * b.z - a.z * b.y,
        a.z * b.x - a.x * b.z,
        a.x * b.y - a.y * b.x,
    )
}
pub fn len(a: Vec3) -> f32 {
    dot(a, a).sqrt()
}
fn finite(v: Vec3) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}

pub const IDENTITY: Quat = Quat {
    x: 0.0,
    y: 0.0,
    z: 0.0,
    w: 1.0,
};

/// `v` turned by the unit quaternion `q`.
pub fn rotate(q: &Quat, v: Vec3) -> Vec3 {
    let u = v3(q.x, q.y, q.z);
    let t = add(cross(u, v), scale(v, q.w));
    add(v, scale(cross(u, t), 2.0))
}

/// `a` after `b`: turning by the result turns by `b` first.
pub fn mul(a: &Quat, b: &Quat) -> Quat {
    Quat {
        w: a.w * b.w - a.x * b.x - a.y * b.y - a.z * b.z,
        x: a.w * b.x + a.x * b.w + a.y * b.z - a.z * b.y,
        y: a.w * b.y - a.x * b.z + a.y * b.w + a.z * b.x,
        z: a.w * b.z + a.x * b.y - a.y * b.x + a.z * b.w,
    }
}

pub fn conjugate(q: &Quat) -> Quat {
    Quat {
        x: -q.x,
        y: -q.y,
        z: -q.z,
        w: q.w,
    }
}

/// A turn of `angle` radians about the unit `axis`.
pub fn about(axis: Vec3, angle: f32) -> Quat {
    let (s, c) = (angle / 2.0).sin_cos();
    Quat {
        x: axis.x * s,
        y: axis.y * s,
        z: axis.z * s,
        w: c,
    }
}

/// A rectangle in screen pixels: `x` and `y` are its top-left corner, y grows downward.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect { x, y, w, h }
    }
    pub fn around(cx: f32, cy: f32, w: f32, h: f32) -> Rect {
        Rect::new(cx - w / 2.0, cy - h / 2.0, w, h)
    }
    pub fn cx(&self) -> f32 {
        self.x + self.w / 2.0
    }
    pub fn cy(&self) -> f32 {
        self.y + self.h / 2.0
    }
    pub fn contains(&self, (px, py): (f32, f32)) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }
    pub fn intersects(&self, o: &Rect) -> bool {
        self.x < o.x + o.w && o.x < self.x + self.w && self.y < o.y + o.h && o.y < self.y + self.h
    }
    /// The largest rectangle of the given width-to-height ratio that fits inside, centered.
    pub fn fit(&self, aspect: f32) -> Rect {
        let (w, h) = if self.w / self.h > aspect {
            (self.h * aspect, self.h)
        } else {
            (self.w, self.w / aspect)
        };
        Rect::around(self.cx(), self.cy(), w, h)
    }
    /// Grown or shrunk by `s` about its center.
    pub fn scaled(&self, s: f32) -> Rect {
        Rect::around(self.cx(), self.cy(), self.w * s, self.h * s)
    }
    pub fn moved(&self, dx: f32, dy: f32) -> Rect {
        Rect::new(self.x + dx, self.y + dy, self.w, self.h)
    }
}

/// The flat screen everything is drawn on, with a mapping between its pixels and
/// reference space.
#[derive(Clone, Copy, Debug)]
pub struct Screen {
    pub orientation: Quat,
    center: Vec3,
    right: Vec3,
    up: Vec3,
    /// Toward the viewer.
    normal: Vec3,
    /// Pixels per metre on the screen plane, across and down.
    ppm_x: f32,
    ppm_y: f32,
    pub width: f32,
    pub height: f32,
    pub eye: Vec3,
}

impl Screen {
    /// The backend's screen, or `None` if it is degenerate.
    pub fn new(s: &WitScreen) -> Option<Screen> {
        let q = &s.orientation;
        let n = (q.x * q.x + q.y * q.y + q.z * q.z + q.w * q.w).sqrt();
        let ok = finite(s.center)
            && finite(s.eye)
            && n.is_finite()
            && (n - 1.0).abs() < 0.01
            && [s.width, s.height, s.pixel_width, s.pixel_height]
                .iter()
                .all(|v| v.is_finite() && *v > 0.0);
        if !ok {
            return None;
        }
        let orientation = Quat {
            x: q.x / n,
            y: q.y / n,
            z: q.z / n,
            w: q.w / n,
        };
        let screen = Screen {
            orientation,
            center: s.center,
            right: rotate(&orientation, v3(1.0, 0.0, 0.0)),
            up: rotate(&orientation, v3(0.0, 1.0, 0.0)),
            normal: rotate(&orientation, v3(0.0, 0.0, 1.0)),
            ppm_x: s.pixel_width / s.width,
            ppm_y: s.pixel_height / s.height,
            width: s.pixel_width,
            height: s.pixel_height,
            eye: s.eye,
        };
        // The eye must be in front of the screen, or nothing on it can be seen.
        (dot(sub(s.eye, s.center), screen.normal) > 0.0).then_some(screen)
    }

    /// A phone held half a metre in front of the start position, for backends without a
    /// screen of their own, such as a headset.
    pub fn handheld() -> Screen {
        let (w_px, h_px) = (390.0, 844.0);
        let height = 0.36;
        Screen::new(&WitScreen {
            center: v3(0.0, -0.1, -0.5),
            orientation: IDENTITY,
            width: height * w_px / h_px,
            height,
            pixel_width: w_px,
            pixel_height: h_px,
            eye: v3(0.0, 0.0, 0.0),
        })
        .expect("the handheld screen is well formed")
    }

    pub fn full(&self) -> Rect {
        Rect::new(0.0, 0.0, self.width, self.height)
    }

    /// The point on the screen plane at pixel (x, y).
    pub fn point(&self, x: f32, y: f32) -> Vec3 {
        let a = (x - self.width / 2.0) / self.ppm_x;
        let b = (self.height / 2.0 - y) / self.ppm_y;
        add(self.center, add(scale(self.right, a), scale(self.up, b)))
    }

    /// The pixel a ray points at, on or off the screen, or `None` if it points away from
    /// the screen's plane.
    pub fn pixel_at(&self, ray: &Ray) -> Option<(f32, f32)> {
        let denom = dot(ray.direction, self.normal);
        if denom.abs() < 1e-6 {
            return None;
        }
        let t = dot(sub(self.center, ray.origin), self.normal) / denom;
        if !t.is_finite() || t <= 0.0 {
            return None;
        }
        let d = sub(add(ray.origin, scale(ray.direction, t)), self.center);
        Some((
            self.width / 2.0 + dot(d, self.right) * self.ppm_x,
            self.height / 2.0 - dot(d, self.up) * self.ppm_y,
        ))
    }

    /// Where something drawn over the pixel rectangle `r` goes if it is moved toward or
    /// away from the eye by the factor `k`: its center, and its size in metres. Seen from
    /// the eye it covers exactly `r` whatever `k` is, so `k` only decides what is in front.
    pub fn place(&self, r: &Rect, k: f32) -> (Vec3, f32, f32) {
        let on = self.point(r.cx(), r.cy());
        let center = add(self.eye, scale(sub(on, self.eye), k));
        (center, k * r.w / self.ppm_x, k * r.h / self.ppm_y)
    }

    /// The factor `place` needs to put a thing `extent` metres across so that it looks
    /// `px` pixels across, and how far that factor changes over `depth` metres of it.
    pub fn depth_for(&self, r: &Rect, extent: f32, px: f32, depth: f32) -> (f32, f32) {
        let ppm = (self.ppm_x + self.ppm_y) / 2.0;
        let along = len(sub(self.point(r.cx(), r.cy()), self.eye)).max(1e-3);
        (extent * ppm / px.max(1.0), depth / along)
    }
}

/// `ray` in the coordinates of a thing at `center` turned by `orientation`.
pub fn to_local(center: Vec3, orientation: &Quat, ray: &Ray) -> Ray {
    let inv = conjugate(orientation);
    Ray {
        origin: rotate(&inv, sub(ray.origin, center)),
        direction: rotate(&inv, ray.direction),
    }
}

/// Möller–Trumbore. The distance along `ray` to triangle `a b c`, from either side.
fn ray_triangle(ray: &Ray, a: Vec3, b: Vec3, c: Vec3) -> Option<f32> {
    let (e1, e2) = (sub(b, a), sub(c, a));
    let p = cross(ray.direction, e2);
    let det = dot(e1, p);
    if det.abs() < 1e-9 {
        return None;
    }
    let s = sub(ray.origin, a);
    let u = dot(s, p) / det;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = cross(s, e1);
    let v = dot(ray.direction, q) / det;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let t = dot(e2, q) / det;
    (t > 0.0).then_some(t)
}

/// Where a ray in a volume's own coordinates first meets its collider.
pub fn collider_hit(collider: &Collider, ray: &Ray) -> Option<Vec3> {
    let p = &collider.positions;
    let vertex = |i: u32| {
        let i = i as usize * 3;
        Some(v3(*p.get(i)?, *p.get(i + 1)?, *p.get(i + 2)?))
    };
    collider
        .indices
        .as_chunks::<3>()
        .0
        .iter()
        .filter_map(|t| ray_triangle(ray, vertex(t[0])?, vertex(t[1])?, vertex(t[2])?))
        .min_by(f32::total_cmp)
        .map(|t| add(ray.origin, scale(ray.direction, t)))
}
