//! A desk globe of the weather. The Earth is lit by the real sun, so the night side is
//! dark and the line between day and night moves through the day. Clouds drift over it,
//! and pins stand in the world's cities, each with its weather on top: a sun, a cloud,
//! rain or snow. Drag sideways to turn the globe; tap near a city to pick it, and its
//! name, temperature and local time float above the globe.
//!
//! On a table it stands in a brass meridian on a wooden foot.

use std::cell::RefCell;

use exports::spatial::system::application::Guest as Application;
use exports::spatial::system::ticker::Guest as Ticker;
use exports::spatial::system::volume_application::Guest as VolumeApplication;
use scenery::noise::fbm;
use scenery::shapes::{blob, cone, ellipsoid, glow_ball, icosphere, soft_shadow, streak};
use scenery::sky::sky;
use scenery::{
    Builder, Condition, Light, Linear, V3, Weather, add, dot, dot_text, mix, normalize, scale,
    srgb, to_srgb,
};
use spatial::system::types::{PointerEvent, PointerPhase, Vec3, VolumePointerEvent, VolumeSupport};
use spatial::system::volumes::{Mesh, Volume};
use spatial::system::{clock, weather};

wit_bindgen::generate!({ world: "weather-volume-app", path: "../../../wit" });

const HALF: V3 = [0.15, 0.175, 0.15];
const R: f32 = 0.095;
const CENTER: V3 = [0.0, 0.0, 0.0];
/// The tilt of the Earth's axis, as on a desk globe.
const TILT: f32 = -23.44 * std::f32::consts::PI / 180.0;
/// One bit per degree cell, 360 by 180, from 180°W and 90°N; see scripts/land-mask.ts.
const LAND: &[u8; 8100] = include_bytes!("../land.bin");

pub struct City {
    pub name: &'static str,
    pub lat: f32,
    pub lon: f32,
}

pub const CITIES: [City; 14] = [
    City {
        name: "TOKYO",
        lat: 35.68,
        lon: 139.69,
    },
    City {
        name: "SINGAPORE",
        lat: 1.35,
        lon: 103.82,
    },
    City {
        name: "DELHI",
        lat: 28.61,
        lon: 77.21,
    },
    City {
        name: "DUBAI",
        lat: 25.2,
        lon: 55.27,
    },
    City {
        name: "CAIRO",
        lat: 30.04,
        lon: 31.24,
    },
    City {
        name: "NAIROBI",
        lat: -1.29,
        lon: 36.82,
    },
    City {
        name: "LONDON",
        lat: 51.51,
        lon: -0.13,
    },
    City {
        name: "MOSCOW",
        lat: 55.76,
        lon: 37.62,
    },
    City {
        name: "NEW YORK",
        lat: 40.71,
        lon: -74.01,
    },
    City {
        name: "MEXICO CITY",
        lat: 19.43,
        lon: -99.13,
    },
    City {
        name: "SAO PAULO",
        lat: -23.55,
        lon: -46.63,
    },
    City {
        name: "LOS ANGELES",
        lat: 34.05,
        lon: -118.24,
    },
    City {
        name: "SYDNEY",
        lat: -33.87,
        lon: 151.21,
    },
    City {
        name: "REYKJAVIK",
        lat: 64.15,
        lon: -21.94,
    },
];

/// Whether the degree cell holding (`lat`, `lon`) is land.
pub fn land_cell(lat: f32, lon: f32) -> bool {
    let row = ((90.0 - lat).floor() as i32).clamp(0, 179) as usize;
    let col = ((lon + 180.0).floor() as i32).rem_euclid(360) as usize;
    let k = row * 360 + col;
    LAND[k >> 3] & (0x80 >> (k & 7)) != 0
}

