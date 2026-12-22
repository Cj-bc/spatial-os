//! Software drawing for sample apps: an RGBA canvas, rectangles, a 3x5 bitmap font of
//! digits, Latin capitals (lower case is drawn as capitals) and some punctuation,
//! and a button press tracker that turns pointer events into clicks.

pub type Rgba = [u8; 4];

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl Rect {
    pub const fn new(x: u32, y: u32, w: u32, h: u32) -> Self {
        Self { x, y, w, h }
    }

    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x as f32
            && py >= self.y as f32
            && px < (self.x + self.w) as f32
            && py < (self.y + self.h) as f32
    }
}

pub struct Canvas {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl Canvas {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            pixels: vec![0; (width * height * 4) as usize],
        }
    }

    pub fn fill(&mut self, r: Rect, color: Rgba) {
        let x1 = (r.x + r.w).min(self.width);
        let y1 = (r.y + r.h).min(self.height);
        for y in r.y.min(y1)..y1 {
            for x in r.x.min(x1)..x1 {
                let i = ((y * self.width + x) * 4) as usize;
                self.pixels[i..i + 4].copy_from_slice(&color);
            }
        }
    }

    /// Draws text with the 3x5 font, each font pixel `scale` canvas pixels wide.
    pub fn text(&mut self, x: u32, y: u32, scale: u32, s: &str, color: Rgba) {
        for (col, row) in text_dots(s) {
            let r = Rect::new(x + col * scale, y + row * scale, scale, scale);
            self.fill(r, color);
        }
    }
}

/// The lit font pixels of `s` in the 3x5 font, as (column, row) from its top-left
/// corner. Each character is 3 columns wide and the next starts 4 columns on.
pub fn text_dots(s: &str) -> impl Iterator<Item = (u32, u32)> + '_ {
    s.chars().enumerate().flat_map(|(i, ch)| {
        let rows = glyph(ch);
        (0..5u32).flat_map(move |row| {
            (0..3u32)
                .filter(move |col| rows[row as usize] & (0b100 >> col) != 0)
                .map(move |col| (i as u32 * 4 + col, row))
        })
    })
}

/// Width in canvas pixels of `s` drawn at `scale`.
pub fn text_width(s: &str, scale: u32) -> u32 {
    (s.chars().count() as u32 * 4).saturating_sub(1) * scale
}

/// The font's rows for `ch`, top first, three bits each with the left column highest. A
/// character the font lacks, such as a space, lights nothing.
fn glyph(ch: char) -> [u8; 5] {
    match ch {
        '0' => [0b111, 0b101, 0b101, 0b101, 0b111],
        '1' => [0b010, 0b110, 0b010, 0b010, 0b111],
        '2' => [0b111, 0b001, 0b111, 0b100, 0b111],
        '3' => [0b111, 0b001, 0b111, 0b001, 0b111],
        '4' => [0b101, 0b101, 0b111, 0b001, 0b001],
        '5' => [0b111, 0b100, 0b111, 0b001, 0b111],
        '6' => [0b111, 0b100, 0b111, 0b101, 0b111],
        '7' => [0b111, 0b001, 0b010, 0b010, 0b010],
        '8' => [0b111, 0b101, 0b111, 0b101, 0b111],
        '9' => [0b111, 0b101, 0b111, 0b001, 0b111],
        '+' => [0b000, 0b010, 0b111, 0b010, 0b000],
        '-' => [0b000, 0b000, 0b111, 0b000, 0b000],
        ':' => [0b000, 0b010, 0b000, 0b010, 0b000],
        'A' => [0b010, 0b101, 0b111, 0b101, 0b101],
        'B' => [0b110, 0b101, 0b110, 0b101, 0b110],
        'C' => [0b011, 0b100, 0b100, 0b100, 0b011],
        'D' => [0b110, 0b101, 0b101, 0b101, 0b110],
        'E' => [0b111, 0b100, 0b110, 0b100, 0b111],
        'F' => [0b111, 0b100, 0b110, 0b100, 0b100],
        'G' => [0b011, 0b100, 0b101, 0b101, 0b011],
        'H' => [0b101, 0b101, 0b111, 0b101, 0b101],
        'I' => [0b111, 0b010, 0b010, 0b010, 0b111],
        'J' => [0b001, 0b001, 0b001, 0b101, 0b010],
        'K' => [0b101, 0b101, 0b110, 0b101, 0b101],
        'L' => [0b100, 0b100, 0b100, 0b100, 0b111],
        'M' => [0b101, 0b111, 0b111, 0b101, 0b101],
        'N' => [0b110, 0b101, 0b101, 0b101, 0b101],
        'O' => [0b010, 0b101, 0b101, 0b101, 0b010],
        'P' => [0b110, 0b101, 0b110, 0b100, 0b100],
        'Q' => [0b010, 0b101, 0b101, 0b110, 0b011],
        'R' => [0b110, 0b101, 0b110, 0b101, 0b101],
        'S' => [0b011, 0b100, 0b010, 0b001, 0b110],
        'T' => [0b111, 0b010, 0b010, 0b010, 0b010],
        'U' => [0b101, 0b101, 0b101, 0b101, 0b111],
        'V' => [0b101, 0b101, 0b101, 0b101, 0b010],
        'W' => [0b101, 0b101, 0b111, 0b111, 0b101],
        'X' => [0b101, 0b101, 0b010, 0b101, 0b101],
        'Y' => [0b101, 0b101, 0b010, 0b010, 0b010],
        'Z' => [0b111, 0b001, 0b010, 0b100, 0b111],
        '.' => [0b000, 0b000, 0b000, 0b000, 0b010],
        ',' => [0b000, 0b000, 0b000, 0b010, 0b100],
        '!' => [0b010, 0b010, 0b010, 0b000, 0b010],
        '?' => [0b111, 0b001, 0b010, 0b000, 0b010],
        '/' => [0b001, 0b001, 0b010, 0b100, 0b100],
        '\'' => [0b010, 0b010, 0b000, 0b000, 0b000],
        '(' => [0b010, 0b100, 0b100, 0b100, 0b010],
        ')' => [0b010, 0b001, 0b001, 0b001, 0b010],
        '#' => [0b101, 0b111, 0b101, 0b111, 0b101],
        '&' => [0b010, 0b101, 0b010, 0b101, 0b011],
        '=' => [0b000, 0b111, 0b000, 0b111, 0b000],
        '<' => [0b001, 0b010, 0b100, 0b010, 0b001],
        '>' => [0b100, 0b010, 0b001, 0b010, 0b100],
        // Lower case is drawn as upper case.
        'a'..='z' => glyph(ch.to_ascii_uppercase()),
        _ => [0; 5],
    }
}

