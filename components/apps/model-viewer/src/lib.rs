//! A volume app that shows 3D models. The model sits in a volume and turns when dragged;
//! a panel beside it names the model and has buttons to page through the models, switch
//! between smooth and flat shading, color by normal, and reset the turn.
//!
//! Besides the models built into it, it opens model files the user hands it through the
//! host (`opener::open`): OBJ, STL, PLY and glTF, whose color textures it shows as
//! colors at the vertices. An opened model joins the list after the
//! built-in ones and is shown at once. One with more triangles than fit is simplified.
//!
//! The flow of one interaction:
//! - a press on the volume's collider starts a drag, remembering the ray's direction;
//! - each move turns the model by how far the ray has swung since then, and the app sends
//!   the turned mesh to the host (`Volume::update`);
//! - a release keeps the turn, a cancel puts back the turn from before the drag.
//!
//! The panel works like the other sample apps: a click is a down and an up on the same
//! button, and every change redraws the panel's pixels and the volume's mesh.
//!
//! Everything but the two host resources lives in `View`, so the tests run without a host.

mod formats;
mod geom;
mod models;
mod obj;
mod texture;

use std::cell::RefCell;
use std::f32::consts::{FRAC_PI_2, PI};

use exports::spatial::system::application::Guest as Application;
use exports::spatial::system::opener::Guest as Opener;
use exports::spatial::system::volume_application::Guest as VolumeApplication;
use geom::{Model, Rotation, V3, normalize};
use gfx::{Canvas, Phase, Presses, Rect, text_width};
use models::{Entry, MODELS};
use spatial::system::surfaces::Window;
use spatial::system::types::{Collider, PointerEvent, PointerPhase, Ray, Vec3, VolumePointerEvent};
use spatial::system::volumes::{Mesh, Volume};

wit_bindgen::generate!({ world: "volume-opener-app", path: "../../../wit" });

/// Side of the volume's box in metres.
const SIDE: f32 = 0.4;
/// Radius the model is scaled to. Inside half the side, so no turn takes it out of the box.
const RADIUS: f32 = 0.19;
/// How many times the ray's swing the model turns, so a short drag turns it a long way.
const GAIN: f32 = 4.0;
/// The most triangles a model keeps. Flat shading gives each its own three corners, and
/// the host takes at most 65536 vertices.
const MAX_TRIANGLES: usize = 65536 / 3;
/// Opened models kept in the list. Opening another drops the oldest.
const MAX_OPENED: usize = 8;

const SIZE: u32 = 256;
const PREV: Rect = Rect::new(12, 112, 64, 52);
const RESET: Rect = Rect::new(84, 112, 88, 52);
const NEXT: Rect = Rect::new(180, 112, 64, 52);
const SHADING: Rect = Rect::new(12, 180, 112, 52);
const COLORING: Rect = Rect::new(132, 180, 112, 52);
const BUTTONS: [Rect; 5] = [PREV, RESET, NEXT, SHADING, COLORING];

const BACKGROUND: [u8; 4] = [24, 28, 40, 255];
const DIM: [u8; 4] = [130, 140, 165, 255];
const BRIGHT: [u8; 4] = [240, 240, 240, 255];
const FACE: [u8; 4] = [60, 70, 100, 255];
const FACE_PRESSED: [u8; 4] = [90, 110, 160, 255];
const FACE_ON: [u8; 4] = [60, 150, 255, 255];

/// A drag on the model: which pointer, where its ray pointed and how the model was turned
/// when it started.
#[derive(Clone, Copy, Debug)]
struct Drag {
    pointer: u32,
    start: (f32, f32),
    from: Rotation,
}

/// The ray's direction as (angle around the vertical, angle above the horizontal). The
/// volume stays upright and faces the viewer, so its +Y is up and the viewer is toward +Z.
fn angles(direction: V3) -> (f32, f32) {
    let d = normalize(direction);
    (d[0].atan2(-d[2]), d[1].clamp(-1.0, 1.0).asin())
}

/// `a` wrapped into -PI..PI, so a swing across straight behind does not spin the model.
fn wrap(a: f32) -> f32 {
    (a + PI).rem_euclid(2.0 * PI) - PI
}

