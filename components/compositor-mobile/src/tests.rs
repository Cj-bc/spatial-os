use super::*;
use crate::geom::{IDENTITY, add, scale, sub};
use crate::spatial::system::types::{Collider, Quat, Screen as WitScreen};

const W: f32 = 400.0;
const H: f32 = 800.0;
const FRAME_MS: f64 = 1000.0 / 60.0;

/// What the desktop page passes: the rectangle one metre in front of the camera that a
/// 60-degree picture shows.
fn wit_screen() -> WitScreen {
    let h = 2.0 * (std::f32::consts::PI / 6.0).tan();
    WitScreen {
        center: v3(0.0, 0.0, -1.0),
        orientation: IDENTITY,
        width: h * W / H,
        height: h,
        pixel_width: W,
        pixel_height: H,
        eye: v3(0.0, 0.0, 0.0),
    }
}

fn screen() -> Screen {
    Screen::new(&wit_screen()).unwrap()
}

fn cube_collider(h: f32) -> Collider {
    // Two triangles facing +Z are enough to point at.
    Collider {
        positions: vec![-h, -h, h, h, -h, h, h, h, h, -h, h, h],
        indices: vec![0, 1, 2, 0, 2, 3],
    }
}

struct Phone {
    state: State,
    time: f64,
    surfaces: Vec<SurfaceInfo>,
    volumes: Vec<VolumeInfo>,
    screen: Option<WitScreen>,
    last: FrameResult,
}

fn ev(pointer_id: u32, phase: PointerPhase, at: Option<(f32, f32)>) -> SpatialEvent {
    SpatialEvent {
        pointer_id,
        phase,
        target_ray: at.map(|(x, y)| ray(x, y)),
        grip: None,
    }
}

/// A ray from the eye through pixel (x, y).
fn ray(x: f32, y: f32) -> Ray {
    Ray {
        origin: v3(0.0, 0.0, 0.0),
        direction: screen().point(x, y),
    }
}

impl Phone {
    fn with(panels: u32, volumes: &[u32]) -> Phone {
        let surfaces = (1..=panels)
            .map(|id| SurfaceInfo {
                id,
                width: 256,
                height: 256,
            })
            .collect();
        let volumes = volumes
            .iter()
            .map(|&id| VolumeInfo {
                id,
                size: v3(0.3, 0.3, 0.3),
                collider: cube_collider(0.15),
            })
            .collect();
        let mut phone = Phone {
            state: State::default(),
            time: 1000.0,
            surfaces,
            volumes,
            screen: Some(wit_screen()),
            last: FrameResult {
                quads: vec![],
                deliveries: vec![],
                cursors: vec![],
                focus: None,
                decorations: vec![],
                volumes: vec![],
                volume_deliveries: vec![],
                dismissals: vec![],
            },
        };
        phone.frame(vec![]);
        phone
    }

    fn new(panels: u32) -> Phone {
        Phone::with(panels, &[])
    }

    fn frame(&mut self, events: Vec<SpatialEvent>) -> &FrameResult {
        self.time += FRAME_MS;
        self.last = self.state.frame(
            self.surfaces.clone(),
            self.volumes.clone(),
            events,
            FrameContext {
                time: self.time,
                screen: self.screen,
            },
        );
        check(&self.last);
        &self.last
    }

    /// Runs frames with no input until everything has come to rest.
    fn settle(&mut self) -> &FrameResult {
        for _ in 0..120 {
            self.frame(vec![]);
        }
        &self.last
    }

    fn tap(&mut self, x: f32, y: f32) -> Vec<Delivery> {
        let mut got = self
            .frame(vec![ev(1, PointerPhase::Down, Some((x, y)))])
            .deliveries
            .clone();
        got.extend(
            self.frame(vec![ev(1, PointerPhase::Up, Some((x, y)))])
                .deliveries
                .clone(),
        );
        got
    }

    /// A finger from `a` to `b` over `frames` frames, let go on the last one.
    fn swipe(&mut self, a: (f32, f32), b: (f32, f32), frames: u32) -> Vec<FrameResult> {
        let mut out = vec![self.frame(vec![ev(1, PointerPhase::Down, Some(a))]).clone()];
        for i in 1..=frames {
            let t = i as f32 / frames as f32;
            let p = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
            let phase = if i == frames {
                PointerPhase::Up
            } else {
                PointerPhase::Move
            };
            out.push(self.frame(vec![ev(1, phase, Some(p))]).clone());
        }
        out
    }

    /// Where the last frame drew surface `id`, in screen pixels.
    fn drawn(&self, id: u32) -> Option<Rect> {
        let q = self.last.quads.iter().find(|q| q.surface_id == id)?;
        Some(pixels(q.center, &q.orientation, q.width, q.height))
    }

    fn mode(&self) -> Mode {
        self.state.mode
    }
}

