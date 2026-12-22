//! A sky window: a deep oak frame to hang on a wall, and inside it the sky over another
//! city as it is right now. The sky's colour follows the sun's real height there, so the
//! window is dark when it is night in that city and glows orange at its sunset. Hills
//! fade into the haze, the city's lights come on at dusk, clouds hang at several depths
//! and rain falls toward the room.
//!
//! The city's name is on the top of the frame and its local time and temperature on the
//! bottom, between two brass buttons that go to the previous and the next city. A tap
//! anywhere else does nothing, so the window is not changed by accident.
//!
//! It is redrawn only when what it shows changes: once a minute for the clock, when the
//! weather arrives or a button is pressed. The mesh is large, and every new one costs the
//! host a copy and an upload, so the clouds and the rain stand still between minutes.

use std::cell::RefCell;
use std::f32::consts::PI;

use exports::spatial::system::application::Guest as Application;
use exports::spatial::system::ticker::Guest as Ticker;
use exports::spatial::system::volume_application::Guest as VolumeApplication;
use scenery::noise::fbm;
use scenery::shapes::{Fallzone, bolt, cloud, rain, shaded_box, snow, soft_shadow};
use scenery::sky::{Sky, daylight, gradient, light, sky};
use scenery::weather::Fall;
use scenery::{
    Builder, Condition, Light, Linear, Rng, V3, Weather, add, dot_text, mix, normalize, srgb,
    to_srgb,
};
use spatial::system::types::{PointerEvent, PointerPhase, Vec3, VolumePointerEvent, VolumeSupport};
use spatial::system::volumes::{Mesh, Volume};
use spatial::system::{clock, weather};

wit_bindgen::generate!({ world: "weather-volume-app", path: "../../../wit" });

const HALF: V3 = [0.19, 0.15, 0.07];
/// The opening inside the frame, and the depth of the frame's front face.
const OPEN_X: f32 = 0.158;
const OPEN_Y: f32 = 0.118;
const FRONT: f32 = 0.068;
/// The back of the window, where the sky is.
const BACK: f32 = -0.064;
/// The horizon on the sky, in metres from the middle of the window.
const HORIZON: f32 = -0.05;
/// How wide a view the window gives, side to side, in radians.
const VIEW: f32 = 2.0 * PI / 3.0;
/// The two buttons on the bottom of the frame: their distance from the middle and radius.
const BUTTON_X: f32 = 0.145;
const BUTTON_R: f32 = 0.012;
/// The middle of the top and bottom bars of the frame.
const BORDER: f32 = (HALF[1] + OPEN_Y) / 2.0;

pub struct City {
    pub name: &'static str,
    pub latitude: f32,
    pub longitude: f32,
}

pub const CITIES: [City; 10] = [
    City {
        name: "TOKYO",
        latitude: 35.68,
        longitude: 139.69,
    },
    City {
        name: "LONDON",
        latitude: 51.51,
        longitude: -0.13,
    },
    City {
        name: "NEW YORK",
        latitude: 40.71,
        longitude: -74.01,
    },
    City {
        name: "PARIS",
        latitude: 48.86,
        longitude: 2.35,
    },
    City {
        name: "SYDNEY",
        latitude: -33.87,
        longitude: 151.21,
    },
    City {
        name: "HONOLULU",
        latitude: 21.31,
        longitude: -157.86,
    },
    City {
        name: "REYKJAVIK",
        latitude: 64.15,
        longitude: -21.94,
    },
    City {
        name: "CAIRO",
        latitude: 30.04,
        longitude: 31.24,
    },
    City {
        name: "SINGAPORE",
        latitude: 1.35,
        longitude: 103.82,
    },
    City {
        name: "SAN FRANCISCO",
        latitude: 37.77,
        longitude: -122.42,
    },
];

/// Everything one drawing depends on.
#[derive(Clone, PartialEq)]
pub struct View {
    pub name: String,
    pub latitude: f32,
    pub longitude: f32,
    pub weather: Option<Weather>,
    /// Seconds since the epoch, to the minute.
    pub seconds: i64,
    pub support: VolumeSupport,
    /// The button held down, if any: -1 for previous, 1 for next.
    pub held: Option<i32>,
}

