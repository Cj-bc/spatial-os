use std::cell::RefCell;

use exports::spatial::system::application::Guest;
use gfx::{Canvas, Phase, Presses, Rect, text_width};
use spatial::system::surfaces::Window;
use spatial::system::types::{PointerEvent, PointerPhase};

wit_bindgen::generate!({ world: "app", path: "../../../wit" });

const SIZE: u32 = 256;
const PLUS: Rect = Rect::new(64, 160, 128, 64);

struct Counter {
    window: Window,
    count: u32,
    presses: Presses,
}

thread_local! {
    static APP: RefCell<Option<Counter>> = const { RefCell::new(None) };
}

impl Counter {
    fn draw(&self) {
        let mut c = Canvas::new(SIZE, SIZE);
        c.fill(Rect::new(0, 0, SIZE, SIZE), [24, 28, 40, 255]);
        let n = self.count.to_string();
        let scale = 12;
        c.text(
            (SIZE - text_width(&n, scale)) / 2,
            40,
            scale,
            &n,
            [240, 240, 240, 255],
        );
        let face = if self.presses.is_pressed(0) {
            [40, 120, 220, 255]
        } else {
            [60, 150, 255, 255]
        };
        c.fill(PLUS, face);
        c.text(
            PLUS.x + (PLUS.w - text_width("+", 8)) / 2,
            PLUS.y + 12,
            8,
            "+",
            [255, 255, 255, 255],
        );
        self.window.update(&c.pixels);
    }
}

struct Component;

impl Guest for Component {
    fn init() {
        let app = Counter {
            window: Window::new(SIZE, SIZE),
            count: 0,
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
            if app
                .presses
                .handle(&[PLUS], event.pointer_id, phase, event.x, event.y)
                .is_some()
            {
                app.count += 1;
            }
            app.draw();
        });
    }
}

export!(Component);
