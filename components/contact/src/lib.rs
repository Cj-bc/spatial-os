//! Touching the real room, for apps that simulate things in it. An app takes a scan (WIT
//! `room`), adds its surfaces to a [`Field`] once, and then asks the field about as many
//! points a frame as it likes: a query looks at one cell, however many triangles there are.

pub type V3 = [f32; 3];

pub fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
pub fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub fn scale(a: V3, s: f32) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}
pub fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
pub fn len(a: V3) -> f32 {
    dot(a, a).sqrt()
}

/// Where a volume is in its scan: the WIT `standing`, as x, y, z and x, y, z, w.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub position: V3,
    pub orientation: [f32; 4],
    pub scale: f32,
}

impl Pose {
    pub const HERE: Pose = Pose {
        position: [0.0; 3],
        orientation: [0.0, 0.0, 0.0, 1.0],
        scale: 1.0,
    };

    /// A direction of the volume in the scan's coordinates.
    pub fn turn(&self, v: V3) -> V3 {
        turned(self.orientation, v)
    }
    /// A direction of the scan in the volume's coordinates.
    pub fn turn_back(&self, v: V3) -> V3 {
        let [x, y, z, w] = self.orientation;
        turned([-x, -y, -z, w], v)
    }
    /// A volume-local point in the scan's coordinates.
    pub fn to_scan(&self, p: V3) -> V3 {
        add(self.position, self.turn(scale(p, self.scale)))
    }
    /// A point of the scan in the volume's coordinates.
    pub fn to_local(&self, p: V3) -> V3 {
        scale(self.turn_back(sub(p, self.position)), 1.0 / self.scale)
    }
}

/// `v` turned by the unit quaternion `q`.
fn turned(q: [f32; 4], v: V3) -> V3 {
    let u = [q[0], q[1], q[2]];
    let t = add(cross(u, v), scale(v, q[3]));
    add(v, scale(cross(u, t), 2.0))
}

/// Side of a cell in metres.
const CELL: f32 = 0.05;
/// How far from a surface cells know about it: past the reach of any query from the far
/// corner of a cell.
const BAND: f32 = MAX_RADIUS + THICKNESS + CELL;
/// The largest thing the field can tell about: something further than this from every
/// surface touches nothing.
pub const MAX_RADIUS: f32 = 0.03;
/// How deep under a surface a point still counts as sunk into it and is told the way back.
/// A point deeper than this is on the other side, such as under a table. A moving point must
/// be asked about at least this often along its way, or it can pass through.
pub const THICKNESS: f32 = 0.04;
/// Marks a cell that is near no surface.
const FAR: f32 = f32::INFINITY;

/// The side of a surface that things touch. A scan does not say which side is the room's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// The upper side, for floors and tables. Steep parts, such as a cupboard's front, are
    /// taken as `Origin`.
    Top,
    /// The side the scan's origin is on, for walls and ceilings: the volume is in the room.
    Origin,
}
/// The least a unit normal rises on a surface that has an upper side.
const LEVEL: f32 = 0.5;

/// Where a point is relative to the surface nearest to it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Contact {
    /// Away from the surface, a unit vector.
    pub normal: V3,
    /// Metres from the surface along `normal`; negative for a point sunk into it.
    pub distance: f32,
}

/// The distance to the nearest surface, worked out once for the middle of every cell of a box
/// centered on the scan's origin.
pub struct Field {
    cells: [usize; 3],
    half: V3,
    distance: Vec<f32>,
    normal: Vec<V3>,
}

impl Field {
    /// A field without surfaces, `half` metres to each side of the origin.
    pub fn new(half: V3) -> Field {
        let cells = half.map(|h| (2.0 * h / CELL).ceil().max(1.0) as usize);
        let count = cells.iter().product();
        Field {
            cells,
            half,
            distance: vec![FAR; count],
            normal: vec![[0.0; 3]; count],
        }
    }

    /// Adds a surface: x, y, z per vertex, and three vertex numbers per triangle.
    pub fn add(&mut self, positions: &[f32], indices: &[u32], side: Side) {
        let vertex = |i: u32| -> V3 {
            let at = i as usize * 3;
            [positions[at], positions[at + 1], positions[at + 2]]
        };
        for t in indices.as_chunks::<3>().0 {
            self.add_triangle([vertex(t[0]), vertex(t[1]), vertex(t[2])], side);
        }
    }

    /// Adds a level floor at height `y` that fills the box from side to side.
    pub fn add_floor(&mut self, y: f32) {
        let [x, _, z] = self.half;
        let positions = [-x, y, z, x, y, z, x, y, -z, -x, y, -z];
        self.add(&positions, &[0, 1, 2, 0, 2, 3], Side::Top);
    }