/// Which button, if any, a point on the volume is on: -1 for previous, 1 for next.
pub fn button_at(p: V3) -> Option<i32> {
    if p[2] < FRONT - 0.01 {
        return None;
    }
    [-1, 1].into_iter().find(|&d| {
        let (dx, dy) = (p[0] - d as f32 * BUTTON_X, p[1] + BORDER);
        // A little larger than drawn: a hand ray is not a fingertip.
        dx * dx + dy * dy < (BUTTON_R * 1.6).powi(2)
    })
}

/// A domed brass button on the frame with an arrow engraved in it, lit when held.
fn button(b: &mut Builder, dir: i32, held: bool) {
    let l = room_light();
    let c = [dir as f32 * BUTTON_X, -BORDER, FRONT];
    let brass = if held {
        srgb(255, 214, 120)
    } else {
        srgb(196, 152, 72)
    };
    let glow = if held { 0.35 } else { 0.0 };
    let color = |n: V3| {
        let lit = l.shade(n, brass, 1.0, 0.0);
        to_srgb(lit.map(|x| x + glow), 1.0)
    };
    // The dome: a centre and two rings, its height kept inside the box.
    let segs = 24;
    let rings = [(0.55, 0.0016), (1.0, 0.0)];
    let mid = b.vertex([c[0], c[1], c[2] + 0.0019], color([0.0, 0.0, 1.0]));
    let mut first = Vec::new();
    for (k, h) in rings {
        first.push(b.vertex_count());
        for i in 0..segs {
            let a = i as f32 / segs as f32 * 2.0 * PI;
            let (x, y) = (a.cos(), a.sin());
            let tilt = k * 0.9;
            let n = normalize([x * tilt, y * tilt, 1.0]);
            b.vertex(
                [c[0] + x * BUTTON_R * k, c[1] + y * BUTTON_R * k, c[2] + h],
                color(n),
            );
        }
    }
    for i in 0..segs {
        let j = (i + 1) % segs;
        b.triangle(mid, first[0] + i, first[0] + j);
        b.quad(first[0] + i, first[1] + i, first[1] + j, first[0] + j);
    }
    // The arrow, dark in the brass, pointing the way it goes.
    let ink = if held {
        [120, 60, 10, 255]
    } else {
        [52, 34, 16, 255]
    };
    let r = BUTTON_R;
    let z = c[2] + 0.002;
    let d = dir as f32;
    let tip = b.vertex([c[0] + d * 0.45 * r, c[1], z], ink);
    let top = b.vertex([c[0] - d * 0.3 * r, c[1] + 0.42 * r, z], ink);
    let low = b.vertex([c[0] - d * 0.3 * r, c[1] - 0.42 * r, z], ink);
    if dir > 0 {
        b.triangle(tip, top, low);
    } else {
        b.triangle(tip, low, top);
    }
}

impl View {
    /// The sun's elevation and azimuth there, in radians.
    pub fn sun(&self) -> (f32, f32) {
        scenery::sun::position(self.seconds, self.latitude, self.longitude)
    }

    /// The local time there, as hours and minutes. Without weather, from the longitude.
    pub fn local_time(&self) -> (i64, i64) {
        let offset = self
            .weather
            .map(|w| i64::from(w.utc_offset))
            .unwrap_or_else(|| (self.longitude / 15.0).round() as i64 * 3600);
        let s = (self.seconds + offset).rem_euclid(86_400);
        (s / 3600, s / 60 % 60)
    }

    pub fn bottom_text(&self) -> String {
        let (h, m) = self.local_time();
        match self.weather {
            Some(w) => format!("{h:02}:{m:02}  {}°", w.temperature.round() as i32),
            None => format!("{h:02}:{m:02}  ..."),
        }
    }
}

/// Where the sun stands on the window's sky, which faces the equator: (x, y) in metres
/// from the middle. None when it is outside the window.
pub fn sun_on_sky(elevation: f32, azimuth: f32, latitude: f32) -> Option<(f32, f32)> {
    let facing = if latitude >= 0.0 { PI } else { 0.0 };
    let mut rel = azimuth - facing;
    rel = (rel + PI).rem_euclid(2.0 * PI) - PI;
    // Facing south, east is on the left; facing north, east is on the right.
    let side = if latitude >= 0.0 { -1.0 } else { 1.0 };
    let x = -side * rel / (VIEW / 2.0) * OPEN_X;
    let y = HORIZON + elevation / (PI / 3.5) * (OPEN_Y - HORIZON);
    (x.abs() < OPEN_X * 1.1 && y > HORIZON - 0.02 && y < OPEN_Y * 1.2).then_some((x, y))
}