/// How much of the neighbourhood of (`lat`, `lon`) is land, from 0 to 1, blended
/// smoothly between cell centres so coasts are not jagged.
pub fn land(lat: f32, lon: f32) -> f32 {
    let (y, x) = (lat - 0.5, lon - 0.5);
    let (y0, x0) = (y.floor(), x.floor());
    let (ty, tx) = (y - y0, x - x0);
    let v = |dy: f32, dx: f32| {
        if land_cell(y0 + dy + 0.5, x0 + dx + 0.5) {
            1.0
        } else {
            0.0
        }
    };
    let top = v(1.0, 0.0) * (1.0 - tx) + v(1.0, 1.0) * tx;
    let bottom = v(0.0, 0.0) * (1.0 - tx) + v(0.0, 1.0) * tx;
    bottom * (1.0 - ty) + top * ty
}

/// A unit vector on the Earth, in its own frame: north is +y, and longitude 0 faces +z.
pub fn on_earth(lat: f32, lon: f32) -> V3 {
    let (p, l) = (lat.to_radians(), lon.to_radians());
    [p.cos() * l.sin(), p.sin(), p.cos() * l.cos()]
}

pub fn lat_lon(v: V3) -> (f32, f32) {
    let v = normalize(v);
    (
        v[1].clamp(-1.0, 1.0).asin().to_degrees(),
        v[0].atan2(v[2]).to_degrees(),
    )
}

/// Turns the Earth's frame into the box's: spun by `spin` about its axis, then tilted.
pub fn place(v: V3, spin: f32) -> V3 {
    let (s, c) = spin.sin_cos();
    let [x, y, z] = [v[0] * c + v[2] * s, v[1], -v[0] * s + v[2] * c];
    let (ts, tc) = TILT.sin_cos();
    [x * tc - y * ts, x * ts + y * tc, z]
}

/// The inverse of [`place`].
pub fn unplace(v: V3, spin: f32) -> V3 {
    let (ts, tc) = TILT.sin_cos();
    let [x, y, z] = [v[0] * tc + v[1] * ts, -v[0] * ts + v[1] * tc, v[2]];
    let (s, c) = spin.sin_cos();
    [x * c - z * s, y, x * s + z * c]
}

/// How often, in seconds, the sun and the clouds are moved on. Between those times, and
/// while the weather stays the same, nothing is redrawn: the mesh is large, and every new
/// one costs the host a copy and an upload.
const SUN_STEP: i64 = 300;
/// How far, in radians, a drag turns the globe before it is redrawn.
const SPIN_STEP: f32 = 0.05;
/// How finely the Earth is split: level 5 has 10242 points, enough for the coastlines.
const EARTH_LEVEL: u32 = 5;

thread_local! {
    /// The ground's colour at each point of the Earth, which never changes.
    static GROUND: RefCell<Vec<Linear>> = const { RefCell::new(Vec::new()) };
}

#[derive(Clone, PartialEq)]
pub struct View {
    pub spin: f32,
    pub seconds: i64,
    pub weather: Vec<Option<Weather>>,
    pub selected: Option<usize>,
    pub support: VolumeSupport,
}

/// The colour of the ground at (lat, lon), before it is lit.
fn surface(lat: f32, lon: f32) -> Linear {
    let l = land(lat, lon);
    let dir = on_earth(lat, lon);
    let n = fbm(scale(dir, 6.0), 4, 2);
    let coast = (0..8).any(|k| {
        let a = k as f32 * std::f32::consts::FRAC_PI_4;
        land_cell(
            lat + 1.6 * a.sin(),
            lon + 1.6 * a.cos() / lat.to_radians().cos().max(0.2),
        )
    });
    let ocean = if coast {
        srgb(22, 74, 112)
    } else {
        mix(srgb(8, 30, 74), srgb(14, 44, 92), n)
    };
    let a = lat.abs();
    let mut ground = mix(srgb(56, 104, 40), srgb(120, 130, 62), n);
    // Deserts in the subtropics, steppe and tundra further out, ice at the poles.
    let dry = (1.0 - ((a - 24.0) / 10.0).abs()).clamp(0.0, 1.0) * (n * 1.6 - 0.2).clamp(0.0, 1.0);
    ground = mix(ground, srgb(196, 166, 116), dry);
    ground = mix(
        ground,
        srgb(118, 112, 84),
        ((a - 52.0) / 10.0).clamp(0.0, 1.0),
    );
    let ice = if lat < -60.0 {
        1.0
    } else {
        ((a - 68.0) / 6.0).clamp(0.0, 1.0)
    };
    ground = mix(ground, srgb(232, 238, 244), ice);
    let sea_ice = ((a - 74.0) / 6.0).clamp(0.0, 1.0);
    mix(mix(ocean, srgb(214, 222, 232), sea_ice), ground, l)
}

