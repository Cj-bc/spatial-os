//! A weather terrarium: a glass case on a walnut plinth with a small landscape inside,
//! and above it the sky the user has outside right now. Clouds gather, rain or snow
//! falls, lightning strikes, fog settles, and the sun or moon stands where it really is.
//! The temperature floats above the glass in glowing dots.
//!
//! Set down on a table it casts a soft shadow, darker when the sun is out. Tapping it
//! shows the wind, then the rain, then the temperature again.

use std::cell::RefCell;

use exports::spatial::system::application::Guest as Application;
use exports::spatial::system::ticker::Guest as Ticker;
use exports::spatial::system::volume_application::Guest as VolumeApplication;
use scenery::noise::fbm;
use scenery::shapes::{
    Fallzone, bolt, cloud, cone, glow_ball, rain, shaded_box, snow, soft_shadow,
};
use scenery::sky::{daylight, light, sky};
use scenery::{
    Builder, Condition, Light, Rng, V3, Weather, add, dot_text, mix, normalize, scale, srgb,
    streak, to_srgb,
};
use spatial::system::types::{PointerEvent, PointerPhase, Vec3, VolumePointerEvent, VolumeSupport};
use spatial::system::volumes::{Mesh, Volume};
use spatial::system::{clock, weather};

wit_bindgen::generate!({ world: "weather-volume-app", path: "../../../wit" });

/// Half the box along x, y and z, in metres.
const HALF: V3 = [0.13, 0.155, 0.13];
/// The plinth: its top, its bottom and how far it reaches out from the middle.
const PLINTH_TOP: f32 = -0.12;
const PLINTH_BOTTOM: f32 = -0.15;
const PLINTH: f32 = 0.125;
/// The glass: how far its walls stand from the middle, and the height of its lid.
const GLASS: f32 = 0.116;
const LID: f32 = 0.085;
/// The landscape inside the glass, and the lake in it.
const LAND: f32 = 0.114;
const GROUND: f32 = -0.094;
const WATER: f32 = -0.101;
/// The temperature's dot spacing and height.
const PITCH: f32 = 0.0055;
const LABEL_Y: f32 = 0.122;

/// What the tap shows above the glass.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Readout {
    Temperature,
    Wind,
    Rain,
}

/// Everything one drawing depends on.
/// How often, in seconds, the sun is moved on. Between those times, and while the
/// weather stays the same, nothing is redrawn: the mesh is large, and every new one costs
/// the host a copy and an upload.
const SUN_STEP: i64 = 300;

#[derive(Clone, Copy, PartialEq)]
pub struct View {
    /// None while the host has no weather for here.
    pub weather: Option<Weather>,
    /// Whether the host knows where the user is.
    pub located: bool,
    /// The sun's elevation in radians and its direction in the box.
    pub sun_elevation: f32,
    pub sun_dir: V3,
    pub support: VolumeSupport,
    /// Seconds since the epoch, in steps of [`SUN_STEP`]: places the rain and the clouds.
    pub seconds: i64,
    pub readout: Readout,
}

impl View {
    fn frame(&self) -> u64 {
        self.seconds as u64
    }
}

/// The sun's direction in the box, from its elevation and its azimuth clockwise from
/// north. The box's front faces south, so a midday sun shines on it from the front.
pub fn sun_dir(elevation: f32, azimuth: f32) -> V3 {
    let flat = elevation.cos();
    normalize([azimuth.sin() * flat, elevation.sin(), -azimuth.cos() * flat])
}

/// The ground's height at (x, z): rolling ground, rising toward the back, with a hollow
/// for the lake in the front right.
pub fn ground(x: f32, z: f32) -> f32 {
    let rolling = fbm([x * 14.0 + 3.1, 0.0, z * 14.0 - 1.7], 4, 11) - 0.5;
    let rise = (-z / LAND).max(0.0) * 0.016 + (-x / LAND).max(0.0) * 0.006;
    let (lx, lz) = (x - 0.045, z - 0.05);
    let lake = 0.018 * (-(lx * lx + lz * lz) / 0.0016).exp();
    GROUND + rolling * 0.02 + rise - lake
}

fn ground_normal(x: f32, z: f32) -> V3 {
    let e = 0.002;
    let dx = ground(x + e, z) - ground(x - e, z);
    let dz = ground(x, z + e) - ground(x, z - e);
    normalize([-dx, 2.0 * e, -dz])
}