/// The light in the user's room, which the frame is lit by: soft and from above.
fn room_light() -> Light {
    Light {
        sun_dir: normalize([-0.35, 0.8, 0.5]),
        sun: srgb(255, 244, 228).map(|c| c * 0.9),
        sky: srgb(200, 205, 215).map(|c| c * 0.55),
        ground: srgb(110, 100, 90).map(|c| c * 0.25),
    }
}

/// The oak frame: its front face, its outer sides and the tunnel walls inside, which
/// grow darker toward the back.
fn frame(b: &mut Builder, inner: &Sky) {
    let l = room_light();
    let oak = |p: V3, _: V3| {
        let grain = fbm([p[0] * 12.0 + p[1] * 3.0, p[1] * 220.0, p[2] * 40.0], 4, 3);
        mix(srgb(122, 84, 52), srgb(168, 124, 80), grain)
    };
    let (ox, oy) = (HALF[0] - 0.001, HALF[1] - 0.001);
    // Four bars, each a box, with mitred look from the grain.
    shaded_box(
        b,
        [-ox, OPEN_Y, BACK - 0.004],
        [ox, oy, FRONT],
        0.01,
        &l,
        oak,
        false,
    );
    shaded_box(
        b,
        [-ox, -oy, BACK - 0.004],
        [ox, -OPEN_Y, FRONT],
        0.01,
        &l,
        oak,
        false,
    );
    shaded_box(
        b,
        [-ox, -OPEN_Y, BACK - 0.004],
        [-OPEN_X, OPEN_Y, FRONT],
        0.01,
        &l,
        oak,
        false,
    );
    shaded_box(
        b,
        [OPEN_X, -OPEN_Y, BACK - 0.004],
        [ox, OPEN_Y, FRONT],
        0.01,
        &l,
        oak,
        false,
    );
    // The tunnel walls are painted, and catch the sky's colour toward the back.
    let n = 10;
    let walls: [(V3, V3, V3, V3); 4] = [
        (
            [-OPEN_X, OPEN_Y - 0.0005, FRONT],
            [2.0 * OPEN_X, 0.0, 0.0],
            [0.0, 0.0, -1.0],
            [0.0, -1.0, 0.0],
        ),
        (
            [OPEN_X, -OPEN_Y + 0.0005, FRONT],
            [-2.0 * OPEN_X, 0.0, 0.0],
            [0.0, 0.0, -1.0],
            [0.0, 1.0, 0.0],
        ),
        (
            [-OPEN_X + 0.0005, -OPEN_Y, FRONT],
            [0.0, 2.0 * OPEN_Y, 0.0],
            [0.0, 0.0, -1.0],
            [1.0, 0.0, 0.0],
        ),
        (
            [OPEN_X - 0.0005, OPEN_Y, FRONT],
            [0.0, -2.0 * OPEN_Y, 0.0],
            [0.0, 0.0, -1.0],
            [-1.0, 0.0, 0.0],
        ),
    ];
    let paint = srgb(178, 168, 150);
    for (o, along, inward, nrm) in walls {
        let depth = FRONT - BACK;
        let base = b.vertex_count();
        for j in 0..=n {
            let t = j as f32 / n as f32;
            for i in 0..=n {
                let s = i as f32 / n as f32;
                let p = add(add(o, along.map(|c| c * s)), inward.map(|c| c * depth * t));
                let lit = l.shade(nrm, paint, 0.45 + 0.5 * t, 0.0);
                let tint = mix(
                    lit,
                    mul(paint, mix(inner.horizon, inner.zenith, 0.5)),
                    t * 0.7,
                );
                b.vertex(p, to_srgb(tint, 1.0));
            }
        }
        for j in 0..n {
            for i in 0..n {
                let a = base + j * (n + 1) + i;
                b.quad(a, a + 1, a + n + 2, a + n + 1);
            }
        }
    }
}

fn mul(a: Linear, c: Linear) -> Linear {
    scenery::mul(a, c)
}