/// Sunlight on the Earth: bright on the day side, a narrow twilight band, then night,
/// which is not quite black.
fn sunlit(albedo: Linear, normal: V3, sun: V3) -> Linear {
    let d = dot(normal, sun);
    let day = ((d + 0.06) / 0.2).clamp(0.0, 1.0);
    let lit = 0.05 + 1.7 * d.max(0.0).powf(0.8);
    let dusk = mix(
        srgb(255, 150, 90),
        [1.0; 3],
        ((d - 0.02) / 0.15).clamp(0.0, 1.0),
    );
    let night = srgb(6, 10, 26);
    mix(
        add(scenery::mul(albedo, night), [0.002; 3]),
        scenery::mul(albedo, dusk.map(|c| c * lit)),
        day,
    )
}

fn earth(b: &mut Builder, v: &View, sun: V3) {
    GROUND.with_borrow_mut(|ground| {
        if ground.is_empty() {
            *ground = icosphere(EARTH_LEVEL)
                .0
                .iter()
                .map(|&d| {
                    let (lat, lon) = lat_lon(d);
                    surface(lat, lon)
                })
                .collect();
        }
        // blob paints the points in order, so the n-th call is the n-th point.
        let next = std::cell::Cell::new(0);
        blob(
            b,
            EARTH_LEVEL,
            |d| add(CENTER, scale(place(d, v.spin), R)),
            |d, _, _| {
                let i = next.get();
                next.set(i + 1);
                to_srgb(sunlit(ground[i], place(d, v.spin), sun), 1.0)
            },
        );
    });
}

/// The cloud layer: drifting noise, thicker where a city reports cloud.
fn clouds(b: &mut Builder, v: &View, sun: V3) {
    let drift = v.seconds as f32 / 3600.0 * 0.15;
    let cities: Vec<(V3, f32)> = CITIES
        .iter()
        .zip(&v.weather)
        .filter_map(|(c, w)| w.map(|w| (on_earth(c.lat, c.lon), w.cloudiness())))
        .collect();
    blob(
        b,
        4,
        |d| add(CENTER, scale(place(d, v.spin), R * 1.018)),
        |d, _, _| {
            let (s, c) = drift.sin_cos();
            let moved = [d[0] * c + d[2] * s, d[1], -d[0] * s + d[2] * c];
            let mut cover = (fbm(scale(moved, 3.2), 5, 8) - 0.55) * 2.6;
            // The intertropical band and the storm tracks are cloudier.
            let (lat, _) = lat_lon(d);
            cover += 0.25 * (1.0 - (lat.abs() - 50.0).abs() / 20.0).max(0.0);
            for &(p, cloudy) in &cities {
                let near = ((dot(p, d) - 0.985) / 0.015).clamp(0.0, 1.0);
                cover = mix([cover; 3], [cloudy * 0.9; 3], near)[0];
            }
            let a = cover.clamp(0.0, 0.65);
            let col = sunlit(srgb(245, 246, 250), place(d, v.spin), sun);
            to_srgb(col, a)
        },
    );
}

