//! The water: drops that fall, run along the room's surfaces and push each other apart there,
//! so that a stream spreads over a table and runs off its edge. Everything here is in the
//! scan's coordinates, metres fixed to the room, so moving the volume does not stir it.
//!
//! Drops keep their distance by double density relaxation (Clavet, Beaudoin and Poulin,
//! "Particle-based Viscoelastic Fluid Simulation", 2005): each looks at how crowded it is
//! and moves its neighbours and itself to even that out.

use contact::{Field, Pose, THICKNESS, V3, add, dot, len, scale, sub};

/// Seconds the water moves on at a time.
const STEP: f32 = 1.0 / 60.0;
/// Steps made up for in one frame. Below 20 frames a second the water runs slower instead.
const MAX_STEPS: u32 = 3;
const GRAVITY: f32 = 9.8;
/// Drops let out per second while the tap is open.
pub const RATE: f32 = 100.0;
/// Seconds until a drop has dried up. With `RATE`, this bounds how many there are.
pub const LIFE: f32 = 10.0;
/// How far from a surface a drop's middle comes to rest.
pub const RADIUS: f32 = 0.012;
/// The speed drops leave the tap at.
const OUTFLOW: f32 = 0.5;
/// How much of its speed a drop on a surface loses per second.
const DRAG: f32 = 2.0;
/// Fast enough for a fall through any volume, slow enough to be checked for contact.
const MAX_SPEED: f32 = 8.0;

/// How far apart two drops still push each other.
const REACH: f32 = 0.06;
/// The crowding drops settle at.
const REST: f32 = 2.5;
/// Metres per step that crowding moves a neighbour, for all drops and for close ones.
const PUSH: f32 = 0.0004;
const CLOSE_PUSH: f32 = 0.0008;
/// How strongly drops with room to spare pull together, as a share of `PUSH`. A little
/// keeps a puddle in one piece; more would draw it into beads.
const PULL: f32 = 0.3;
/// The furthest crowding moves a drop in one step.
const MAX_PUSH: f32 = 0.015;

#[derive(Clone, Debug)]
pub struct Drop {
    pub at: V3,
    pub velocity: V3,
    pub age: f32,
    /// The normal of the surface it is on.
    pub on: Option<V3>,
    pushed: V3,
}

#[derive(Default)]
pub struct Water {
    drops: Vec<Drop>,
    /// Time not yet simulated, less than a step.
    pub left: f32,
    /// The part of a drop the tap has let out so far.
    due: f32,
    noise: Noise,
    near: Near,
}

impl Water {
    pub fn drops(&self) -> &[Drop] {
        &self.drops
    }

    /// Moves on by `elapsed` seconds. `tap` is where water comes out, if it is open.
    pub fn advance(&mut self, elapsed: f32, field: &Field, tap: Option<V3>) {
        self.left = (self.left + elapsed).min(STEP * MAX_STEPS as f32 + STEP / 2.0);
        while self.left >= STEP {
            self.left -= STEP;
            if let Some(tap) = tap {
                self.pour(tap);
            }
            self.step(field);
        }
    }

    /// Forgets the drops `keep` is false for.
    pub fn retain(&mut self, keep: impl Fn(&Drop) -> bool) {
        self.drops.retain(keep);
    }

    /// Restates every drop for a new scan, given where the volume is in both.
    pub fn rebase(&mut self, old: &Pose, new: &Pose) {
        let turn = |v: V3| new.turn(old.turn_back(v));
        for d in &mut self.drops {
            d.at = new.to_scan(old.to_local(d.at));
            d.velocity = turn(d.velocity);
            d.on = d.on.map(turn);
        }
    }

    fn pour(&mut self, tap: V3) {
        self.due += RATE * STEP;
        while self.due >= 1.0 {
            self.due -= 1.0;
            let mut jitter = |size: f32| (self.noise.next() - 0.5) * size;
            let at = add(tap, [jitter(0.012), jitter(0.006), jitter(0.012)]);
            let velocity = [jitter(0.06), -OUTFLOW, jitter(0.06)];
            self.drops.push(Drop {
                at,
                velocity,
                age: 0.0,
                on: None,
                pushed: [0.0; 3],
            });
        }
    }