/// The pixel rectangle a flat thing covers, seen from the eye.
fn pixels(center: Vec3, q: &Quat, w: f32, h: f32) -> Rect {
    let s = screen();
    let right = geom::rotate(q, v3(w / 2.0, 0.0, 0.0));
    let up = geom::rotate(q, v3(0.0, h / 2.0, 0.0));
    let at = |p: Vec3| {
        s.pixel_at(&Ray {
            origin: v3(0.0, 0.0, 0.0),
            direction: p,
        })
        .unwrap()
    };
    let (l, t) = at(add(sub(center, right), up));
    let (r, b) = at(sub(add(center, right), up));
    Rect::new(l, t, r - l, b - t)
}

/// What the host would reject never comes out.
fn check(r: &FrameResult) {
    let unit =
        |q: &Quat| ((q.x * q.x + q.y * q.y + q.z * q.z + q.w * q.w).sqrt() - 1.0).abs() < 1e-3;
    let fin = |v: Vec3| v.x.is_finite() && v.y.is_finite() && v.z.is_finite();
    for q in &r.quads {
        assert!(fin(q.center) && unit(&q.orientation));
        assert!(q.width > 0.0 && q.height > 0.0 && q.width < 100.0 && q.height < 100.0);
    }
    for d in &r.decorations {
        assert!(fin(d.center) && unit(&d.orientation));
        assert!(d.width > 0.0 && d.height > 0.0 && d.width < 100.0 && d.height < 100.0);
    }
    for v in &r.volumes {
        assert!(fin(v.center) && unit(&v.orientation));
    }
    let mut ids: Vec<u32> = r.quads.iter().map(|q| q.surface_id).collect();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), r.quads.len(), "a surface drawn twice");
}

fn near(a: f32, b: f32, tol: f32) -> bool {
    (a - b).abs() <= tol
}

fn assert_full(r: Rect) {
    assert!(
        near(r.x, 0.0, 1.0) && near(r.w, W, 1.0),
        "not the full width: {r:?}"
    );
    assert!(near(r.cy(), H / 2.0, 1.0), "not centered: {r:?}");
}

// ---- Geometry -----------------------------------------------------------------------

#[test]
fn a_pixel_maps_to_the_screen_and_back() {
    let s = screen();
    for (x, y) in [(0.0, 0.0), (W, H), (123.0, 456.0), (-50.0, 900.0)] {
        let (px, py) = s.pixel_at(&ray(x, y)).unwrap();
        assert!(
            near(px, x, 1e-2) && near(py, y, 1e-2),
            "{x},{y} came back as {px},{py}"
        );
    }
}

#[test]
fn something_placed_nearer_or_further_still_covers_the_same_pixels() {
    let s = screen();
    let r = Rect::new(40.0, 100.0, 200.0, 120.0);
    for k in [0.3, 1.0, 2.5, 7.0] {
        let (center, w, h) = s.place(&r, k);
        let seen = pixels(center, &IDENTITY, w, h);
        assert!(
            near(seen.x, r.x, 0.05) && near(seen.y, r.y, 0.05),
            "k {k}: {seen:?}"
        );
        assert!(
            near(seen.w, r.w, 0.05) && near(seen.h, r.h, 0.05),
            "k {k}: {seen:?}"
        );
    }
}

#[test]
fn a_ray_pointing_away_from_the_screen_hits_no_pixel() {
    let away = Ray {
        origin: v3(0.0, 0.0, 0.0),
        direction: v3(0.0, 0.0, 1.0),
    };
    assert_eq!(screen().pixel_at(&away), None);
    let along = Ray {
        origin: v3(0.0, 0.0, 0.0),
        direction: v3(1.0, 0.0, 0.0),
    };
    assert_eq!(screen().pixel_at(&along), None);
}

#[test]
fn a_degenerate_screen_is_refused() {
    let mut s = wit_screen();
    s.pixel_width = 0.0;
    assert!(Screen::new(&s).is_none());
    let mut s = wit_screen();
    s.orientation.w = 2.0;
    assert!(Screen::new(&s).is_none());
    let mut s = wit_screen();
    s.eye = v3(0.0, 0.0, -3.0);
    assert!(Screen::new(&s).is_none(), "the eye behind the screen");
}

#[test]
fn a_rectangle_fits_content_of_another_shape_inside_it() {
    let r = Rect::new(0.0, 0.0, 400.0, 800.0).fit(1.0);
    assert_eq!(r, Rect::new(0.0, 200.0, 400.0, 400.0));
    let r = Rect::new(0.0, 0.0, 800.0, 400.0).fit(1.0);
    assert_eq!(r, Rect::new(200.0, 0.0, 400.0, 400.0));
}

// ---- Motion -------------------------------------------------------------------------

#[test]
fn a_spring_comes_to_rest_on_its_target() {
    let mut s = Spring::at(0.0);
    for _ in 0..120 {
        s.step(100.0, CARD, 1.0 / 60.0);
    }
    assert!(s.resting_at(100.0));
}

#[test]
fn a_spring_let_go_moving_keeps_going_before_it_turns_back() {
    let mut s = Spring {
        pos: 0.0,
        vel: 2000.0,
    };
    s.step(0.0, CARD, 1.0 / 60.0);
    assert!(s.pos > 20.0, "the speed carried it on: {}", s.pos);
}

