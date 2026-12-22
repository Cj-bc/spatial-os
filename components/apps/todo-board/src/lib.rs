//! A todo list as a pegboard for the wall. Tasks hang on it as cards in three columns:
//! due today, this week, and later. Pressing a card turns it over to its done side, and
//! pressing it again turns it back; a done card comes off the next day. Dragging a card to
//! another column changes when it is due, and dragging it up or down its column changes
//! its place. The `+` under each column opens a keyboard panel for a new card there. The
//! list is saved after every change.

use std::cell::RefCell;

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
use todo::mesh::{MeshData, V3, dot, fit, ray_plane, sub};
use todo::{Bucket, List, Task};

wit_bindgen::generate!({ world: "stored-timed-volume-app", path: "../../../wit" });

/// Half the box along x, y and z, in metres. The board fills its back.
const HALF: V3 = [0.45, 0.31, 0.04];
/// The board's front, and the front of the cards hanging on it.
const BOARD_FRONT: f32 = -0.028;
const CARD_BACK: f32 = -0.024;
const CARD_FRONT: f32 = -0.012;
/// A card being dragged comes this far off the others.
const LIFT: f32 = 0.012;

const COLUMN_X: [f32; 3] = [-0.29, 0.0, 0.29];
const CARD_W: f32 = 0.26;
const CARD_H: f32 = 0.068;
/// Centre of the first row, and the distance from one row to the next.
const ROW_Y: f32 = 0.185;
const ROW_PITCH: f32 = 0.088;
/// Cards shown in a column. The row after them holds the `+`.
const SHOWN: usize = 5;
const HEADER_Y: f32 = 0.235;

/// How far a press must move before it is a drag rather than a click.
const DRAG_START: f32 = 0.02;

const TITLE_PITCH: f32 = 0.0034;
const NOTE_PITCH: f32 = 0.0022;
const HEADER_PITCH: f32 = 0.006;
const DOT: f32 = 0.85;
/// Characters of a title that fit on a card.
const TITLE_CHARS: usize = 16;

const WOOD: [u8; 4] = [122, 100, 73, 255];
const HOLE: [u8; 4] = [58, 47, 34, 255];
const PEG: [u8; 4] = [214, 217, 222, 255];
const AMBER: [u8; 4] = [242, 165, 65, 255];
const CORAL: [u8; 4] = [255, 122, 89, 255];
const CORAL_BRIGHT: [u8; 4] = [255, 170, 140, 255];
const TEAL: [u8; 4] = [95, 175, 163, 255];
const GREY: [u8; 4] = [170, 162, 148, 255];
const INK: [u8; 4] = [42, 26, 5, 255];
const TEAL_INK: [u8; 4] = [12, 44, 39, 255];
const HEADER: [u8; 4] = [255, 231, 191, 255];
const GHOST: [u8; 4] = [255, 255, 255, 46];
const TARGET: [u8; 4] = [255, 255, 255, 90];

const KEY: &str = "tasks";

// The headers, the last column and a lifted card stay inside the box.
const _: () = assert!(HEADER_Y + 5.0 * HEADER_PITCH < HALF[1]);
const _: () = assert!(COLUMN_X[2] + CARD_W / 2.0 < HALF[0]);
const _: () = assert!(CARD_FRONT + LIFT + 0.001 < HALF[2]);

/// A place on the board: a column and a row in it.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Slot {
    column: usize,
    row: usize,
}

fn slot_centre(s: Slot) -> (f32, f32) {
    (COLUMN_X[s.column], ROW_Y - s.row as f32 * ROW_PITCH)
}

/// The slot at (x, y) on the board's face, if any: a card's or the `+` row's.
fn slot_at(x: f32, y: f32) -> Option<Slot> {
    let column = COLUMN_X
        .iter()
        .position(|cx| (x - cx).abs() <= CARD_W / 2.0 + 0.015)?;
    let row = ((ROW_Y - y) / ROW_PITCH).round();
    (0.0..=SHOWN as f32).contains(&row).then_some(Slot {
        column,
        row: row as usize,
    })
}

/// A press on a card or on a `+`, and where it is going.
struct Press {
    pointer: u32,
    from: Slot,
    /// The card pressed; none for a `+`.
    task: Option<u32>,
    start: V3,
    /// Where the pointer is on the board's face, once it has moved.
    at: Option<V3>,
    dragging: bool,
}

struct Board {
    volume: Volume,
    list: List,
    today: Day,
    /// Overdue cards pulse: bright on odd seconds.
    bright: bool,
    press: Option<Press>,
    /// The keyboard panel, while a new card is being typed, and its column.
    keyboard: Option<(Window, Keyboard, Bucket)>,
}

