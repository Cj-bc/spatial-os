//! A volume app: a cube whose faces change color when clicked. It draws one mesh and
//! gives the compositor a coarser one, its box as twelve triangles, to hit-test. Which
//! face was clicked comes from the volume-local point the compositor delivers.

use std::cell::RefCell;

use exports::spatial::system::application::Guest as Application;
use exports::spatial::system::volume_application::Guest as VolumeApplication;
use spatial::system::types::{
    Collider, PointerEvent, PointerPhase, Vec3, VolumePointerEvent, VolumeSupport,
};
use spatial::system::volumes::{Mesh, Volume};

wit_bindgen::generate!({ world: "volume-app", path: "../../../wit" });

/// Side of the box in metres. The cube fills it.
const SIDE: f32 = 0.3;

/// The six faces as (axis, sign): +X, -X, +Y, -Y, +Z, -Z.
const FACES: [(usize, f32); 6] = [
    (0, 1.0),
    (0, -1.0),
    (1, 1.0),
    (1, -1.0),
    (2, 1.0),
    (2, -1.0),
];
const COLORS: [[u8; 4]; 6] = [
    [230, 80, 70, 255],
    [70, 190, 110, 255],
    [240, 200, 60, 255],
    [90, 120, 230, 255],
    [200, 90, 220, 255],
    [70, 200, 220, 255],
];
const LIT: [u8; 4] = [250, 250, 250, 255];

struct Cube {
    volume: Volume,
    lit: [bool; 6],
    /// Pointers that went down on a face, and which face.
    presses: Vec<(u32, usize)>,
}

thread_local! {
    static APP: RefCell<Option<Cube>> = const { RefCell::new(None) };
}

/// A point on face `(axis, sign)`: `a` and `b` run across it from -1 to 1.
fn corner(axis: usize, sign: f32, a: f32, b: f32) -> [f32; 3] {
    let h = SIDE / 2.0;
    let mut p = [0.0; 3];
    p[axis] = sign * h;
    p[(axis + 1) % 3] = a * h;
    p[(axis + 2) % 3] = b * h;
    p
}

/// The face a point on the cube is on: the axis it is furthest along.
fn face_at(p: Vec3) -> usize {
    let c = [p.x, p.y, p.z];
    let axis = (0..3)
        .max_by(|&i, &j| c[i].abs().total_cmp(&c[j].abs()))
        .unwrap_or(0);
    FACES
        .iter()
        .position(|&(a, s)| a == axis && s * c[axis] >= 0.0)
        .unwrap_or(0)
}

/// Four corners per face, so each face has its own flat normal and color.
fn mesh(lit: &[bool; 6]) -> Mesh {
    let mut m = Mesh {
        positions: vec![],
        normals: vec![],
        colors: vec![],
        indices: vec![],
    };
    for (i, &(axis, sign)) in FACES.iter().enumerate() {
        let base = (m.positions.len() / 3) as u32;
        let mut normal = [0.0; 3];
        normal[axis] = sign;
        let color = if lit[i] { LIT } else { COLORS[i] };
        for (a, b) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            m.positions.extend(corner(axis, sign, a, b));
            m.normals.extend(normal);
            m.colors.extend(color);
        }
        m.indices
            .extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    m
}

/// The box as twelve triangles. Here it matches the cube; a detailed model would keep a
/// collider this coarse and draw far more.
fn collider() -> Collider {
    let m = mesh(&[false; 6]);
    Collider {
        positions: m.positions,
        indices: m.indices,
    }
}

impl Cube {
    fn draw(&self) {
        self.volume.update(&mesh(&self.lit));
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
        volume.set_collider(&collider());
        let app = Cube {
            volume,
            lit: [false; 6],
            presses: vec![],
        };
        app.draw();
        APP.with_borrow_mut(|a| *a = Some(app));
    }

    /// This app has no panels.
    fn on_pointer(_event: PointerEvent) {}
}

impl VolumeApplication for Component {
    fn on_volume_pointer(event: VolumePointerEvent) {
        APP.with_borrow_mut(|a| {
            let Some(app) = a else { return };
            let id = event.pointer_id;
            let face = event.point.map(face_at);
            match event.phase {
                PointerPhase::Down => {
                    app.presses.retain(|(p, _)| *p != id);
                    if let Some(f) = face {
                        app.presses.push((id, f));
                    }
                }
                // A click is a down and an up on the same face.
                PointerPhase::Up => {
                    let pressed = app.presses.iter().position(|(p, _)| *p == id);
                    if let Some(i) = pressed {
                        let (_, f) = app.presses.remove(i);
                        if face == Some(f) {
                            app.lit[f] = !app.lit[f];
                            app.draw();
                        }
                    }
                }
                PointerPhase::Cancel => app.presses.retain(|(p, _)| *p != id),
                PointerPhase::Move => {}
            }
        });
    }
    /// The cube looks the same in the air, on a table or on a wall.
    fn on_volume_support(_: VolumeSupport) {}
}

export!(Component);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_point_on_a_face_names_that_face() {
        let h = SIDE / 2.0;
        let v = |x, y, z| Vec3 { x, y, z };
        assert_eq!(face_at(v(h, 0.01, -0.02)), 0);
        assert_eq!(face_at(v(-h, 0.0, 0.0)), 1);
        assert_eq!(face_at(v(0.05, h, 0.0)), 2);
        assert_eq!(face_at(v(0.0, -h, 0.1)), 3);
        assert_eq!(face_at(v(0.0, 0.0, h)), 4);
        assert_eq!(face_at(v(0.1, -0.1, -h)), 5);
    }

    #[test]
    fn the_mesh_stays_inside_the_box_and_every_index_names_a_vertex() {
        let m = mesh(&[false; 6]);
        assert!(m.positions.iter().all(|p| p.abs() <= SIDE / 2.0));
        let vertices = m.positions.len() / 3;
        assert_eq!(m.normals.len(), vertices * 3);
        assert_eq!(m.colors.len(), vertices * 4);
        assert!(m.indices.iter().all(|&i| (i as usize) < vertices));
        assert_eq!(collider().indices.len(), 12 * 3);
    }
}