/// A small weather token above a pin: sun, moon, cloud, rain or snow.
fn token(b: &mut Builder, at: V3, up: V3, size: f32, w: &Weather, l: &Light, day: bool) {
    let right = normalize(scenery::cross(up, [0.0, 0.0, 1.0]));
    let right = if right.iter().all(|c| c.is_finite()) && scenery::length(right) > 0.1 {
        right
    } else {
        [1.0, 0.0, 0.0]
    };
    let s = sky(if day { 0.8 } else { -0.4 }, w);
    let show_sun = w.cloudiness() < 0.7;
    if show_sun {
        let c = add(at, add(scale(up, size * 0.6), scale(right, size * 0.5)));
        if day {
            glow_ball(b, c, size * 0.45, s.disc.map(|x| x * 1.5), s.glow, 0.8);
        } else {
            ellipsoid(
                b,
                c,
                [size * 0.35; 3],
                1,
                l,
                srgb(230, 228, 210).map(|x| x * 3.0),
            );
        }
    }
    if w.cloudiness() > 0.25 {
        let grey = mix(srgb(250, 250, 252), srgb(70, 74, 84), w.gloom());
        for (dx, dy, r) in [
            (-0.45, 0.0, 0.42),
            (0.0, 0.18, 0.55),
            (0.45, 0.0, 0.4),
            (0.15, -0.08, 0.38),
        ] {
            let c = add(at, add(scale(right, dx * size), scale(up, dy * size)));
            ellipsoid(b, c, [r * size; 3], 1, l, grey);
        }
        let base = add(at, scale(up, -size * 0.35));
        match w.fall() {
            scenery::weather::Fall::Rain => {
                for k in 0..5 {
                    let p = add(base, scale(right, (k as f32 - 2.0) * size * 0.25));
                    let q = add(p, scale(up, -size * 0.7));
                    streak(
                        b,
                        p,
                        q,
                        size * 0.06,
                        [150, 190, 255, 60],
                        [150, 190, 255, 230],
                    );
                }
            }
            scenery::weather::Fall::Snow => {
                for k in 0..5 {
                    let p = add(
                        base,
                        add(
                            scale(right, (k as f32 - 2.0) * size * 0.25),
                            scale(up, -size * (0.2 + 0.25 * (k % 2) as f32)),
                        ),
                    );
                    ellipsoid(
                        b,
                        p,
                        [size * 0.08; 3],
                        0,
                        l,
                        srgb(255, 255, 255).map(|x| x * 3.0),
                    );
                }
            }
            scenery::weather::Fall::None => {}
        }
    }
}

fn pins(b: &mut Builder, v: &View, sun: V3, l: &Light) {
    for (i, city) in CITIES.iter().enumerate() {
        let d = place(on_earth(city.lat, city.lon), v.spin);
        let selected = v.selected == Some(i);
        let foot = add(CENTER, scale(d, R * 0.99));
        let head = add(CENTER, scale(d, R * 1.1));
        let brass = srgb(196, 160, 82);
        cone(b, foot, head, 0.0007, 0.0005, 5, l, brass);
        let red = if selected {
            srgb(80, 230, 255).map(|c| c * 3.0)
        } else {
            srgb(200, 40, 36)
        };
        ellipsoid(b, head, [0.0026; 3], 1, l, red);
        let day = dot(d, sun) > 0.0;
        if let Some(Some(w)) = v.weather.get(i) {
            let size = if selected { 0.016 } else { 0.0085 };
            token(b, add(head, scale(d, size * 1.1)), d, size, w, l, day);
        }
        if selected {
            let ring = [80, 235, 255, 200];
            let segs = 20;
            let (e1, e2) = basis(d);
            for k in 0..segs {
                let a0 = k as f32 / segs as f32 * std::f32::consts::TAU;
                let a1 = (k + 1) as f32 / segs as f32 * std::f32::consts::TAU;
                let p = |a: f32| {
                    add(
                        add(CENTER, scale(d, R * 1.003)),
                        add(scale(e1, a.cos() * 0.007), scale(e2, a.sin() * 0.007)),
                    )
                };
                streak(b, p(a0), p(a1), 0.0012, ring, ring);
            }
        }
    }
}

fn basis(n: V3) -> (V3, V3) {
    let any = if n[1].abs() < 0.9 {
        [0.0, 1.0, 0.0]
    } else {
        [1.0, 0.0, 0.0]
    };
    let e1 = normalize(scenery::cross(any, n));
    (e1, scenery::cross(n, e1))
}

