//! Motion: springs that carry a finger's speed into the animation that follows it,
//! a finger-speed estimate, and the rubber band past the end of a scroll.

use std::collections::VecDeque;

use crate::geom::Rect;

/// How a spring moves: `response` is roughly how long it takes to get there, in seconds,
/// and `damping` is 1 for no overshoot and less for a little bounce.
#[derive(Clone, Copy, Debug)]
pub struct Feel {
    stiffness: f32,
    friction: f32,
}

impl Feel {
    pub const fn new(response: f32, damping: f32) -> Feel {
        let w = 2.0 * std::f32::consts::PI / response;
        Feel {
            stiffness: w * w,
            friction: 2.0 * damping * w,
        }
    }
}

/// Opening and closing apps, cards and tiles moving into place: quick, barely overshooting.
pub const CARD: Feel = Feel::new(0.42, 0.86);
/// A tile sinking under a finger and coming back.
pub const PRESS: Feel = Feel::new(0.2, 1.0);
/// Pages and the card strip settling on a stop.
pub const SCROLL: Feel = Feel::new(0.45, 1.0);

/// Integration step. Fixed and short so a slow frame does not make a spring explode.
const STEP: f32 = 1.0 / 240.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Spring {
    pub pos: f32,
    pub vel: f32,
}

impl Spring {
    pub const fn at(pos: f32) -> Spring {
        Spring { pos, vel: 0.0 }
    }

    /// Moves `dt` seconds toward `target`. Close enough and slow enough, it stops there.
    pub fn step(&mut self, target: f32, feel: Feel, dt: f32) {
        let mut left = dt;
        while left > 0.0 {
            let h = left.min(STEP);
            let a = -feel.stiffness * (self.pos - target) - feel.friction * self.vel;
            self.vel += a * h;
            self.pos += self.vel * h;
            left -= h;
        }
        if (self.pos - target).abs() < 0.25 && self.vel.abs() < 4.0 {
            *self = Spring::at(target);
        }
    }

    pub fn resting_at(&self, target: f32) -> bool {
        self.pos == target && self.vel == 0.0
    }
}

/// A rectangle animated by its center and size, so it grows and shrinks about its middle.
#[derive(Clone, Copy, Debug, Default)]
pub struct RectSpring {
    cx: Spring,
    cy: Spring,
    w: Spring,
    h: Spring,
}

impl RectSpring {
    pub fn at(r: Rect) -> RectSpring {
        RectSpring {
            cx: Spring::at(r.cx()),
            cy: Spring::at(r.cy()),
            w: Spring::at(r.w),
            h: Spring::at(r.h),
        }
    }

    pub fn rect(&self) -> Rect {
        Rect::around(
            self.cx.pos,
            self.cy.pos,
            self.w.pos.max(0.0),
            self.h.pos.max(0.0),
        )
    }

    pub fn step(&mut self, to: Rect, feel: Feel, dt: f32) {
        self.cx.step(to.cx(), feel, dt);
        self.cy.step(to.cy(), feel, dt);
        self.w.step(to.w, feel, dt);
        self.h.step(to.h, feel, dt);
    }

    /// Put where a finger has it, moving at the finger's speed in pixels per second.
    pub fn hold(&mut self, r: Rect, (vx, vy): (f32, f32)) {
        *self = RectSpring::at(r);
        self.cx.vel = vx;
        self.cy.vel = vy;
    }

    /// Slid along with a scroll, without animating.
    pub fn shift(&mut self, dx: f32) {
        self.cx.pos += dx;
    }

    pub fn resting_at(&self, r: Rect) -> bool {
        self.cx.resting_at(r.cx())
            && self.cy.resting_at(r.cy())
            && self.w.resting_at(r.w)
            && self.h.resting_at(r.h)
    }
}

/// How far back the speed of a finger is measured, in milliseconds.
const WINDOW_MS: f64 = 100.0;

/// A finger's recent positions, for its speed when it lets go.
#[derive(Clone, Debug, Default)]
pub struct Velocity {
    samples: VecDeque<(f64, f32, f32)>,
}

impl Velocity {
    pub fn push(&mut self, t: f64, (x, y): (f32, f32)) {
        if let Some(&(last, ..)) = self.samples.back()
            && last >= t
        {
            // Several samples in one frame: keep the latest position for that time.
            self.samples.pop_back();
        }
        self.samples.push_back((t, x, y));
        while self.samples.len() > 2 && self.samples.front().is_some_and(|s| t - s.0 > WINDOW_MS) {
            self.samples.pop_front();
        }
    }

    /// Pixels per second across and down. A finger that stopped before letting go has
    /// no speed.
    pub fn get(&self) -> (f32, f32) {
        let (Some(&(t0, x0, y0)), Some(&(t1, x1, y1))) =
            (self.samples.front(), self.samples.back())
        else {
            return (0.0, 0.0);
        };
        let dt = ((t1 - t0) / 1000.0) as f32;
        if dt <= 0.0 || t1 - t0 > 2.0 * WINDOW_MS {
            return (0.0, 0.0);
        }
        ((x1 - x0) / dt, (y1 - y0) / dt)
    }
}

/// Where a scroll at `pos` goes past `lo..=hi` when a finger pulls it there: further out
/// it moves less and less, and never more than `dim`.
pub fn rubber(pos: f32, lo: f32, hi: f32, dim: f32) -> f32 {
    let band = |over: f32| (1.0 - 1.0 / (over * 0.55 / dim + 1.0)) * dim;
    if pos < lo {
        lo - band(lo - pos)
    } else if pos > hi {
        hi + band(pos - hi)
    } else {
        pos
    }
}

/// Where something let go at `pos` with speed `vel` would coast to.
pub fn coast(pos: f32, vel: f32) -> f32 {
    pos + vel * 0.25
}
