//! A keyboard on a panel of its own, for typing a task's title. The host has no text
//! input, so an app that needs a title opens this panel, draws it into a window and hands
//! it the window's pointer events. It reports when the user has finished or given up.

use gfx::{Canvas, Phase, Presses, Rect, Rgba, text_width};

use crate::list::{MAX_TITLE, clean_title};

pub const WIDTH: u32 = 256;
pub const HEIGHT: u32 = 192;

const ROWS: [&str; 4] = ["1234567890", "QWERTYUIOP", "ASDFGHJKL-", "ZXCVBNM.!?"];
const KEY_W: u32 = 24;
const KEY_H: u32 = 24;
const PITCH_X: u32 = 25;
const PITCH_Y: u32 = 26;
const LEFT: u32 = 3;
const TOP: u32 = 56;
/// The field the title is typed into.
const FIELD: Rect = Rect::new(4, 24, 248, 26);

const BACKGROUND: Rgba = [24, 26, 32, 255];
const KEY: Rgba = [58, 62, 72, 255];
const PRESSED: Rgba = [242, 165, 65, 255];
const OK: Rgba = [242, 165, 65, 255];
const LABEL: Rgba = [240, 240, 240, 255];
const DARK: Rgba = [40, 24, 6, 255];
const DIM: Rgba = [150, 156, 166, 255];
const FIELD_BG: Rgba = [10, 12, 16, 255];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Key {
    Char(char),
    Space,
    Delete,
    Cancel,
    Ok,
}

impl Key {
    fn label(self) -> String {
        match self {
            Key::Char(c) => c.to_string(),
            Key::Space => "SPACE".into(),
            Key::Delete => "DEL".into(),
            Key::Cancel => "CANCEL".into(),
            Key::Ok => "OK".into(),
        }
    }
}

/// What a pointer event did to the keyboard.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Outcome {
    /// Something changed on the panel: draw it again.
    Redraw,
    /// OK with this title, which is not empty.
    Done(String),
    Cancelled,
}

/// Every key and where it is, top row first.
pub fn keys() -> Vec<(Rect, Key)> {
    let mut keys = vec![];
    for (r, row) in ROWS.iter().enumerate() {
        for (c, ch) in row.chars().enumerate() {
            let at = Rect::new(
                LEFT + c as u32 * PITCH_X,
                TOP + r as u32 * PITCH_Y,
                KEY_W,
                KEY_H,
            );
            keys.push((at, Key::Char(ch)));
        }
    }
    let y = TOP + ROWS.len() as u32 * PITCH_Y;
    let mut x = LEFT;
    for (w, key) in [
        (74, Key::Space),
        (49, Key::Delete),
        (62, Key::Cancel),
        (62, Key::Ok),
    ] {
        keys.push((Rect::new(x, y, w, KEY_H), key));
        x += w + 1;
    }
    keys
}

pub struct Keyboard {
    /// Shown above the field, such as where the task will go.
    pub prompt: String,
    pub text: String,
    presses: Presses,
}

impl Keyboard {
    pub fn new(prompt: &str) -> Self {
        Keyboard {
            prompt: prompt.to_string(),
            text: String::new(),
            presses: Presses::default(),
        }
    }

    pub fn draw(&self) -> Canvas {
        let mut c = Canvas::new(WIDTH, HEIGHT);
        c.fill(Rect::new(0, 0, WIDTH, HEIGHT), BACKGROUND);
        c.text(6, 7, 2, &self.prompt, DIM);
        c.fill(FIELD, FIELD_BG);
        c.text(FIELD.x + 6, FIELD.y + 8, 2, &self.text, LABEL);
        let cursor =
            FIELD.x + 6 + text_width(&self.text, 2) + if self.text.is_empty() { 0 } else { 2 };
        if self.text.len() < MAX_TITLE {
            c.fill(Rect::new(cursor, FIELD.y + 6, 2, 14), PRESSED);
        }
        for (i, (at, key)) in keys().into_iter().enumerate() {
            let (bg, fg) = match key {
                _ if self.presses.is_pressed(i) => (PRESSED, DARK),
                Key::Ok => (OK, DARK),
                _ => (KEY, LABEL),
            };
            c.fill(at, bg);
            let label = key.label();
            let w = text_width(&label, 2);
            c.text(at.x + (at.w - w) / 2, at.y + 7, 2, &label, fg);
        }
        c
    }