/// The sky at the back of the window, with the sun's glow, the sun or moon, and stars.
fn backdrop(b: &mut Builder, s: &Sky, sun: Option<(f32, f32)>, seconds: i64) {
    let (nx, ny) = (32, 24);
    let base = b.vertex_count();
    for j in 0..=ny {
        for i in 0..=nx {
            let x = -OPEN_X + 2.0 * OPEN_X * i as f32 / nx as f32;
            let y = -OPEN_Y + 2.0 * OPEN_Y * j as f32 / ny as f32;
            let height = (y - HORIZON) / (OPEN_Y - HORIZON);
            let near = sun.map_or(0.0, |(sx, sy)| {
                let d = ((x - sx).powi(2) + (y - sy).powi(2)).sqrt();
                (-d / 0.07).exp()
            });
            b.vertex(
                [x, y, BACK],
                to_srgb(gradient(s, height.max(0.0), near), 1.0),
            );
        }
    }
    for j in 0..ny {
        for i in 0..nx {
            let a = base + j * (nx + 1) + i;
            b.quad(a, a + 1, a + nx + 2, a + nx + 1);
        }
    }
    if s.stars > 0.05 {
        let mut rng = Rng::new(77);
        for _ in 0..90 {
            let x = rng.range(-OPEN_X, OPEN_X);
            let y = rng.range(HORIZON, OPEN_Y);
            let twinkle = 0.6 + 0.4 * ((seconds as f32 * 1.3 + x * 400.0).sin() * 0.5 + 0.5);
            let bright = rng.range(0.3, 1.0) * s.stars * twinkle;
            let r = 0.0006 + 0.0006 * bright;
            let col = to_srgb(srgb(235, 238, 255).map(|c| c * bright), 1.0);
            let q = [[-r, -r], [r, -r], [r, r], [-r, r]]
                .map(|[dx, dy]| b.vertex([x + dx, y + dy, BACK + 0.0006], col));
            b.quad(q[0], q[1], q[2], q[3]);
        }
    }
    if let Some((x, y)) = sun
        && s.clear > 0.2
    {
        let day = s.disc[0] > s.disc[2] + 0.01 || s.stars < 0.3;
        let r = if day { 0.011 } else { 0.009 };
        disc(
            b,
            [x, y, BACK + 0.001],
            r,
            to_srgb(s.disc.map(|c| c * if day { 1.6 } else { 1.0 }), 1.0),
        );
        for (k, a) in [(1.8, 0.25), (3.2, 0.1)] {
            disc(
                b,
                [x, y, BACK + 0.0008],
                r * k,
                to_srgb(s.glow, a * s.clear),
            );
        }
    }
}

fn disc(b: &mut Builder, c: V3, r: f32, color: [u8; 4]) {
    let segs = 28;
    let mid = b.vertex(c, color);
    let edge = if color[3] < 255 {
        [color[0], color[1], color[2], 0]
    } else {
        color
    };
    let first = b.vertex_count();
    for i in 0..segs {
        let a = i as f32 / segs as f32 * 2.0 * PI;
        b.vertex([c[0] + a.cos() * r, c[1] + a.sin() * r, c[2]], edge);
    }
    for i in 0..segs {
        b.triangle(mid, first + i, first + (i + 1) % segs);
    }
}