#[test]
fn a_slow_frame_does_not_throw_a_spring_off() {
    let mut s = Spring::at(0.0);
    s.step(100.0, SCROLL, 10.0);
    assert!(s.pos.is_finite() && near(s.pos, 100.0, 1.0));
}

#[test]
fn speed_is_measured_over_the_last_moments_only() {
    let mut v = Velocity::default();
    v.push(0.0, (0.0, 0.0));
    v.push(500.0, (0.0, 0.0));
    v.push(516.0, (0.0, -16.0));
    v.push(532.0, (0.0, -32.0));
    let (vx, vy) = v.get();
    assert!(near(vx, 0.0, 1.0) && near(vy, -1000.0, 50.0), "{vx} {vy}");
}

#[test]
fn a_finger_that_stopped_before_letting_go_has_no_speed() {
    let mut v = Velocity::default();
    v.push(0.0, (0.0, 0.0));
    v.push(16.0, (0.0, -50.0));
    for t in 1..20 {
        v.push(16.0 + t as f64 * 16.0, (0.0, -50.0));
    }
    assert_eq!(v.get(), (0.0, 0.0));
}

#[test]
fn the_rubber_band_gives_less_and_less() {
    assert_eq!(rubber(50.0, 0.0, 100.0, 400.0), 50.0);
    let a = rubber(-100.0, 0.0, 100.0, 400.0);
    let b = rubber(-1000.0, 0.0, 100.0, 400.0);
    assert!(a < 0.0 && a > -100.0 && b < a && b > -400.0, "{a} {b}");
    assert!(rubber(200.0, 0.0, 100.0, 400.0) < 200.0);
}

// ---- Home screen --------------------------------------------------------------------

#[test]
fn apps_there_from_the_start_are_tiles_on_the_home_screen() {
    let phone = Phone::new(3);
    assert_eq!(phone.mode(), Mode::Home);
    let grid = Grid::new(W, H);
    for id in 1..=3 {
        let r = phone.drawn(id).unwrap();
        let t = grid.tile(id as usize - 1);
        assert!(
            near(r.x, t.x, 0.5) && near(r.w, t.w, 0.5),
            "{id}: {r:?} vs {t:?}"
        );
    }
    // No home bar and no page dots for a single page.
    assert!(phone.last.decorations.is_empty());
    assert!(phone.last.cursors.is_empty());
}

#[test]
fn tiles_fill_two_columns_on_a_phone_and_more_on_a_wide_screen() {
    assert_eq!(Grid::new(390.0, 844.0).columns, 2);
    assert!(Grid::new(1280.0, 720.0).columns >= 4);
    let g = Grid::new(390.0, 844.0);
    let last = g.tile(g.columns - 1);
    assert!(last.x + last.w <= 390.0 && g.tile(0).x >= 0.0);
}

#[test]
fn tapping_a_tile_opens_its_app_to_the_whole_screen() {
    let mut phone = Phone::new(2);
    let t = phone.drawn(2).unwrap();
    // It sinks under the finger, and the app is told nothing.
    let pressed = phone
        .frame(vec![ev(1, PointerPhase::Down, Some((t.cx(), t.cy())))])
        .clone();
    assert!(pressed.deliveries.is_empty());
    for _ in 0..10 {
        phone.frame(vec![ev(1, PointerPhase::Move, Some((t.cx(), t.cy())))]);
    }
    assert!(
        phone.drawn(2).unwrap().w < t.w - 5.0,
        "the tile shrinks while pressed"
    );
    let up = phone
        .frame(vec![ev(1, PointerPhase::Up, Some((t.cx(), t.cy())))])
        .clone();
    assert!(up.deliveries.is_empty());
    assert_eq!(phone.mode(), Mode::App(2));

    // It grows out of its tile rather than jumping.
    let early = phone.frame(vec![]).clone();
    let r = pixels(
        early.quads.last().unwrap().center,
        &IDENTITY,
        early.quads.last().unwrap().width,
        early.quads.last().unwrap().height,
    );
    assert!(r.w < W - 20.0, "{r:?}");
    assert_eq!(
        early.quads.last().unwrap().surface_id,
        2,
        "the opening app is on top"
    );

    phone.settle();
    assert_full(phone.drawn(2).unwrap());
    // Once it covers the screen, nothing under it is drawn.
    assert_eq!(phone.last.quads.len(), 1);
    // A home bar along the bottom, in front of the app.
    let bar = &phone
        .last
        .decorations
        .iter()
        .find(|d| d.kind == DecorationKind::Indicator)
        .unwrap();
    let b = pixels(bar.center, &bar.orientation, bar.width, bar.height);
    assert!(b.y > H - EDGE && b.y + b.h < H, "{b:?}");
    assert!(
        bar.center.z > phone.last.quads[0].center.z,
        "the bar is nearer the eye"
    );
}