    /// Handles one pointer event in the panel's pixels.
    pub fn on_pointer(&mut self, pointer: u32, phase: Phase, x: f32, y: f32) -> Option<Outcome> {
        let keys = keys();
        let rects: Vec<Rect> = keys.iter().map(|(r, _)| *r).collect();
        // A press lights its key until it ends, whether or not it ends in a click.
        let shows_press = !matches!(phase, Phase::Move);
        let clicked = self.presses.handle(&rects, pointer, phase, x, y);
        let Some(i) = clicked else {
            return shows_press.then_some(Outcome::Redraw);
        };
        match keys[i].1 {
            Key::Char(ch) => self.type_char(ch),
            Key::Space => self.type_char(' '),
            Key::Delete => {
                self.text.pop();
            }
            Key::Cancel => return Some(Outcome::Cancelled),
            Key::Ok => {
                let title = clean_title(&self.text);
                if !title.is_empty() {
                    return Some(Outcome::Done(title));
                }
            }
        }
        Some(Outcome::Redraw)
    }

    fn type_char(&mut self, ch: char) {
        if self.text.len() < MAX_TITLE
            && !(ch == ' ' && (self.text.is_empty() || self.text.ends_with(' ')))
        {
            self.text.push(ch);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(k: &mut Keyboard, key: Key) -> Option<Outcome> {
        let (at, _) = keys().into_iter().find(|(_, k)| *k == key).unwrap();
        let (x, y) = (at.x as f32 + 2.0, at.y as f32 + 2.0);
        k.on_pointer(1, Phase::Down, x, y);
        k.on_pointer(1, Phase::Up, x, y)
    }

    #[test]
    fn every_key_fits_on_the_panel_and_none_overlap() {
        let keys = keys();
        assert_eq!(keys.len(), 44);
        for (i, (a, _)) in keys.iter().enumerate() {
            assert!(a.x + a.w <= WIDTH && a.y + a.h <= HEIGHT, "{a:?}");
            assert!(a.y >= FIELD.y + FIELD.h);
            for (b, _) in &keys[i + 1..] {
                let apart =
                    a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.h <= b.y || b.y + b.h <= a.y;
                assert!(apart, "{a:?} {b:?}");
            }
        }
        assert_eq!(
            Keyboard::new("NEW").draw().pixels.len(),
            (WIDTH * HEIGHT * 4) as usize
        );
    }

    #[test]
    fn typing_deleting_and_ok() {
        let mut k = Keyboard::new("NEW");
        assert_eq!(
            press(&mut k, Key::Ok),
            Some(Outcome::Redraw),
            "an empty title is not taken"
        );
        assert_eq!(press(&mut k, Key::Space), Some(Outcome::Redraw));
        assert_eq!(k.text, "", "no leading space");
        for key in [
            Key::Char('G'),
            Key::Char('Y'),
            Key::Char('M'),
            Key::Space,
            Key::Space,
            Key::Char('2'),
            Key::Char('X'),
        ] {
            press(&mut k, key);
        }
        assert_eq!(k.text, "GYM 2X");
        press(&mut k, Key::Delete);
        press(&mut k, Key::Delete);
        press(&mut k, Key::Space);
        assert_eq!(press(&mut k, Key::Ok), Some(Outcome::Done("GYM".into())));
        assert_eq!(press(&mut k, Key::Cancel), Some(Outcome::Cancelled));
    }

    #[test]
    fn a_press_released_on_another_key_types_nothing() {
        let mut k = Keyboard::new("NEW");
        let keys = keys();
        let (a, b) = (keys[0].0, keys[1].0);
        assert_eq!(
            k.on_pointer(1, Phase::Down, a.x as f32 + 1.0, a.y as f32 + 1.0),
            Some(Outcome::Redraw)
        );
        assert_eq!(
            k.on_pointer(1, Phase::Up, b.x as f32 + 1.0, b.y as f32 + 1.0),
            Some(Outcome::Redraw)
        );
        assert_eq!(k.text, "");
        for _ in 0..40 {
            press(&mut k, Key::Char('A'));
        }
        assert_eq!(k.text.len(), MAX_TITLE);
    }
}