/// One silhouette of land: a ridge across the window at depth `z`, faded into the haze
/// by `haze`. `lights` scatters lit windows over it at night.
#[allow(clippy::too_many_arguments)]
fn ridge(
    b: &mut Builder,
    s: &Sky,
    l: &Light,
    z: f32,
    top: f32,
    rough: f32,
    jag: f32,
    seed: u32,
    albedo: Linear,
    haze: f32,
    lights: f32,
) {
    let n = 128;
    let lit = l.shade([0.0, 0.6, 0.8], albedo, 0.2, 0.0);
    let color = mix(lit, s.horizon, haze);
    let base = b.vertex_count();
    let mut tops = Vec::new();
    for i in 0..=n {
        let x = -OPEN_X + 2.0 * OPEN_X * i as f32 / n as f32;
        // Broad hills, and on the near ones the ragged edge of trees.
        let y = top
            + rough * (fbm([x * 9.0, seed as f32, 0.0], 5, seed) - 0.5)
            + jag * (fbm([x * 180.0, seed as f32, 1.0], 2, seed + 1) - 0.5);
        tops.push((x, y));
        b.vertex([x, -OPEN_Y, z], to_srgb(color.map(|c| c * 0.8), 1.0));
        b.vertex([x, y, z], to_srgb(color, 1.0));
    }
    for i in 0..n {
        let a = base + 2 * i;
        b.quad(a, a + 2, a + 3, a + 1);
    }
    if lights > 0.02 {
        let mut rng = Rng::new(u64::from(seed) * 13);
        for _ in 0..70 {
            let i = (rng.unit() * n as f32) as usize;
            let (x, y) = tops[i];
            let wy = rng.range(-OPEN_Y + 0.004, y - 0.004);
            if wy <= -OPEN_Y + 0.003 {
                continue;
            }
            let warm = to_srgb(
                srgb(255, 196, 120).map(|c| c * lights * rng.range(0.5, 1.0)),
                1.0,
            );
            let r = 0.0008;
            let q = [[-r, -r], [r, -r], [r, r], [-r, r]]
                .map(|[dx, dy]| b.vertex([x + dx, wy + dy, z + 0.0005], warm));
            b.quad(q[0], q[1], q[2], q[3]);
        }
    }
}

/// How often, in seconds, the sky, the sun and the clouds are moved on. The clock on the
/// frame changes every minute; the scene behind it is kept for this long.
const SCENE_STEP: i64 = 300;

impl View {
    /// What the scene behind the labels depends on: the time to [`SCENE_STEP`], and no
    /// buttons.
    fn scene(&self) -> View {
        View {
            seconds: self.seconds - self.seconds.rem_euclid(SCENE_STEP),
            held: None,
            ..self.clone()
        }
    }
}

/// The whole window: the scene and, on its frame, the labels and buttons.
pub fn draw(v: &View) -> Builder {
    let mut b = scene(&v.scene());
    labels(&mut b, v);
    b
}

/// The frame, the sky, the land and the weather: everything but the labels.
fn scene(v: &View) -> Builder {
    let mut b = Builder::new(HALF);
    let fallback = Weather::sample(Condition::PartlyCloudy);
    let w = v.weather.unwrap_or(fallback);
    let (elevation, azimuth) = v.sun();
    let s = sky(elevation, &w);
    let sun = sun_on_sky(elevation, azimuth, v.latitude);
    let toward = match sun {
        Some((x, y)) => normalize([x, y - HORIZON + 0.02, BACK - 0.1]).map(|c| -c),
        None => normalize([0.4, elevation.sin().max(0.05), -0.6]),
    };
    // Light from the sky in the window shines out toward the room, from behind.
    let mut toward = toward;
    toward[2] = -toward[2].abs();
    let l = light(elevation, toward, &w);
    let night = 1.0 - daylight(elevation);

    frame(&mut b, &s);
    backdrop(&mut b, &s, sun, v.seconds);
    ridge(
        &mut b,
        &s,
        &l,
        BACK + 0.006,
        HORIZON + 0.016,
        0.05,
        0.0,
        4,
        srgb(70, 84, 96),
        0.65,
        0.0,
    );
    ridge(
        &mut b,
        &s,
        &l,
        BACK + 0.018,
        HORIZON - 0.006,
        0.032,
        0.004,
        9,
        srgb(56, 76, 58),
        0.35,
        night * 0.7,
    );
    ridge(
        &mut b,
        &s,
        &l,
        BACK + 0.034,
        HORIZON - 0.036,
        0.02,
        0.008,
        15,
        srgb(40, 56, 38),
        0.1,
        night,
    );

    let t = v.seconds as f32;
    let cloudiness = w.cloudiness();
    let count = if cloudiness < 0.08 {
        0
    } else {
        1 + (cloudiness * 4.0) as usize
    };
    for k in 0..count {
        let half = [0.055 + 0.02 * (k % 2) as f32, 0.016, 0.01];
        let room = OPEN_X - half[0] - 0.004;
        let speed = 0.0004 * (1.0 + w.wind_speed / 5.0);
        let x = ((t * speed + k as f32 * 0.37).rem_euclid(1.0) * 2.0 - 1.0) * room;
        let y = OPEN_Y - 0.04 - (k as f32 * 0.023) % 0.07;
        let z = BACK + 0.012 + 0.012 * k as f32;
        if z + half[2] < FRONT - 0.02 {
            cloud(&mut b, [x, y, z], half, 300 + k as u64, &l, w.gloom());
        }
    }
    if w.condition == Condition::Thunderstorm {
        bolt(
            &mut b,
            [0.04, OPEN_Y - 0.03, BACK + 0.02],
            [0.02, HORIZON, BACK + 0.02],
            v.seconds as u64,
        );
    }
    let zone = Fallzone {
        min: [-OPEN_X + 0.003, -OPEN_Y + 0.003, BACK + 0.02],
        max: [OPEN_X - 0.003, OPEN_Y - 0.01, FRONT - 0.004],
    };
    let drift = [(w.wind_speed / 30.0).min(0.3), 0.0, 0.05];
    match w.fall() {
        Fall::Rain if v.weather.is_some() => {
            let tint = mix(srgb(200, 214, 232), s.horizon, 0.4);
            rain(
                &mut b,
                zone,
                (60.0 + 220.0 * w.intensity()) as usize,
                0.028,
                drift,
                tint,
                v.seconds as u64,
            );
        }
        Fall::Snow if v.weather.is_some() => {
            snow(
                &mut b,
                zone,
                (80.0 + 160.0 * w.intensity()) as usize,
                0.0014,
                &l,
                v.seconds as u64,
            );
        }
        _ => {}
    }
    if w.condition == Condition::Fog {
        for k in 0..4 {
            let z = BACK + 0.01 + k as f32 * 0.02;
            let a = 0.25;
            let fog = to_srgb(mix(s.horizon, srgb(210, 212, 214), 0.4), a);
            let q = [
                [-OPEN_X, -OPEN_Y],
                [OPEN_X, -OPEN_Y],
                [OPEN_X, OPEN_Y * 0.4],
                [-OPEN_X, OPEN_Y * 0.4],
            ]
            .map(|[x, y]| b.vertex([x, y, z], fog));
            b.quad(q[0], q[1], q[2], q[3]);
        }
    }
    if v.support == VolumeSupport::Resting {
        soft_shadow(
            &mut b,
            [0.0, -HALF[1] + 0.0005, 0.0],
            HALF[0] * 1.05,
            HALF[2] * 1.1,
            0.4,
        );
    }
    b
}

