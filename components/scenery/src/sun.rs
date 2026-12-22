//! Where the sun is: a low-precision solar position, good to a fraction of a degree,
//! which is far more than a picture needs.

use std::f32::consts::PI;

/// The point on Earth where the sun is overhead at `unix_seconds`, as (latitude,
/// longitude) in degrees.
pub fn subsolar(unix_seconds: i64) -> (f32, f32) {
    // Days since J2000.0 (2000-01-01T12:00Z).
    let d = (unix_seconds as f64 - 946_728_000.0) / 86_400.0;
    let g = (357.529 + 0.985_600_28 * d).to_radians();
    let q = 280.459 + 0.985_647_36 * d;
    let l = (q + 1.915 * g.sin() + 0.020 * (2.0 * g).sin()).to_radians();
    let e = (23.439 - 0.000_000_36 * d).to_radians();
    let declination = (e.sin() * l.sin()).asin();
    let ra = (e.cos() * l.sin()).atan2(l.cos());
    // Equation of time, in degrees of rotation.
    let eot = (q.to_radians() - ra).to_degrees();
    let eot = (eot + 180.0).rem_euclid(360.0) - 180.0;
    let utc_hours = (unix_seconds as f64).rem_euclid(86_400.0) / 3600.0;
    let lon = -15.0 * (utc_hours - 12.0) - eot;
    let lon = (lon + 180.0).rem_euclid(360.0) - 180.0;
    (declination.to_degrees() as f32, lon as f32)
}

/// The sun seen from (`lat`, `lon`) at `unix_seconds`: its elevation above the horizon
/// and its azimuth clockwise from north, both in radians.
pub fn position(unix_seconds: i64, lat: f32, lon: f32) -> (f32, f32) {
    let (slat, slon) = subsolar(unix_seconds);
    let (p, s) = (lat.to_radians(), slat.to_radians());
    let h = (lon - slon).to_radians();
    let elevation = (p.sin() * s.sin() + p.cos() * s.cos() * h.cos())
        .clamp(-1.0, 1.0)
        .asin();
    let azimuth = (-h.sin()).atan2(p.cos() * s.tan() - p.sin() * h.cos());
    (elevation, azimuth.rem_euclid(2.0 * PI))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: f32, b: f32, tol: f32) -> bool {
        (a - b).abs() < tol
    }

    #[test]
    fn solstice_and_equinox_declination() {
        // 2026-06-21T12:00Z and 2026-03-20T12:00Z.
        assert!(near(subsolar(1_782_043_200).0, 23.44, 0.3));
        assert!(near(subsolar(1_774_008_000).0, 0.0, 0.6));
    }

    #[test]
    fn the_sun_is_overhead_near_greenwich_at_noon_utc() {
        let (_, lon) = subsolar(1_774_008_000);
        assert!(near(lon, 0.0, 3.0));
    }

    #[test]
    fn tokyo_noon_is_high_and_midnight_is_below_the_horizon() {
        // 2026-12-21: noon JST is 03:00Z.
        let noon = 1_797_822_000;
        let (e, az) = position(noon, 35.7, 139.7);
        assert!(
            e.to_degrees() > 25.0 && e.to_degrees() < 35.0,
            "{}",
            e.to_degrees()
        );
        assert!(near(az.to_degrees(), 180.0, 12.0), "{}", az.to_degrees());
        let (night, _) = position(noon + 12 * 3600, 35.7, 139.7);
        assert!(night < 0.0);
    }
}