    fn add_triangle(&mut self, t: [V3; 3], side: Side) {
        let across = cross(sub(t[1], t[0]), sub(t[2], t[0]));
        let twice_area = len(across);
        if twice_area < 1e-9 {
            return;
        }
        let mut normal = scale(across, 1.0 / twice_area);
        let away = if side == Side::Top && normal[1].abs() >= LEVEL {
            normal[1] < 0.0
        } else {
            dot(normal, t[0]) > 0.0
        };
        if away {
            normal = scale(normal, -1.0);
        }
        let mut range = [(0, 0); 3];
        for k in 0..3 {
            let low = t.iter().map(|p| p[k]).fold(FAR, f32::min) - BAND;
            let high = t.iter().map(|p| p[k]).fold(-FAR, f32::max) + BAND;
            if high < -self.half[k] || low > self.half[k] {
                return;
            }
            let cell =
                |x: f32| (((x + self.half[k]) / CELL).max(0.0) as usize).min(self.cells[k] - 1);
            range[k] = (cell(low), cell(high));
        }
        for y in range[1].0..=range[1].1 {
            for z in range[2].0..=range[2].1 {
                for x in range[0].0..=range[0].1 {
                    let c = self.middle([x, y, z]);
                    let height = dot(normal, sub(c, t[0]));
                    if height.abs() > BAND {
                        continue;
                    }
                    let nearest = closest_point(c, &t);
                    let away = sub(c, nearest);
                    let d = len(away);
                    let i = self.index([x, y, z]);
                    if d >= self.distance[i].abs() {
                        continue;
                    }
                    // Straight above or below the triangle the surface has a front and a
                    // back. Past its edge there is only the way out, round the edge.
                    let beside = len(sub(away, scale(normal, height))) > 1e-4;
                    (self.distance[i], self.normal[i]) = if beside {
                        (d, scale(away, 1.0 / d))
                    } else {
                        (height, normal)
                    };
                }
            }
        }
    }

    /// The surface within `radius` of `p`, at most [`MAX_RADIUS`], if there is one.
    pub fn contact(&self, p: V3, radius: f32) -> Option<Contact> {
        let mut cell = [0; 3];
        for k in 0..3 {
            let at = (p[k] + self.half[k]) / CELL;
            if !(at >= 0.0 && at < self.cells[k] as f32) {
                return None;
            }
            cell[k] = at as usize;
        }
        let i = self.index(cell);
        if self.distance[i] == FAR {
            return None;
        }
        // The surface is taken to be flat across the cell.
        let normal = self.normal[i];
        let distance = self.distance[i] + dot(normal, sub(p, self.middle(cell)));
        (distance < radius && distance > -THICKNESS).then_some(Contact { normal, distance })
    }

    fn index(&self, [x, y, z]: [usize; 3]) -> usize {
        (y * self.cells[2] + z) * self.cells[0] + x
    }
    fn middle(&self, cell: [usize; 3]) -> V3 {
        [0, 1, 2].map(|k| (cell[k] as f32 + 0.5) * CELL - self.half[k])
    }
}