/// The city's name, its time and temperature, and the two buttons, on the frame.
fn labels(b: &mut Builder, v: &View) {
    let ink = [255, 226, 170, 255];
    let border = BORDER;
    for dir in [-1, 1] {
        button(b, dir, v.held == Some(dir));
    }
    dot_text(
        b,
        [0.0, border, FRONT + 0.0015],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        0.0034,
        &v.name,
        ink,
    );
    dot_text(
        b,
        [0.0, -border, FRONT + 0.0015],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        0.0034,
        &v.bottom_text(),
        ink,
    );
}

fn collider() -> spatial::system::types::Collider {
    let (x, y, z0, z1) = (HALF[0], HALF[1], BACK, FRONT);
    let positions = vec![
        -x, -y, z1, x, -y, z1, x, y, z1, -x, y, z1, -x, -y, z0, x, -y, z0, x, y, z0, -x, y, z0,
    ];
    let indices = vec![
        0, 1, 2, 0, 2, 3, 5, 4, 7, 5, 7, 6, 1, 5, 6, 1, 6, 2, 4, 0, 3, 4, 3, 7, 3, 2, 6, 3, 6, 7,
        4, 5, 1, 4, 1, 0,
    ];
    spatial::system::types::Collider { positions, indices }
}

fn to_weather(c: weather::Conditions) -> Weather {
    use weather::Condition as C;
    Weather {
        condition: match c.condition {
            C::Clear => Condition::Clear,
            C::PartlyCloudy => Condition::PartlyCloudy,
            C::Cloudy => Condition::Cloudy,
            C::Fog => Condition::Fog,
            C::Drizzle => Condition::Drizzle,
            C::Rain => Condition::Rain,
            C::Snow => Condition::Snow,
            C::Thunderstorm => Condition::Thunderstorm,
        },
        temperature: c.temperature,
        cloud_cover: c.cloud_cover,
        precipitation: c.precipitation,
        wind_speed: c.wind_speed,
        wind_direction: c.wind_direction,
        is_day: c.is_day,
        utc_offset: c.utc_offset,
    }
}

