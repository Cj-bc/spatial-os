//! A todo list as a small planetary system. "Now" is the glowing core, and each task is a
//! planet on a ring around it: the nearer the ring, the sooner the task is due. Overdue
//! tasks fall in close to the core and pulse; tasks due today, this week and later go
//! round on the rings beyond, slower the further out. The rings are tilted toward the
//! viewer so they read as ellipses from in front.
//!
//! Pressing a planet picks it, and its full title shows above the system. Pressing the
//! picked planet again finishes it, and it drifts out and fades. Dragging a planet to
//! another ring changes when it is due. Pressing the core opens a keyboard panel for a
//! new task due today. The list is saved after every change.

use std::cell::RefCell;
use std::f32::consts::TAU;

use exports::spatial::system::application::Guest as Application;
use exports::spatial::system::ticker::Guest as Ticker;
use exports::spatial::system::volume_application::Guest as VolumeApplication;
use gfx::Phase;
use spatial::system::types::{
    Collider, PointerEvent, PointerPhase, Vec3, VolumePointerEvent, VolumeSupport,
};
use spatial::system::volumes::{Mesh, Volume};
use spatial::system::{clock, storage, surfaces::Window};
use todo::date::{Day, local_day, month_day, weekday};
use todo::keyboard::{self, Keyboard, Outcome};
use todo::mesh::{MeshData, V3, add, dot, fit, ray_plane, scale, sub, text_width};
use todo::{Bucket, List, Task};

wit_bindgen::generate!({ world: "stored-timed-volume-app", path: "../../../wit" });

/// Half the box along x, y and z, in metres.
const HALF: V3 = [0.45, 0.27, 0.3];
/// The centre of the rings and of the core.
const CENTRE: V3 = [0.0, -0.03, 0.0];
/// How far the rings' plane is turned from level, its back raised, so a viewer in front
/// sees the rings as ellipses.
const TILT: f32 = 32.0 * std::f32::consts::PI / 180.0;

const CORE: f32 = 0.034;
const PLANET: f32 = 0.016;
const PICKED: f32 = 0.022;
const PULSE: f32 = 0.02;
/// Pressing within this of a planet's centre presses it. The collider's shapes stay a
/// little inside these, so every point on them counts.
const REACH: f32 = 0.035;
const CORE_REACH: f32 = 0.06;
const PLANET_SHAPE: f32 = 0.03;
const CORE_SHAPE: f32 = 0.05;
/// How far a press must move before it is a drag rather than a click.
const DRAG_START: f32 = 0.02;

/// Planets drawn on one ring. Each takes eight collider triangles, and the core eight
/// more, which keeps the collider within the host's 256.
const PER_RING: usize = 7;
// The core and full rings stay within the host's 256 collider triangles.
const _: () = assert!((1 + 4 * PER_RING) * 8 <= 256);
/// Seconds a finished planet takes to drift out and fade, and how far it goes each second.
const LEAVE_SECONDS: u8 = 3;
const LEAVE_STEP: f32 = 0.05;

const LABEL_PITCH: f32 = 0.0024;
const LABEL_CHARS: usize = 12;
const DOT: f32 = 0.85;

const AMBER: [u8; 4] = [242, 165, 65, 255];
const AMBER_PICKED: [u8; 4] = [255, 212, 138, 255];
const CORAL: [u8; 4] = [255, 122, 89, 255];
const GREY: [u8; 4] = [170, 162, 148, 255];
const TEAL: [u8; 4] = [95, 175, 163, 255];
const CORE_COLOR: [u8; 4] = [255, 236, 200, 255];
const HALO: [u8; 4] = [255, 200, 112, 60];
const RING: [u8; 4] = [255, 255, 255, 80];
const RING_TARGET: [u8; 4] = [255, 220, 150, 220];
const LABEL: [u8; 4] = [232, 234, 237, 255];
const DIM: [u8; 4] = [154, 160, 168, 255];
const INK: [u8; 4] = [90, 54, 8, 255];
const TITLE: [u8; 4] = [255, 231, 191, 255];

const KEY: &str = "tasks";

/// The rings, from the core out.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Ring {
    Overdue,
    Today,
    Week,
    Later,
}

impl Ring {
    const ALL: [Ring; 4] = [Ring::Overdue, Ring::Today, Ring::Week, Ring::Later];

    fn radius(self) -> f32 {
        match self {
            Ring::Overdue => 0.065,
            Ring::Today => 0.11,
            Ring::Week => 0.175,
            Ring::Later => 0.245,
        }
    }