/// Where a model in the list comes from.
enum Source {
    Builtin(&'static Entry),
    /// Read from a file, simplified if need be and fitted into the unit sphere.
    Opened {
        model: Model,
        /// Its triangles in the file, if it had to be simplified.
        simplified_from: Option<usize>,
    },
}

struct Item {
    name: String,
    /// Whether it starts with flat shading.
    flat: bool,
    source: Source,
}

/// The app's state, apart from the host resources it draws into.
struct View {
    /// The built-in models, then the opened ones, oldest first.
    items: Vec<Item>,
    index: usize,
    /// The current model, fitted into the unit sphere, smooth and flat.
    smooth: Model,
    faceted: Model,
    flat: bool,
    normal_colors: bool,
    rotation: Rotation,
    drag: Option<Drag>,
    presses: Presses,
}

impl View {
    fn new() -> Self {
        let items = MODELS
            .iter()
            .map(|e| Item {
                name: e.name.into(),
                flat: e.flat,
                source: Source::Builtin(e),
            })
            .collect();
        let mut v = View {
            items,
            index: 0,
            smooth: Model::default(),
            faceted: Model::default(),
            flat: false,
            normal_colors: false,
            rotation: Self::initial(),
            drag: None,
            presses: Presses::default(),
        };
        v.select(0);
        v
    }

    /// A turn that shows a little of the top and the side.
    fn initial() -> Rotation {
        Rotation {
            yaw: -0.5,
            pitch: 0.35,
        }
    }

    fn select(&mut self, index: usize) {
        let item = &self.items[index];
        self.index = index;
        self.smooth = match &item.source {
            Source::Builtin(entry) => entry.build(),
            Source::Opened { model, .. } => model.clone(),
        };
        self.faceted = self.smooth.flat();
        self.flat = item.flat;
        self.rotation = Self::initial();
        self.drag = None;
    }

    /// Reads a model file, adds it to the list and shows it.
    fn open(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        let opened = formats::open(name, bytes)?;
        let triangles = opened.model.triangles();
        let mut model = opened.model.simplify(MAX_TRIANGLES);
        model.fit_unit();
        let simplified_from = (triangles > MAX_TRIANGLES).then_some(triangles);
        let title = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
        let opened_count = self.items.len() - MODELS.len();
        if opened_count >= MAX_OPENED {
            self.items.remove(MODELS.len());
        }
        self.items.push(Item {
            name: title.to_ascii_uppercase(),
            flat: opened.flat,
            source: Source::Opened {
                model,
                simplified_from,
            },
        });
        self.select(self.items.len() - 1);
        Ok(())
    }

    fn model(&self) -> &Model {
        if self.flat {
            &self.faceted
        } else {
            &self.smooth
        }
    }

    /// Handles a panel event. Returns whether anything changed that needs a redraw.
    fn on_panel(&mut self, pointer: u32, phase: Phase, x: f32, y: f32) -> bool {
        let moved = matches!(phase, Phase::Move);
        let Some(button) = self.presses.handle(&BUTTONS, pointer, phase, x, y) else {
            // A press or a cancel changes how a button looks; a move never does.
            return !moved;
        };
        let n = self.items.len();
        // In the order of `BUTTONS`.
        match button {
            0 => self.select((self.index + n - 1) % n),
            1 => self.rotation = Self::initial(),
            2 => self.select((self.index + 1) % n),
            3 => self.flat = !self.flat,
            _ => self.normal_colors = !self.normal_colors,
        }
        true
    }

    /// Handles a volume event. Returns whether the model turned.
    fn on_volume(
        &mut self,
        pointer: u32,
        phase: PointerPhase,
        direction: V3,
        on_model: bool,
    ) -> bool {
        match (phase, self.drag) {
            // Only a press that lands on the model starts a drag, and one at a time.
            (PointerPhase::Down, None) if on_model => {
                self.drag = Some(Drag {
                    pointer,
                    start: angles(direction),
                    from: self.rotation,
                });
                false
            }
            (PointerPhase::Move | PointerPhase::Up, Some(d)) if d.pointer == pointer => {
                let (a, b) = angles(direction);
                self.rotation = Rotation {
                    yaw: d.from.yaw + GAIN * wrap(a - d.start.0),
                    pitch: (d.from.pitch - GAIN * (b - d.start.1)).clamp(-FRAC_PI_2, FRAC_PI_2),
                };
                if phase == PointerPhase::Up {
                    self.drag = None;
                }
                true
            }
            (PointerPhase::Cancel, Some(d)) if d.pointer == pointer => {
                self.rotation = d.from;
                self.drag = None;
                true
            }
            _ => false,
        }
    }