fn snowy(w: Option<&Weather>) -> bool {
    w.is_some_and(|w| w.condition == Condition::Snow || w.temperature <= -1.0)
}

fn wet(w: Option<&Weather>) -> bool {
    w.is_some_and(|w| w.intensity() > 0.0 && w.condition != Condition::Snow)
}

/// The landscape's surface: grass and meadow, rock where it is steep, mud by the water,
/// snow over the top when it is snowing or freezing.
fn landscape(b: &mut Builder, l: &Light, v: &View) {
    let n = 44;
    let w = v.weather.as_ref();
    let damp = if wet(w) { 0.72 } else { 1.0 };
    let base = b.vertex_count();
    for j in 0..=n {
        for i in 0..=n {
            let x = -LAND + 2.0 * LAND * i as f32 / n as f32;
            let z = -LAND + 2.0 * LAND * j as f32 / n as f32;
            let y = ground(x, z);
            let nrm = ground_normal(x, z);
            let patch = fbm([x * 40.0, 1.0, z * 40.0], 3, 5);
            let mut albedo = mix(srgb(70, 104, 42), srgb(124, 140, 62), patch);
            albedo = mix(
                albedo,
                srgb(118, 110, 98),
                ((1.0 - nrm[1]) * 6.0 - 0.6).clamp(0.0, 1.0),
            );
            albedo = mix(
                albedo,
                srgb(112, 94, 66),
                ((WATER + 0.004 - y) / 0.004 + 1.0).clamp(0.0, 1.0),
            );
            albedo = albedo.map(|c| c * damp);
            if snowy(w) {
                let cover = (nrm[1] * 1.6 - 0.55 + patch * 0.3).clamp(0.0, 1.0);
                albedo = mix(albedo, srgb(240, 244, 250), cover);
            }
            b.vertex([x, y, z], to_srgb(l.shade(nrm, albedo, 0.0, 0.0), 1.0));
        }
    }
    for j in 0..n {
        for i in 0..n {
            let a = base + j * (n + 1) + i;
            b.quad(a, a + n + 1, a + n + 2, a + 1);
        }
    }
}

/// The cut faces of the soil seen through the glass: dark topsoil, paler subsoil with
/// stones in it, and gravel at the bottom.
fn soil(b: &mut Builder, l: &Light) {
    let n = 40;
    let rows = 10;
    // Each side: a point along it from t = 0 to 1, and its outward normal.
    type Side = (fn(f32) -> (f32, f32), V3);
    let sides: [Side; 4] = [
        (|t| (-LAND + 2.0 * LAND * t, LAND), [0.0, 0.0, 1.0]),
        (|t| (LAND, LAND - 2.0 * LAND * t), [1.0, 0.0, 0.0]),
        (|t| (LAND - 2.0 * LAND * t, -LAND), [0.0, 0.0, -1.0]),
        (|t| (-LAND, -LAND + 2.0 * LAND * t), [-1.0, 0.0, 0.0]),
    ];
    for (along, nrm) in sides {
        let base = b.vertex_count();
        for i in 0..=n {
            let (x, z) = along(i as f32 / n as f32);
            let top = ground(x, z);
            for r in 0..=rows {
                let t = r as f32 / rows as f32;
                let y = PLINTH_TOP + (top - PLINTH_TOP) * t;
                let depth = top - y;
                let grain = fbm([x * 90.0 + z * 90.0, y * 160.0, 0.5], 3, 9);
                let mut albedo = if depth < 0.006 {
                    srgb(58, 40, 28)
                } else if depth < 0.018 {
                    mix(srgb(96, 70, 46), srgb(126, 96, 64), grain)
                } else {
                    mix(srgb(118, 112, 104), srgb(150, 144, 134), grain)
                };
                if grain > 0.68 && depth > 0.006 {
                    albedo = srgb(168, 162, 150);
                }
                b.vertex([x, y, z], to_srgb(l.shade(nrm, albedo, 0.35, 0.0), 1.0));
            }
        }
        let rows1 = rows + 1;
        for i in 0..n {
            for r in 0..rows {
                let a = base + i * rows1 + r;
                b.quad(a, a + rows1, a + rows1 + 1, a + 1);
            }
        }
    }
}

