//! A room app: a tap whose water runs along the real tables, floors and walls inside its
//! volume. It scans the room once, works out a distance field from what it finds, and moves
//! the water through that every frame. A new scan is taken only when the room has changed or
//! the volume has been put somewhere else.

use std::cell::RefCell;

use contact::{Field, Pose, Side, V3};
use exports::spatial::system::animation::Guest as Animation;
use exports::spatial::system::application::Guest as Application;
use exports::spatial::system::volume_application::Guest as VolumeApplication;
use sim::Water;
use spatial::system::room::Scan;
use spatial::system::types::{PlaneKind, PointerEvent, Vec3, VolumePointerEvent, VolumeSupport};
use spatial::system::volumes::Volume;
use tap::Tap;

wit_bindgen::generate!({ world: "room-app", path: "../../../wit" });

mod draw;
mod sim;
mod tap;

/// Side of the box in metres, the largest the host allows, and half of it.
const SIDE: f32 = 2.0;
const HALF: f32 = SIDE / 2.0;
/// How far past the box to scan: room for small moves without a new scan.
const REACH: f32 = 0.1;
/// Drops this many metres outside the box are gone. A box is stood a little above the floor
/// it is on, and its water still runs along that floor.
const SPILL: f32 = 0.03;
/// The most of the room to work out contacts for, to each side, however large the volume is
/// drawn. Memory grows with its cube.
const MAX_FIELD: f32 = 2.5;
/// Where the tap starts: high up, a little behind the middle.
const START: V3 = [0.0, 0.55, -0.35];

/// The part of the room around the volume.
struct Room {
    scan: Scan,
    field: Field,
    /// Where the volume was in the scan at the last frame.
    pose: Pose,
}

struct App {
    volume: Volume,
    tap: Tap,
    water: Water,
    /// None until the volume has been placed.
    room: Option<Room>,
    /// The drawing is out of date although no water moves.
    changed: bool,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

fn pose(scan: &Scan) -> Pose {
    let s = scan.standing();
    let (p, o) = (s.position, s.orientation);
    Pose {
        position: [p.x, p.y, p.z],
        orientation: [o.x, o.y, o.z, o.w],
        scale: s.scale,
    }
}

impl Room {
    fn scan(volume: &Volume) -> Option<Room> {
        let scan = Scan::take(volume, REACH)?;
        let pose = pose(&scan);
        let half = (HALF * pose.scale + REACH).min(MAX_FIELD);
        let mut field = Field::new([half; 3]);
        let surfaces = scan.surfaces();
        for s in &surfaces {
            let side = match s.kind {
                PlaneKind::Floor | PlaneKind::Other => Side::Top,
                PlaneKind::Wall | PlaneKind::Ceiling => Side::Origin,
            };
            field.add(&s.positions, &s.indices, side);
        }
        // Where no room is known the water collects at the bottom of the box.
        if surfaces.is_empty() {
            field.add_floor(-HALF * pose.scale);
        }
        Some(Room { scan, field, pose })
    }
}

impl App {
    /// Brings `room` up to date. A volume that is being moved is scanned once it rests.
    fn look(&mut self) {
        let Some(room) = &mut self.room else {
            self.room = Room::scan(&self.volume);
            return;
        };
        let now = pose(&room.scan);
        let rests = now == room.pose;
        room.pose = now;
        if rests
            && room.scan.stale()
            && let Some(next) = Room::scan(&self.volume)
        {
            self.water.rebase(&now, &next.pose);
            *room = next;
        }
    }

    fn frame(&mut self, elapsed: f32) {
        self.look();
        let Some(Room { field, pose, .. }) = &self.room else {
            return;
        };
        let was_dry = self.water.drops().is_empty();
        let spout = self.tap.open.then(|| pose.to_scan(self.tap.spout()));
        self.water.advance(elapsed, field, spout);
        let edge = HALF + SPILL / pose.scale;
        self.water
            .retain(|d| pose.to_local(d.at).iter().all(|x| x.abs() <= edge));
        if self.changed || !was_dry || !self.water.drops().is_empty() {
            self.draw(*pose);
        }
    }

    fn draw(&mut self, pose: Pose) {
        let (drops, ahead) = (self.water.drops(), self.water.left);
        self.volume
            .update(&draw::mesh(&self.tap, drops, &pose, ahead, HALF));
        self.changed = false;
    }
}

struct Component;

impl Application for Component {
    fn init() {
        let volume = Volume::new(Vec3 {
            x: SIDE,
            y: SIDE,
            z: SIDE,
        });
        let tap = Tap::new(START);
        volume.set_collider(&tap.collider());
        let mut app = App {
            volume,
            tap,
            water: Water::default(),
            room: None,
            changed: false,
        };
        app.draw(Pose::HERE);
        APP.with_borrow_mut(|a| *a = Some(app));
    }

    /// This app has no panels.
    fn on_pointer(_event: PointerEvent) {}
}

impl VolumeApplication for Component {
    fn on_volume_pointer(event: VolumePointerEvent) {
        APP.with_borrow_mut(|a| {
            let Some(app) = a else { return };
            if app.tap.handle(&event, HALF) {
                app.volume.set_collider(&app.tap.collider());
                app.changed = true;
            }
        });
    }

    /// The water runs along whatever is there, wherever the box stands.
    fn on_volume_support(_support: VolumeSupport) {}
}

impl Animation for Component {
    fn on_frame(elapsed: f32) {
        APP.with_borrow_mut(|a| {
            if let Some(app) = a {
                app.frame(elapsed);
            }
        });
    }
}

export!(Component);