    fn step(&mut self, field: &Field) {
        self.drops.retain_mut(|d| {
            d.age += STEP;
            d.age < LIFE
        });
        let start: Vec<V3> = self.drops.iter().map(|d| d.at).collect();
        for d in &mut self.drops {
            d.velocity[1] -= GRAVITY * STEP;
            let speed = len(d.velocity);
            if speed > MAX_SPEED {
                d.velocity = scale(d.velocity, MAX_SPEED / speed);
            }
            d.on = None;
            slide(d, scale(d.velocity, STEP), field);
        }
        self.spread();
        for (d, start) in self.drops.iter_mut().zip(start) {
            let push = d.pushed;
            slide(d, push, field);
            // Where the drop got to says how fast it is: what a surface stopped is gone.
            d.velocity = scale(sub(d.at, start), 1.0 / STEP);
            if d.on.is_some() {
                d.velocity = scale(d.velocity, 1.0 - DRAG * STEP);
            }
        }
    }

    /// Works out how far crowding pushes every drop that is on a surface. Falling drops keep
    /// together as a stream.
    fn spread(&mut self) {
        self.near.fill(&self.drops);
        for d in &mut self.drops {
            d.pushed = [0.0; 3];
        }
        // Each neighbour as its number, the way to it, and how close it is from 0 to 1.
        let mut around: Vec<(usize, V3, f32)> = Vec::new();
        for i in 0..self.drops.len() {
            if self.drops[i].on.is_none() {
                continue;
            }
            around.clear();
            let at = self.drops[i].at;
            let (mut crowding, mut close_crowding) = (0.0, 0.0);
            self.near.each(at, |j| {
                let way = sub(self.drops[j].at, at);
                let d2 = dot(way, way);
                // Two drops in the very same place have no way apart; motion parts them.
                if j == i || d2 >= REACH * REACH || d2 < 1e-12 {
                    return;
                }
                let d = d2.sqrt();
                let close = 1.0 - d / REACH;
                crowding += close * close;
                close_crowding += close * close * close;
                around.push((j, scale(way, 1.0 / d), close));
            });
            let push = (PUSH * (crowding - REST)).max(-PULL * PUSH);
            let close_push = CLOSE_PUSH * close_crowding;
            for &(j, way, close) in &around {
                let by = scale(way, (push * close + close_push * close * close) / 2.0);
                self.drops[j].pushed = add(self.drops[j].pushed, by);
                self.drops[i].pushed = sub(self.drops[i].pushed, by);
            }
        }
        for d in &mut self.drops {
            let by = len(d.pushed);
            if by > MAX_PUSH {
                d.pushed = scale(d.pushed, MAX_PUSH / by);
            }
        }
    }
}

/// Moves a drop by `way`, along any surface it meets instead of through it.
fn slide(d: &mut Drop, way: V3, field: &Field) {
    // Short enough pieces that none of them crosses the depth a surface can be felt at.
    let pieces = (len(way) / (THICKNESS / 2.0)).ceil().max(1.0);
    let mut piece = scale(way, 1.0 / pieces);
    for _ in 0..pieces as u32 {
        d.at = add(d.at, piece);
        if let Some(c) = field.contact(d.at, RADIUS) {
            d.at = add(d.at, scale(c.normal, RADIUS - c.distance));
            piece = sub(piece, scale(c.normal, dot(piece, c.normal).min(0.0)));
            d.on = Some(c.normal);
        }
    }
}

/// Finds the drops on surfaces around a point: a table of short lists, by the cell of side
/// `REACH` they are in. Different cells can share a list.
#[derive(Default)]
struct Near {
    first: Vec<u32>,
    entries: Vec<Entry>,
}
struct Entry {
    cell: [i32; 3],
    drop: u32,
    next: u32,
}
/// A power of two, a few times as many as there are drops.
const LISTS: usize = 4096;
const END: u32 = u32::MAX;