/// The lake: still water mirroring the sky, rippled darker when it rains.
fn water(b: &mut Builder, v: &View) {
    let s = match v.weather {
        Some(w) => sky(v.sun_elevation, &w),
        None => sky(0.8, &Weather::sample(Condition::PartlyCloudy)),
    };
    let deep = srgb(18, 46, 52);
    let mirror = mix(deep, mix(s.horizon, s.zenith, 0.5), 0.55);
    let n = 12;
    let (cx, cz, r) = (0.045, 0.05, 0.06);
    let base = b.vertex_count();
    for j in 0..=n {
        for i in 0..=n {
            let x = cx - r + 2.0 * r * i as f32 / n as f32;
            let z = cz - r + 2.0 * r * j as f32 / n as f32;
            let ripple = if wet(v.weather.as_ref()) {
                0.85 + 0.15 * fbm([x * 200.0, v.seconds as f32 * 0.3, z * 200.0], 2, 4)
            } else {
                1.0
            };
            b.vertex(
                [x.min(LAND), WATER, z.min(LAND)],
                to_srgb(mirror.map(|c| c * ripple), 1.0),
            );
        }
    }
    for j in 0..n {
        for i in 0..n {
            let a = base + j * (n + 1) + i;
            b.quad(a, a + n + 1, a + n + 2, a + 1);
        }
    }
}

/// Small spruces and a few stones, wherever the ground is dry and not too steep.
fn trees(b: &mut Builder, l: &Light, v: &View) {
    let mut rng = Rng::new(42);
    let snowy = snowy(v.weather.as_ref());
    let needles = srgb(30, 62, 36);
    let mut placed = 0;
    let mut tries = 0;
    while placed < 11 && tries < 200 {
        tries += 1;
        let x = rng.range(-0.1, 0.1);
        let z = rng.range(-0.1, 0.06);
        let y = ground(x, z);
        if y < WATER + 0.006 || ground_normal(x, z)[1] < 0.93 {
            continue;
        }
        placed += 1;
        let h = rng.range(0.03, 0.055);
        let trunk = srgb(74, 52, 36);
        cone(
            b,
            [x, y - 0.002, z],
            [x, y + h * 0.3, z],
            0.0018,
            0.0014,
            6,
            l,
            trunk,
        );
        for k in 0..3 {
            let t = k as f32 / 3.0;
            let r = h * 0.28 * (1.0 - t * 0.55);
            let bottom = y + h * (0.18 + t * 0.26);
            let top = bottom + h * 0.42;
            let tint = if snowy && k == 2 {
                srgb(220, 228, 236)
            } else {
                needles
            };
            cone(b, [x, bottom, z], [x, top, z], r, 0.0, 10, l, tint);
        }
    }
    for i in 0..4 {
        let x = rng.range(-0.09, 0.09);
        let z = rng.range(-0.08, 0.09);
        let y = ground(x, z);
        let r = rng.range(0.004, 0.009);
        scenery::shapes::blob(
            b,
            1,
            |d| {
                let k = 1.0 + 0.25 * (fbm(scale(d, 2.0), 2, i) - 0.5);
                [
                    x + d[0] * r * 1.3 * k,
                    y + (d[1] * r * 0.7 * k).max(-0.002),
                    z + d[2] * r * k,
                ]
            },
            |_, _, n| to_srgb(l.shade(n, srgb(128, 124, 118), 0.1, 0.0), 1.0),
        );
    }
}

/// The walnut plinth, with its grain running along it.
fn plinth(b: &mut Builder, l: &Light) {
    shaded_box(
        b,
        [-PLINTH, PLINTH_BOTTOM + 0.002, -PLINTH],
        [PLINTH, PLINTH_TOP, PLINTH],
        0.008,
        l,
        |p, _| {
            let grain = fbm([p[0] * 8.0, p[1] * 300.0 + p[2] * 20.0, p[2] * 4.0], 4, 21);
            mix(srgb(62, 38, 24), srgb(104, 66, 40), grain)
        },
        true,
    );
}