    /// The model turned and scaled into the volume, as the host takes it.
    fn mesh(&self) -> Mesh {
        let m = self.model();
        let r = self.rotation;
        let mut out = Mesh {
            positions: Vec::with_capacity(m.positions.len() * 3),
            normals: Vec::with_capacity(m.normals.len() * 3),
            colors: Vec::with_capacity(m.colors.len() * 4),
            indices: m.indices.clone(),
        };
        for ((&p, &n), &c) in m.positions.iter().zip(&m.normals).zip(&m.colors) {
            out.positions.extend(r.apply(p).map(|x| x * RADIUS));
            out.normals.extend(r.apply(n));
            // Colored by normal, the colors stay on the model as it turns.
            let c = if self.normal_colors {
                n.map(|x| ((x * 0.5 + 0.5) * 255.0).round() as u8)
            } else {
                [c[0], c[1], c[2]]
            };
            out.colors.extend([c[0], c[1], c[2], 255]);
        }
        out
    }

    fn panel(&self) -> Canvas {
        let mut c = Canvas::new(SIZE, SIZE);
        c.fill(Rect::new(0, 0, SIZE, SIZE), BACKGROUND);
        let centered = |c: &mut Canvas, y: u32, scale: u32, s: &str, color| {
            c.text((SIZE - text_width(s, scale)) / 2, y, scale, s, color);
        };
        centered(&mut c, 10, 2, "MODEL VIEWER", DIM);
        let name = &self.items[self.index].name;
        // As large as fits, and cut short at the smallest size.
        let (scale, name) = match [5, 3, 2]
            .into_iter()
            .find(|&s| text_width(name, s) <= SIZE - 16)
        {
            Some(s) => (s, name.clone()),
            None => {
                let fit = ((SIZE - 16) / 8) as usize - 2;
                (
                    2,
                    format!("{}..", name.chars().take(fit).collect::<String>()),
                )
            }
        };
        centered(&mut c, 42 - 5 * scale / 2, scale, &name, BRIGHT);
        let simplified_from = match self.items[self.index].source {
            Source::Opened {
                simplified_from, ..
            } => simplified_from,
            Source::Builtin(_) => None,
        };
        let mut page = format!("{}/{}", self.index + 1, self.items.len());
        if simplified_from.is_some() {
            page += "  SIMPLIFIED";
        }
        centered(&mut c, 64, 2, &page, DIM);
        let m = self.model();
        // A simplified model also shows how many triangles the file had.
        let mut stats = format!("V {}  T {}", m.positions.len(), m.triangles());
        if let Some(n) = simplified_from {
            stats += &format!("/{n}");
        }
        centered(&mut c, 84, 2, &stats, DIM);

        let labels = [
            "<",
            "RESET",
            ">",
            if self.flat { "FLAT" } else { "SMOOTH" },
            if self.normal_colors {
                "NORMAL"
            } else {
                "COLOR"
            },
        ];
        let on = [false, false, false, self.flat, self.normal_colors];
        for (i, (b, label)) in BUTTONS.iter().zip(labels).enumerate() {
            let face = if self.presses.is_pressed(i) {
                FACE_PRESSED
            } else if on[i] {
                FACE_ON
            } else {
                FACE
            };
            c.fill(*b, face);
            let scale = if label.len() == 1 { 5 } else { 3 };
            let (w, h) = (text_width(label, scale), 5 * scale);
            c.text(
                b.x + (b.w - w) / 2,
                b.y + (b.h - h) / 2,
                scale,
                label,
                BRIGHT,
            );
        }
        c
    }
}

/// An icosahedron split once, a little inside the model's sphere: 80 triangles to hit-test
/// however the model is turned.
fn collider() -> Collider {
    let mut m = Model::default();
    let t = (1.0 + 5f32.sqrt()) / 2.0;
    let corners: [V3; 12] = [
        [-1.0, t, 0.0],
        [1.0, t, 0.0],
        [-1.0, -t, 0.0],
        [1.0, -t, 0.0],
        [0.0, -1.0, t],
        [0.0, 1.0, t],
        [0.0, -1.0, -t],
        [0.0, 1.0, -t],
        [t, 0.0, -1.0],
        [t, 0.0, 1.0],
        [-t, 0.0, -1.0],
        [-t, 0.0, 1.0],
    ];
    m.positions = corners.map(normalize).to_vec();
    let faces: [[u32; 3]; 20] = [
        [0, 11, 5],
        [0, 5, 1],
        [0, 1, 7],
        [0, 7, 10],
        [0, 10, 11],
        [1, 5, 9],
        [5, 11, 4],
        [11, 10, 2],
        [10, 7, 6],
        [7, 1, 8],
        [3, 9, 4],
        [3, 4, 2],
        [3, 2, 6],
        [3, 6, 8],
        [3, 8, 9],
        [4, 9, 5],
        [2, 4, 11],
        [6, 2, 10],
        [8, 6, 7],
        [9, 8, 1],
    ];
    for [a, b, c] in faces {
        let mut mid = |i: u32, j: u32| {
            let p = normalize(geom::add(m.positions[i as usize], m.positions[j as usize]));
            m.positions.push(p);
            m.positions.len() as u32 - 1
        };
        let (ab, bc, ca) = (mid(a, b), mid(b, c), mid(c, a));
        m.indices
            .extend([a, ab, ca, b, bc, ab, c, ca, bc, ab, bc, ca]);
    }
    Collider {
        positions: m
            .positions
            .iter()
            .flat_map(|p| p.map(|x| x * RADIUS))
            .collect(),
        indices: m.indices,
    }
}

struct Viewer {
    window: Window,
    volume: Volume,
    view: View,
}

impl Viewer {
    fn draw_panel(&self) {
        self.window.update(&self.view.panel().pixels);
    }