    /// Seconds per turn. Outer rings go round more slowly.
    fn period(self) -> f32 {
        match self {
            Ring::Overdue => 90.0,
            Ring::Today => 120.0,
            Ring::Week => 240.0,
            Ring::Later => 480.0,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Ring::Overdue => "LATE",
            Ring::Today => "TODAY",
            Ring::Week => "WEEK",
            Ring::Later => "LATER",
        }
    }

    fn of(task: &Task, today: Day) -> Ring {
        if task.overdue(today) {
            return Ring::Overdue;
        }
        match task.bucket(today) {
            Bucket::Today => Ring::Today,
            Bucket::Week => Ring::Week,
            Bucket::Later => Ring::Later,
        }
    }

    /// The ring nearest a distance from the centre. A drop inside the first ring counts
    /// as today, since nothing can be made overdue.
    fn nearest(r: f32) -> Ring {
        Ring::ALL[1..]
            .iter()
            .copied()
            .min_by(|a, b| (a.radius() - r).abs().total_cmp(&(b.radius() - r).abs()))
            .unwrap_or(Ring::Today)
    }
}

/// The rings' plane: across it, toward the viewer along it, and its normal.
fn axes() -> (V3, V3, V3) {
    let (s, c) = TILT.sin_cos();
    ([1.0, 0.0, 0.0], [0.0, -s, c], [0.0, c, s])
}

/// The point on `ring` at angle `a`, which runs from +x toward the viewer.
fn on_ring(r: f32, a: f32) -> V3 {
    let (e1, e2, _) = axes();
    add(CENTRE, add(scale(e1, r * a.cos()), scale(e2, r * a.sin())))
}

/// A planet as drawn this second.
#[derive(Clone, Copy, Debug)]
struct Planet {
    id: u32,
    ring: Ring,
    at: V3,
    angle: f32,
}

/// Where every task that is not done goes at `seconds`, at most `PER_RING` on a ring.
/// The planets of a ring are spread evenly round it and turn together.
fn planets(list: &List, today: Day, seconds: i64) -> (Vec<Planet>, [usize; 4]) {
    let mut out = vec![];
    let mut hidden = [0; 4];
    for (k, ring) in Ring::ALL.into_iter().enumerate() {
        let on: Vec<&Task> = list
            .tasks()
            .iter()
            .filter(|t| t.done.is_none() && Ring::of(t, today) == ring)
            .collect();
        hidden[k] = on.len().saturating_sub(PER_RING);
        let n = on.len().min(PER_RING);
        let turn = (seconds.rem_euclid(ring.period() as i64) as f32) / ring.period() * TAU;
        // Each ring starts at its own angle so the planets of neighbouring rings do not
        // line up.
        let start = k as f32 * 0.9;
        for (i, t) in on.iter().take(n).enumerate() {
            let angle = start + turn + TAU * i as f32 / n as f32;
            out.push(Planet {
                id: t.id,
                ring,
                at: on_ring(ring.radius(), angle),
                angle,
            });
        }
    }
    (out, hidden)
}

/// A finished planet on its way out.
struct Leaving {
    at: V3,
    outward: V3,
    seconds: u8,
}

struct Press {
    pointer: u32,
    /// The planet pressed; none for the core.
    task: Option<u32>,
    start: V3,
    /// Where the pointer meets the rings' plane, once it has moved.
    at: Option<V3>,
    dragging: bool,
}

struct Orbit {
    volume: Volume,
    list: List,
    today: Day,
    seconds: i64,
    picked: Option<u32>,
    press: Option<Press>,
    leaving: Vec<Leaving>,
    keyboard: Option<(Window, Keyboard)>,
}

thread_local! {
    static APP: RefCell<Option<Orbit>> = const { RefCell::new(None) };
}

fn now() -> (Day, i64) {
    let t = clock::now();
    (local_day(t.seconds, clock::utc_offset(t)), t.seconds)
}

/// When a task is due, in a few words.
fn due_text(task: &Task, today: Day) -> String {
    match task.due {
        Some(d) if d < today => format!("{} DAYS LATE", today - d),
        Some(d) if d == today => "DUE TODAY".into(),
        Some(d) => format!("DUE {} {}", weekday(d), month_day(d)),
        None => "NO DATE".into(),
    }
}