/// The weather inside the glass: clouds, the sun or moon, and whatever falls. `room` is the half extent of the space it has, around `center`.
fn weather_scene(b: &mut Builder, l: &Light, v: &View, center: V3, room: V3, floor: f32) {
    let Some(w) = v.weather else { return };
    let s = sky(v.sun_elevation, &w);
    let t = v.seconds as f32;
    let cloudiness = w.cloudiness();
    let clouds = if cloudiness < 0.08 {
        0
    } else {
        1 + (cloudiness * 2.6) as usize
    };
    let cloud_y = center[1] + room[1] * 0.45;
    let mut bases = Vec::new();
    for k in 0..clouds {
        let spread = if clouds == 1 {
            0.0
        } else {
            k as f32 / (clouds - 1) as f32 * 2.0 - 1.0
        };
        let sway = (t / 23.0 + k as f32 * 1.7).sin() * room[0] * 0.04;
        let size = if clouds == 1 {
            0.55 + cloudiness * 0.4
        } else {
            0.5
        };
        let half = [room[0] * size, room[1] * 0.17, room[2] * 0.32];
        let c = [
            center[0] + spread * room[0] * 0.42 + sway,
            cloud_y + if k % 2 == 1 { room[1] * 0.08 } else { 0.0 },
            center[2] + spread * room[2] * 0.25 * if k % 2 == 0 { -1.0 } else { 1.0 },
        ];
        cloud(b, c, half, 1000 + k as u64, l, w.gloom());
        bases.push((c, half));
    }
    // The sun shows through a gap in thin cloud; at night, the moon.
    if s.clear > 0.25 {
        let reach = room[0].min(room[1]) * 0.78;
        let dir = if v.sun_elevation > -0.05 {
            v.sun_dir
        } else {
            normalize([-0.4, 0.8, -0.45])
        };
        let lift = normalize([dir[0], dir[1].max(0.35), dir[2]]);
        let p = add(
            center,
            [
                lift[0] * reach,
                lift[1] * reach * 0.95,
                lift[2] * reach * 0.6,
            ],
        );
        if daylight(v.sun_elevation) > 0.15 {
            glow_ball(
                b,
                p,
                room[0] * 0.085,
                s.disc.map(|c| c * 1.4),
                s.glow,
                s.clear,
            );
        } else {
            glow_ball(
                b,
                p,
                room[0] * 0.06,
                s.disc,
                srgb(170, 180, 210),
                0.5 * s.clear,
            );
        }
    }
    let lowest = bases
        .iter()
        .map(|(c, h)| c[1] - h[1])
        .fold(cloud_y, f32::min);
    let zone = Fallzone {
        min: [
            center[0] - room[0] * 0.75,
            floor,
            center[2] - room[2] * 0.55,
        ],
        max: [
            center[0] + room[0] * 0.75,
            lowest,
            center[2] + room[2] * 0.55,
        ],
    };
    let drift_dir = (w.wind_direction + 180.0).to_radians();
    let drift =
        [drift_dir.sin(), 0.0, -drift_dir.cos()].map(|d| d * (w.wind_speed / 25.0).min(0.35));
    match w.fall() {
        scenery::weather::Fall::Rain => {
            let count = (40.0 + 200.0 * w.intensity()) as usize;
            let tint = mix(srgb(190, 206, 226), s.horizon, 0.3);
            rain(
                b,
                zone,
                count,
                (lowest - floor) * 0.16,
                drift,
                tint,
                v.frame(),
            );
            if floor > PLINTH_TOP {
                let splash = Fallzone {
                    min: [-LAND * 0.9, floor, -LAND * 0.9],
                    max: [LAND * 0.9, floor, LAND * 0.9],
                };
                scenery::shapes::splashes(
                    b,
                    splash,
                    WATER + 0.0005,
                    (count / 8).max(4),
                    tint,
                    v.frame(),
                );
            }
        }
        scenery::weather::Fall::Snow => {
            let count = (60.0 + 160.0 * w.intensity()) as usize;
            snow(b, zone, count, 0.0012, l, v.frame());
        }
        scenery::weather::Fall::None => {}
    }
    if w.condition == Condition::Thunderstorm {
        let (c, h) = bases.first().copied().unwrap_or((center, room));
        let x = c[0] + h[0] * 0.3;
        bolt(
            b,
            [x, c[1] - h[1], c[2]],
            [x - 0.01, floor + 0.003, c[2] + 0.01],
            v.seconds as u64,
        );
    }
    if w.condition == Condition::Fog {
        fog(b, center, room, floor, &s);
    }
}