#[test]
fn a_tap_that_drifts_turns_pages_instead_of_opening() {
    let mut phone = Phone::new(2);
    let t = phone.drawn(1).unwrap();
    phone.swipe((t.cx(), t.cy()), (t.cx() + 60.0, t.cy()), 6);
    assert_eq!(phone.mode(), Mode::Home);
}

#[test]
fn many_apps_spread_over_pages_turned_by_swiping() {
    let mut phone = Phone::new(12);
    let grid = Grid::new(W, H);
    assert!(grid.pages(12) >= 2, "{grid:?}");
    let dots = phone.last.decorations.len();
    assert_eq!(dots, grid.pages(12), "a dot per page");
    let first_on_page_two = grid.per_page() as u32 + 1;
    assert!(
        phone.drawn(first_on_page_two).is_none(),
        "off screen tiles are not drawn"
    );

    // A short flick still turns the page.
    phone.swipe((300.0, 300.0), (220.0, 300.0), 4);
    phone.settle();
    assert!(
        near(phone.state.pages.pos, W, 0.5),
        "{}",
        phone.state.pages.pos
    );
    let r = phone.drawn(first_on_page_two).unwrap();
    assert!(near(r.x, grid.tile(0).x, 0.5), "{r:?}");
    assert!(phone.drawn(1).is_none());

    // Past the last page it gives a little and springs back.
    let frames = phone.swipe((300.0, 300.0), (50.0, 300.0), 20);
    let mid = frames[19]
        .quads
        .iter()
        .find(|q| q.surface_id == first_on_page_two)
        .unwrap();
    let mid = pixels(mid.center, &IDENTITY, mid.width, mid.height);
    assert!(
        mid.x < grid.tile(0).x && mid.x > grid.tile(0).x - 250.0,
        "rubber band: {mid:?}"
    );
    phone.settle();
    assert!(near(phone.state.pages.pos, W, 0.5));
}

#[test]
fn a_page_swipe_moves_one_page_at_most() {
    let mut phone = Phone::new(20);
    let pages = Grid::new(W, H).pages(20);
    assert!(pages >= 3);
    phone.swipe((380.0, 300.0), (20.0, 300.0), 2);
    phone.settle();
    assert!(
        near(phone.state.pages.pos, W, 0.5),
        "{}",
        phone.state.pages.pos
    );
}

// ---- Inside an app ------------------------------------------------------------------

fn opened(panels: u32, id: u32) -> Phone {
    let mut phone = Phone::new(panels);
    let t = phone.drawn(id).unwrap();
    phone.tap(t.cx(), t.cy());
    phone.settle();
    assert_eq!(phone.mode(), Mode::App(id));
    phone
}

#[test]
fn touches_on_an_open_app_reach_it_in_its_own_pixels() {
    let mut phone = opened(2, 1);
    let content = phone.drawn(1).unwrap();
    let (x, y) = (content.x + content.w * 0.25, content.y + content.h * 0.75);
    let got = phone.tap(x, y);
    assert_eq!(got.len(), 2);
    assert_eq!(got[0].surface_id, 1);
    assert_eq!(got[0].event.phase, PointerPhase::Down);
    assert_eq!(got[1].event.phase, PointerPhase::Up);
    assert!(
        near(got[0].event.x, 64.0, 0.5) && near(got[0].event.y, 192.0, 0.5),
        "{:?}",
        got[0].event
    );
}

#[test]
fn an_app_keeps_a_finger_that_slides_off_its_edges() {
    let mut phone = opened(1, 1);
    let content = phone.drawn(1).unwrap();
    let frames = phone.swipe(
        (content.cx(), content.cy()),
        (content.cx(), content.y - 50.0),
        5,
    );
    let last = &frames.last().unwrap().deliveries;
    assert_eq!(last.len(), 1);
    assert_eq!(last[0].event.phase, PointerPhase::Up);
    assert!(last[0].event.y < 0.0);
}

#[test]
fn a_touch_on_the_bottom_edge_belongs_to_the_system() {
    let mut phone = opened(1, 1);
    let got = phone.tap(W / 2.0, H - 5.0);
    assert!(got.is_empty());
    assert_eq!(phone.mode(), Mode::App(1));
}

#[test]
fn a_flick_up_from_the_bottom_edge_goes_home() {
    let mut phone = opened(3, 2);
    let frames = phone.swipe((W / 2.0, H - 4.0), (W / 2.0, H - 250.0), 6);
    // The card follows the finger, shrinking, with the home screen behind it.
    let mid = &frames[4];
    let card = mid.quads.iter().find(|q| q.surface_id == 2).unwrap();
    let r = pixels(card.center, &IDENTITY, card.width, card.height);
    assert!(r.w < W - 30.0, "{r:?}");
    assert!(
        mid.quads.len() == 3,
        "the home screen shows behind the card"
    );
    assert_eq!(phone.mode(), Mode::Home);
    phone.settle();
    let t = Grid::new(W, H).tile(1);
    let r = phone.drawn(2).unwrap();
    assert!(
        near(r.x, t.x, 0.5) && near(r.w, t.w, 0.5),
        "back in its tile: {r:?}"
    );
}