/// The wooden foot, the post and the brass half meridian that hold the globe.
fn stand(b: &mut Builder, l: &Light) {
    let wood = srgb(84, 54, 32);
    let brass = srgb(190, 150, 70);
    let bottom = -HALF[1] + 0.001;
    cone(
        b,
        [0.0, bottom, 0.0],
        [0.0, bottom + 0.012, 0.0],
        0.07,
        0.064,
        40,
        l,
        wood,
    );
    cone(
        b,
        [0.0, bottom + 0.012, 0.0],
        [0.0, bottom + 0.018, 0.0],
        0.03,
        0.022,
        24,
        l,
        wood,
    );
    let axis_dir = place([0.0, 1.0, 0.0], 0.0);
    let ring_r = R * 1.07;
    let south = add(CENTER, scale(axis_dir, -ring_r));
    cone(
        b,
        [0.0, bottom + 0.018, 0.0],
        [south[0], south[1], south[2]],
        0.004,
        0.003,
        12,
        l,
        brass,
    );
    // The meridian: a half circle in the plane of the axis, behind the globe.
    let side = normalize(scenery::cross(axis_dir, [0.0, 0.0, 1.0]));
    let segs = 40;
    for k in 0..segs {
        let a0 = k as f32 / segs as f32 * std::f32::consts::PI;
        let a1 = (k + 1) as f32 / segs as f32 * std::f32::consts::PI;
        let p = |a: f32| {
            add(
                CENTER,
                add(
                    scale(axis_dir, -a.cos() * ring_r),
                    scale(side, -a.sin() * ring_r),
                ),
            )
        };
        cone(b, p(a0), p(a1), 0.0028, 0.0028, 8, l, brass);
    }
    soft_shadow(b, [0.0, -HALF[1] + 0.0004, 0.0], 0.1, 0.1, 0.45);
}

/// The light the globe's own hardware is lit by: the room's.
fn room_light() -> Light {
    Light {
        sun_dir: normalize([-0.4, 0.8, 0.5]),
        sun: srgb(255, 244, 228).map(|c| c * 1.0),
        sky: srgb(200, 205, 215).map(|c| c * 0.5),
        ground: srgb(110, 100, 90).map(|c| c * 0.25),
    }
}

/// The sun's direction in the box: toward the point where it is overhead.
pub fn sun_dir(seconds: i64, spin: f32) -> V3 {
    let (lat, lon) = scenery::sun::subsolar(seconds);
    place(on_earth(lat, lon), spin)
}

pub fn info(v: &View) -> Option<(String, String)> {
    let i = v.selected?;
    let city = &CITIES[i];
    let w = v.weather.get(i).copied().flatten();
    let offset = w
        .map(|w| i64::from(w.utc_offset))
        .unwrap_or((city.lon / 15.0).round() as i64 * 3600);
    let s = (v.seconds + offset).rem_euclid(86_400);
    let time = format!("{:02}:{:02}", s / 3600, s / 60 % 60);
    let second = match w {
        Some(w) => format!("{}°  {time}", w.temperature.round() as i32),
        None => format!("...  {time}"),
    };
    Some((city.name.to_string(), second))
}

pub fn draw(v: &View) -> Builder {
    let mut b = Builder::new(HALF);
    let sun = sun_dir(v.seconds, v.spin);
    let l = room_light();
    if v.support == VolumeSupport::Resting {
        stand(&mut b, &l);
    }
    earth(&mut b, v, sun);
    pins(&mut b, v, sun, &l);
    clouds(&mut b, v, sun);
    // A thin blue haze of air around the planet.
    blob(
        &mut b,
        3,
        |d| add(CENTER, scale(d, R * 1.035)),
        |d, _, _| {
            let lit = (dot(d, sun) + 0.2).clamp(0.0, 1.0);
            to_srgb(srgb(110, 160, 255).map(|c| c * (0.3 + lit)), 0.08)
        },
    );
    if let Some((name, second)) = info(v) {
        let ink = [90, 235, 255, 255];
        dot_text(
            &mut b,
            [0.0, 0.158, 0.03],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            0.0032,
            &name,
            ink,
        );
        dot_text(
            &mut b,
            [0.0, 0.139, 0.03],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            0.0032,
            &second,
            ink,
        );
    }
    b
}