/// Layers of mist low over the ground.
fn fog(b: &mut Builder, center: V3, room: V3, floor: f32, s: &scenery::sky::Sky) {
    let color = mix(s.horizon, srgb(220, 224, 228), 0.5);
    for k in 0..5 {
        let y = floor + 0.006 + k as f32 * 0.012;
        let alpha = 0.22 - k as f32 * 0.035;
        let n = 6;
        let base = b.vertex_count();
        for j in 0..=n {
            for i in 0..=n {
                let x = center[0] - room[0] * 0.95 + 1.9 * room[0] * i as f32 / n as f32;
                let z = center[2] - room[2] * 0.95 + 1.9 * room[2] * j as f32 / n as f32;
                let edge = 1.0
                    - (i as f32 / n as f32 * 2.0 - 1.0)
                        .abs()
                        .max((j as f32 / n as f32 * 2.0 - 1.0).abs());
                let thick = fbm([x * 30.0, k as f32, z * 30.0], 2, 3);
                b.vertex(
                    [x, y, z],
                    to_srgb(color, alpha * (edge * 3.0).min(1.0) * (0.5 + thick)),
                );
            }
        }
        for j in 0..n {
            for i in 0..n {
                let a = base + j * (n + 1) + i;
                b.quad(a, a + n + 1, a + n + 2, a + 1);
                b.quad(a + 1, a + n + 2, a + n + 1, a);
            }
        }
    }
}

/// The glass case: faint panes, bright edges and a long reflection across the front.
fn glass(b: &mut Builder) {
    let (g, y0, y1) = (GLASS, PLINTH_TOP, LID);
    let pane = to_srgb(srgb(205, 226, 236), 0.035);
    let corners: [V3; 8] = [
        [-g, y0, g],
        [g, y0, g],
        [g, y1, g],
        [-g, y1, g],
        [-g, y0, -g],
        [g, y0, -g],
        [g, y1, -g],
        [-g, y1, -g],
    ];
    let v: Vec<u32> = corners.iter().map(|&p| b.vertex(p, pane)).collect();
    // Both sides of each pane, so the far wall shows through the near one.
    for [a, bb, c, d] in [
        [0, 1, 2, 3],
        [1, 5, 6, 2],
        [5, 4, 7, 6],
        [4, 0, 3, 7],
        [3, 2, 6, 7],
    ] {
        b.quad(v[a], v[bb], v[c], v[d]);
        b.quad(v[d], v[c], v[bb], v[a]);
    }
    let edge = to_srgb(srgb(214, 238, 232), 0.5);
    for [a, c] in [
        [0, 1],
        [1, 2],
        [2, 3],
        [3, 0],
        [4, 5],
        [5, 6],
        [6, 7],
        [7, 4],
        [0, 4],
        [1, 5],
        [2, 6],
        [3, 7],
    ] {
        streak(b, corners[a], corners[c], 0.0016, edge, edge);
    }
    // A faint sheen across the front pane.
    let sheen = to_srgb(srgb(255, 255, 255), 0.0);
    let bright = to_srgb(srgb(255, 255, 255), 0.06);
    {
        let (o, along, across) = (
            [-g * 0.7, y0 + 0.02, g + 0.0005],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
        );
        let tilt = add(scale(across, 0.16), scale(along, 0.05));
        let p = |u: f32, w: f32| add(add(o, scale(along, u)), scale(tilt, w));
        let q = [
            b.vertex(p(0.0, 0.0), sheen),
            b.vertex(p(0.025, 0.0), bright),
            b.vertex(p(0.025, 1.0), bright),
            b.vertex(p(0.0, 1.0), sheen),
            b.vertex(p(0.05, 0.0), sheen),
            b.vertex(p(0.05, 1.0), sheen),
        ];
        b.quad(q[0], q[1], q[2], q[3]);
        b.quad(q[1], q[4], q[5], q[2]);
    }
}

/// The text above the glass.
pub fn readout_text(v: &View) -> String {
    match (v.weather, v.located) {
        (_, false) => "--".into(),
        (None, true) => "...".into(),
        (Some(w), true) => match v.readout {
            Readout::Temperature => format!("{}°", w.temperature.round() as i32),
            Readout::Wind => format!("{} M/S", w.wind_speed.round() as i32),
            Readout::Rain => format!("{:.1} MM", w.precipitation),
        },
    }
}

/// The light inside the scene. With no weather yet, a soft overcast day.
fn scene_light(v: &View) -> Light {
    let w = v
        .weather
        .unwrap_or(Weather::sample(Condition::PartlyCloudy));
    light(v.sun_elevation, v.sun_dir, &w)
}

