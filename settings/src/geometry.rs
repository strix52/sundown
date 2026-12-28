//! Rectangles, scrolling and keyboard movement. No drawing and no Windows
//! calls, so that tests cover it. Units are 1/96 inch, like in Direct2D.

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn right(&self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }

    pub fn inset(&self, by: f32) -> Self {
        Self::new(self.x + by, self.y + by, self.w - 2. * by, self.h - 2. * by)
    }

    pub fn moved(&self, x: f32, y: f32) -> Self {
        Self::new(self.x + x, self.y + y, self.w, self.h)
    }

    /// Whether any part lies between two heights.
    pub fn crosses(&self, top: f32, bottom: f32) -> bool {
        self.y < bottom && self.bottom() > top
    }
}

/// Places boxes of these widths from left to right, in as many lines as it
/// takes. Returns their places from (0, 0), and the height of all.
pub fn wrap(sizes: &[(f32, f32)], width: f32, gap: f32) -> (Vec<Rect>, f32) {
    let (mut x, mut y, mut line) = (0., 0., 0f32);
    let mut places = Vec::with_capacity(sizes.len());
    for &(w, h) in sizes {
        let w = w.min(width);
        if x > 0. && x + w > width {
            (x, y, line) = (0., y + line + gap, 0.);
        }
        places.push(Rect::new(x, y, w, h));
        x += w + gap;
        line = line.max(h);
    }
    (places, y + line)
}

/// The number of columns and their width, when tiles of at least `least` share
/// the whole width.
pub fn columns(width: f32, least: f32, gap: f32) -> (usize, f32) {
    let count = ((width + gap) / (least + gap)).floor().max(1.);
    let each = ((width - gap * (count - 1.)) / count).floor();
    (count as usize, each)
}

/// A page behind a window that is `view` high.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Scroll {
    pub offset: f32,
    pub page: f32,
    pub view: f32,
}

/// The smallest scrollbar thumb that is still easy to catch.
const THUMB: f32 = 32.;

impl Scroll {
    pub fn most(&self) -> f32 {
        (self.page - self.view).max(0.)
    }

    /// True when the page moved.
    pub fn to(&mut self, offset: f32) -> bool {
        let old = self.offset;
        self.offset = offset.clamp(0., self.most());
        self.offset != old
    }

    /// Moves as little as possible to show this part of the page.
    pub fn reveal(&mut self, top: f32, bottom: f32) -> bool {
        if top < self.offset {
            self.to(top)
        } else if bottom > self.offset + self.view {
            self.to(bottom - self.view)
        } else {
            false
        }
    }

    /// Top and height of the thumb in a track. `None` when all of the page shows.
    pub fn thumb(&self, track: f32) -> Option<(f32, f32)> {
        if self.most() <= 0. || self.page <= 0. {
            return None;
        }
        let height = (track * self.view / self.page).max(THUMB).min(track);
        Some(((track - height) * self.offset / self.most(), height))
    }

    /// The offset that puts the thumb at `top`.
    pub fn at_thumb(&self, top: f32, track: f32) -> f32 {
        match self.thumb(track) {
            Some((_, height)) if track > height => top / (track - height) * self.most(),
            _ => 0.,
        }
    }
}