/// An octahedron round `c`, eight triangles, for the collider.
fn octahedron(positions: &mut Vec<f32>, indices: &mut Vec<u32>, c: V3, r: f32) {
    let base = (positions.len() / 3) as u32;
    for d in [
        [r, 0.0, 0.0],
        [-r, 0.0, 0.0],
        [0.0, r, 0.0],
        [0.0, -r, 0.0],
        [0.0, 0.0, r],
        [0.0, 0.0, -r],
    ] {
        positions.extend(add(c, d));
    }
    for (a, b, t) in [
        (0, 2, 4),
        (2, 1, 4),
        (1, 3, 4),
        (3, 0, 4),
        (2, 0, 5),
        (1, 2, 5),
        (3, 1, 5),
        (0, 3, 5),
    ] {
        indices.extend([base + a, base + b, base + t]);
    }
}

/// Moves a point inside the box, which the host requires of every vertex.
fn inside(p: V3) -> V3 {
    [0, 1, 2].map(|i| p[i].clamp(-HALF[i], HALF[i]))
}

impl Orbit {
    fn save(&self) {
        storage::set(KEY, &self.list.encode());
    }

    fn planets(&self) -> (Vec<Planet>, [usize; 4]) {
        planets(&self.list, self.today, self.seconds)
    }

    /// Where a press's pointer meets the rings' plane.
    fn on_plane(e: &VolumePointerEvent) -> Option<V3> {
        let r = &e.ray;
        let (_, _, n) = axes();
        ray_plane(
            [r.origin.x, r.origin.y, r.origin.z],
            [r.direction.x, r.direction.y, r.direction.z],
            CENTRE,
            n,
        )
    }

    /// The ring a dragged planet would go to, if released now.
    fn drop_ring(&self) -> Option<Ring> {
        let p = self.press.as_ref().filter(|p| p.dragging)?;
        let d = sub(p.at?, CENTRE);
        Some(Ring::nearest(dot(d, d).sqrt()))
    }

    fn draw(&self) {
        let (planets, hidden) = self.planets();
        let (e1, e2, _) = axes();
        let (right, up) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let pulse = self.seconds % 2 == 1;
        let target = self.drop_ring();
        let mut m = MeshData::default();

        // The core, with a "+" on its front for adding.
        m.sphere(CENTRE, CORE, CORE_COLOR, 10, 16);
        // A see-through glow round it, unlit so it is as bright on every side.
        let glow = m.vertices();
        m.sphere(CENTRE, CORE * 1.6, HALO, 8, 12);
        m.unlit_from(glow);
        let plus_pitch = 0.006;
        m.text(
            "+",
            add(CENTRE, [-1.5 * plus_pitch, -2.5 * plus_pitch, CORE + 0.002]),
            [right, up],
            plus_pitch,
            DOT,
            INK,
        );

        // The rings, each named at its front, with how many tasks it cannot show.
        for (k, ring) in Ring::ALL.into_iter().enumerate() {
            let color = if target == Some(ring) {
                RING_TARGET
            } else {
                RING
            };
            if ring != Ring::Overdue {
                m.ring(CENTRE, [e1, e2], ring.radius(), 0.0025, 72, color);
            }
            let label = match hidden[k] {
                0 => ring.label().to_string(),
                n => format!("{} +{n}", ring.label()),
            };
            if ring != Ring::Overdue || hidden[k] > 0 {
                let front = on_ring(ring.radius(), TAU / 4.0);
                let w = text_width(&label, LABEL_PITCH);
                m.text(
                    &label,
                    add(front, [-w / 2.0, -0.02, 0.0]),
                    [right, up],
                    LABEL_PITCH,
                    DOT,
                    DIM,
                );
            }
        }

        // The planets, each with the start of its title beside it.
        let dragged = self
            .press
            .as_ref()
            .filter(|p| p.dragging)
            .and_then(|p| p.task);
        for p in &planets {
            let Some(task) = self.list.get(p.id) else {
                continue;
            };
            let at = match (Some(p.id) == dragged, &self.press) {
                (true, Some(press)) => press.at.unwrap_or(p.at),
                _ => p.at,
            };
            let picked = self.picked == Some(p.id);
            let (radius, color) = match p.ring {
                _ if picked => (PICKED, AMBER_PICKED),
                Ring::Overdue => (if pulse { PULSE } else { PLANET }, CORAL),
                Ring::Later => (PLANET, GREY),
                _ => (PLANET, AMBER),
            };
            m.sphere(at, radius, color, 8, 12);
            let label = fit(&task.title, LABEL_CHARS);
            let w = text_width(&label, LABEL_PITCH);
            // Labels on the left half read leftward from their planet.
            let x = if p.angle.cos() < -0.3 {
                -w - radius - 0.008
            } else {
                radius + 0.008
            };
            let color = if picked { TITLE } else { LABEL };
            m.text(
                &label,
                add(at, [x, -2.5 * LABEL_PITCH, 0.0]),
                [right, up],
                LABEL_PITCH,
                DOT,
                color,
            );
        }

        for l in &self.leaving {
            let fade = 255 * l.seconds as u32 / (LEAVE_SECONDS as u32 + 1);
            let [r, g, b, _] = TEAL;
            m.sphere(l.at, PLANET, [r, g, b, fade as u8], 8, 12);
        }

        // Above the system: the picked task in full, or how the day is going.
        let (line1, line2) = match self.picked.and_then(|id| self.list.get(id)) {
            Some(t) => (
                t.title.clone(),
                format!("{} - PRESS AGAIN TO FINISH", due_text(t, self.today)),
            ),
            None => {
                let count = |ring| planets.iter().filter(|p| p.ring == ring).count();
                let done = self
                    .list
                    .tasks()
                    .iter()
                    .filter(|t| t.done == Some(self.today))
                    .count();
                (
                    format!(
                        "{} TODAY  {} LATE  {} DONE",
                        count(Ring::Today),
                        count(Ring::Overdue),
                        done
                    ),
                    "PRESS A PLANET. PRESS THE CORE TO ADD".to_string(),
                )
            }
        };
        let pitch = 0.0042;
        let w = text_width(&line1, pitch);
        m.text(
            &line1,
            [-w / 2.0, 0.205, 0.0],
            [right, up],
            pitch,
            DOT,
            TITLE,
        );
        let w = text_width(&line2, 0.0022);
        m.text(&line2, [-w / 2.0, 0.18, 0.0], [right, up], 0.0022, DOT, DIM);

        m.clamp(HALF);
        self.volume.update(&Mesh {
            positions: m.positions,
            normals: m.normals,
            colors: m.colors,
            indices: m.indices,
        });

        // The collider follows the planets as they turn.
        let mut positions = vec![];
        let mut indices = vec![];
        octahedron(&mut positions, &mut indices, CENTRE, CORE_SHAPE);
        for p in &planets {
            octahedron(&mut positions, &mut indices, p.at, PLANET_SHAPE);
        }
        let positions = positions
            .chunks(3)
            .flat_map(|c| inside([c[0], c[1], c[2]]))
            .collect();
        self.volume.set_collider(&Collider { positions, indices });
    }