    fn draw_model(&self) {
        self.volume.update(&self.view.mesh());
    }
}

thread_local! {
    static APP: RefCell<Option<Viewer>> = const { RefCell::new(None) };
}

struct Component;

impl Application for Component {
    fn init() {
        let volume = Volume::new(Vec3 {
            x: SIDE,
            y: SIDE,
            z: SIDE,
        });
        volume.set_collider(&collider());
        let app = Viewer {
            window: Window::new(SIZE, SIZE),
            volume,
            view: View::new(),
        };
        app.draw_panel();
        app.draw_model();
        APP.with_borrow_mut(|a| *a = Some(app));
    }

    fn on_pointer(event: PointerEvent) {
        APP.with_borrow_mut(|a| {
            let Some(app) = a else { return };
            let phase = match event.phase {
                PointerPhase::Down => Phase::Down,
                PointerPhase::Up => Phase::Up,
                PointerPhase::Move => Phase::Move,
                PointerPhase::Cancel => Phase::Cancel,
            };
            let before = (
                app.view.index,
                app.view.flat,
                app.view.normal_colors,
                app.view.rotation,
            );
            if app.view.on_panel(event.pointer_id, phase, event.x, event.y) {
                app.draw_panel();
                if before
                    != (
                        app.view.index,
                        app.view.flat,
                        app.view.normal_colors,
                        app.view.rotation,
                    )
                {
                    app.draw_model();
                }
            }
        });
    }
}

impl Opener for Component {
    fn accepts() -> Vec<String> {
        formats::EXTENSIONS.iter().map(|e| e.to_string()).collect()
    }

    fn open(name: String, contents: Vec<u8>) -> Result<(), String> {
        APP.with_borrow_mut(|a| {
            let Some(app) = a else {
                return Err("the viewer has not started yet".into());
            };
            app.view.open(&name, &contents)?;
            app.draw_panel();
            app.draw_model();
            Ok(())
        })
    }
}

impl VolumeApplication for Component {
    fn on_volume_pointer(event: VolumePointerEvent) {
        APP.with_borrow_mut(|a| {
            let Some(app) = a else { return };
            let Ray { direction: d, .. } = event.ray;
            if app.view.on_volume(
                event.pointer_id,
                event.phase,
                [d.x, d.y, d.z],
                event.point.is_some(),
            ) {
                app.draw_model();
            }
        });
    }
}

export!(Component);

#[cfg(test)]
mod tests {
    use super::*;

