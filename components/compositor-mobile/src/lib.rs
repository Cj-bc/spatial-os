//! Phone-style window management for fingers on a flat screen.
//!
//! Every surface and every volume is one app card. The card is a tile on the home screen,
//! the whole screen while its app is open, or a card in the app switcher, and it morphs
//! between them on springs that keep the finger's speed when it lets go:
//!
//! - Home: tap a tile to open it. Swipe sideways to turn pages. Swipe up from the bottom
//!   edge for the app switcher.
//! - App: touches go to the app, except in the strip along the bottom edge, which belongs
//!   to the system. From there the card follows the finger: flick up to go home, lift it
//!   part way and let go for the switcher, or swipe sideways along the bottom for the
//!   previous app.
//! - Switcher: swipe sideways through the cards, tap one to open it, flick one up to close
//!   its app, tap between cards or swipe up from the bottom edge to go home.
//!
//! The host passes the screen it draws on. Layout is done in that screen's pixels and
//! turned into reference space at the end, each layer at its own distance from the eye
//! so the depth test keeps them in order without changing what they cover.

mod geom;
mod layout;
mod motion;

use std::cell::RefCell;
use std::collections::BTreeMap;

use exports::spatial::system::compositor::{
    Decoration, DecorationKind, DecorationStyle, Delivery, FrameResult, Guest, VolumeDelivery,
};
use spatial::system::types::{
    FrameContext, Plane, PointerEvent, PointerPhase, Quad, Ray, SpatialEvent, SurfaceInfo, Vec3,
    VolumeInfo, VolumePlacement, VolumePointerEvent, VolumeSupport,
};

use geom::{Rect, Screen, about, collider_hit, len, mul, to_local, v3};
use layout::{EDGE, Grid, SLOP, Strip};
use motion::{CARD, PRESS, RectSpring, SCROLL, Spring, Velocity, coast, rubber};

wit_bindgen::generate!({ world: "compositor-component", path: "../../wit" });

/// The gap between screens when apps slide past each other.
const GAP: f32 = 20.0;
/// How long a closed card may take to fly off before its app is stopped anyway, in ms.
const CLOSE_MS: f64 = 600.0;
/// How long the user may rest on an app reached by swiping sideways before it counts as the
/// most recent one, in ms. Swipes within this time go on along the same row of apps.
const BROWSE_MS: f64 = 3000.0;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Content {
    Panel { width: u32, height: u32 },
    Volume,
}