    fn open_keyboard(&mut self) {
        if self.keyboard.is_none() {
            let kb = Keyboard::new("NEW TASK: TODAY");
            let window = Window::new(keyboard::WIDTH, keyboard::HEIGHT);
            window.update(&kb.draw().pixels);
            self.keyboard = Some((window, kb));
        }
    }

    /// The planet pressed at `point`, if any, or `None` inside for the core.
    fn pressed(&self, point: V3) -> Option<Option<u32>> {
        let near = |a: V3| {
            let d = sub(a, point);
            dot(d, d).sqrt()
        };
        let (planets, _) = self.planets();
        let planet = planets
            .iter()
            .map(|p| (p.id, near(p.at)))
            .filter(|(_, d)| *d <= REACH)
            .min_by(|a, b| a.1.total_cmp(&b.1));
        match planet {
            Some((id, _)) => Some(Some(id)),
            None => (near(CENTRE) <= CORE_REACH).then_some(None),
        }
    }

    fn finish(&mut self, id: u32) {
        let (planets, _) = self.planets();
        if let Some(p) = planets.iter().find(|p| p.id == id) {
            let d = sub(p.at, CENTRE);
            let len = dot(d, d).sqrt().max(1e-4);
            self.leaving.push(Leaving {
                at: p.at,
                outward: scale(d, 1.0 / len),
                seconds: LEAVE_SECONDS,
            });
        }
        self.list.set_done(id, true, self.today);
    }

    /// Moves a planet to `ring`. Returns whether the list changed.
    fn reschedule(&mut self, id: u32, ring: Ring) -> bool {
        let Some(task) = self.list.get(id) else {
            return false;
        };
        if Ring::of(task, self.today) == ring {
            return false;
        }
        match ring {
            // Overdue tasks are already in today's bucket, so their date is set directly.
            Ring::Today => self.list.set_due(id, Bucket::Today.due(self.today)),
            Ring::Week => self.list.move_to(id, Bucket::Week, usize::MAX, self.today),
            Ring::Later => self.list.move_to(id, Bucket::Later, usize::MAX, self.today),
            Ring::Overdue => false,
        }
    }