    fn click(v: &mut View, b: Rect) -> bool {
        let (x, y) = ((b.x + b.w / 2) as f32, (b.y + b.h / 2) as f32);
        v.on_panel(1, Phase::Down, x, y);
        v.on_panel(1, Phase::Up, x, y)
    }

    /// A ray direction `yaw` radians right of straight ahead and `pitch` above it.
    fn toward(yaw: f32, pitch: f32) -> V3 {
        [
            yaw.sin() * pitch.cos(),
            pitch.sin(),
            -yaw.cos() * pitch.cos(),
        ]
    }

    #[test]
    fn the_buttons_page_through_the_models_and_wrap_around() {
        let mut v = View::new();
        assert!(click(&mut v, NEXT));
        assert_eq!(v.index, 1);
        click(&mut v, PREV);
        click(&mut v, PREV);
        assert_eq!(v.index, MODELS.len() - 1);
        assert_eq!(
            v.flat, MODELS[v.index].flat,
            "each model starts with its own shading"
        );
    }

    #[test]
    fn shading_and_coloring_toggle_and_change_the_mesh() {
        let mut v = View::new();
        let smooth = v.mesh();
        click(&mut v, SHADING);
        let flat = v.mesh();
        assert!(flat.positions.len() > smooth.positions.len());
        assert_eq!(flat.indices.len(), smooth.indices.len());
        click(&mut v, COLORING);
        assert_ne!(v.mesh().colors, flat.colors);
        click(&mut v, SHADING);
        assert_eq!(v.mesh().positions, smooth.positions);
    }

    #[test]
    fn a_drag_on_the_model_turns_it_and_a_release_keeps_the_turn() {
        let mut v = View::new();
        let start = v.rotation;
        assert!(!v.on_volume(1, PointerPhase::Down, toward(0.0, 0.0), true));
        assert!(
            v.on_volume(1, PointerPhase::Move, toward(0.1, 0.05), false),
            "moves count off the model too"
        );
        assert!(
            (v.rotation.yaw - (start.yaw + GAIN * 0.1)).abs() < 1e-4,
            "right swings the front right"
        );
        assert!(
            (v.rotation.pitch - (start.pitch - GAIN * 0.05)).abs() < 1e-4,
            "up tips the front up"
        );
        v.on_volume(1, PointerPhase::Up, toward(0.1, 0.05), false);
        let kept = v.rotation;
        assert!(
            !v.on_volume(1, PointerPhase::Move, toward(0.3, 0.0), false),
            "no drag after the release"
        );
        assert_eq!(v.rotation, kept);
    }

    #[test]
    fn a_cancel_puts_back_the_turn_and_other_pointers_are_ignored() {
        let mut v = View::new();
        let start = v.rotation;
        assert!(
            !v.on_volume(1, PointerPhase::Down, toward(0.0, 0.0), false),
            "a press beside the model"
        );
        assert!(!v.on_volume(1, PointerPhase::Move, toward(0.2, 0.0), false));
        v.on_volume(1, PointerPhase::Down, toward(0.0, 0.0), true);
        v.on_volume(2, PointerPhase::Down, toward(0.0, 0.0), true);
        assert!(!v.on_volume(2, PointerPhase::Move, toward(0.2, 0.0), false));
        v.on_volume(1, PointerPhase::Move, toward(0.2, 1.4), false);
        assert_eq!(
            v.rotation.pitch, -FRAC_PI_2,
            "it tips no further than straight up"
        );
        v.on_volume(1, PointerPhase::Cancel, toward(0.2, 0.0), false);
        assert_eq!(v.rotation, start);
    }

    #[test]
    fn a_swing_across_straight_behind_is_a_small_turn() {
        assert!((wrap(2.0 * PI - 0.1) - -0.1).abs() < 1e-5);
        let (a, _) = angles(toward(PI - 0.05, 0.0));
        let (b, _) = angles(toward(-PI + 0.05, 0.0));
        assert!(wrap(b - a).abs() < 0.11);
    }

