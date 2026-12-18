//! A clock that is only its digits: glowing dots in the air, with nothing behind them.
//! It is a volume, so its look follows what holds it up. Floating or hung on a wall, the
//! text stands upright; on a wall it sits at the back of the box, against the wall. Set
//! down on a floor or a table, it leans back like a desk clock and casts its shadow.

use std::cell::{Cell, RefCell};

use exports::spatial::system::application::Guest as Application;
use exports::spatial::system::ticker::Guest as Ticker;
use exports::spatial::system::volume_application::Guest as VolumeApplication;
use gfx::text_dots;
use spatial::system::clock;
use spatial::system::types::{PointerEvent, Vec3, VolumePointerEvent, VolumeSupport};
use spatial::system::volumes::{Mesh, Volume};

wit_bindgen::generate!({ world: "timed-volume-app", path: "../../../wit" });

/// Half the box along x, y and z, in metres. It holds the text whichever way it stands,
/// and the shadow it casts when resting.
const HALF: [f32; 3] = [0.2, 0.07, 0.08];

/// Spacing of the font's dots in the time and in the date. A dot is a little smaller than
/// its spacing, so the text reads as a grid of lights.
const TIME_PITCH: f32 = 0.009;
const DATE_PITCH: f32 = 0.0045;
const DOT: f32 = 0.8;
/// Space between the time and the date.
const LINE_GAP: f32 = 0.012;
/// The 3x5 font is five dots tall.
const ROWS: f32 = 5.0;

const TIME_COLOR: [u8; 4] = [90, 235, 255, 255];
const DATE_COLOR: [u8; 4] = [130, 170, 255, 255];
/// The glow around every dot, and the line between time and date: see-through.
const GLOW_ALPHA: u8 = 48;
const GLOW: f32 = 1.7;
const RULE_ALPHA: u8 = 150;
const SHADOW: [u8; 4] = [0, 0, 0, 110];
const SOFT_SHADOW: [u8; 4] = [0, 0, 0, 28];

/// How far the text leans back when it stands on a surface, and how high above the
/// underside of the box its foot is.
const LEAN: f32 = 22.0 * std::f32::consts::PI / 180.0;
const FOOT_LIFT: f32 = 0.008;
/// Where the foot stands, toward the front of the box, so the lean and the shadow fit.
const FOOT_Z: f32 = 0.035;
/// The light the shadow is cast from, in the box's own coordinates: from above, a little
/// to the right and in front. Each unit of height moves the shadow this far along -x and -z.
const LIGHT_X: f32 = 0.25;
const LIGHT_Z: f32 = 0.55;
/// The shadow lies this far above the underside of the box.
const SHADOW_LIFT: f32 = 0.0015;
/// On a wall the text sits this far in front of the back of the box.
const WALL_INSET: f32 = 0.01;

/// A calendar date and time of day, in whatever zone the seconds were counted in.
#[derive(Debug, PartialEq, Eq)]
pub struct Civil {
    pub year: i64,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

impl Civil {
    /// Splits seconds since 1970-01-01T00:00:00 into a proleptic Gregorian date and time.
    pub fn from_seconds(seconds: i64) -> Self {
        let days = seconds.div_euclid(86_400);
        let secs = seconds.rem_euclid(86_400) as u32;
        let (year, month, day) = date_from_days(days);
        Civil {
            year,
            month,
            day,
            hour: secs / 3600,
            minute: secs / 60 % 60,
            second: secs % 60,
        }
    }

    pub fn time_text(&self) -> String {
        format!("{:02}:{:02}:{:02}", self.hour, self.minute, self.second)
    }