    fn on_volume_pointer(&mut self, e: VolumePointerEvent) {
        match e.phase {
            PointerPhase::Down => {
                self.press = None;
                let Some(p) = e.point else { return };
                let point = [p.x, p.y, p.z];
                let Some(task) = self.pressed(point) else {
                    return;
                };
                self.press = Some(Press {
                    pointer: e.pointer_id,
                    task,
                    start: Self::on_plane(&e).unwrap_or(point),
                    at: None,
                    dragging: false,
                });
            }
            PointerPhase::Move => {
                let Some(press) = self.press.as_mut().filter(|p| p.pointer == e.pointer_id) else {
                    return;
                };
                press.at = Self::on_plane(&e).map(inside);
                if let Some(at) = press.at
                    && press.task.is_some()
                {
                    let d = sub(at, press.start);
                    press.dragging |= dot(d, d).sqrt() > DRAG_START;
                }
                if press.dragging {
                    self.draw();
                }
            }
            PointerPhase::Up => {
                let Some(press) = self.press.take_if(|p| p.pointer == e.pointer_id) else {
                    return;
                };
                if press.dragging {
                    self.press = Some(Press {
                        at: Self::on_plane(&e).map(inside).or(press.at),
                        ..press
                    });
                    let ring = self.drop_ring();
                    let id = self.press.take().and_then(|p| p.task);
                    if let (Some(id), Some(ring)) = (id, ring)
                        && self.reschedule(id, ring)
                    {
                        self.picked = None;
                        self.save();
                    }
                } else {
                    let released = e.point.and_then(|p| self.pressed([p.x, p.y, p.z]));
                    match (press.task, released == Some(press.task)) {
                        (Some(id), true) if self.picked == Some(id) => {
                            self.picked = None;
                            self.finish(id);
                            self.save();
                        }
                        (Some(id), true) => self.picked = Some(id),
                        (None, true) => {
                            self.picked = None;
                            self.open_keyboard();
                        }
                        _ => {}
                    }
                }
                self.draw();
            }
            PointerPhase::Cancel => {
                if self.press.take_if(|p| p.pointer == e.pointer_id).is_some() {
                    self.draw();
                }
            }
        }
    }

    fn on_pointer(&mut self, e: PointerEvent) {
        let Some((window, kb)) = &mut self.keyboard else {
            return;
        };
        let phase = match e.phase {
            PointerPhase::Down => Phase::Down,
            PointerPhase::Up => Phase::Up,
            PointerPhase::Move => Phase::Move,
            PointerPhase::Cancel => Phase::Cancel,
        };
        match kb.on_pointer(e.pointer_id, phase, e.x, e.y) {
            None => {}
            Some(Outcome::Redraw) => window.update(&kb.draw().pixels),
            Some(Outcome::Done(title)) => {
                self.keyboard = None;
                if let Some(id) = self.list.add(&title, Bucket::Today, self.today) {
                    self.picked = Some(id);
                    self.save();
                }
                self.draw();
            }
            Some(Outcome::Cancelled) => self.keyboard = None,
        }
    }

    /// Turns the rings, moves the finished planets on, and starts a new day at midnight.
    fn tick(&mut self) {
        let (today, seconds) = now();
        self.seconds = seconds;
        if today != self.today {
            self.today = today;
            if self.list.purge(today) {
                self.save();
            }
        }
        for l in &mut self.leaving {
            l.seconds -= 1;
            l.at = inside(add(l.at, scale(l.outward, LEAVE_STEP)));
        }
        self.leaving.retain(|l| l.seconds > 0);
        self.draw();
    }
}

fn with_app(f: impl FnOnce(&mut Orbit)) {
    APP.with_borrow_mut(|a| {
        if let Some(app) = a {
            f(app);
        }
    });
}

struct Component;

impl Application for Component {
    fn init() {
        let (today, seconds) = now();
        let volume = Volume::new(Vec3 {
            x: HALF[0] * 2.0,
            y: HALF[1] * 2.0,
            z: HALF[2] * 2.0,
        });
        // The saved list, or the welcome list on a first run or if it cannot be read.
        let mut list = storage::get(KEY)
            .and_then(|bytes| List::decode(&bytes))
            .unwrap_or_else(|| List::welcome(today));
        list.purge(today);
        let app = Orbit {
            volume,
            list,
            today,
            seconds,
            picked: None,
            press: None,
            leaving: vec![],
            keyboard: None,
        };
        app.save();
        app.draw();
        APP.with_borrow_mut(|a| *a = Some(app));
    }