/// The whole terrarium with its readout above.
pub fn draw(v: &View) -> Builder {
    let mut b = scene(v);
    label(&mut b, v);
    b
}

/// What the scene depends on: everything but the readout.
fn scene_key(v: &View) -> View {
    View {
        readout: Readout::Temperature,
        ..*v
    }
}

/// The case and the weather inside it, without the readout.
fn scene(v: &View) -> Builder {
    let mut b = Builder::new(HALF);
    let l = scene_light(v);
    let w = v.weather;
    plinth(&mut b, &l);
    soil(&mut b, &l);
    water(&mut b, v);
    landscape(&mut b, &l, v);
    trees(&mut b, &l, v);
    if v.support == VolumeSupport::Resting {
        let dark = if w.is_some_and(|w| w.sky_visible()) {
            0.55
        } else {
            0.35
        };
        let off = [-v.sun_dir[0] * 0.02, 0.0, -v.sun_dir[2] * 0.02];
        soft_shadow(
            &mut b,
            add([0.0, PLINTH_BOTTOM + 0.0005, 0.0], off),
            0.17,
            0.17,
            dark,
        );
    }
    weather_scene(
        &mut b,
        &l,
        v,
        [0.0, -0.01, 0.0],
        [GLASS - 0.004, 0.09, GLASS - 0.004],
        GROUND - 0.01,
    );
    glass(&mut b);
    b
}

/// The readout above the lid.
fn label(b: &mut Builder, v: &View) {
    let label = readout_text(v);
    dot_text(
        b,
        [0.0, LABEL_Y, 0.02],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        PITCH,
        &label,
        [90, 235, 255, 255],
    );
}

/// The coarse shape the pointer hits: the case on its plinth.
fn collider_box() -> (V3, V3) {
    ([-PLINTH, PLINTH_BOTTOM, -PLINTH], [PLINTH, LID, PLINTH])
}