impl Near {
    fn cell(p: V3) -> [i32; 3] {
        p.map(|x| (x / REACH).floor() as i32)
    }
    fn list([x, y, z]: [i32; 3]) -> usize {
        let mixed =
            x.wrapping_mul(73_856_093) ^ y.wrapping_mul(19_349_663) ^ z.wrapping_mul(83_492_791);
        mixed as u32 as usize & (LISTS - 1)
    }

    fn fill(&mut self, drops: &[Drop]) {
        self.first.clear();
        self.first.resize(LISTS, END);
        self.entries.clear();
        for (i, d) in drops.iter().enumerate().filter(|(_, d)| d.on.is_some()) {
            let cell = Near::cell(d.at);
            let first = &mut self.first[Near::list(cell)];
            self.entries.push(Entry {
                cell,
                drop: i as u32,
                next: *first,
            });
            *first = self.entries.len() as u32 - 1;
        }
    }

    /// Calls `f` once with every such drop in the cell of `p` and those around it, which
    /// takes in all within `REACH`.
    fn each(&self, p: V3, mut f: impl FnMut(usize)) {
        let [x, y, z] = Near::cell(p);
        for k in 0..27 {
            let cell = [x + k % 3 - 1, y + k / 3 % 3 - 1, z + k / 9 - 1];
            let mut i = self.first[Near::list(cell)];
            while i != END {
                let entry = &self.entries[i as usize];
                if entry.cell == cell {
                    f(entry.drop as usize);
                }
                i = entry.next;
            }
        }
    }
}

/// Numbers from 0 to 1 that look random, the same ones in every run (xorshift32).
struct Noise(u32);
impl Default for Noise {
    fn default() -> Self {
        Noise(0x9e37_79b9)
    }
}
impl Noise {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 as f32 / u32::MAX as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use contact::Side;

    const TAP: V3 = [0.0, 0.4, 0.0];
    const TABLE: f32 = -0.2;
    const FLOOR: f32 = -0.9;

    /// A table 0.6 m wide and deep over a floor.
    fn room() -> Field {
        let mut field = Field::new([1.0; 3]);
        let (w, y) = (0.3, TABLE);
        let top = [-w, y, w, w, y, w, w, y, -w, -w, y, -w];
        field.add(&top, &[0, 1, 2, 0, 2, 3], Side::Top);
        field.add_floor(FLOOR);
        field
    }

    /// `seconds` at 72 frames a second.
    fn run(water: &mut Water, field: &Field, tap: Option<V3>, seconds: f32) {
        for _ in 0..(seconds * 72.0) as u32 {
            water.advance(1.0 / 72.0, field, tap);
        }
    }

    fn over_table(d: &Drop) -> bool {
        d.at[0].abs() < 0.29 && d.at[2].abs() < 0.29
    }

    #[test]
    fn water_lands_on_the_table_spreads_and_runs_off_its_edge_to_the_floor() {
        let (field, mut water) = (room(), Water::default());
        run(&mut water, &field, Some(TAP), 1.0);
        let on_table = |w: &Water| {
            w.drops()
                .iter()
                .filter(|d| over_table(d) && d.on.is_some())
                .count()
        };
        assert!(on_table(&water) > 40, "{} on the table", on_table(&water));
        assert!(
            water.drops().iter().all(|d| d.at[1] > TABLE),
            "none on the floor yet"
        );

        run(&mut water, &field, Some(TAP), 7.0);
        let on_floor = water
            .drops()
            .iter()
            .filter(|d| d.at[1] < FLOOR + 0.05)
            .count();
        assert!(on_floor > 100, "{on_floor} on the floor");
        assert!(on_table(&water) > 100, "{} on the table", on_table(&water));
        // Every drop on the floor went round the table, none through it.
        for d in water.drops() {
            assert!(d.at[1] > FLOOR, "through the floor: {d:?}");
            let inside = d.at[0].abs() < 0.25 && d.at[2].abs() < 0.25;
            assert!(
                !(inside && d.at[1] < TABLE && d.at[1] > FLOOR + 0.2),
                "through the table: {d:?}"
            );
        }
    }