thread_local! {
    static APP: RefCell<Option<Board>> = const { RefCell::new(None) };
}

fn now() -> (Day, i64) {
    let t = clock::now();
    (local_day(t.seconds, clock::utc_offset(t)), t.seconds)
}

/// What the second line of a card says: when it is due, or that it is done.
fn note(task: &Task, today: Day) -> String {
    if task.done.is_some() {
        return "DONE".into();
    }
    match task.due {
        Some(d) if d < today => format!("LATE {}D", today - d),
        Some(d) if d == today => "TODAY".into(),
        Some(d) => format!("{} {}", weekday(d), month_day(d)),
        None => "SOMEDAY".into(),
    }
}

impl Board {
    fn bucket(column: usize) -> Bucket {
        Bucket::ALL[column]
    }

    fn column(&self, column: usize) -> Vec<&Task> {
        self.list
            .in_bucket(Self::bucket(column), self.today)
            .collect()
    }

    fn save(&self) {
        storage::set(KEY, &self.list.encode());
    }

    /// Where a dragged card would land, if released now: its slot among the cards there.
    fn drop_slot(&self, press: &Press) -> Option<Slot> {
        let at = press.at?;
        let slot = slot_at(at[0], at[1])?;
        let others = self
            .column(slot.column)
            .iter()
            .filter(|t| Some(t.id) != press.task)
            .count();
        Some(Slot {
            column: slot.column,
            row: slot.row.min(others).min(SHOWN - 1),
        })
    }

    fn card(&self, m: &mut MeshData, task: &Task, centre: (f32, f32), z: f32) {
        let (cx, cy) = centre;
        let (w, h) = (CARD_W / 2.0, CARD_H / 2.0);
        let (color, ink) = if task.done.is_some() {
            (TEAL, TEAL_INK)
        } else if task.overdue(self.today) {
            (if self.bright { CORAL_BRIGHT } else { CORAL }, INK)
        } else if task.bucket(self.today) == Bucket::Later {
            (GREY, INK)
        } else {
            (AMBER, INK)
        };
        m.cuboid(
            [cx - w, cy - h, CARD_BACK + z],
            [cx + w, cy + h, CARD_FRONT + z],
            color,
        );
        let face = CARD_FRONT + z + 0.0008;
        let left = cx - w + 0.012;
        let (right, up) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let title = fit(&task.title, TITLE_CHARS);
        m.text(
            &title,
            [left, cy + 0.002, face],
            [right, up],
            TITLE_PITCH,
            DOT,
            ink,
        );
        let n = note(task, self.today);
        m.text(
            &n,
            [left, cy - 0.022, face],
            [right, up],
            NOTE_PITCH,
            DOT,
            ink,
        );
        if task.done.is_some() {
            // A tick at the right end of the card, in dots like the text.
            let pitch = 0.005;
            let (x, y) = (cx + w - 0.035, cy - 0.012);
            for (col, row) in [(4, 0), (3, 1), (0, 2), (2, 2), (1, 3)] {
                let (u, v) = (x + col as f32 * pitch, y + (4 - row) as f32 * pitch);
                let d = pitch * DOT / 2.0;
                m.quad(
                    [
                        [u - d, v - d, face],
                        [u + d, v - d, face],
                        [u + d, v + d, face],
                        [u - d, v + d, face],
                    ],
                    [0.0; 3],
                    ink,
                );
            }
        }
    }