    /// Only the keyboard panel is a window.
    fn on_pointer(event: PointerEvent) {
        with_app(|app| app.on_pointer(event));
    }
}

impl VolumeApplication for Component {
    fn on_volume_pointer(event: VolumePointerEvent) {
        with_app(|app| app.on_volume_pointer(event));
    }

    /// The system looks the same in the air, on a table or on a wall.
    fn on_volume_support(_: VolumeSupport) {}
}

impl Ticker for Component {
    fn tick() {
        with_app(|app| app.tick());
    }
}

export!(Component);

#[cfg(test)]
mod tests {
    use super::*;

    const TODAY: Day = 20_808;

    #[test]
    fn every_planet_and_label_fits_in_the_box() {
        for ring in Ring::ALL {
            for k in 0..64 {
                let p = on_ring(ring.radius(), TAU * k as f32 / 64.0);
                for i in 0..3 {
                    assert!(p[i].abs() + PICKED < HALF[i], "{ring:?} {p:?}");
                }
                let label = text_width(&"W".repeat(LABEL_CHARS), LABEL_PITCH) + PICKED + 0.008;
                assert!(p[0].abs() + label < HALF[0]);
            }
        }
        // The core and the lines above the system clear the outer ring.
        assert!(on_ring(Ring::Later.radius(), -TAU / 4.0)[1] + PICKED < 0.18);
        let widest = text_width("NO DATE - PRESS AGAIN TO FINISH", 0.0022);
        assert!(widest / 2.0 < HALF[0]);
    }

    #[test]
    fn planets_go_on_their_rings_and_a_ring_shows_at_most_seven() {
        let mut list = List::default();
        let late = list.add("LATE", Bucket::Today, TODAY - 3).unwrap();
        let today = list.add("TODAY", Bucket::Today, TODAY).unwrap();
        let done = list.add("DONE", Bucket::Today, TODAY).unwrap();
        list.set_done(done, true, TODAY);
        for i in 0..10 {
            list.add(&format!("W{i}"), Bucket::Week, TODAY);
        }
        let (ps, hidden) = planets(&list, TODAY, 1_000);
        let ring = |id| ps.iter().find(|p| p.id == id).map(|p| p.ring);
        assert_eq!(ring(late), Some(Ring::Overdue));
        assert_eq!(ring(today), Some(Ring::Today));
        assert_eq!(ring(done), None, "done tasks leave the system");
        assert_eq!(ps.iter().filter(|p| p.ring == Ring::Week).count(), PER_RING);
        assert_eq!(hidden, [0, 0, 3, 0]);
    }

    #[test]
    fn rings_turn_with_the_seconds_and_outer_ones_more_slowly() {
        let mut list = List::default();
        let a = list.add("A", Bucket::Today, TODAY).unwrap();
        let b = list.add("B", Bucket::Later, TODAY).unwrap();
        let angle = |s, id| {
            planets(&list, TODAY, s)
                .0
                .iter()
                .find(|p| p.id == id)
                .unwrap()
                .angle
        };
        let step_a = angle(10, a) - angle(0, a);
        let step_b = angle(10, b) - angle(0, b);
        assert!(step_a > 0.0 && step_b > 0.0 && step_b < step_a);
        // A full period brings a planet back where it was.
        assert_eq!(angle(0, a), angle(120, a));
    }

    #[test]
    fn a_drop_goes_to_the_nearest_ring_and_never_to_overdue() {
        assert_eq!(Ring::nearest(0.0), Ring::Today);
        assert_eq!(Ring::nearest(Ring::Overdue.radius()), Ring::Today);
        assert_eq!(Ring::nearest(0.17), Ring::Week);
        assert_eq!(Ring::nearest(0.4), Ring::Later);
    }

    #[test]
    fn due_text_reads_naturally() {
        let task = |due| Task {
            id: 0,
            title: "X".into(),
            due,
            done: None,
        };
        assert_eq!(due_text(&task(Some(TODAY - 2)), TODAY), "2 DAYS LATE");
        assert_eq!(due_text(&task(Some(TODAY)), TODAY), "DUE TODAY");
        assert_eq!(due_text(&task(Some(TODAY + 3)), TODAY), "DUE THU 12-24");
        assert_eq!(due_text(&task(None), TODAY), "NO DATE");
    }
}