    #[test]
    fn water_on_a_table_covers_it_instead_of_piling_up() {
        let (field, mut water) = (room(), Water::default());
        run(&mut water, &field, Some(TAP), 4.0);
        run(&mut water, &field, None, 1.0);
        let on: Vec<_> = water.drops().iter().filter(|d| over_table(d)).collect();
        let spread = on
            .iter()
            .map(|d| d.at[0].hypot(d.at[2]))
            .fold(0.0, f32::max);
        assert!(spread > 0.25, "only {spread} m wide");
        let high = on.iter().map(|d| d.at[1] - TABLE).fold(0.0, f32::max);
        assert!(high < 0.05, "{high} m deep");
        let fast = on.iter().map(|d| len(d.velocity)).sum::<f32>() / on.len() as f32;
        assert!(fast < 0.2, "still running at {fast} m/s");
    }

    #[test]
    fn falling_water_keeps_together() {
        let (field, mut water) = (Field::new([1.0; 3]), Water::default());
        run(&mut water, &field, Some([0.0; 3]), 0.4);
        let far = |d: &Drop| d.at[0].hypot(d.at[2]);
        assert!(water.drops().iter().any(|d| d.at[1] < -0.8));
        assert!(water.drops().iter().all(|d| far(d) < 0.03));
    }

    #[test]
    fn water_dries_up_after_the_tap_is_closed() {
        let (field, mut water) = (room(), Water::default());
        run(&mut water, &field, Some(TAP), 2.0);
        let count = water.drops().len();
        assert!((190..=210).contains(&count), "{count} drops in 2 s");
        run(&mut water, &field, None, LIFE + 0.1);
        assert_eq!(water.drops().len(), 0);
    }

    #[test]
    fn the_fastest_drops_do_not_pass_through_a_surface_at_any_frame_rate() {
        for elapsed in [1.0 / 120.0, 1.0 / 60.0, 0.1] {
            let mut water = Water::default();
            let field = room();
            for k in 0..40 {
                water.drops.push(Drop {
                    at: [0.0, 0.5 + k as f32 * 0.011, 0.0],
                    velocity: [0.0, -MAX_SPEED, 0.0],
                    age: 0.0,
                    on: None,
                    pushed: [0.0; 3],
                });
            }
            for _ in 0..(0.4 / elapsed) as u32 {
                water.advance(elapsed, &field, None);
            }
            assert!(
                water.drops().iter().all(|d| d.at[1] > TABLE),
                "at {elapsed} s a frame"
            );
        }
    }

    #[test]
    fn a_new_scan_leaves_every_drop_where_it_was() {
        let (field, mut water) = (room(), Water::default());
        run(&mut water, &field, Some(TAP), 0.5);
        let half = std::f32::consts::FRAC_1_SQRT_2;
        let old = Pose {
            position: [0.2, 0.0, 0.1],
            orientation: [0.0, half, 0.0, half],
            scale: 1.5,
        };
        let new = Pose {
            position: [0.0; 3],
            orientation: [0.0, 0.0, 0.0, 1.0],
            scale: 1.5,
        };
        let before: Vec<_> = water.drops().to_vec();
        water.rebase(&old, &new);
        for (a, b) in before.iter().zip(water.drops()) {
            assert!(len(sub(old.to_local(a.at), new.to_local(b.at))) < 1e-4);
            assert!((len(a.velocity) - len(b.velocity)).abs() < 1e-3);
            assert!(
                (a.velocity[1] - b.velocity[1]).abs() < 1e-3,
                "down stays down"
            );
        }
    }
}