#[test]
fn a_slow_short_lift_opens_the_switcher() {
    let mut phone = opened(3, 2);
    // Up 200 px over a second, then held still before letting go.
    phone.frame(vec![ev(1, PointerPhase::Down, Some((W / 2.0, H - 4.0)))]);
    for i in 1..=60 {
        let y = H - 4.0 - 200.0 * (i as f32 / 60.0);
        phone.frame(vec![ev(1, PointerPhase::Move, Some((W / 2.0, y)))]);
    }
    for _ in 0..10 {
        phone.frame(vec![ev(1, PointerPhase::Move, Some((W / 2.0, H - 204.0)))]);
    }
    phone.frame(vec![ev(1, PointerPhase::Up, Some((W / 2.0, H - 204.0)))]);
    assert_eq!(phone.mode(), Mode::Switcher);
    phone.settle();
    // The app just left is the middle card, smaller than the screen, older ones to its left.
    let mid = phone.drawn(2).unwrap();
    assert!(near(mid.cx(), W / 2.0, 1.0) && mid.w < W * 0.8, "{mid:?}");
}

#[test]
fn a_small_nudge_on_the_home_bar_springs_back_into_the_app() {
    let mut phone = opened(2, 1);
    phone.frame(vec![ev(1, PointerPhase::Down, Some((W / 2.0, H - 4.0)))]);
    for _ in 0..20 {
        phone.frame(vec![ev(1, PointerPhase::Move, Some((W / 2.0, H - 40.0)))]);
    }
    phone.frame(vec![ev(1, PointerPhase::Up, Some((W / 2.0, H - 40.0)))]);
    assert_eq!(phone.mode(), Mode::App(1));
    phone.settle();
    assert_full(phone.drawn(1).unwrap());
}

#[test]
fn swiping_sideways_along_the_bottom_brings_back_the_previous_app() {
    let mut phone = Phone::new(3);
    for id in [1, 3] {
        let t = phone.drawn(id).unwrap();
        phone.tap(t.cx(), t.cy());
        phone.settle();
        phone.swipe((W / 2.0, H - 4.0), (W / 2.0, H - 400.0), 3);
        phone.settle();
    }
    let t = phone.drawn(2).unwrap();
    phone.tap(t.cx(), t.cy());
    phone.settle();
    assert_eq!(phone.state.recents[..2], [2, 3]);

    let frames = phone.swipe((W / 2.0, H - 4.0), (W / 2.0 + 200.0, H - 10.0), 8);
    let mid = &frames[5];
    let prev = mid
        .quads
        .iter()
        .find(|q| q.surface_id == 3)
        .expect("the previous app slides in");
    let r = pixels(prev.center, &IDENTITY, prev.width, prev.height);
    assert!(r.x < 0.0 && r.x + r.w > 0.0, "{r:?}");
    assert_eq!(phone.mode(), Mode::App(3));
    phone.settle();
    assert_full(phone.drawn(3).unwrap());
    assert_eq!(
        phone.last.quads.len(),
        1,
        "the app left behind is hidden again"
    );
}

#[test]
fn a_finger_on_the_app_is_cancelled_when_the_app_leaves_the_screen() {
    let mut phone = opened(2, 1);
    let c = phone.drawn(1).unwrap();
    phone.frame(vec![ev(7, PointerPhase::Down, Some((c.cx(), c.cy())))]);
    // A second finger swipes home while the first still holds the app.
    phone.frame(vec![
        ev(7, PointerPhase::Move, Some((c.cx(), c.cy()))),
        ev(1, PointerPhase::Down, Some((W / 2.0, H - 4.0))),
    ]);
    phone.frame(vec![
        ev(7, PointerPhase::Move, Some((c.cx(), c.cy()))),
        ev(1, PointerPhase::Move, Some((W / 2.0, H - 200.0))),
    ]);
    let r = phone
        .frame(vec![
            ev(1, PointerPhase::Up, Some((W / 2.0, H - 500.0))),
            ev(7, PointerPhase::Move, Some((c.cx(), c.cy()))),
        ])
        .clone();
    assert_eq!(phone.mode(), Mode::Home);
    let cancel: Vec<_> = r
        .deliveries
        .iter()
        .filter(|d| d.event.pointer_id == 7)
        .collect();
    assert_eq!(cancel.len(), 1);
    assert_eq!(cancel[0].event.phase, PointerPhase::Cancel);
    // Its later release goes nowhere.
    let after = phone
        .frame(vec![ev(7, PointerPhase::Up, Some((c.cx(), c.cy())))])
        .clone();
    assert!(after.deliveries.is_empty());
}

