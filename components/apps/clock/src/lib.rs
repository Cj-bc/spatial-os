use std::cell::RefCell;

use exports::spatial::system::application::Guest as Application;
use exports::spatial::system::ticker::Guest as Ticker;
use gfx::{Canvas, Rect, text_width};
use spatial::system::clock;
use spatial::system::surfaces::Window;
use spatial::system::types::PointerEvent;

wit_bindgen::generate!({ world: "timed-app", path: "../../../wit" });

const SIZE: u32 = 256;
const BACKGROUND: gfx::Rgba = [20, 24, 32, 255];
const TIME_COLOR: gfx::Rgba = [240, 240, 240, 255];
const DATE_COLOR: gfx::Rgba = [150, 170, 200, 255];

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

struct Clock {
    window: Window,
}

thread_local! {
    static APP: RefCell<Option<Clock>> = const { RefCell::new(None) };
}

impl Clock {
    fn draw(&self) {
        let now = local_now();
        let mut c = Canvas::new(SIZE, SIZE);
        c.fill(Rect::new(0, 0, SIZE, SIZE), BACKGROUND);
        let time = now.time_text();
        c.text((SIZE - text_width(&time, 7)) / 2, 76, 7, &time, TIME_COLOR);
        let date = now.date_text();
        c.text((SIZE - text_width(&date, 5)) / 2, 148, 5, &date, DATE_COLOR);
        self.window.update(&c.pixels);
    }
}

struct Component;

impl Application for Component {
    fn init() {
        let app = Clock {
            window: Window::new(SIZE, SIZE),
        };
        app.draw();
        APP.with_borrow_mut(|a| *a = Some(app));
    }

    /// The clock has no controls.
    fn on_pointer(_: PointerEvent) {}
}

impl Ticker for Component {
    fn tick() {
        APP.with_borrow(|a| {
            if let Some(app) = a {
                app.draw();
            }
        });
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
}