struct App {
    volume: Volume,
    support: VolumeSupport,
    /// Which city: 0 is here when the host knows where that is, then the list.
    index: usize,
    /// Pointers pressed on a button, and which button.
    pressed: Vec<(u32, i32)>,
    /// What the mesh last sent shows.
    drawn: Option<View>,
    /// The scene behind the labels, kept until it changes.
    scene: Option<(View, Builder)>,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

impl App {
    /// The places to cycle through: here first, if known.
    fn places() -> Vec<(String, f32, f32)> {
        let mut out = Vec::new();
        if let Some(p) = weather::here() {
            out.push(("HERE".to_string(), p.latitude, p.longitude));
        }
        out.extend(
            CITIES
                .iter()
                .map(|c| (c.name.to_string(), c.latitude, c.longitude)),
        );
        out
    }

    fn view(&self) -> View {
        let places = Self::places();
        let (name, latitude, longitude) = places[self.index % places.len()].clone();
        let place = weather::Coordinates {
            latitude,
            longitude,
        };
        let now = clock::now().seconds;
        View {
            name,
            latitude,
            longitude,
            weather: weather::at(place).map(to_weather),
            seconds: now - now.rem_euclid(60),
            support: self.support,
            held: self.pressed.last().map(|p| p.1),
        }
    }

    /// Redraws only if the picture would change.
    fn draw(&mut self) {
        let view = self.view();
        if self.drawn.as_ref() == Some(&view) {
            return;
        }
        let key = view.scene();
        if self.scene.as_ref().is_none_or(|(k, _)| *k != key) {
            self.scene = Some((key.clone(), scene(&key)));
        }
        let mut b = self
            .scene
            .as_ref()
            .map(|(_, s)| s.clone())
            .unwrap_or_default();
        labels(&mut b, &view);
        let (positions, normals, colors, indices) = b.finish();
        self.drawn = Some(view);
        self.volume.update(&Mesh {
            positions,
            normals,
            colors,
            indices,
        });
    }
}

fn with_app(f: impl FnOnce(&mut App)) {
    APP.with_borrow_mut(|a| {
        if let Some(app) = a {
            f(app);
        }
    });
}

struct Component;

impl Application for Component {
    fn init() {
        let volume = Volume::new(Vec3 {
            x: HALF[0] * 2.0,
            y: HALF[1] * 2.0,
            z: HALF[2] * 2.0,
        });
        volume.set_collider(&collider());
        // Start on London, a city far from most users, which is what the window is for.
        let index = App::places()
            .iter()
            .position(|p| p.0 == "LONDON")
            .unwrap_or(0);
        let mut app = App {
            volume,
            support: VolumeSupport::Floating,
            index,
            pressed: Vec::new(),
            drawn: None,
            scene: None,
        };
        app.draw();
        APP.with_borrow_mut(|a| *a = Some(app));
    }

    fn on_pointer(_: PointerEvent) {}
}

impl VolumeApplication for Component {
    fn on_volume_pointer(event: VolumePointerEvent) {
        let on = event.point.and_then(|p| button_at([p.x, p.y, p.z]));
        with_app(|app| match event.phase {
            PointerPhase::Down => {
                if let Some(dir) = on {
                    app.pressed.push((event.pointer_id, dir));
                    app.draw();
                }
            }
            PointerPhase::Up => {
                if let Some(i) = app.pressed.iter().position(|p| p.0 == event.pointer_id) {
                    let (_, dir) = app.pressed.remove(i);
                    // A press counts only if it is let go on the same button, or off the
                    // window altogether, as a hand ray often is.
                    if on.is_none_or(|d| d == dir) && (on.is_some() || event.point.is_none()) {
                        let n = App::places().len() as i32;
                        app.index = (app.index as i32 + dir).rem_euclid(n) as usize;
                    }
                    app.draw();
                }
            }
            PointerPhase::Cancel => {
                app.pressed.retain(|p| p.0 != event.pointer_id);
                app.draw();
            }
            _ => {}
        });
    }

