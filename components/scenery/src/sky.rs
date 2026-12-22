//! The colour of the sky and of the light it gives, from the sun's height and the weather.

use crate::{Light, Linear, V3, Weather, mix, normalize, srgb};

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// How much daylight there is, from 0 (night) to 1 (day), for a sun `elevation` radians
/// above the horizon. Twilight lasts until the sun is about 6° below it.
pub fn daylight(elevation: f32) -> f32 {
    smoothstep(-0.10, 0.12, elevation)
}

/// How golden the light is: strongest with the sun on the horizon.
pub fn golden(elevation: f32) -> f32 {
    (1.0 - (elevation.abs() / 0.22)).clamp(0.0, 1.0)
}

#[derive(Clone, Copy, Debug)]
pub struct Sky {
    pub zenith: Linear,
    pub horizon: Linear,
    /// The colour around the sun, blended in near it.
    pub glow: Linear,
    /// The sun's disc, or the moon's at night.
    pub disc: Linear,
    /// How many stars show, from 0 to 1.
    pub stars: f32,
    /// How much of the sun or moon shows through the clouds, from 0 to 1.
    pub clear: f32,
}

pub fn sky(elevation: f32, w: &Weather) -> Sky {
    let day = daylight(elevation);
    let gold = golden(elevation) * (1.0 - w.cloudiness() * 0.7);
    let night_z = srgb(5, 9, 22);
    let night_h = srgb(16, 24, 46);
    let mut zenith = mix(night_z, srgb(46, 104, 196), day);
    let mut horizon = mix(night_h, srgb(170, 202, 234), day);
    horizon = mix(horizon, srgb(246, 150, 82), gold * 0.85);
    zenith = mix(zenith, srgb(58, 70, 130), gold * 0.5);
    // Clouds grey the whole sky out, darker the stormier.
    let grey_day = mix(srgb(172, 178, 188), srgb(66, 70, 80), w.gloom());
    let grey = mix(srgb(14, 16, 22), grey_day, day);
    let cover = smoothstep(0.35, 0.95, w.cloudiness());
    zenith = mix(zenith, mix(grey, srgb(0, 0, 0), 0.08), cover);
    horizon = mix(horizon, grey, cover);
    if matches!(w.condition, crate::Condition::Fog) {
        let fog = mix(srgb(20, 22, 26), srgb(196, 200, 204), day);
        zenith = mix(zenith, fog, 0.8);
        horizon = mix(horizon, fog, 0.9);
    }
    let glow = mix(srgb(255, 236, 200), srgb(255, 160, 90), gold);
    let disc = if day > 0.2 {
        mix(srgb(255, 250, 235), srgb(255, 190, 120), gold)
    } else {
        srgb(232, 230, 214)
    };
    Sky {
        zenith,
        horizon,
        glow,
        disc,
        stars: (1.0 - smoothstep(-0.2, -0.05, elevation)) * (1.0 - cover),
        clear: 1.0 - smoothstep(0.55, 0.85, w.cloudiness()),
    }
}

/// The colour of the sky at `height` from 0 (horizon) to 1 (zenith), `near_sun` from 0
/// (far from it) to 1 (right by it).
pub fn gradient(s: &Sky, height: f32, near_sun: f32) -> Linear {
    let h = height.clamp(0.0, 1.0).powf(0.6);
    let base = mix(s.horizon, s.zenith, h);
    mix(base, s.glow, near_sun * near_sun * 0.6 * s.clear)
}

/// The light a scene under this sky is lit by. `toward_sun` is the sun's direction in
/// the scene; at night the moon stands in for it, much dimmer and bluer.
pub fn light(elevation: f32, toward_sun: V3, w: &Weather) -> Light {
    let s = sky(elevation, w);
    let day = daylight(elevation);
    let gold = golden(elevation);
    let shade = 1.0 - 0.85 * smoothstep(0.3, 0.95, w.cloudiness());
    let sun_color = mix(srgb(255, 246, 228), srgb(255, 170, 100), gold);
    let strength = 2.6 * smoothstep(-0.03, 0.2, elevation) * shade;
    let moon = 0.18 * (1.0 - day) * shade;
    let sun = if strength > moon {
        sun_color.map(|c| c * strength)
    } else {
        srgb(150, 170, 220).map(|c| c * moon)
    };
    // A sun under the horizon lights from just above it, as the moon would.
    let mut dir = toward_sun;
    if dir[1] < 0.15 {
        dir[1] = if day > 0.1 { dir[1].max(0.05) } else { 0.6 };
    }
    let lift = 0.25 + 0.75 * day;
    Light {
        sun_dir: normalize(dir),
        sun,
        sky: mix(s.zenith, s.horizon, 0.4).map(|c| c * 1.5 * lift + 0.01),
        ground: srgb(70, 62, 52).map(|c| c * 0.35 * lift + 0.004),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Condition;

    fn luma(c: Linear) -> f32 {
        0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
    }

    #[test]
    fn noon_is_bright_blue_and_midnight_is_dark() {
        let w = Weather::sample(Condition::Clear);
        let noon = sky(1.0, &w);
        let night = sky(-0.8, &w);
        assert!(noon.zenith[2] > noon.zenith[0]);
        assert!(luma(noon.zenith) > 10.0 * luma(night.zenith));
        assert!(night.stars > 0.9 && noon.stars < 0.01);
    }

    #[test]
    fn sunsets_are_warm_at_the_horizon() {
        let s = sky(0.01, &Weather::sample(Condition::Clear));
        assert!(s.horizon[0] > s.horizon[2]);
    }

    #[test]
    fn storms_are_grey_and_hide_the_sun() {
        let s = sky(1.0, &Weather::sample(Condition::Thunderstorm));
        let spread = s.zenith.iter().cloned().fold(0.0, f32::max)
            - s.zenith.iter().cloned().fold(1.0, f32::min);
        assert!(spread < 0.05 && s.clear < 0.1);
    }

    #[test]
    fn overcast_light_is_dimmer_than_sunshine() {
        let up = [0.3, 0.8, 0.5];
        let sunny = light(0.9, up, &Weather::sample(Condition::Clear));
        let grey = light(0.9, up, &Weather::sample(Condition::Rain));
        assert!(luma(sunny.sun) > 3.0 * luma(grey.sun));
    }
}