#[test]
fn a_second_finger_on_an_app_reaches_it_too() {
    let mut phone = opened(1, 1);
    let c = phone.drawn(1).unwrap();
    phone.frame(vec![ev(1, PointerPhase::Down, Some((c.cx(), c.cy())))]);
    let r = phone
        .frame(vec![ev(
            2,
            PointerPhase::Down,
            Some((c.cx() + 20.0, c.cy())),
        )])
        .clone();
    assert_eq!(r.deliveries.len(), 1);
    assert_eq!(r.deliveries[0].event.pointer_id, 2);
}

#[test]
fn a_cancel_ends_the_apps_press() {
    let mut phone = opened(1, 1);
    let c = phone.drawn(1).unwrap();
    phone.frame(vec![ev(1, PointerPhase::Down, Some((c.cx(), c.cy())))]);
    let r = phone.frame(vec![ev(1, PointerPhase::Cancel, None)]).clone();
    assert_eq!(r.deliveries.len(), 1);
    assert_eq!(r.deliveries[0].event.phase, PointerPhase::Cancel);
}

#[test]
fn a_cancelled_swipe_from_the_bottom_stays_in_the_app() {
    let mut phone = opened(1, 1);
    phone.frame(vec![ev(1, PointerPhase::Down, Some((W / 2.0, H - 4.0)))]);
    phone.frame(vec![ev(1, PointerPhase::Move, Some((W / 2.0, H - 500.0)))]);
    phone.frame(vec![ev(1, PointerPhase::Cancel, None)]);
    assert_eq!(phone.mode(), Mode::App(1));
}

// ---- App switcher -------------------------------------------------------------------

fn switcher(panels: u32) -> Phone {
    let mut phone = Phone::new(panels);
    phone.swipe((W / 2.0, H - 4.0), (W / 2.0, H - 200.0), 4);
    assert_eq!(phone.mode(), Mode::Switcher);
    phone.settle();
    phone
}

#[test]
fn swiping_up_from_the_bottom_of_the_home_screen_opens_the_switcher() {
    let phone = switcher(3);
    let first = phone.drawn(phone.state.recents[0]).unwrap();
    assert!(near(first.cx(), W / 2.0, 1.0));
}

#[test]
fn flicking_a_card_up_closes_its_app() {
    let mut phone = switcher(3);
    let id = phone.state.recents[0];
    let c = phone.drawn(id).unwrap();
    let frames = phone.swipe((c.cx(), c.cy()), (c.cx(), c.cy() - 150.0), 5);
    let follow = pixels(
        frames[3]
            .quads
            .iter()
            .find(|q| q.surface_id == id)
            .unwrap()
            .center,
        &IDENTITY,
        1e-3,
        1e-3,
    );
    assert!(follow.y < c.cy() - 50.0, "the card follows the finger up");
    let mut dismissed = vec![];
    for _ in 0..60 {
        dismissed.extend(phone.frame(vec![]).dismissals.clone());
    }
    assert_eq!(dismissed, [id], "asked once");
    // The host stops the app; its card is gone and the others close the gap.
    phone.surfaces.retain(|s| s.id != id);
    phone.settle();
    assert_eq!(phone.mode(), Mode::Switcher);
    let next = phone.drawn(phone.state.recents[0]).unwrap();
    assert!(near(next.cx(), W / 2.0, 1.0));
}

#[test]
fn a_card_pulled_up_only_a_little_drops_back() {
    let mut phone = switcher(2);
    let id = phone.state.recents[0];
    let c = phone.drawn(id).unwrap();
    phone.frame(vec![ev(1, PointerPhase::Down, Some((c.cx(), c.cy())))]);
    for _ in 0..30 {
        phone.frame(vec![ev(
            1,
            PointerPhase::Move,
            Some((c.cx(), c.cy() - 40.0)),
        )]);
    }
    let r = phone
        .frame(vec![ev(1, PointerPhase::Up, Some((c.cx(), c.cy() - 40.0)))])
        .clone();
    assert!(r.dismissals.is_empty());
    phone.settle();
    assert!(phone.last.dismissals.is_empty());
    assert!(near(phone.drawn(id).unwrap().y, c.y, 0.5));
}

#[test]
fn closing_the_last_app_returns_home() {
    let mut phone = switcher(1);
    let c = phone.drawn(1).unwrap();
    phone.swipe((c.cx(), c.cy()), (c.cx(), c.cy() - 300.0), 3);
    phone.settle();
    phone.surfaces.clear();
    phone.settle();
    assert_eq!(phone.mode(), Mode::Home);
    assert!(phone.last.quads.is_empty());
}

#[test]
fn tapping_a_card_opens_it_and_tapping_between_cards_goes_home() {
    let mut phone = switcher(2);
    let id = phone.state.recents[0];
    let c = phone.drawn(id).unwrap();
    phone.tap(c.cx(), c.cy());
    assert_eq!(phone.mode(), Mode::App(id));

    let mut phone = switcher(2);
    phone.tap(W / 2.0, 30.0);
    assert_eq!(phone.mode(), Mode::Home);
}