    fn on_volume_support(support: VolumeSupport) {
        with_app(|app| {
            app.support = support;
            app.draw();
        });
    }
}

impl Ticker for Component {
    fn tick() {
        with_app(|app| app.draw());
    }
}

export!(Component);

#[cfg(test)]
mod tests {
    use super::*;

    fn view(condition: Option<Condition>, seconds: i64) -> View {
        View {
            name: "LONDON".into(),
            latitude: 51.51,
            longitude: -0.13,
            weather: condition.map(Weather::sample).map(|mut w| {
                w.utc_offset = 0;
                w
            }),
            seconds,
            support: VolumeSupport::Mounted,
            held: None,
        }
    }

    #[test]
    fn only_the_buttons_change_the_city() {
        let front = |x: f32, y: f32| [x, y, FRONT];
        assert_eq!(button_at(front(-BUTTON_X, -BORDER)), Some(-1));
        assert_eq!(button_at(front(BUTTON_X + 0.01, -BORDER + 0.005)), Some(1));
        // The sky, the name, the time and the back of the window are not buttons.
        for p in [
            front(0.0, 0.0),
            front(0.0, BORDER),
            front(0.0, -BORDER),
            [BUTTON_X, -BORDER, BACK],
        ] {
            assert_eq!(button_at(p), None);
        }
    }

    #[test]
    fn a_held_button_is_lit() {
        let mut v = view(Some(Condition::Clear), NOON);
        let bright = |v: &View| {
            let (p, _, col, _) = draw(v).finish();
            p.chunks(3)
                .zip(col.chunks(4))
                .filter(|(p, _)| p[2] > FRONT && (p[0] - BUTTON_X).abs() < BUTTON_R)
                .map(|(_, c)| u32::from(c[0]) + u32::from(c[1]))
                .sum::<u32>()
        };
        let idle = bright(&v);
        v.held = Some(1);
        assert!(bright(&v) > idle);
    }

    /// 2026-12-21T12:00Z, around noon in London.
    const NOON: i64 = 1_797_854_400;

    #[test]
    fn every_window_fits_the_box() {
        for c in [
            None,
            Some(Condition::Clear),
            Some(Condition::Rain),
            Some(Condition::Snow),
            Some(Condition::Fog),
            Some(Condition::Thunderstorm),
        ] {
            for t in [NOON, NOON + 12 * 3600] {
                let (p, n, col, idx) = draw(&view(c, t)).finish();
                let verts = p.len() / 3;
                assert!(verts <= 65_536 && idx.len() / 3 <= 65_536);
                assert!(p.chunks(3).all(|v| (0..3).all(|i| v[i].abs() <= HALF[i])));
                assert!(idx.iter().all(|&i| (i as usize) < verts));
                assert_eq!(col.len(), verts * 4);
                assert!(n.iter().all(|&x| x == 0.0));
            }
        }
    }

    #[test]
    fn night_in_the_window_is_darker_than_day() {
        // The sky at the back of the window; the frame is lit by the room either way.
        let mean = |t| {
            let (p, _, col, _) = draw(&view(Some(Condition::Clear), t)).finish();
            let sky: Vec<f32> = p
                .chunks(3)
                .zip(col.chunks(4))
                .filter(|(p, _)| p[2] == BACK)
                .map(|(_, c)| f32::from(c[2]))
                .collect();
            sky.iter().sum::<f32>() / sky.len() as f32
        };
        assert!(mean(NOON) > mean(NOON + 12 * 3600) + 5.0);
    }

    #[test]
    fn the_midday_sun_is_in_the_middle_of_the_window() {
        let (e, az) = scenery::sun::position(NOON, 51.51, -0.13);
        let (x, y) = sun_on_sky(e, az, 51.51).unwrap();
        assert!(x.abs() < 0.03 && y > HORIZON);
        let (e, az) = scenery::sun::position(NOON + 12 * 3600, 51.51, -0.13);
        assert!(sun_on_sky(e, az, 51.51).is_none());
    }

    #[test]
    fn local_time_uses_the_places_offset() {
        let mut v = view(Some(Condition::Clear), NOON);
        assert_eq!(v.local_time(), (12, 0));
        v.weather.as_mut().unwrap().utc_offset = 9 * 3600;
        assert_eq!(v.bottom_text(), "21:00  24°");
        v.weather = None;
        assert_eq!(v.bottom_text(), "12:00  ...");
    }
}