    pub fn date_text(&self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

/// Days since 1970-01-01 to (year, month, day). Howard Hinnant's `civil_from_days`.
fn date_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

/// Local date and time now, as the host reports them.
fn local_now() -> Civil {
    let now = clock::now();
    let offset = clock::utc_offset(now);
    Civil::from_seconds(now.seconds.saturating_add(i64::from(offset)))
}

/// Where the text stands in the box: its foot, its up direction and its front.
#[derive(Clone, Copy)]
struct Stance {
    foot: [f32; 3],
    up: [f32; 3],
    normal: [f32; 3],
}

/// Height of the text block: the time, the gap and the date.
fn block_height() -> f32 {
    ROWS * TIME_PITCH + LINE_GAP + ROWS * DATE_PITCH
}

fn stance(support: VolumeSupport) -> Stance {
    let upright = |z: f32| Stance {
        foot: [0.0, -block_height() / 2.0, z],
        up: [0.0, 1.0, 0.0],
        normal: [0.0, 0.0, 1.0],
    };
    match support {
        VolumeSupport::Floating => upright(0.0),
        VolumeSupport::Mounted => upright(-HALF[2] + WALL_INSET),
        VolumeSupport::Resting => Stance {
            foot: [0.0, -HALF[1] + FOOT_LIFT, FOOT_Z],
            up: [0.0, LEAN.cos(), -LEAN.sin()],
            normal: [0.0, LEAN.sin(), LEAN.cos()],
        },
    }
}

impl Stance {
    /// The point `u` to the right, `v` up and `w` out of the front of the text's foot.
    fn at(&self, u: f32, v: f32, w: f32) -> [f32; 3] {
        let f = self.foot;
        [
            f[0] + u,
            f[1] + self.up[1] * v + self.normal[1] * w,
            f[2] + self.up[2] * v + self.normal[2] * w,
        ]
    }
}

/// Keeps a point inside the box, which the host requires of every vertex.
fn inside(p: [f32; 3]) -> [f32; 3] {
    [0, 1, 2].map(|i| p[i].clamp(-HALF[i], HALF[i]))
}

/// Where `p` falls on the shadow's plane, along the light.
fn cast(p: [f32; 3]) -> [f32; 3] {
    let floor = -HALF[1] + SHADOW_LIFT;
    let h = (p[1] - floor).max(0.0);
    [p[0] - LIGHT_X * h, floor, p[2] - LIGHT_Z * h]
}

/// A mesh built up from flat quads. Every vertex is unlit, so the text glows evenly
/// whichever way the clock is turned.
#[derive(Default)]
struct Builder {
    positions: Vec<f32>,
    colors: Vec<u8>,
    indices: Vec<u32>,
}

impl Builder {
    fn quad(&mut self, corners: [[f32; 3]; 4], color: [u8; 4]) {
        let base = (self.positions.len() / 3) as u32;
        for c in corners {
            self.positions.extend(inside(c));
            self.colors.extend(color);
        }
        self.indices
            .extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    }

    fn finish(self) -> Mesh {
        Mesh {
            normals: vec![0.0; self.positions.len()],
            positions: self.positions,
            colors: self.colors,
            indices: self.indices,
        }
    }
}

/// One line of text: its dots, their spacing, how high above the foot its bottom is,
/// and its color.
struct Line {
    text: String,
    pitch: f32,
    bottom: f32,
    color: [u8; 4],
}

impl Line {
    /// The centers of its dots, as (right, up) from the middle of the foot.
    fn dots(&self) -> impl Iterator<Item = (f32, f32)> + '_ {
        let cols = (self.text.chars().count() * 4).saturating_sub(1) as f32;
        let left = -cols * self.pitch / 2.0;
        text_dots(&self.text).map(move |(col, row)| {
            (
                left + (col as f32 + 0.5) * self.pitch,
                self.bottom + (ROWS - row as f32 - 0.5) * self.pitch,
            )
        })
    }
}

/// A square of side `side` centered at (`u`, `v`) on the text's plane, lifted `w` off it.
fn square(s: &Stance, u: f32, v: f32, w: f32, side: f32) -> [[f32; 3]; 4] {
    let h = side / 2.0;
    [
        s.at(u - h, v - h, w),
        s.at(u + h, v - h, w),
        s.at(u + h, v + h, w),
        s.at(u - h, v + h, w),
    ]
}

/// The clock showing `now`, held up by `support`. Opaque dots first, then everything
/// see-through: their glow, the rule between the lines, and when resting, the shadow.
fn mesh(now: &Civil, support: VolumeSupport) -> Mesh {
    let s = stance(support);
    let lines = [
        Line {
            text: now.time_text(),
            pitch: TIME_PITCH,
            bottom: ROWS * DATE_PITCH + LINE_GAP,
            color: TIME_COLOR,
        },
        Line {
            text: now.date_text(),
            pitch: DATE_PITCH,
            bottom: 0.0,
            color: DATE_COLOR,
        },
    ];
    let mut b = Builder::default();
    for line in &lines {
        for (u, v) in line.dots() {
            b.quad(square(&s, u, v, 0.0, line.pitch * DOT), line.color);
        }
    }
    for line in &lines {
        let [r, g, bl, _] = line.color;
        for (u, v) in line.dots() {
            b.quad(
                square(&s, u, v, -0.001, line.pitch * GLOW),
                [r, g, bl, GLOW_ALPHA],
            );
        }
    }
    let rule = ROWS * DATE_PITCH + LINE_GAP / 2.0;
    let half_width = 15.5 * TIME_PITCH;
    let [r, g, bl, _] = TIME_COLOR;
    b.quad(
        [
            s.at(-half_width, rule - 0.0005, 0.0),
            s.at(half_width, rule - 0.0005, 0.0),
            s.at(half_width, rule + 0.0005, 0.0),
            s.at(-half_width, rule + 0.0005, 0.0),
        ],
        [r, g, bl, RULE_ALPHA],
    );
    if support == VolumeSupport::Resting {
        for line in &lines {
            for (u, v) in line.dots() {
                b.quad(
                    square(&s, u, v, 0.0, line.pitch * GLOW * 1.2).map(cast),
                    SOFT_SHADOW,
                );
                b.quad(square(&s, u, v, 0.0, line.pitch).map(cast), SHADOW);
            }
        }
    }
    b.finish()
}

struct Clock {
    volume: Volume,
}

thread_local! {
    static APP: RefCell<Option<Clock>> = const { RefCell::new(None) };
    static SUPPORT: Cell<VolumeSupport> = const { Cell::new(VolumeSupport::Floating) };
}

impl Clock {
    fn draw(&self) {
        self.volume.update(&mesh(&local_now(), SUPPORT.get()));
    }
}

fn redraw() {
    APP.with_borrow(|a| {
        if let Some(app) = a {
            app.draw();
        }
    });
}

struct Component;

impl Application for Component {
    fn init() {
        // No collider: the clock has no controls, and a pointer passes between its digits
        // to whatever is behind. Its plate still carries it.
        let volume = Volume::new(Vec3 {
            x: HALF[0] * 2.0,
            y: HALF[1] * 2.0,
            z: HALF[2] * 2.0,
        });
        let app = Clock { volume };
        app.draw();
        APP.with_borrow_mut(|a| *a = Some(app));
    }