#[test]
fn swiping_through_the_cards_settles_on_one() {
    let mut phone = switcher(3);
    let older = phone.state.recents[1];
    phone.swipe((100.0, 400.0), (250.0, 400.0), 5);
    phone.settle();
    let r = phone.drawn(older).unwrap();
    assert!(near(r.cx(), W / 2.0, 1.0), "{r:?}");
}

// ---- Apps coming and going ----------------------------------------------------------

#[test]
fn an_app_started_later_opens() {
    let mut phone = Phone::new(1);
    phone.surfaces.push(SurfaceInfo {
        id: 9,
        width: 256,
        height: 256,
    });
    phone.frame(vec![]);
    assert_eq!(phone.mode(), Mode::App(9));
    phone.settle();
    assert_full(phone.drawn(9).unwrap());
    assert_eq!(phone.state.recents[0], 9);
}

#[test]
fn an_open_app_that_stops_leaves_the_home_screen() {
    let mut phone = opened(2, 1);
    let c = phone.drawn(1).unwrap();
    phone.frame(vec![ev(1, PointerPhase::Down, Some((c.cx(), c.cy())))]);
    phone.surfaces.retain(|s| s.id != 1);
    let r = phone
        .frame(vec![ev(1, PointerPhase::Up, Some((c.cx(), c.cy())))])
        .clone();
    assert_eq!(phone.mode(), Mode::Home);
    assert!(
        r.deliveries.is_empty(),
        "nothing goes to a surface that is gone"
    );
}

// ---- Volumes ------------------------------------------------------------------------

#[test]
fn a_volume_is_a_tile_that_opens_and_takes_touches_on_its_collider() {
    let mut phone = Phone::with(1, &[5]);
    assert_eq!(phone.last.volumes.len(), 1);
    let tile = Grid::new(W, H).tile(1);
    let v = phone.last.volumes[0];
    let seen = screen().pixel_at(&Ray {
        origin: v3(0.0, 0.0, 0.0),
        direction: v.center,
    });
    let (x, y) = seen.unwrap();
    assert!(
        tile.contains((x, y)),
        "the volume sits in its tile: {x},{y} {tile:?}"
    );
    // Its backdrop is behind it, and the panel's tile in front of nothing.
    let back = phone
        .last
        .decorations
        .iter()
        .find(|d| d.kind == DecorationKind::Backdrop)
        .unwrap();
    assert!(len(back.center) > len(v.center));

    phone.tap(tile.cx(), tile.cy());
    phone.settle();
    assert_eq!(phone.mode(), Mode::App(5));
    let v = phone.last.volumes[0];
    let (x, y) = screen()
        .pixel_at(&Ray {
            origin: v3(0.0, 0.0, 0.0),
            direction: v.center,
        })
        .unwrap();
    assert!(near(x, W / 2.0, 1.0) && near(y, H / 2.0, 1.0));
    // A press through its middle meets the collider: the app gets it in its own coordinates.
    phone.frame(vec![ev(1, PointerPhase::Down, Some((x, y)))]);
    let got = phone
        .frame(vec![ev(1, PointerPhase::Up, Some((x, y)))])
        .clone();
    let all: Vec<_> = phone.state.placements.keys().copied().collect();
    assert_eq!(all, [5]);
    assert_eq!(got.volume_deliveries.len(), 1);
    assert_eq!(got.volume_deliveries[0].event.phase, PointerPhase::Up);
    let p = got.volume_deliveries[0]
        .event
        .point
        .expect("on the collider");
    assert!(p.z.abs() <= 0.15 + 1e-3);
}

#[test]
fn a_press_beside_the_volume_reaches_nothing() {
    let mut phone = Phone::with(0, &[5]);
    let tile = Grid::new(W, H).tile(0);
    phone.tap(tile.cx(), tile.cy());
    phone.settle();
    let r = phone
        .frame(vec![ev(1, PointerPhase::Down, Some((10.0, 60.0)))])
        .clone();
    assert!(r.volume_deliveries.is_empty() && r.deliveries.is_empty());
}

#[test]
fn layers_are_nearer_the_eye_the_higher_they_are() {
    let mut phone = Phone::new(2);
    let t = phone.drawn(2).unwrap();
    phone.tap(t.cx(), t.cy());
    for _ in 0..5 {
        phone.frame(vec![]);
    }
    let q = &phone.last.quads;
    assert_eq!(q.len(), 2);
    assert_eq!(q[1].surface_id, 2);
    assert!(
        len(q[1].center) < len(q[0].center),
        "the opening app is in front"
    );
}

// ---- Without a screen ---------------------------------------------------------------

#[test]
fn without_a_screen_the_phone_floats_in_front_and_its_layers_stay_together() {
    let mut phone = Phone::new(2);
    phone.screen = None;
    let r = phone.frame(vec![]).clone();
    assert_eq!(r.quads.len(), 2);
    let ks: Vec<f32> = r.quads.iter().map(|q| len(q.center)).collect();
    let spread =
        ks.iter().cloned().fold(f32::MIN, f32::max) / ks.iter().cloned().fold(f32::MAX, f32::min);
    assert!(spread < 1.02, "{ks:?}");
    assert!(
        r.quads
            .iter()
            .all(|q| q.center.z < -0.3 && q.center.z > -0.8)
    );
}