/// The point of triangle `t` nearest to `p`.
fn closest_point(p: V3, [a, b, c]: &[V3; 3]) -> V3 {
    let (ab, ac) = (sub(*b, *a), sub(*c, *a));
    let along = |from: V3, way: V3, t: f32| add(from, scale(way, t));
    let ap = sub(p, *a);
    let (d1, d2) = (dot(ab, ap), dot(ac, ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return *a;
    }
    let bp = sub(p, *b);
    let (d3, d4) = (dot(ab, bp), dot(ac, bp));
    if d3 >= 0.0 && d4 <= d3 {
        return *b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return along(*a, ab, d1 / (d1 - d3));
    }
    let cp = sub(p, *c);
    let (d5, d6) = (dot(ab, cp), dot(ac, cp));
    if d6 >= 0.0 && d5 <= d6 {
        return *c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return along(*a, ac, d2 / (d2 - d6));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && d4 - d3 >= 0.0 && d5 - d6 >= 0.0 {
        let t = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return along(*b, sub(*c, *b), t);
    }
    let whole = va + vb + vc;
    along(along(*a, ab, vb / whole), ac, vc / whole)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: V3, b: V3) -> bool {
        len(sub(a, b)) < 1e-4
    }

    /// A level table top 1 m wide and deep at height `y`.
    fn table(field: &mut Field, y: f32) {
        let positions = [-0.5, y, 0.5, 0.5, y, 0.5, 0.5, y, -0.5, -0.5, y, -0.5];
        field.add(&positions, &[0, 1, 2, 0, 2, 3], Side::Top);
    }

    #[test]
    fn a_point_near_a_surface_is_told_its_exact_height_wherever_the_cells_fall() {
        for step in 0..20 {
            let y = -0.31 + step as f32 * 0.0037;
            let mut field = Field::new([1.0; 3]);
            table(&mut field, y);
            for (x, z) in [(0.0, 0.0), (0.21, -0.33), (-0.4, 0.4)] {
                for height in [-0.039, -0.01, 0.0, 0.012, 0.029] {
                    let c = field.contact([x, y + height, z], MAX_RADIUS);
                    let c = c.unwrap_or_else(|| panic!("nothing {height} from y = {y}"));
                    assert!((c.distance - height).abs() < 1e-5, "{c:?} at {height}");
                    assert!(near(c.normal, [0.0, 1.0, 0.0]));
                }
                assert_eq!(field.contact([x, y + 0.031, z], MAX_RADIUS), None);
                assert_eq!(field.contact([x, y - 0.041, z], MAX_RADIUS), None);
            }
        }
    }

    #[test]
    fn past_the_edge_of_a_surface_the_way_out_leads_round_the_edge() {
        let mut field = Field::new([1.0; 3]);
        table(&mut field, 0.0);
        // Below the top and just outside it: not lifted back up onto it.
        let c = field.contact([0.52, -0.02, 0.0], MAX_RADIUS).unwrap();
        assert!(c.normal[0] > 0.5 && c.distance > 0.0, "{c:?}");
        assert_eq!(field.contact([0.6, 0.0, 0.0], MAX_RADIUS), None);
    }

    #[test]
    fn a_wall_is_solid_from_the_side_the_origin_is_on_however_it_winds() {
        for indices in [[0, 1, 2, 0, 2, 3], [0, 2, 1, 0, 3, 2]] {
            let mut field = Field::new([1.0; 3]);
            let (x, w) = (0.72, 0.9);
            let positions = [x, -w, -w, x, w, -w, x, w, w, x, -w, w];
            field.add(&positions, &indices, Side::Origin);
            let c = field.contact([x - 0.01, 0.1, 0.1], MAX_RADIUS).unwrap();
            assert!(near(c.normal, [-1.0, 0.0, 0.0]) && (c.distance - 0.01).abs() < 1e-5);
            let sunk = field.contact([x + 0.02, 0.1, 0.1], MAX_RADIUS).unwrap();
            assert!((sunk.distance + 0.02).abs() < 1e-5, "{sunk:?}");
        }
    }

    #[test]
    fn a_table_is_solid_from_above_however_it_winds_and_its_steep_sides_from_the_origin() {
        let mut field = Field::new([1.0; 3]);
        let positions = [-0.5, 0.3, 0.5, 0.5, 0.3, 0.5, 0.5, 0.3, -0.5];
        field.add(&positions, &[0, 2, 1], Side::Top);
        let c = field.contact([0.2, 0.31, 0.1], MAX_RADIUS).unwrap();
        assert!(
            near(c.normal, [0.0, 1.0, 0.0]),
            "{c:?} above the origin too"
        );
        let mut field = Field::new([1.0; 3]);
        let positions = [0.4, -0.5, 0.5, 0.4, 0.5, 0.5, 0.4, 0.5, -0.5];
        field.add(&positions, &[0, 1, 2], Side::Top);
        let c = field.contact([0.39, 0.2, 0.1], MAX_RADIUS).unwrap();
        assert!(near(c.normal, [-1.0, 0.0, 0.0]), "{c:?}");
    }

    #[test]
    fn a_floor_can_be_made_up_and_points_outside_the_box_touch_nothing() {
        let mut field = Field::new([0.5, 1.0, 0.5]);
        assert_eq!(field.contact([0.0; 3], MAX_RADIUS), None);
        field.add_floor(-0.99);
        assert!(field.contact([0.49, -0.98, -0.49], MAX_RADIUS).is_some());
        for p in [[0.0, -1.1, 0.0], [0.6, -0.99, 0.0], [f32::NAN; 3]] {
            assert_eq!(field.contact(p, MAX_RADIUS), None);
        }
    }

    #[test]
    fn triangles_without_an_area_or_outside_the_box_are_left_out() {
        let mut field = Field::new([0.5; 3]);
        field.add(&[0.0; 9], &[0, 1, 2], Side::Top);
        field.add(
            &[5.0, 0.0, 0.0, 6.0, 0.0, 0.0, 5.0, 0.0, -1.0],
            &[0, 1, 2],
            Side::Top,
        );
        assert!(field.distance.iter().all(|&d| d == FAR));
    }

    #[test]
    fn a_pose_goes_to_the_scan_and_back() {
        let half = std::f32::consts::FRAC_1_SQRT_2;
        let pose = Pose {
            position: [1.0, 2.0, 3.0],
            orientation: [0.0, half, 0.0, half],
            scale: 2.0,
        };
        // A quarter turn about the vertical brings +Z to +X.
        assert!(near(pose.to_scan([0.0, 0.0, 0.5]), [2.0, 2.0, 3.0]));
        let p = [0.3, -0.2, 0.7];
        assert!(near(pose.to_local(pose.to_scan(p)), p));
        assert_eq!(Pose::HERE.to_scan(p), p);
    }
}