    /// The clock has no panels.
    fn on_pointer(_: PointerEvent) {}
}

impl VolumeApplication for Component {
    /// It has no collider, so it is never pointed at.
    fn on_volume_pointer(_: VolumePointerEvent) {}

    fn on_volume_support(support: VolumeSupport) {
        SUPPORT.set(support);
        redraw();
    }
}

impl Ticker for Component {
    fn tick() {
        redraw();
    }
}

export!(Component);

#[cfg(test)]
mod tests {
    use super::*;

    fn civil(year: i64, month: u32, day: u32, hour: u32, minute: u32, second: u32) -> Civil {
        Civil {
            year,
            month,
            day,
            hour,
            minute,
            second,
        }
    }

    #[test]
    fn epoch() {
        assert_eq!(Civil::from_seconds(0), civil(1970, 1, 1, 0, 0, 0));
    }

    #[test]
    fn leap_day() {
        assert_eq!(
            Civil::from_seconds(951_868_799),
            civil(2000, 2, 29, 23, 59, 59)
        );
        assert_eq!(Civil::from_seconds(951_868_800), civil(2000, 3, 1, 0, 0, 0));
    }

    #[test]
    fn before_the_epoch() {
        assert_eq!(Civil::from_seconds(-1), civil(1969, 12, 31, 23, 59, 59));
    }

    #[test]
    fn offset_moves_the_date() {
        // 2026-12-07T00:00:00Z is still the 6th in New York (UTC-5).
        let t = 1_796_601_600;
        assert_eq!(Civil::from_seconds(t - 5 * 3600).date_text(), "2026-12-06");
        assert_eq!(Civil::from_seconds(t + 9 * 3600).time_text(), "09:00:00");
    }

    #[test]
    fn text_is_zero_padded() {
        let c = Civil::from_seconds(951_868_799);
        assert_eq!(c.time_text(), "23:59:59");
        assert_eq!(c.date_text(), "2000-02-29");
        assert_eq!(civil(2026, 1, 2, 3, 4, 5).time_text(), "03:04:05");
    }