    #[test]
    fn every_model_stays_inside_the_box_however_it_is_turned() {
        let mut v = View::new();
        for _ in 0..MODELS.len() {
            for flat in [false, true] {
                v.flat = flat;
                for (yaw, pitch) in [(0.0, 0.0), (0.8, 1.2), (-2.5, -1.5707964)] {
                    v.rotation = Rotation { yaw, pitch };
                    let m = v.mesh();
                    let vertices = m.positions.len() / 3;
                    assert!(m.positions.iter().all(|p| p.abs() <= SIDE / 2.0));
                    assert_eq!(m.normals.len(), vertices * 3);
                    assert_eq!(m.colors.len(), vertices * 4);
                    assert!(m.indices.iter().all(|&i| (i as usize) < vertices));
                    assert!(vertices <= 65536 && m.indices.len() / 3 <= 65536);
                }
            }
            click(&mut v, NEXT);
        }
    }

    #[test]
    fn an_opened_file_joins_the_list_and_is_shown() {
        let mut v = View::new();
        v.open("tri.obj", b"v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n")
            .unwrap();
        assert_eq!(v.index, MODELS.len());
        assert_eq!(v.items[v.index].name, "TRI");
        assert!(v.flat, "an OBJ without normals starts flat");
        assert_eq!(v.mesh().indices.len(), 3);
        click(&mut v, NEXT);
        assert_eq!(v.index, 0, "paging wraps past the opened model");
        assert!(v.open("junk.obj", b"f 1 2 3\n").is_err());
        assert_eq!(
            v.items.len(),
            MODELS.len() + 1,
            "a file that fails adds nothing"
        );
    }

    #[test]
    fn only_the_newest_opened_models_are_kept() {
        let mut v = View::new();
        for i in 0..MAX_OPENED + 2 {
            v.open(
                &format!("m{i}.obj"),
                b"v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n",
            )
            .unwrap();
        }
        assert_eq!(v.items.len(), MODELS.len() + MAX_OPENED);
        assert_eq!(v.items[MODELS.len()].name, "M2");
        assert_eq!(v.index, v.items.len() - 1);
    }

    #[test]
    fn a_model_with_too_many_triangles_is_simplified_to_fit() {
        // A grid of 200 by 200 squares: 80000 triangles.
        let n = 200;
        let mut src = String::new();
        for i in 0..=n {
            for j in 0..=n {
                src += &format!("v {i} {} {j}\n", ((i * j) as f32 * 0.01).sin());
            }
        }
        for i in 0..n {
            for j in 0..n {
                let k = |i: usize, j: usize| i * (n + 1) + j + 1;
                src += &format!(
                    "f {} {} {} {}\n",
                    k(i, j),
                    k(i, j + 1),
                    k(i + 1, j + 1),
                    k(i + 1, j)
                );
            }
        }
        let mut v = View::new();
        v.open("terrain.obj", src.as_bytes()).unwrap();
        let t = v.model().triangles();
        assert!(t <= MAX_TRIANGLES && t > MAX_TRIANGLES / 4, "{t} triangles");
        v.flat = true;
        let m = v.mesh();
        assert!(m.positions.len() / 3 <= 65536);
        assert!(m.positions.iter().all(|p| p.abs() <= SIDE / 2.0));
        assert!(v.panel().pixels.len() == (SIZE * SIZE * 4) as usize);
    }

    #[test]
    fn a_long_name_is_cut_short_to_fit_the_panel() {
        let mut v = View::new();
        let long = format!("{}.obj", "A".repeat(80));
        v.open(&long, b"v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n")
            .unwrap();
        v.panel();
    }

    #[test]
    fn the_collider_is_coarse_and_inside_the_box() {
        let c = collider();
        assert_eq!(c.indices.len(), 80 * 3);
        assert!(c.positions.iter().all(|p| p.abs() <= SIDE / 2.0));
        assert!(
            c.indices
                .iter()
                .all(|&i| (i as usize) < c.positions.len() / 3)
        );
    }

    #[test]
    fn the_panel_is_exactly_the_window_size_and_shows_a_press() {
        let mut v = View::new();
        let idle = v.panel().pixels;
        assert_eq!(idle.len(), (SIZE * SIZE * 4) as usize);
        assert!(v.on_panel(1, Phase::Down, (NEXT.x + 2) as f32, (NEXT.y + 2) as f32));
        assert_ne!(v.panel().pixels, idle);
        assert!(
            !v.on_panel(1, Phase::Move, 0.0, 0.0),
            "a move needs no redraw"
        );
    }
}