/// Click recognition for one pointer at a time per button set.
/// A click is a down and an up inside the same button. Cancel forgets the press.
#[derive(Default)]
pub struct Presses {
    pressed: Vec<(u32, usize)>,
}

pub enum Phase {
    Down,
    Up,
    Move,
    Cancel,
}

impl Presses {
    /// Returns the index of the clicked button, if this event completes a click.
    pub fn handle(
        &mut self,
        buttons: &[Rect],
        pointer: u32,
        phase: Phase,
        x: f32,
        y: f32,
    ) -> Option<usize> {
        let hit = buttons.iter().position(|b| b.contains(x, y));
        match phase {
            Phase::Down => {
                self.pressed.retain(|(p, _)| *p != pointer);
                if let Some(i) = hit {
                    self.pressed.push((pointer, i));
                }
                None
            }
            Phase::Up => {
                let at = self.pressed.iter().position(|(p, _)| *p == pointer)?;
                let (_, i) = self.pressed.swap_remove(at);
                (hit == Some(i)).then_some(i)
            }
            Phase::Cancel => {
                self.pressed.retain(|(p, _)| *p != pointer);
                None
            }
            Phase::Move => None,
        }
    }

    pub fn is_pressed(&self, button: usize) -> bool {
        self.pressed.iter().any(|(_, i)| *i == button)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const B: [Rect; 2] = [Rect::new(0, 0, 10, 10), Rect::new(20, 0, 10, 10)];

    #[test]
    fn down_up_inside_same_button_clicks() {
        let mut p = Presses::default();
        assert_eq!(p.handle(&B, 1, Phase::Down, 5.0, 5.0), None);
        assert_eq!(p.handle(&B, 1, Phase::Up, 6.0, 6.0), Some(0));
    }

    #[test]
    fn up_on_other_button_or_outside_does_not_click() {
        let mut p = Presses::default();
        p.handle(&B, 1, Phase::Down, 5.0, 5.0);
        assert_eq!(p.handle(&B, 1, Phase::Up, 25.0, 5.0), None);
        p.handle(&B, 1, Phase::Down, 5.0, 5.0);
        assert_eq!(p.handle(&B, 1, Phase::Up, 50.0, 50.0), None);
    }

    #[test]
    fn cancel_resets_press() {
        let mut p = Presses::default();
        p.handle(&B, 1, Phase::Down, 5.0, 5.0);
        p.handle(&B, 1, Phase::Cancel, 0.0, 0.0);
        assert_eq!(p.handle(&B, 1, Phase::Up, 5.0, 5.0), None);
    }

    #[test]
    fn pointers_are_independent() {
        let mut p = Presses::default();
        p.handle(&B, 1, Phase::Down, 5.0, 5.0);
        p.handle(&B, 2, Phase::Down, 25.0, 5.0);
        assert_eq!(p.handle(&B, 2, Phase::Up, 25.0, 5.0), Some(1));
        assert_eq!(p.handle(&B, 1, Phase::Up, 5.0, 5.0), Some(0));
    }

    #[test]
    fn letters_are_drawn_and_lower_case_matches_upper_case() {
        let dots = |s: &str| text_dots(s).collect::<Vec<_>>();
        for ch in ('A'..='Z').chain(".,!?/'()#&=<>".chars()) {
            assert!(!dots(&ch.to_string()).is_empty(), "{ch} lights nothing");
        }
        assert_eq!(dots("todo list"), dots("TODO LIST"));
        // O and 0 can be told apart.
        assert_ne!(dots("O"), dots("0"));
        // Unknown characters, such as a space, still take up their cell.
        assert_eq!(text_width("A B", 1), 11);
    }

    #[test]
    fn canvas_is_exact_size_and_fill_clips() {
        let mut c = Canvas::new(4, 3);
        assert_eq!(c.pixels.len(), 4 * 3 * 4);
        c.fill(Rect::new(2, 1, 10, 10), [1, 2, 3, 4]);
        assert_eq!(c.pixels.len(), 4 * 3 * 4);
        assert_eq!(&c.pixels[(4 + 3) * 4..][..4], &[1, 2, 3, 4]);
        assert_eq!(&c.pixels[0..4], &[0, 0, 0, 0]);
    }
}