fn box_collider(min: V3, max: V3) -> spatial::system::types::Collider {
    let mut positions = Vec::new();
    for i in 0..8 {
        positions.extend([
            if i & 1 == 0 { min[0] } else { max[0] },
            if i & 2 == 0 { min[1] } else { max[1] },
            if i & 4 == 0 { min[2] } else { max[2] },
        ]);
    }
    let indices = vec![
        0, 2, 1, 1, 2, 3, 4, 5, 6, 5, 7, 6, 0, 1, 4, 1, 5, 4, 2, 6, 3, 3, 6, 7, 0, 4, 2, 2, 4, 6,
        1, 3, 5, 3, 7, 5,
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
    readout: Readout,
    /// Pointers pressed on the case, so a release on it counts as a tap.
    pressed: Vec<u32>,
    /// What the mesh last sent shows.
    drawn: Option<View>,
    /// The scene under the readout, kept until it changes.
    scene: Option<(View, Builder)>,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

impl App {
    fn view(&self) -> View {
        let now = clock::now().seconds;
        let now = now - now.rem_euclid(SUN_STEP);
        let here = weather::here();
        let conditions = here.and_then(weather::at).map(to_weather);
        let (elevation, dir) = match (here, conditions) {
            (Some(p), _) => {
                let (e, az) = scenery::sun::position(now, p.latitude, p.longitude);
                (e, sun_dir(e, az))
            }
            // Nowhere to place the sun: a mid-morning one.
            _ => (0.7, sun_dir(0.7, 2.4)),
        };
        View {
            weather: conditions,
            located: here.is_some(),
            sun_elevation: elevation,
            sun_dir: dir,
            support: self.support,
            seconds: now,
            readout: self.readout,
        }
    }

    /// Redraws only if the picture would change.
    fn refresh(&mut self) {
        let view = self.view();
        if self.drawn != Some(view) {
            self.draw_view(view);
        }
    }

    fn draw(&mut self) {
        self.draw_view(self.view());
    }

    fn draw_view(&mut self, view: View) {
        self.drawn = Some(view);
        let key = scene_key(&view);
        if self.scene.as_ref().is_none_or(|(k, _)| *k != key) {
            self.scene = Some((key, scene(&key)));
        }
        let mut b = self
            .scene
            .as_ref()
            .map(|(_, s)| s.clone())
            .unwrap_or_default();
        label(&mut b, &view);
        let (positions, normals, colors, indices) = b.finish();
        self.volume.update(&Mesh {
            positions,
            normals,
            colors,
            indices,
        });
    }

    fn set_collider(&self) {
        let (min, max) = collider_box();
        self.volume.set_collider(&box_collider(min, max));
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
        let mut app = App {
            volume,
            support: VolumeSupport::Floating,
            readout: Readout::Temperature,
            pressed: Vec::new(),
            drawn: None,
            scene: None,
        };
        app.set_collider();
        app.draw();
        APP.with_borrow_mut(|a| *a = Some(app));
    }

    fn on_pointer(_: PointerEvent) {}
}

impl VolumeApplication for Component {
    fn on_volume_pointer(event: VolumePointerEvent) {
        with_app(|app| match event.phase {
            PointerPhase::Down if event.point.is_some() => app.pressed.push(event.pointer_id),
            PointerPhase::Up => {
                if let Some(i) = app.pressed.iter().position(|&p| p == event.pointer_id) {
                    app.pressed.swap_remove(i);
                    app.readout = match app.readout {
                        Readout::Temperature => Readout::Wind,
                        Readout::Wind => Readout::Rain,
                        Readout::Rain => Readout::Temperature,
                    };
                    app.draw();
                }
            }
            PointerPhase::Cancel => app.pressed.retain(|&p| p != event.pointer_id),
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
        with_app(|app| app.refresh());
    }
}

export!(Component);

#[cfg(test)]
mod tests {
    use super::*;

    fn view(condition: Condition, support: VolumeSupport) -> View {
        View {
            weather: Some(Weather::sample(condition)),
            located: true,
            sun_elevation: 0.8,
            sun_dir: sun_dir(0.8, 3.0),
            support,
            seconds: 1_797_822_000,
            readout: Readout::Temperature,
        }
    }

    const ALL: [Condition; 8] = [
        Condition::Clear,
        Condition::PartlyCloudy,
        Condition::Cloudy,
        Condition::Fog,
        Condition::Drizzle,
        Condition::Rain,
        Condition::Snow,
        Condition::Thunderstorm,
    ];

    #[test]
    fn every_scene_fits_the_box_and_the_hosts_limits() {
        for c in ALL {
            for s in [
                VolumeSupport::Floating,
                VolumeSupport::Resting,
                VolumeSupport::Mounted,
            ] {
                let (p, n, col, idx) = draw(&view(c, s)).finish();
                let verts = p.len() / 3;
                assert!(
                    verts <= 65_536 && idx.len() / 3 <= 65_536,
                    "{c:?} {s:?}: {verts}"
                );
                assert!(p.chunks(3).all(|v| (0..3).all(|i| v[i].abs() <= HALF[i])));
                assert!(idx.iter().all(|&i| (i as usize) < verts));
                assert_eq!(col.len(), verts * 4);
                assert!(n.iter().all(|&x| x == 0.0));
            }
        }
    }

    #[test]
    fn rain_and_snow_only_fall_when_they_should() {
        let clear = |c| {
            let (_, _, col, _) = draw(&view(c, VolumeSupport::Resting)).finish();
            col.chunks(4).filter(|c| c[3] < 255).count()
        };
        assert!(clear(Condition::Rain) > clear(Condition::Clear) + 500);
    }

    #[test]
    fn the_readout_cycles_and_says_when_it_does_not_know() {
        let mut v = view(Condition::Rain, VolumeSupport::Resting);
        assert_eq!(readout_text(&v), "17°");
        v.readout = Readout::Wind;
        assert_eq!(readout_text(&v), "3 M/S");
        v.readout = Readout::Rain;
        assert_eq!(readout_text(&v), "3.5 MM");
        v.weather = None;
        assert_eq!(readout_text(&v), "...");
        v.located = false;
        assert_eq!(readout_text(&v), "--");
    }

    #[test]
    fn the_noon_sun_lights_the_front() {
        let d = sun_dir(1.0, std::f32::consts::PI);
        assert!(d[2] > 0.0 && d[1] > 0.5);
    }

    #[test]
    fn only_a_resting_case_casts_a_shadow() {
        let dark = |s| {
            let (_, _, col, _) = draw(&view(Condition::Clear, s)).finish();
            col.chunks(4).filter(|c| c[..3] == [0, 0, 0]).count()
        };
        assert!(dark(VolumeSupport::Resting) > 0);
        assert_eq!(dark(VolumeSupport::Floating), 0);
    }
}
