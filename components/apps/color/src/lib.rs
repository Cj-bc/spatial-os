use std::cell::RefCell;

use exports::spatial::system::application::Guest;
use gfx::{Canvas, Phase, Presses, Rect, Rgba};
use spatial::system::surfaces::Window;
use spatial::system::types::{PointerEvent, PointerPhase};

wit_bindgen::generate!({ world: "app", path: "../../../wit" });

const SIZE: u32 = 256;
const SWATCH: Rect = Rect::new(16, 16, 224, 144);
const COLORS: [Rgba; 4] = [
    [230, 70, 70, 255],
    [70, 200, 110, 255],
    [70, 120, 240, 255],
    [240, 200, 60, 255],
];
const BUTTONS: [Rect; 4] = [
    Rect::new(16, 184, 50, 56),
    Rect::new(74, 184, 50, 56),
    Rect::new(132, 184, 50, 56),
    Rect::new(190, 184, 50, 56),
];

struct ColorApp {
    window: Window,
    selected: usize,
    presses: Presses,
}

thread_local! {
    static APP: RefCell<Option<ColorApp>> = const { RefCell::new(None) };
}

impl ColorApp {
    fn draw(&self) {
        let mut c = Canvas::new(SIZE, SIZE);
        c.fill(Rect::new(0, 0, SIZE, SIZE), [32, 32, 36, 255]);
        c.fill(SWATCH, COLORS[self.selected]);
        for (i, b) in BUTTONS.iter().enumerate() {
            let ring = if i == self.selected {
                [255, 255, 255, 255]
            } else {
                [70, 70, 76, 255]
            };
            c.fill(*b, ring);
            let inset = if self.presses.is_pressed(i) { 10 } else { 4 };
            c.fill(
                Rect::new(b.x + inset, b.y + inset, b.w - 2 * inset, b.h - 2 * inset),
                COLORS[i],
            );
        }
        self.window.update(&c.pixels);
    }
}

struct Component;

impl Guest for Component {
    fn init() {
        let app = ColorApp {
            window: Window::new(SIZE, SIZE),
            selected: 0,
            presses: Presses::default(),
        };
        app.draw();
        APP.with_borrow_mut(|a| *a = Some(app));
    }

    fn on_pointer(event: PointerEvent) {
        APP.with_borrow_mut(|a| {
            let Some(app) = a else { return };
            let phase = match event.phase {
                PointerPhase::Down => Phase::Down,
                PointerPhase::Up => Phase::Up,
                PointerPhase::Move => return,
                PointerPhase::Cancel => Phase::Cancel,
            };
            if let Some(i) = app
                .presses
                .handle(&BUTTONS, event.pointer_id, phase, event.x, event.y)
            {
                app.selected = i;
            }
            app.draw();
        });
    }
}

export!(Component);