/// Places a menu below its button, or above it when there is more room there.
/// It never leaves `bounds`.
pub fn menu(anchor: Rect, size: (f32, f32), bounds: Rect) -> Rect {
    let (w, h) = (size.0.min(bounds.w), size.1.min(bounds.h));
    let gap = 4.;
    let below = bounds.bottom() - anchor.bottom() - gap;
    let above = anchor.y - gap - bounds.y;
    let y = if below >= h || below >= above {
        anchor.bottom() + gap
    } else {
        anchor.y - gap - h
    };
    Rect::new(
        // Right edges line up, because the buttons stand at the right.
        (anchor.right() - w).clamp(bounds.x, bounds.right() - w),
        y.clamp(bounds.y, bounds.bottom() - h),
        w,
        h,
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrow {
    Left,
    Right,
    Up,
    Down,
}

/// The tile next to `from` in a grid of `count` tiles.
pub fn neighbour(from: usize, count: usize, columns: usize, arrow: Arrow) -> usize {
    let to = match arrow {
        Arrow::Left => from.checked_sub(1),
        Arrow::Right => Some(from + 1),
        Arrow::Up => from.checked_sub(columns),
        // From a full row to a shorter last one: its last tile.
        Arrow::Down if from / columns < (count.max(1) - 1) / columns => {
            Some((from + columns).min(count - 1))
        }
        Arrow::Down => None,
    };
    to.filter(|to| *to < count).unwrap_or(from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boxes_wrap() {
        let (places, height) = wrap(&[(60., 20.), (30., 30.), (50., 20.)], 100., 8.);
        assert_eq!(
            places,
            [
                Rect::new(0., 0., 60., 20.),
                Rect::new(68., 0., 30., 30.),
                Rect::new(0., 38., 50., 20.),
            ]
        );
        assert_eq!(height, 58.);
        // Wider than the line: cut, and not on a second line.
        assert_eq!(wrap(&[(300., 20.)], 100., 8.).0[0].w, 100.);
        assert_eq!(wrap(&[], 100., 8.), (Vec::new(), 0.));
    }

    #[test]
    fn tiles_fill_the_width() {
        assert_eq!(columns(684., 140., 4.), (4, 168.));
        assert_eq!(columns(100., 140., 4.), (1, 100.));
        for width in 140..1300 {
            let (count, each) = columns(width as f32, 140., 4.);
            assert!(each >= 140.);
            assert!(each * count as f32 + 4. * (count - 1) as f32 <= width as f32);
        }
    }

    #[test]
    fn scrolling_stays_on_the_page() {
        let mut scroll = Scroll {
            offset: 0.,
            page: 1000.,
            view: 400.,
        };
        assert!(!scroll.to(-50.));
        assert!(scroll.to(5000.));
        assert_eq!(scroll.offset, 600.);
        // A page that became shorter than the window.
        scroll.page = 300.;
        assert!(scroll.to(scroll.offset));
        assert_eq!(scroll.offset, 0.);
        assert_eq!(scroll.thumb(400.), None);
    }

    #[test]
    fn focus_scrolls_as_little_as_possible() {
        let mut scroll = Scroll {
            offset: 100.,
            page: 1000.,
            view: 400.,
        };
        assert!(!scroll.reveal(150., 450.));
        assert!(scroll.reveal(480., 520.));
        assert_eq!(scroll.offset, 120.);
        assert!(scroll.reveal(20., 60.));
        assert_eq!(scroll.offset, 20.);
    }

    #[test]
    fn the_thumb_and_the_page_move_together() {
        let mut scroll = Scroll {
            offset: 0.,
            page: 2000.,
            view: 500.,
        };
        for offset in [0., 300., 1500.] {
            scroll.to(offset);
            let (top, height) = scroll.thumb(480.).unwrap();
            assert_eq!(height, 120.);
            assert!((scroll.at_thumb(top, 480.) - offset).abs() < 0.01);
        }
        assert_eq!(scroll.thumb(480.), Some((360., 120.)));
        // A very long page keeps a thumb that can be caught.
        scroll.page = 1e6;
        assert_eq!(scroll.thumb(480.).unwrap().1, THUMB);
    }

    #[test]
    fn a_menu_opens_where_there_is_room() {
        let bounds = Rect::new(0., 0., 400., 300.);
        let button = Rect::new(300., 40., 80., 32.);
        let below = menu(button, (200., 100.), bounds);
        assert_eq!(below, Rect::new(180., 76., 200., 100.));
        let above = menu(button.moved(0., 200.), (200., 100.), bounds);
        assert_eq!(above, Rect::new(180., 136., 200., 100.));
        // Too large and too far left: still inside.
        let left = menu(Rect::new(4., 40., 30., 32.), (200., 900.), bounds);
        assert_eq!(left, Rect::new(0., 0., 200., 300.));
    }

    #[test]
    fn arrows_move_in_the_grid() {
        use Arrow::*;
        // Four, four and two tiles.
        let go = |from, arrow| neighbour(from, 10, 4, arrow);
        assert_eq!(go(0, Left), 0);
        assert_eq!(go(3, Right), 4);
        assert_eq!(go(9, Right), 9);
        assert_eq!(go(1, Up), 1);
        assert_eq!(go(5, Up), 1);
        assert_eq!(go(1, Down), 5);
        assert_eq!(go(7, Down), 9);
        assert_eq!(go(8, Down), 8);
        assert_eq!(neighbour(0, 0, 4, Down), 0);
    }
}