    fn noon() -> Civil {
        civil(2026, 12, 14, 12, 34, 56)
    }

    fn vertices(m: &Mesh) -> Vec<[f32; 3]> {
        m.positions.chunks(3).map(|p| [p[0], p[1], p[2]]).collect()
    }

    #[test]
    fn every_mesh_stays_inside_the_box_and_is_unlit() {
        for support in [
            VolumeSupport::Floating,
            VolumeSupport::Resting,
            VolumeSupport::Mounted,
        ] {
            let m = mesh(&noon(), support);
            let n = m.positions.len() / 3;
            assert!(
                m.positions
                    .chunks(3)
                    .all(|p| (0..3).all(|i| p[i].abs() <= HALF[i]))
            );
            assert_eq!(m.colors.len(), n * 4);
            assert!(m.normals.iter().all(|&x| x == 0.0), "unlit");
            assert!(m.indices.iter().all(|&i| (i as usize) < n));
        }
    }

    /// Nothing is clamped: the text, and its shadow when it casts one, fit the box as
    /// they are.
    #[test]
    fn nothing_needs_pulling_into_the_box() {
        for support in [
            VolumeSupport::Floating,
            VolumeSupport::Resting,
            VolumeSupport::Mounted,
        ] {
            let s = stance(support);
            let top = block_height();
            for (u, v) in [(-0.16, 0.0), (0.16, top), (-0.16, top), (0.16, 0.0)] {
                let p = s.at(u, v, 0.0);
                assert_eq!(inside(p), p);
                if support == VolumeSupport::Resting {
                    assert_eq!(inside(cast(p)), cast(p));
                }
            }
        }
    }

    #[test]
    fn only_a_resting_clock_casts_a_shadow() {
        let dark = |m: &Mesh| m.colors.chunks(4).filter(|c| c[..3] == [0, 0, 0]).count();
        assert!(dark(&mesh(&noon(), VolumeSupport::Resting)) > 0);
        assert_eq!(dark(&mesh(&noon(), VolumeSupport::Floating)), 0);
        assert_eq!(dark(&mesh(&noon(), VolumeSupport::Mounted)), 0);
    }

    #[test]
    fn a_resting_clock_leans_back_and_the_others_stand_upright() {
        // The highest and lowest vertices of the text: upright, they are straight above
        // one another.
        let tilt = |support| {
            let v = vertices(&mesh(&noon(), support));
            let top = v.iter().max_by(|a, b| a[1].total_cmp(&b[1])).unwrap();
            let bottom = v.iter().min_by(|a, b| a[1].total_cmp(&b[1])).unwrap();
            (top[2] - bottom[2], top[1] - bottom[1])
        };
        let (dz, dy) = tilt(VolumeSupport::Floating);
        assert!(dz.abs() < 1e-5 && dy > 0.05);
        let (dz, _) = tilt(VolumeSupport::Mounted);
        assert!(dz.abs() < 1e-5);
        // Leaning back: the top is further back (lower z) than the foot. The shadow lies
        // on the bottom of the box, so measure the text's own dots only.
        let s = stance(VolumeSupport::Resting);
        let (foot, head) = (s.at(0.0, 0.0, 0.0), s.at(0.0, block_height(), 0.0));
        assert!(head[2] < foot[2] && head[1] > foot[1]);
    }

    #[test]
    fn on_a_wall_the_text_sits_at_the_back_of_the_box() {
        let v = vertices(&mesh(&noon(), VolumeSupport::Mounted));
        assert!(v.iter().all(|p| p[2] < -HALF[2] + 2.0 * WALL_INSET));
        let v = vertices(&mesh(&noon(), VolumeSupport::Floating));
        assert!(v.iter().all(|p| p[2].abs() < 0.002));
    }

    #[test]
    fn opaque_dots_come_before_anything_see_through() {
        let m = mesh(&noon(), VolumeSupport::Resting);
        let alphas: Vec<u8> = m.colors.chunks(4).map(|c| c[3]).collect();
        let first_clear = alphas.iter().position(|&a| a < 255).unwrap();
        assert!(alphas[..first_clear].iter().all(|&a| a == 255));
        assert!(alphas[first_clear..].iter().all(|&a| a < 255));
    }
}