#[test]
fn the_home_bar_tracks_a_screen_turned_to_any_orientation() {
    // A screen turned a quarter about +Y, its eye off to the side.
    let mut s = wit_screen();
    s.orientation = about(v3(0.0, 1.0, 0.0), std::f32::consts::FRAC_PI_2);
    s.center = v3(-1.0, 0.0, 0.0);
    s.eye = v3(0.0, 0.0, 0.0);
    let screen = Screen::new(&s).unwrap();
    let (x, y) = screen
        .pixel_at(&Ray {
            origin: s.eye,
            direction: sub(screen.point(10.0, 20.0), s.eye),
        })
        .unwrap();
    assert!(near(x, 10.0, 0.01) && near(y, 20.0, 0.01));
    let (c, ..) = screen.place(&Rect::new(0.0, 0.0, 10.0, 10.0), 2.0);
    let d = sub(c, s.eye);
    assert!(near(
        len(d),
        2.0 * len(sub(screen.point(5.0, 5.0), s.eye)),
        1e-3
    ));
    let _ = scale(d, 1.0);
}

/// Opens apps 1, 3 and 2 in turn from the home screen, so the most recent is 2, then 3, then 1.
fn three_recent() -> Phone {
    let mut phone = Phone::new(3);
    for id in [1, 3, 2] {
        let t = phone.drawn(id).unwrap();
        phone.tap(t.cx(), t.cy());
        phone.settle();
        if id != 2 {
            phone.swipe((W / 2.0, H - 4.0), (W / 2.0, H - 400.0), 3);
            phone.settle();
        }
    }
    assert_eq!(phone.state.recents, [2, 3, 1]);
    phone
}

fn swipe_along_bottom(phone: &mut Phone, dx: f32) {
    phone.swipe((W / 2.0, H - 4.0), (W / 2.0 + dx, H - 10.0), 8);
    phone.settle();
}

#[test]
fn swiping_sideways_again_goes_further_back_instead_of_returning() {
    let mut phone = three_recent();
    swipe_along_bottom(&mut phone, 200.0);
    assert_eq!(phone.mode(), Mode::App(3));
    swipe_along_bottom(&mut phone, 200.0);
    assert_eq!(
        phone.mode(),
        Mode::App(1),
        "on to the next older app, not back to 2"
    );
    swipe_along_bottom(&mut phone, 200.0);
    assert_eq!(
        phone.mode(),
        Mode::App(1),
        "the oldest app is the end of the row"
    );
    swipe_along_bottom(&mut phone, -200.0);
    assert_eq!(
        phone.mode(),
        Mode::App(3),
        "the other way comes forward again"
    );
    swipe_along_bottom(&mut phone, -200.0);
    assert_eq!(phone.mode(), Mode::App(2));
    swipe_along_bottom(&mut phone, -200.0);
    assert_eq!(
        phone.mode(),
        Mode::App(2),
        "the most recent app is the other end"
    );
    assert_eq!(
        phone.state.recents,
        [2, 3, 1],
        "browsing leaves the order alone"
    );
}

#[test]
fn resting_on_an_app_reached_sideways_makes_it_the_most_recent() {
    let mut phone = three_recent();
    swipe_along_bottom(&mut phone, 200.0);
    assert_eq!(phone.state.recents, [2, 3, 1]);
    phone.settle();
    assert_eq!(phone.state.recents, [3, 2, 1]);
    swipe_along_bottom(&mut phone, 200.0);
    assert_eq!(
        phone.mode(),
        Mode::App(2),
        "now the app before is the one just left"
    );
}

#[test]
fn touching_an_app_reached_sideways_makes_it_the_most_recent() {
    let mut phone = three_recent();
    swipe_along_bottom(&mut phone, 200.0);
    phone.tap(W / 2.0, H / 2.0);
    assert_eq!(phone.state.recents, [3, 2, 1]);
}

#[test]
fn the_switcher_opened_while_browsing_starts_with_the_open_app() {
    let mut phone = three_recent();
    swipe_along_bottom(&mut phone, 200.0);
    swipe_along_bottom(&mut phone, 200.0);
    // A slow, short lift, held before letting go.
    phone.frame(vec![ev(1, PointerPhase::Down, Some((W / 2.0, H - 4.0)))]);
    for i in 1..=30 {
        let y = H - 4.0 - 200.0 * (i as f32 / 30.0);
        phone.frame(vec![ev(1, PointerPhase::Move, Some((W / 2.0, y)))]);
    }
    for _ in 0..10 {
        phone.frame(vec![ev(1, PointerPhase::Move, Some((W / 2.0, H - 204.0)))]);
    }
    phone.frame(vec![ev(1, PointerPhase::Up, Some((W / 2.0, H - 204.0)))]);
    assert_eq!(phone.mode(), Mode::Switcher);
    assert_eq!(phone.state.recents, [1, 2, 3]);
}