/// The city nearest the point `p` on the globe's surface, if one is near enough.
pub fn pick(p: V3, spin: f32) -> Option<usize> {
    let d = normalize(unplace(scenery::sub(p, CENTER), spin));
    CITIES
        .iter()
        .enumerate()
        .map(|(i, c)| (i, dot(on_earth(c.lat, c.lon), d)))
        .filter(|&(_, cos)| cos > 12f32.to_radians().cos())
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}

/// A coarse sphere for the pointer: an icosahedron a little larger than the globe.
fn collider() -> spatial::system::types::Collider {
    let (points, faces) = (*icosphere(1)).clone();
    spatial::system::types::Collider {
        positions: points
            .iter()
            .flat_map(|p| add(CENTER, scale(*p, R * 1.12)))
            .collect(),
        indices: faces.into_iter().flatten().collect(),
    }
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

/// Where a ray meets the vertical plane through the globe's middle, facing the ray.
fn on_plane(origin: V3, dir: V3) -> Option<f32> {
    (dir[2].abs() > 1e-4).then(|| {
        let t = -origin[2] / dir[2];
        origin[0] + dir[0] * t
    })
}

struct Drag {
    pointer: u32,
    start_x: f32,
    start_spin: f32,
    moved: bool,
    point: Option<V3>,
}

struct App {
    volume: Volume,
    support: VolumeSupport,
    spin: f32,
    selected: Option<usize>,
    drag: Option<Drag>,
    /// What the mesh last sent shows.
    drawn: Option<View>,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

impl App {
    fn view(&self) -> View {
        let weather = CITIES
            .iter()
            .map(|c| {
                weather::at(weather::Coordinates {
                    latitude: c.lat,
                    longitude: c.lon,
                })
                .map(to_weather)
            })
            .collect();
        let now = clock::now().seconds;
        View {
            spin: self.spin,
            seconds: now - now.rem_euclid(SUN_STEP),
            weather,
            selected: self.selected,
            support: self.support,
        }
    }

    /// Redraws only if the picture would change.
    fn draw(&mut self) {
        let view = self.view();
        if self.drawn.as_ref() == Some(&view) {
            return;
        }
        let (positions, normals, colors, indices) = draw(&view).finish();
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
        // Turn the user's own longitude to the front, or Japan's if it is not known.
        let lon = weather::here().map_or(139.7, |p| p.longitude);
        let mut app = App {
            volume,
            support: VolumeSupport::Floating,
            spin: -lon.to_radians(),
            selected: None,
            drag: None,
            drawn: None,
        };
        app.draw();
        APP.with_borrow_mut(|a| *a = Some(app));
    }

    fn on_pointer(_: PointerEvent) {}
}

impl VolumeApplication for Component {
    fn on_volume_pointer(e: VolumePointerEvent) {
        let o = [e.ray.origin.x, e.ray.origin.y, e.ray.origin.z];
        let d = [e.ray.direction.x, e.ray.direction.y, e.ray.direction.z];
        let point = e.point.map(|p| [p.x, p.y, p.z]);
        with_app(|app| match e.phase {
            PointerPhase::Down => {
                if let (Some(x), Some(_)) = (on_plane(o, d), point) {
                    app.drag = Some(Drag {
                        pointer: e.pointer_id,
                        start_x: x,
                        start_spin: app.spin,
                        moved: false,
                        point,
                    });
                }
            }
            PointerPhase::Move => {
                if let (Some(drag), Some(x)) = (app.drag.as_mut(), on_plane(o, d))
                    && drag.pointer == e.pointer_id
                {
                    let dx = x - drag.start_x;
                    if dx.abs() > 0.008 {
                        drag.moved = true;
                    }
                    if drag.moved {
                        app.spin = drag.start_spin + dx / R;
                        // Pointer moves come every frame; turn the drawn globe in steps.
                        let shown = app.drawn.as_ref().map_or(f32::MAX, |v| v.spin);
                        if (app.spin - shown).abs() >= SPIN_STEP {
                            app.draw();
                        }
                    }
                }
            }
            PointerPhase::Up => {
                if let Some(drag) = app.drag.take_if(|g| g.pointer == e.pointer_id) {
                    if !drag.moved {
                        app.selected = drag.point.and_then(|p| pick(p, app.spin));
                    }
                    // Shows the selection, or where the drag ended.
                    app.draw();
                }
            }
            PointerPhase::Cancel => {
                app.drag.take_if(|g| g.pointer == e.pointer_id);
            }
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
        with_app(|app| {
            if app.drag.as_ref().is_none_or(|d| !d.moved) {
                app.draw();
            }
        });
    }
}

export!(Component);

#[cfg(test)]
mod tests {
    use super::*;

    fn view(support: VolumeSupport) -> View {
        View {
            spin: -139.7f32.to_radians(),
            seconds: 1_797_822_000,
            weather: CITIES
                .iter()
                .enumerate()
                .map(|(i, _)| {
                    let all = [
                        Condition::Clear,
                        Condition::Rain,
                        Condition::Snow,
                        Condition::Cloudy,
                        Condition::Thunderstorm,
                    ];
                    Some(Weather::sample(all[i % all.len()]))
                })
                .collect(),
            selected: Some(0),
            support,
        }
    }

    #[test]
    fn the_land_mask_knows_the_continents() {
        assert!(land_cell(48.0, 2.0), "France");
        assert!(land_cell(-25.0, 134.0), "Australia");
        assert!(land_cell(36.0, 138.5), "Honshu");
        assert!(land_cell(-80.0, 0.0), "Antarctica");
        assert!(!land_cell(0.0, -150.0), "Pacific");
        assert!(!land_cell(30.0, -40.0), "Atlantic");
        assert!(!land_cell(85.0, 0.0), "Arctic Ocean");
    }

    #[test]
    fn placing_and_unplacing_round_trip() {
        for spin in [0.0, 1.0, -2.5] {
            let v = on_earth(35.0, 139.0);
            let back = unplace(place(v, spin), spin);
            assert!((0..3).all(|i| (back[i] - v[i]).abs() < 1e-5));
        }
        // Spun by minus its longitude, a place faces the front, tilted with the axis.
        let front = place(on_earth(0.0, 139.7), -139.7f32.to_radians());
        assert!(front[2] > 0.99);
    }

    #[test]
    fn tapping_a_city_picks_it() {
        let spin = 0.3;
        let p = add(CENTER, scale(place(on_earth(51.0, 0.0), spin), R));
        assert_eq!(pick(p, spin).map(|i| CITIES[i].name), Some("LONDON"));
        let ocean = add(CENTER, scale(place(on_earth(-50.0, -120.0), spin), R));
        assert_eq!(pick(ocean, spin), None);
    }

    #[test]
    fn every_globe_fits_the_box() {
        for s in [VolumeSupport::Floating, VolumeSupport::Resting] {
            let (p, n, col, idx) = draw(&view(s)).finish();
            let verts = p.len() / 3;
            assert!(verts <= 65_536 && idx.len() / 3 <= 65_536, "{verts}");
            assert!(p.chunks(3).all(|v| (0..3).all(|i| v[i].abs() <= HALF[i])));
            assert!(idx.iter().all(|&i| (i as usize) < verts));
            assert_eq!(col.len(), verts * 4);
            assert!(n.iter().all(|&x| x == 0.0));
        }
    }

    #[test]
    fn the_night_side_is_dark() {
        let sun = sun_dir(1_797_822_000, 0.0);
        let land = srgb(60, 100, 50);
        let day = sunlit(land, sun, sun);
        let night = sunlit(land, scale(sun, -1.0), sun);
        assert!(day[1] > 10.0 * night[1]);
    }

    #[test]
    fn the_selected_city_is_shown_above() {
        let (name, second) = info(&view(VolumeSupport::Floating)).unwrap();
        assert_eq!(name, "TOKYO");
        assert!(second.starts_with("24°  12:00"), "{second}");
    }

    #[test]
    fn the_collider_is_small_enough() {
        assert!(collider().indices.len() / 3 <= 256);
    }
}