    fn draw(&self) {
        let mut m = MeshData::default();
        // The board and its holes.
        m.cuboid(
            [-HALF[0], -HALF[1], -HALF[2]],
            [HALF[0], HALF[1], BOARD_FRONT],
            WOOD,
        );
        let z = BOARD_FRONT + 0.0005;
        for i in 0..30 {
            for j in 0..20 {
                let (x, y) = (-0.435 + i as f32 * 0.03, -0.285 + j as f32 * 0.03);
                let s = 0.002;
                m.quad(
                    [
                        [x - s, y - s, z],
                        [x + s, y - s, z],
                        [x + s, y + s, z],
                        [x - s, y + s, z],
                    ],
                    [0.0, 0.0, 1.0],
                    HOLE,
                );
            }
        }
        let dragged = self
            .press
            .as_ref()
            .filter(|p| p.dragging)
            .and_then(|p| p.task);
        for (column, x) in COLUMN_X.into_iter().enumerate() {
            let tasks = self.column(column);
            let header = format!("{} {}", Self::bucket(column).label(), tasks.len());
            m.text(
                &header,
                [x - CARD_W / 2.0, HEADER_Y, BOARD_FRONT + 0.001],
                [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
                HEADER_PITCH,
                DOT,
                HEADER,
            );
            for (row, task) in tasks.iter().take(SHOWN).enumerate() {
                let centre = slot_centre(Slot { column, row });
                // The peg the card hangs on.
                let peg_y = centre.1 + CARD_H / 2.0 + 0.007;
                m.cuboid(
                    [centre.0 - 0.003, peg_y - 0.003, BOARD_FRONT],
                    [centre.0 + 0.003, peg_y + 0.003, CARD_FRONT],
                    PEG,
                );
                if Some(task.id) == dragged {
                    ghost(&mut m, centre, GHOST);
                } else {
                    self.card(&mut m, task, centre, 0.0);
                }
            }
            // The `+`, and how many cards are not shown.
            let row = tasks.len().min(SHOWN);
            let (cx, cy) = slot_centre(Slot { column, row });
            ghost(&mut m, (cx, cy), GHOST);
            let label = match tasks.len().saturating_sub(SHOWN) {
                0 => "+".to_string(),
                more => format!("+   {more} MORE"),
            };
            let pitch = 0.005;
            let w = todo::mesh::text_width(&label, pitch);
            m.text(
                &label,
                [cx - w / 2.0, cy - 2.5 * pitch, CARD_BACK + 0.001],
                [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
                pitch,
                DOT,
                HEADER,
            );
        }
        if let Some(press) = &self.press
            && press.dragging
            && let Some(id) = press.task
            && let Some(task) = self.list.get(id)
            && let Some(at) = press.at
        {
            if let Some(slot) = self.drop_slot(press) {
                ghost(&mut m, slot_centre(slot), TARGET);
            }
            self.card(&mut m, task, (at[0], at[1]), LIFT);
        }
        m.clamp(HALF);
        self.volume.update(&to_mesh(m));
    }

    fn open_keyboard(&mut self, column: usize) {
        let bucket = Self::bucket(column);
        let prompt = format!("NEW CARD: {}", bucket.label());
        match &mut self.keyboard {
            Some((window, kb, b)) => {
                kb.prompt = prompt;
                *b = bucket;
                window.update(&kb.draw().pixels);
            }
            None => {
                let kb = Keyboard::new(&prompt);
                let window = Window::new(keyboard::WIDTH, keyboard::HEIGHT);
                window.update(&kb.draw().pixels);
                self.keyboard = Some((window, kb, bucket));
            }
        }
    }

    fn on_volume_pointer(&mut self, e: VolumePointerEvent) {
        let on_face = |e: &VolumePointerEvent| {
            let r = &e.ray;
            ray_plane(
                [r.origin.x, r.origin.y, r.origin.z],
                [r.direction.x, r.direction.y, r.direction.z],
                [0.0, 0.0, CARD_FRONT],
                [0.0, 0.0, 1.0],
            )
        };
        match e.phase {
            PointerPhase::Down => {
                self.press = None;
                let Some(p) = e.point else { return };
                let Some(slot) = slot_at(p.x, p.y) else {
                    return;
                };
                let tasks = self.column(slot.column);
                let task = if slot.row < tasks.len().min(SHOWN) {
                    Some(tasks[slot.row].id)
                } else if slot.row == tasks.len().min(SHOWN) {
                    None
                } else {
                    return;
                };
                self.press = Some(Press {
                    pointer: e.pointer_id,
                    from: slot,
                    task,
                    start: [p.x, p.y, p.z],
                    at: None,
                    dragging: false,
                });
            }
            PointerPhase::Move => {
                let Some(press) = self.press.as_mut().filter(|p| p.pointer == e.pointer_id) else {
                    return;
                };
                press.at = on_face(&e);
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
                let Some(mut press) = self.press.take().filter(|p| p.pointer == e.pointer_id)
                else {
                    return;
                };
                press.at = on_face(&e).or(press.at);
                let changed = if press.dragging {
                    match (self.drop_slot(&press), press.task) {
                        (Some(to), Some(id)) => {
                            self.list
                                .move_to(id, Self::bucket(to.column), to.row, self.today)
                        }
                        _ => false,
                    }
                } else if press.at.and_then(|a| slot_at(a[0], a[1])) == Some(press.from)
                    || press.at.is_none()
                {
                    match press.task {
                        Some(id) => self.list.toggle(id, self.today),
                        None => {
                            self.open_keyboard(press.from.column);
                            false
                        }
                    }
                } else {
                    false
                };
                if changed {
                    self.save();
                }
                self.draw();
            }
            PointerPhase::Cancel => {
                if self
                    .press
                    .as_ref()
                    .is_some_and(|p| p.pointer == e.pointer_id)
                {
                    self.press = None;
                    self.draw();
                }
            }
        }
    }

    fn on_pointer(&mut self, e: PointerEvent) {
        let Some((window, kb, bucket)) = &mut self.keyboard else {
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
                let bucket = *bucket;
                self.keyboard = None;
                if self.list.add(&title, bucket, self.today).is_some() {
                    self.save();
                }
                self.draw();
            }
            Some(Outcome::Cancelled) => self.keyboard = None,
        }
    }

    fn tick(&mut self) {
        let (today, seconds) = now();
        let bright = seconds % 2 == 1;
        let new_day = today != self.today;
        self.today = today;
        if new_day && self.list.purge(today) {
            self.save();
        }
        let pulsing = self.list.tasks().iter().any(|t| t.overdue(today));
        if new_day || (pulsing && bright != self.bright) {
            self.bright = bright;
            self.draw();
        }
    }
}

/// A see-through card-sized sheet on the board: where a card was, or will go.
fn ghost(m: &mut MeshData, (cx, cy): (f32, f32), color: [u8; 4]) {
    let (w, h, z) = (CARD_W / 2.0, CARD_H / 2.0, CARD_BACK);
    m.quad(
        [
            [cx - w, cy - h, z],
            [cx + w, cy - h, z],
            [cx + w, cy + h, z],
            [cx - w, cy + h, z],
        ],
        [0.0; 3],
        color,
    );
}

fn to_mesh(m: MeshData) -> Mesh {
    Mesh {
        positions: m.positions,
        normals: m.normals,
        colors: m.colors,
        indices: m.indices,
    }
}

/// The board's face as two triangles: every press lands on it, and the app works out what
/// is there.
fn collider() -> Collider {
    let (x, y, z) = (HALF[0], HALF[1], CARD_FRONT);
    Collider {
        positions: vec![-x, -y, z, x, -y, z, x, y, z, -x, y, z],
        indices: vec![0, 1, 2, 0, 2, 3],
    }
}

/// The saved list, or the welcome list on a first run or if what was saved cannot be read.
fn load(today: Day) -> List {
    storage::get(KEY)
        .and_then(|bytes| List::decode(&bytes))
        .unwrap_or_else(|| List::welcome(today))
}

fn with_app(f: impl FnOnce(&mut Board)) {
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
        volume.set_collider(&collider());
        let mut list = load(today);
        list.purge(today);
        let app = Board {
            volume,
            list,
            today,
            bright: seconds % 2 == 1,
            press: None,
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

    /// The board looks the same on a wall, on a table or in the air.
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

    #[test]
    fn slots_are_found_where_cards_are_drawn() {
        for column in 0..3 {
            for row in 0..=SHOWN {
                let s = Slot { column, row };
                let (x, y) = slot_centre(s);
                assert_eq!(slot_at(x, y), Some(s));
                assert_eq!(
                    slot_at(x + CARD_W / 2.0 - 0.001, y - CARD_H / 2.0 + 0.001),
                    Some(s)
                );
            }
        }
        assert_eq!(
            slot_at(0.0, HEADER_Y + 0.01),
            None,
            "the headers are not slots"
        );
        assert_eq!(slot_at(-0.44, 0.0), None, "nor the margin");
    }

    #[test]
    fn every_slot_and_header_fits_on_the_board() {
        let (_, bottom) = slot_centre(Slot {
            column: 0,
            row: SHOWN,
        });
        assert!(bottom - CARD_H / 2.0 > -HALF[1]);
        let longest = todo::mesh::text_width(&"W".repeat(TITLE_CHARS), TITLE_PITCH);
        assert!(longest < CARD_W - 0.024);
    }

    #[test]
    fn notes_say_when_a_card_is_due() {
        let task = |due, done| Task {
            id: 0,
            title: "X".into(),
            due,
            done,
        };
        let today = 20_808; // a Monday
        assert_eq!(note(&task(Some(today - 2), None), today), "LATE 2D");
        assert_eq!(note(&task(Some(today), None), today), "TODAY");
        assert_eq!(note(&task(Some(today + 1), None), today), "TUE 12-22");
        assert_eq!(note(&task(None, None), today), "SOMEDAY");
        assert_eq!(note(&task(None, Some(today)), today), "DONE");
    }
}
