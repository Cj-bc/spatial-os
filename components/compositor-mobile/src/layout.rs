//! Where things go on a phone-shaped screen, in its pixels: the home screen's grid of
//! tiles in pages, the strip of cards in the app switcher, and the system's own marks.

use crate::geom::Rect;

/// Space kept clear at the top, for the status bar a phone shows there.
pub const TOP: f32 = 40.0;
/// Space kept clear at the bottom: the home bar's edge strip and, above it, a row for the
/// page dots that the page's own controls share (web/index.html puts them there on a phone).
pub const BOTTOM: f32 = 88.0;
/// The middle of that row, up from the bottom.
const DOCK: f32 = 60.0;
/// The strip along the bottom edge where a touch belongs to the system, not the app.
pub const EDGE: f32 = 32.0;
/// How far a finger moves before a tap becomes a drag.
pub const SLOP: f32 = 10.0;

const MARGIN: f32 = 24.0;
const GAP: f32 = 20.0;
const MIN_TILE: f32 = 132.0;
const MAX_TILE: f32 = 220.0;
const MAX_COLUMNS: usize = 6;

/// The home screen: tiles in rows and columns, a page per screenful, pages side by side.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grid {
    pub columns: usize,
    pub rows: usize,
    pub tile: f32,
    left: f32,
    top: f32,
    page_width: f32,
}

impl Grid {
    pub fn new(width: f32, height: f32) -> Grid {
        let fit = |avail: f32, min: f32| ((avail + GAP) / (min + GAP)).floor().max(1.0) as usize;
        let columns = fit(width - 2.0 * MARGIN, MIN_TILE).clamp(2, MAX_COLUMNS);
        let tile = ((width - 2.0 * MARGIN - GAP * (columns - 1) as f32) / columns as f32)
            .clamp(1.0, MAX_TILE);
        let rows = fit(height - TOP - BOTTOM, tile);
        let used = columns as f32 * tile + (columns - 1) as f32 * GAP;
        Grid {
            columns,
            rows,
            tile,
            left: (width - used) / 2.0,
            top: TOP,
            page_width: width,
        }
    }

    pub fn per_page(&self) -> usize {
        self.columns * self.rows
    }

    pub fn pages(&self, tiles: usize) -> usize {
        tiles.div_ceil(self.per_page()).max(1)
    }

    pub fn page_of(&self, i: usize) -> usize {
        i / self.per_page()
    }

    /// Tile `i` with the first page on screen.
    pub fn tile(&self, i: usize) -> Rect {
        let (page, n) = (i / self.per_page(), i % self.per_page());
        let (row, col) = (n / self.columns, n % self.columns);
        Rect::new(
            page as f32 * self.page_width + self.left + col as f32 * (self.tile + GAP),
            self.top + row as f32 * (self.tile + GAP),
            self.tile,
            self.tile,
        )
    }

    /// Scroll offset that shows `page`.
    pub fn offset(&self, page: usize) -> f32 {
        page as f32 * self.page_width
    }
}

/// The app switcher: one card per app, the screen's shape at a smaller size, in a row.
/// Card 0, the most recent, is in the middle at scroll 0; older ones are to its left, and
/// scrolling right brings them in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Strip {
    card_w: f32,
    card_h: f32,
    pub spacing: f32,
    mid_x: f32,
    mid_y: f32,
}

impl Strip {
    pub fn new(width: f32, height: f32) -> Strip {
        const SCALE: f32 = 0.62;
        let (card_w, card_h) = (width * SCALE, height * SCALE);
        Strip {
            card_w,
            card_h,
            spacing: card_w + GAP,
            mid_x: width / 2.0,
            mid_y: height / 2.0 - 12.0,
        }
    }

    pub fn card(&self, i: usize, scroll: f32) -> Rect {
        let cx = self.mid_x - (i as f32 * self.spacing - scroll);
        Rect::around(cx, self.mid_y, self.card_w, self.card_h)
    }

    pub fn max_scroll(&self, cards: usize) -> f32 {
        cards.saturating_sub(1) as f32 * self.spacing
    }
}

/// The home bar along the bottom of an app.
pub fn home_bar(width: f32, height: f32) -> Rect {
    let w = (width * 0.36).clamp(72.0, 140.0);
    Rect::around(width / 2.0, height - 9.0, w, 5.0)
}

/// The dots that show which home page is shown, one per page.
pub fn page_dots(width: f32, height: f32, pages: usize) -> Vec<Rect> {
    const DOT: f32 = 7.0;
    const PITCH: f32 = 16.0;
    let first = width / 2.0 - (pages.saturating_sub(1)) as f32 * PITCH / 2.0;
    (0..pages)
        .map(|i| Rect::around(first + i as f32 * PITCH, height - DOCK, DOT, DOT))
        .collect()
}