impl Content {
    fn aspect(&self) -> f32 {
        match *self {
            Content::Panel { width, height } => width as f32 / height as f32,
            Content::Volume => 1.0,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Closing {
    since: f64,
    from: Rect,
    /// The host has been asked to stop the app; the card is no longer drawn.
    sent: bool,
}

#[derive(Clone, Copy, Debug)]
struct Item {
    content: Content,
    card: RectSpring,
    closing: Option<Closing>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Mode {
    #[default]
    Home,
    App(u32),
    Switcher,
}

/// A press the app got and has not seen end.
#[derive(Clone, Copy, Debug)]
enum Capture {
    Panel {
        id: u32,
        x: f32,
        y: f32,
    },
    Volume {
        id: u32,
        ray: Ray,
        point: Option<Vec3>,
    },
}

impl Capture {
    fn id(&self) -> u32 {
        match *self {
            Capture::Panel { id, .. } | Capture::Volume { id, .. } => id,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Axis {
    Across,
    Along,
}

/// What a finger the system kept for itself is doing.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Gesture {
    /// Home screen, on a tile or between them. A tap opens the tile; moving turns pages.
    Press(Option<u32>),
    Pages {
        from: f32,
    },
    HomeEdge,
    /// From the bottom edge of an open app. Locked to an axis once it moves.
    AppEdge {
        app: u32,
        axis: Option<Axis>,
    },
    /// Switcher, on a card or between them. A tap opens the card or goes home; moving
    /// up on a card flings it, anything else scrolls.
    CardPress(Option<u32>),
    Cards {
        from: f32,
    },
    Fling(u32),
    SwitcherEdge,
}

impl Gesture {
    /// The card the gesture is about, if any.
    fn card(&self) -> Option<u32> {
        match *self {
            Gesture::Press(c) | Gesture::CardPress(c) => c,
            Gesture::Fling(c) | Gesture::AppEdge { app: c, .. } => Some(c),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum Touch {
    /// Not anyone's: it landed nowhere, or the system was busy with another finger.
    Ignored,
    App(Capture),
    /// Was the app's until the app left the screen. The app gets a cancel the next time
    /// this pointer is seen.
    Revoked(Capture),
    System {
        gesture: Gesture,
        start: (f32, f32),
        now: (f32, f32),
        moved: bool,
    },
}

#[derive(Default)]
struct Output {
    deliveries: Vec<Delivery>,
    volume_deliveries: Vec<VolumeDelivery>,
    dismissals: Vec<u32>,
}

impl Output {
    fn panel(&mut self, surface_id: u32, pointer_id: u32, phase: PointerPhase, x: f32, y: f32) {
        self.deliveries.push(Delivery {
            surface_id,
            event: PointerEvent {
                pointer_id,
                phase,
                x,
                y,
            },
        });
    }

    fn volume(
        &mut self,
        volume_id: u32,
        pointer_id: u32,
        phase: PointerPhase,
        ray: Ray,
        point: Option<Vec3>,
    ) {
        self.volume_deliveries.push(VolumeDelivery {
            volume_id,
            event: VolumePointerEvent {
                pointer_id,
                phase,
                ray,
                point,
            },
        });
    }

    fn end(&mut self, c: Capture, pointer_id: u32, phase: PointerPhase) {
        match c {
            Capture::Panel { id, x, y } => self.panel(id, pointer_id, phase, x, y),
            Capture::Volume { id, ray, point } => self.volume(id, pointer_id, phase, ray, point),
        }
    }
}

/// The screen and the layouts that follow from its size, for one frame.
struct View {
    screen: Screen,
    grid: Grid,
    strip: Strip,
    /// The phone is imagined in front of a headset rather than shown on a real screen,
    /// so its layers must stay close together or they would part when the head moves.
    handheld: bool,
}

impl View {
    fn new(screen: Option<Screen>) -> View {
        let handheld = screen.is_none();
        let screen = screen.unwrap_or_else(Screen::handheld);
        View {
            grid: Grid::new(screen.width, screen.height),
            strip: Strip::new(screen.width, screen.height),
            screen,
            handheld,
        }
    }
    fn width(&self) -> f32 {
        self.screen.width
    }
    fn height(&self) -> f32 {
        self.screen.height
    }
}

#[derive(Default)]
struct State {
    started: bool,
    time: Option<f64>,
    /// In the order of the home screen, which is the order apps appeared in.
    items: BTreeMap<u32, Item>,
    volumes: Vec<VolumeInfo>,
    /// Most recently opened first: the switcher's order.
    recents: Vec<u32>,
    /// When the last sideways swipe along the bottom changed apps. While the user goes on
    /// swiping, `recents` keeps its order, so each swipe goes one app further instead of
    /// back to the app just left. The order catches up once the user settles on an app.
    browsing: Option<f64>,
    mode: Mode,
    /// Home screen scroll in pixels, and where it is settling.
    pages: Spring,
    pages_to: f32,
    pages_seen: f32,
    /// Switcher scroll in pixels, and where it is settling.
    cards: Spring,
    cards_to: f32,
    cards_seen: f32,
    touches: BTreeMap<u32, Touch>,
    speeds: BTreeMap<u32, Velocity>,
    /// Drawn above the rest until it settles: the card that last opened, closed or moved.
    lifted: Option<u32>,
    /// After a sideways switch, the app that was left and the side it slides off to.
    leaving: Option<(u32, f32)>,
    /// Where each volume was drawn last frame, for hit testing what the user saw.
    placements: BTreeMap<u32, VolumePlacement>,
}

fn sign(v: f32) -> f32 {
    if v < 0.0 { -1.0 } else { 1.0 }
}

/// Pixel (x, y) of the screen in the pixels of `content`, a `w` by `h` surface drawn there.
fn surface_pixel(content: &Rect, (x, y): (f32, f32), w: u32, h: u32) -> (f32, f32) {
    (
        (x - content.x) / content.w * w as f32,
        (y - content.y) / content.h * h as f32,
    )
}

impl State {
    fn frame(
        &mut self,
        surfaces: Vec<SurfaceInfo>,
        volumes: Vec<VolumeInfo>,
        events: Vec<SpatialEvent>,
        context: FrameContext,
    ) -> FrameResult {
        let view = View::new(context.screen.as_ref().and_then(Screen::new));
        let now = if context.time.is_finite() {
            context.time
        } else {
            self.time.unwrap_or(0.0) + 1000.0 / 60.0
        };
        let dt = match self.time {
            Some(t) => ((now - t) / 1000.0).clamp(0.0, 0.05) as f32,
            None => 1.0 / 60.0,
        };
        self.time = Some(now);
        self.volumes = volumes;

        let mut out = Output::default();
        self.sync(&surfaces, &view);
        for ev in events {
            self.input(ev, &view, now, &mut out);
        }
        self.animate(&view, dt, now, &mut out);
        self.draw(&view, out)
    }

    // ---- Apps coming and going -------------------------------------------------------

    fn index(&self, id: u32) -> usize {
        self.items.keys().position(|&k| k == id).unwrap_or(0)
    }

    fn tile(&self, view: &View, id: u32) -> Rect {
        view.grid.tile(self.index(id)).moved(-self.pages.pos, 0.0)
    }

    fn card(&self, view: &View, id: u32) -> Rect {
        let i = self.recents.iter().position(|&r| r == id).unwrap_or(0);
        view.strip.card(i, self.cards.pos)
    }

    fn sync(&mut self, surfaces: &[SurfaceInfo], view: &View) {
        let live: BTreeMap<u32, Content> = surfaces
            .iter()
            .map(|s| {
                (
                    s.id,
                    Content::Panel {
                        width: s.width.max(1),
                        height: s.height.max(1),
                    },
                )
            })
            .chain(self.volumes.iter().map(|v| (v.id, Content::Volume)))
            .collect();

        let gone: Vec<u32> = self
            .items
            .keys()
            .filter(|id| !live.contains_key(id))
            .copied()
            .collect();
        for id in gone {
            self.items.remove(&id);
            self.recents.retain(|&r| r != id);
            self.placements.remove(&id);
            if self.mode == Mode::App(id) {
                self.mode = Mode::Home;
            }
            if self.lifted == Some(id) {
                self.lifted = None;
            }
            if self.leaving.is_some_and(|(l, _)| l == id) {
                self.leaving = None;
            }
            for t in self.touches.values_mut() {
                *t = match *t {
                    // The host forgets the presses of an app it stops.
                    Touch::App(c) | Touch::Revoked(c) if c.id() == id => Touch::Ignored,
                    Touch::System { gesture, .. } if gesture.card() == Some(id) => Touch::Ignored,
                    other => other,
                };
            }
        }
        if self.mode == Mode::Switcher && self.recents.is_empty() {
            self.mode = Mode::Home;
        }

        let mut opened = None;
        for (&id, &content) in &live {
            if let Some(item) = self.items.get_mut(&id) {
                item.content = content;
                continue;
            }
            self.items.insert(
                id,
                Item {
                    content,
                    card: RectSpring::default(),
                    closing: None,
                },
            );
            // Apps there from the start are tiles. One that starts later opens, growing
            // out of the middle of the screen as a launched app does.
            let from = if self.started {
                self.recents.insert(0, id);
                opened = Some(id);
                view.screen.full().scaled(0.2)
            } else {
                self.recents.push(id);
                self.tile(view, id)
            };
            self.items.get_mut(&id).expect("just inserted").card = RectSpring::at(from);
        }
        if let Some(id) = opened {
            self.open(id);
        }
        self.started = true;
    }

    // ---- Changing what is shown ------------------------------------------------------

    fn open(&mut self, id: u32) {
        self.show(id);
        self.browsing = None;
        self.recents.retain(|&r| r != id);
        self.recents.insert(0, id);
    }

    /// Opens the app beside the open one, keeping the order of `recents`.
    fn open_beside(&mut self, id: u32, now: f64) {
        self.show(id);
        self.browsing = Some(now);
    }

    fn show(&mut self, id: u32) {
        self.mode = Mode::App(id);
        self.lifted = Some(id);
        self.revoke(Some(id));
    }

    /// Ends sideways browsing: the open app becomes the most recent one.
    fn settle_recents(&mut self) {
        if self.browsing.take().is_some()
            && let Mode::App(fg) = self.mode
        {
            self.recents.retain(|&r| r != fg);
            self.recents.insert(0, fg);
        }
    }

    fn go_home(&mut self, view: &View) {
        self.settle_recents();
        if let Mode::App(fg) = self.mode {
            // The home screen was hidden, so turn straight to the page the app's tile is
            // on, and the card shrinks into its own tile.
            self.lifted = Some(fg);
            let page = view.grid.page_of(self.index(fg));
            self.pages = Spring::at(view.grid.offset(page));
            self.pages_to = self.pages.pos;
            self.pages_seen = self.pages.pos;
        }
        self.mode = Mode::Home;
        self.revoke(None);
    }

    fn show_switcher(&mut self) {
        self.settle_recents();
        if let Mode::App(fg) = self.mode {
            self.lifted = Some(fg);
        }
        self.mode = Mode::Switcher;
        self.cards = Spring::at(0.0);
        self.cards_to = 0.0;
        self.cards_seen = 0.0;
        self.revoke(None);
    }

    fn close(&mut self, id: u32, now: f64) {
        if let Some(item) = self.items.get_mut(&id) {
            item.closing = Some(Closing {
                since: now,
                from: item.card.rect(),
                sent: false,
            });
        }
        self.recents.retain(|&r| r != id);
        self.lifted = Some(id);
    }

    /// Takes the app's presses away from every app but `keep`.
    fn revoke(&mut self, keep: Option<u32>) {
        for t in self.touches.values_mut() {
            if let Touch::App(c) = *t
                && Some(c.id()) != keep
            {
                *t = Touch::Revoked(c);
            }
        }
    }

    /// The app a sideways swipe in direction `dir` brings in. The apps lie in a row in
    /// the order of `recents`, older ones to the left: a swipe to the right goes back to
    /// the app used before, a swipe to the left comes forward again. The row has ends.
    fn neighbor(&self, app: u32, dir: f32) -> Option<u32> {
        let i = self.recents.iter().position(|&r| r == app)?;
        if dir > 0.0 {
            self.recents.get(i + 1).copied()
        } else {
            i.checked_sub(1).map(|j| self.recents[j])
        }
    }

    // ---- Input -----------------------------------------------------------------------

    fn system_busy(&self) -> bool {
        self.touches
            .values()
            .any(|t| matches!(t, Touch::System { .. }))
    }

    /// The topmost card drawn under a pixel, ignoring cards being closed.
    fn card_at(&self, p: (f32, f32)) -> Option<u32> {
        let mut hits: Vec<u32> = self
            .items
            .iter()
            .filter(|(_, it)| it.closing.is_none() && it.card.rect().contains(p))
            .map(|(&id, _)| id)
            .collect();
        if let Some(l) = self.lifted
            && hits.contains(&l)
        {
            return Some(l);
        }
        hits.pop()
    }

    fn input(&mut self, ev: SpatialEvent, view: &View, now: f64, out: &mut Output) {
        let pointer = ev.pointer_id;
        let at = ev.target_ray.as_ref().and_then(|r| view.screen.pixel_at(r));
        if let Some(p) = at {
            self.speeds.entry(pointer).or_default().push(now, p);
        }
        match ev.phase {
            PointerPhase::Down => {
                // A press for a pointer that is still down means its release was lost.
                if self.touches.contains_key(&pointer) {
                    self.release(pointer, None, true, view, now, out);
                }
                let mut v = Velocity::default();
                let touch = match (at, ev.target_ray) {
                    (Some(p), Some(ray)) => {
                        v.push(now, p);
                        self.press(pointer, p, &ray, view, out)
                    }
                    _ => Touch::Ignored,
                };
                self.speeds.insert(pointer, v);
                self.touches.insert(pointer, touch);
            }
            PointerPhase::Move => self.motion(pointer, at, ev.target_ray, view, out, true),
            PointerPhase::Up => {
                // The release says where the finger left; the app hears it in the up.
                self.motion(pointer, at, ev.target_ray, view, out, false);
                self.release(pointer, at, false, view, now, out);
            }
            PointerPhase::Cancel => self.release(pointer, None, true, view, now, out),
        }
    }

    fn press(
        &mut self,
        pointer: u32,
        p: (f32, f32),
        ray: &Ray,
        view: &View,
        out: &mut Output,
    ) -> Touch {
        let edge = p.1 >= view.height() - EDGE;
        let system = |gesture| Touch::System {
            gesture,
            start: p,
            now: p,
            moved: false,
        };
        if self.system_busy() {
            // One system gesture at a time. Other fingers still reach an open app, so it
            // can take more than one, unless the app is the one being swiped away.
            return match self.mode {
                Mode::App(fg) if !edge && !self.app_dragged(fg) => {
                    self.capture(fg, pointer, p, ray, out)
                }
                _ => Touch::Ignored,
            };
        }
        match self.mode {
            Mode::App(fg) if edge => system(Gesture::AppEdge {
                app: fg,
                axis: None,
            }),
            Mode::App(fg) => {
                // Touching the app settles on it.
                self.settle_recents();
                self.capture(fg, pointer, p, ray, out)
            }
            Mode::Home if edge => system(Gesture::HomeEdge),
            Mode::Home => system(Gesture::Press(self.card_at(p))),
            Mode::Switcher if edge => system(Gesture::SwitcherEdge),
            Mode::Switcher => system(Gesture::CardPress(self.card_at(p))),
        }
    }

    fn app_dragged(&self, app: u32) -> bool {
        self.touches.values().any(|t| {
            matches!(t, Touch::System { gesture: Gesture::AppEdge { app: a, .. }, .. } if *a == app)
        })
    }

    /// Gives a press on the open app to it, if it lands on what the app draws.
    fn capture(&self, fg: u32, pointer: u32, p: (f32, f32), ray: &Ray, out: &mut Output) -> Touch {
        let Some(item) = self.items.get(&fg) else {
            return Touch::Ignored;
        };
        match item.content {
            Content::Panel { width, height } => {
                let content = item.card.rect().fit(item.content.aspect());
                if !content.contains(p) {
                    return Touch::Ignored;
                }
                let (x, y) = surface_pixel(&content, p, width, height);
                out.panel(fg, pointer, PointerPhase::Down, x, y);
                Touch::App(Capture::Panel { id: fg, x, y })
            }
            Content::Volume => {
                let (Some(placed), Some(info)) = (
                    self.placements.get(&fg),
                    self.volumes.iter().find(|v| v.id == fg),
                ) else {
                    return Touch::Ignored;
                };
                let local = to_local(placed.center, &placed.orientation, ray);
                let Some(point) = collider_hit(&info.collider, &local) else {
                    return Touch::Ignored;
                };
                out.volume(fg, pointer, PointerPhase::Down, local, Some(point));
                Touch::App(Capture::Volume {
                    id: fg,
                    ray: local,
                    point: Some(point),
                })
            }
        }
    }

    /// A finger moved. `tell` says whether a captured app hears the move itself.
    fn motion(
        &mut self,
        pointer: u32,
        at: Option<(f32, f32)>,
        ray: Option<Ray>,
        view: &View,
        out: &mut Output,
        tell: bool,
    ) {
        let Some(touch) = self.touches.get(&pointer).copied() else {
            return;
        };
        let next = match touch {
            Touch::Ignored => return,
            Touch::Revoked(c) => {
                out.end(c, pointer, PointerPhase::Cancel);
                Touch::Ignored
            }
            Touch::App(Capture::Panel { id, .. }) => {
                let (Some(p), Some(item)) = (at, self.items.get(&id)) else {
                    return;
                };
                let Content::Panel { width, height } = item.content else {
                    return;
                };
                // Captured: the app keeps getting the finger even off its edges.
                let content = item.card.rect().fit(item.content.aspect());
                let (x, y) = surface_pixel(&content, p, width, height);
                if tell {
                    out.panel(id, pointer, PointerPhase::Move, x, y);
                }
                Touch::App(Capture::Panel { id, x, y })
            }
            Touch::App(Capture::Volume { id, .. }) => {
                let (Some(ray), Some(placed), Some(info)) = (
                    ray,
                    self.placements.get(&id),
                    self.volumes.iter().find(|v| v.id == id),
                ) else {
                    return;
                };
                let local = to_local(placed.center, &placed.orientation, &ray);
                let point = collider_hit(&info.collider, &local);
                if tell {
                    out.volume(id, pointer, PointerPhase::Move, local, point);
                }
                Touch::App(Capture::Volume {
                    id,
                    ray: local,
                    point,
                })
            }
            Touch::System {
                gesture,
                start,
                moved,
                ..
            } => {
                let Some(p) = at else {
                    return;
                };
                let (dx, dy) = (p.0 - start.0, p.1 - start.1);
                let moving = moved || dx.hypot(dy) > SLOP;
                let gesture = if moving && !moved {
                    self.begin_drag(gesture, dx, dy)
                } else {
                    gesture
                };
                match gesture {
                    Gesture::Pages { from } => {
                        let last = view.grid.offset(view.grid.pages(self.items.len()) - 1);
                        self.pages.pos = rubber(from - dx, 0.0, last, view.width());
                    }
                    Gesture::Cards { from } => {
                        let last = view.strip.max_scroll(self.recents.len());
                        self.cards.pos = rubber(from + dx, 0.0, last, view.width());
                    }
                    _ => {}
                }
                Touch::System {
                    gesture,
                    start,
                    now: p,
                    moved: moving,
                }
            }
        };
        self.touches.insert(pointer, next);
    }

    /// What a press becomes once the finger moves past the slop.
    fn begin_drag(&self, gesture: Gesture, dx: f32, dy: f32) -> Gesture {
        match gesture {
            Gesture::Press(_) => Gesture::Pages {
                from: self.pages.pos,
            },
            Gesture::CardPress(Some(c)) if -dy > dx.abs() => Gesture::Fling(c),
            Gesture::CardPress(_) => Gesture::Cards {
                from: self.cards.pos,
            },
            Gesture::AppEdge { app, axis: None } => Gesture::AppEdge {
                app,
                axis: Some(if dx.abs() > (-dy).max(0.0) {
                    Axis::Across
                } else {
                    Axis::Along
                }),
            },
            other => other,
        }
    }

    fn release(
        &mut self,
        pointer: u32,
        at: Option<(f32, f32)>,
        cancelled: bool,
        view: &View,
        now: f64,
        out: &mut Output,
    ) {
        let speed = self
            .speeds
            .remove(&pointer)
            .map(|v| v.get())
            .unwrap_or_default();
        let (vx, vy) = if cancelled { (0.0, 0.0) } else { speed };
        let Some(touch) = self.touches.remove(&pointer) else {
            return;
        };
        let (gesture, start, end, moved) = match touch {
            Touch::Ignored => return,
            Touch::App(c) if !cancelled => return out.end(c, pointer, PointerPhase::Up),
            Touch::App(c) | Touch::Revoked(c) => return out.end(c, pointer, PointerPhase::Cancel),
            Touch::System {
                gesture,
                start,
                now: last,
                moved,
            } => (gesture, start, at.unwrap_or(last), moved),
        };
        let (dx, dy) = (end.0 - start.0, end.1 - start.1);
        let tap = !moved && !cancelled;
        match gesture {
            Gesture::Press(target) => {
                if let (true, Some(id)) = (tap, target) {
                    self.open(id);
                }
            }
            Gesture::CardPress(target) if tap => match target {
                Some(id) => self.open(id),
                None => self.go_home(view),
            },
            Gesture::CardPress(_) => {}
            Gesture::Pages { from } => {
                let pages = view.grid.pages(self.items.len()) as f32;
                let was = (from / view.width()).round();
                let to = (coast(self.pages.pos, -vx) / view.width())
                    .round()
                    .clamp(was - 1.0, was + 1.0)
                    .clamp(0.0, pages - 1.0);
                self.pages_to = to * view.width();
                self.pages.vel = -vx;
            }
            Gesture::Cards { from } => {
                let s = view.strip.spacing;
                let was = (from / s).round();
                let to = (coast(self.cards.pos, vx) / s)
                    .round()
                    .clamp(was - 1.0, was + 1.0)
                    .clamp(0.0, self.recents.len().saturating_sub(1) as f32);
                self.cards_to = to * s;
                self.cards.vel = vx;
            }
            Gesture::HomeEdge => {
                if !cancelled && (-dy > 60.0 || vy < -500.0) {
                    self.show_switcher();
                }
            }
            Gesture::SwitcherEdge => {
                if !cancelled && (-dy > 40.0 || vy < -400.0) {
                    self.go_home(view);
                }
            }
            Gesture::Fling(id) => {
                let h = self.card(view, id).h;
                if !cancelled && (-dy > h * 0.3 || vy < -700.0) {
                    self.close(id, now);
                }
            }
            Gesture::AppEdge { app, axis } => {
                if cancelled {
                    return;
                }
                match axis {
                    Some(Axis::Across) => {
                        // Still browsing, even when this swipe ran into the end of the row.
                        if self.browsing.is_some() {
                            self.browsing = Some(now);
                        }
                        let dir = sign(dx);
                        let flick = vx.abs() > 400.0 && sign(vx) == dir;
                        if (dx.abs() > view.width() * 0.3 || flick)
                            && let Some(next) = self.neighbor(app, dir)
                        {
                            self.leaving = Some((app, dir));
                            self.open_beside(next, now);
                        }
                    }
                    Some(Axis::Along) => {
                        let lift = -dy;
                        if vy < -900.0 || lift > view.height() * 0.45 {
                            self.go_home(view);
                        } else if lift > view.height() * 0.12 {
                            self.show_switcher();
                        }
                    }
                    None => {}
                }
            }
        }
    }

    // ---- Motion ----------------------------------------------------------------------

    /// Where a card should be now, and the finger's speed if a finger holds it there.
    fn target(&self, view: &View, id: u32, item: &Item) -> (Rect, Option<(f32, f32)>, bool) {
        let full = view.screen.full();
        if let Some(c) = item.closing {
            return (
                c.from.moved(0.0, -(c.from.y + c.from.h) - 60.0),
                None,
                false,
            );
        }
        for (pointer, touch) in &self.touches {
            let Touch::System {
                gesture,
                start,
                now,
                moved,
            } = *touch
            else {
                continue;
            };
            let (dx, dy) = (now.0 - start.0, now.1 - start.1);
            let speed = || {
                Some(
                    self.speeds
                        .get(pointer)
                        .map(Velocity::get)
                        .unwrap_or_default(),
                )
            };
            match gesture {
                Gesture::AppEdge {
                    app,
                    axis: Some(Axis::Along),
                } if app == id => {
                    let lift = (-dy).max(0.0);
                    let s = 1.0 - 0.55 * (lift / (view.height() * 0.6)).min(1.0);
                    let bottom = view.height() - lift;
                    let r = Rect::around(
                        full.cx() + dx * 0.6,
                        bottom - s * full.h / 2.0,
                        full.w * s,
                        full.h * s,
                    );
                    return (r, speed(), false);
                }
                Gesture::AppEdge {
                    app,
                    axis: Some(Axis::Across),
                } => {
                    if app == id {
                        return (full.moved(dx, 0.0), speed(), false);
                    }
                    if self.neighbor(app, sign(dx)) == Some(id) {
                        return (
                            full.moved(dx - sign(dx) * (full.w + GAP), 0.0),
                            speed(),
                            false,
                        );
                    }
                }
                Gesture::Fling(c) if c == id => {
                    let r = self.card(view, id);
                    return (
                        r.moved(0.0, rubber(dy, f32::MIN, 0.0, 80.0)),
                        speed(),
                        false,
                    );
                }
                Gesture::Press(Some(c)) if c == id && !moved && self.mode == Mode::Home => {
                    return (self.tile(view, id).scaled(0.92), None, true);
                }
                Gesture::CardPress(Some(c)) if c == id && !moved && self.mode == Mode::Switcher => {
                    return (self.card(view, id).scaled(0.96), None, true);
                }
                _ => {}
            }
        }
        let r = match self.mode {
            Mode::Home => self.tile(view, id),
            Mode::Switcher => self.card(view, id),
            Mode::App(fg) if fg == id => full,
            Mode::App(_) => match self.leaving {
                Some((l, dir)) if l == id => full.moved(dir * (full.w + GAP), 0.0),
                _ => self.tile(view, id),
            },
        };
        (r, None, false)
    }

    fn scrolling(&self, pages: bool) -> bool {
        self.touches.values().any(|t| match t {
            Touch::System {
                gesture: Gesture::Pages { .. },
                ..
            } => pages,
            Touch::System {
                gesture: Gesture::Cards { .. },
                ..
            } => !pages,
            _ => false,
        })
    }

    fn animate(&mut self, view: &View, dt: f32, now: f64, out: &mut Output) {
        if self.browsing.is_some_and(|t| now - t > BROWSE_MS) && !self.system_busy() {
            self.settle_recents();
        }
        let last_page = view.grid.offset(view.grid.pages(self.items.len()) - 1);
        if !self.scrolling(true) {
            self.pages_to = self.pages_to.clamp(0.0, last_page);
            self.pages.step(self.pages_to, SCROLL, dt);
        }
        let last_card = view.strip.max_scroll(self.recents.len());
        if !self.scrolling(false) {
            self.cards_to = self.cards_to.clamp(0.0, last_card);
            self.cards.step(self.cards_to, SCROLL, dt);
        }
        // Tiles and cards ride along with their scroll rather than chase it.
        let paged = self.pages.pos - self.pages_seen;
        let carded = self.cards.pos - self.cards_seen;
        self.pages_seen = self.pages.pos;
        self.cards_seen = self.cards.pos;

        let ids: Vec<u32> = self.items.keys().copied().collect();
        for id in ids {
            let item = self.items[&id];
            let (to, held, pressed) = self.target(view, id, &item);
            let mut card = item.card;
            match held {
                Some(speed) => card.hold(to, speed),
                None => {
                    if item.closing.is_none() {
                        match self.mode {
                            Mode::Home => card.shift(-paged),
                            Mode::Switcher => card.shift(carded),
                            Mode::App(_) => {}
                        }
                    }
                    let feel = if pressed { PRESS } else { CARD };
                    card.step(to, feel, dt);
                }
            }
            let item = self.items.get_mut(&id).expect("listed above");
            item.card = card;
            if let Some(c) = &mut item.closing
                && !c.sent
                && (card.rect().y + card.rect().h < 0.0 || now - c.since > CLOSE_MS)
            {
                c.sent = true;
                out.dismissals.push(id);
            }
            let at_rest = card.resting_at(to) && held.is_none();
            if at_rest && self.lifted == Some(id) && self.mode != Mode::App(id) {
                self.lifted = None;
            }
            if at_rest && self.leaving.is_some_and(|(l, _)| l == id) {
                // Off screen now: it waits as a tile, hidden behind the open app.
                self.leaving = None;
                let tile = self.tile(view, id);
                self.items.get_mut(&id).expect("listed above").card = RectSpring::at(tile);
            }
        }
        if self.mode == Mode::Switcher && self.recents.is_empty() && self.lifted.is_none() {
            self.go_home(view);
        }
    }

    // ---- Drawing ---------------------------------------------------------------------

    /// Cards from the bottom up, leaving out those that are off screen or covered.
    fn stack(&self, view: &View) -> Vec<u32> {
        let full = view.screen.full();
        if let Mode::App(fg) = self.mode {
            // A settled open app covers everything else.
            let settled = self
                .items
                .get(&fg)
                .is_some_and(|it| it.card.resting_at(full))
                && self.leaving.is_none()
                && !self.system_busy();
            if settled {
                return vec![fg];
            }
        }
        let mut order: Vec<u32> = self
            .items
            .iter()
            .filter(|(_, it)| !it.closing.is_some_and(|c| c.sent))
            .filter(|(_, it)| {
                let r = it.card.rect();
                r.w >= 0.5 && r.h >= 0.5 && r.intersects(&full)
            })
            .map(|(&id, _)| id)
            .collect();
        let mut raise = |id: Option<u32>| {
            if let Some(id) = id
                && let Some(i) = order.iter().position(|&o| o == id)
            {
                let id = order.remove(i);
                order.push(id);
            }
        };
        raise(self.leaving.map(|(l, _)| l));
        raise(self.lifted);
        if let Mode::App(fg) = self.mode {
            raise(Some(fg));
        }
        for (&id, it) in &self.items {
            if it.closing.is_some() {
                raise(Some(id));
            }
        }
        order
    }

    fn draw(&mut self, view: &View, out: Output) -> FrameResult {
        let screen = &view.screen;
        let full = screen.full();
        // Distances from the eye, as a factor of the screen's: the front layer first.
        let (mut k, step) = if view.handheld {
            (0.97, 1.002)
        } else {
            (0.4, 1.01)
        };
        let mut decorations = Vec::new();
        let mut decorate = |r: Rect, k: f32, kind: DecorationKind| {
            let (center, width, height) = screen.place(&r, k);
            decorations.push(Decoration {
                center,
                orientation: screen.orientation,
                width,
                height,
                kind,
                style: DecorationStyle::Solid,
                opacity: 1.0,
            });
        };

        match self.mode {
            Mode::App(_) => decorate(
                layout::home_bar(full.w, full.h),
                k,
                DecorationKind::Indicator,
            ),
            Mode::Home => {
                let pages = view.grid.pages(self.items.len());
                if pages > 1 {
                    let shown = (self.pages.pos / full.w).round() as usize;
                    for (i, dot) in layout::page_dots(full.w, full.h, pages)
                        .into_iter()
                        .enumerate()
                    {
                        let kind = if i == shown {
                            DecorationKind::Indicator
                        } else {
                            DecorationKind::IndicatorDim
                        };
                        decorate(dot, k, kind);
                    }
                }
            }
            Mode::Switcher => {}
        }
        k *= step;

        let tilt = mul(
            &about(v3(1.0, 0.0, 0.0), 0.45),
            &about(v3(0.0, 1.0, 0.0), -0.6),
        );
        let mut quads = Vec::new();
        let mut volumes = Vec::new();
        self.placements.clear();
        for id in self.stack(view).into_iter().rev() {
            let item = self.items[&id];
            let card = item.card.rect();
            let content = card.fit(item.content.aspect());
            match item.content {
                Content::Panel { .. } => {
                    if content.w >= 0.5 && content.h >= 0.5 {
                        let (center, width, height) = screen.place(&content, k);
                        quads.push(Quad {
                            surface_id: id,
                            center,
                            orientation: screen.orientation,
                            width,
                            height,
                        });
                    }
                    k *= step;
                    let fills =
                        (content.w - card.w).abs() < 0.5 && (content.h - card.h).abs() < 0.5;
                    if !fills {
                        decorate(card, k, DecorationKind::Backdrop);
                        k *= step;
                    }
                }
                Content::Volume => {
                    let Some(info) = self.volumes.iter().find(|v| v.id == id) else {
                        continue;
                    };
                    let extent = len(info.size);
                    let looks = 0.8 * content.w.min(content.h);
                    let (want, half) = screen.depth_for(&content, extent, looks, extent / 2.0);
                    let at = want.max(k + half);
                    let (center, ..) = screen.place(&content, at);
                    let placement = VolumePlacement {
                        volume_id: id,
                        center,
                        orientation: mul(&screen.orientation, &tilt),
                        scale: 1.0,
                        // A card is held up by nothing in the room.
                        support: VolumeSupport::Floating,
                    };
                    self.placements.insert(id, placement);
                    volumes.push(placement);
                    k = (at + half) * step;
                    decorate(card, k, DecorationKind::Backdrop);
                    k *= step;
                }
            }
        }
        quads.reverse();
        decorations.reverse();

        FrameResult {
            quads,
            deliveries: out.deliveries,
            // Fingers need no pointer drawn.
            cursors: Vec::new(),
            focus: None,
            decorations,
            volumes,
            volume_deliveries: out.volume_deliveries,
            dismissals: out.dismissals,
        }
    }
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

struct Component;

impl Guest for Component {
    fn frame(
        surfaces: Vec<SurfaceInfo>,
        volumes: Vec<VolumeInfo>,
        events: Vec<SpatialEvent>,
        // A phone has no room around it to stick things to.
        _planes: Vec<Plane>,
        context: FrameContext,
    ) -> FrameResult {
        STATE.with_borrow_mut(|s| s.frame(surfaces, volumes, events, context))
    }
}

export!(Component);

#[cfg(test)]
mod tests;
