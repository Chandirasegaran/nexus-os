//! Where each thing lies in a view. Drawing, clicking, rubber band, keyboard
//! and drag and drop all ask here, so they always agree.

use iced::{Point, Rectangle, Size};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Mode {
    #[default]
    Large,
    Medium,
    Small,
    List,
    Details,
    Tiles,
}

impl Mode {
    pub const ALL: [Mode; 6] = [
        Mode::Large,
        Mode::Medium,
        Mode::Small,
        Mode::List,
        Mode::Details,
        Mode::Tiles,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Mode::Large => "Large icons",
            Mode::Medium => "Medium icons",
            Mode::Small => "Small icons",
            Mode::List => "List",
            Mode::Details => "Details",
            Mode::Tiles => "Tiles",
        }
    }

    /// Icon size and the room one thing takes. Width 0: the whole row.
    pub fn cell(self, zoom: f32) -> (f32, Size) {
        match self {
            Mode::Large => (
                96.0 * zoom,
                Size::new(96.0 * zoom + 32.0, 96.0 * zoom + 52.0),
            ),
            Mode::Medium => (
                56.0 * zoom,
                Size::new(56.0 * zoom + 48.0, 56.0 * zoom + 50.0),
            ),
            Mode::Small => (20.0, Size::new(230.0, 30.0)),
            Mode::List => (18.0, Size::new(0.0, 26.0)),
            Mode::Details => (20.0, Size::new(0.0, 30.0)),
            Mode::Tiles => (44.0, Size::new(250.0, 66.0)),
        }
    }
}

pub const PAD: f32 = 10.0;
pub const HEADER: f32 = 34.0;

#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    pub label: String,
    pub first: usize,
    pub count: usize,
}

#[derive(Debug, Clone)]
pub struct Geometry {
    pub cell: Size,
    pub columns: usize,
    pub count: usize,
    /// Each group with where its heading starts. One unnamed group: no heading.
    pub groups: Vec<(f32, Group)>,
    pub height: f32,
}

impl Geometry {
    pub fn new(mode: Mode, zoom: f32, width: f32, count: usize, groups: &[Group]) -> Self {
        let (_, mut cell) = mode.cell(zoom);
        let room = (width - 2.0 * PAD).max(1.0);
        let columns = if cell.width == 0.0 {
            cell.width = room;
            1
        } else {
            ((room / cell.width) as usize).max(1)
        };
        let plain;
        let groups = if groups.is_empty() {
            plain = [Group {
                label: String::new(),
                first: 0,
                count,
            }];
            &plain[..]
        } else {
            groups
        };
        let top = if mode == Mode::Details { 0.0 } else { PAD };
        let mut y = top;
        let groups = groups
            .iter()
            .map(|g| {
                let at = y;
                if !g.label.is_empty() {
                    y += HEADER;
                }
                y += g.count.div_ceil(columns) as f32 * cell.height;
                (at, g.clone())
            })
            .collect();
        Geometry {
            cell,
            columns,
            count,
            groups,
            height: y + PAD,
        }
    }

    fn group_of(&self, i: usize) -> &(f32, Group) {
        let at = self.groups.partition_point(|g| g.1.first <= i);
        &self.groups[at.saturating_sub(1)]
    }

    /// The cell of thing `i`, from the top of the whole list.
    pub fn rect(&self, i: usize) -> Rectangle {
        let (top, g) = self.group_of(i);
        let n = i - g.first;
        let head = if g.label.is_empty() { 0.0 } else { HEADER };
        Rectangle::new(
            Point::new(
                PAD + (n % self.columns) as f32 * self.cell.width,
                top + head + (n / self.columns) as f32 * self.cell.height,
            ),
            self.cell,
        )
    }

    /// The thing at a point of the list. The gaps at a cell's edges are free,
    /// so that a rubber band can start there.
    pub fn hit(&self, p: Point) -> Option<usize> {
        let at = self.groups.partition_point(|g| g.0 <= p.y);
        let (top, g) = self.groups.get(at.checked_sub(1)?)?;
        let head = if g.label.is_empty() { 0.0 } else { HEADER };
        let y = p.y - top - head;
        let x = p.x - PAD;
        if y < 0.0 || x < 0.0 {
            return None;
        }
        let column = (x / self.cell.width) as usize;
        let n = (y / self.cell.height) as usize * self.columns + column;
        if column >= self.columns || n >= g.count {
            return None;
        }
        let i = g.first + n;
        let r = self.rect(i);
        let gap = if self.columns > 1 { 4.0 } else { 0.0 };
        (p.x >= r.x + gap && p.x <= r.x + r.width - gap).then_some(i)
    }

    /// The things whose cells lie between `from` and `to` (list coordinates).
    pub fn within(&self, from: f32, to: f32) -> std::ops::Range<usize> {
        let mut first = None;
        let mut end = 0;
        for (n, (top, g)) in self.groups.iter().enumerate() {
            let next = self.groups.get(n + 1).map_or(self.height, |g| g.0);
            if next < from || *top > to || g.count == 0 {
                continue;
            }
            let head = if g.label.is_empty() { 0.0 } else { HEADER };
            let row = |y: f32| ((y - top - head) / self.cell.height).max(0.0) as usize;
            let a = (row(from) * self.columns).min(g.count);
            let b = ((row(to) + 1) * self.columns).min(g.count);
            first.get_or_insert(g.first + a);
            end = g.first + b;
        }
        let first = first.unwrap_or(0);
        first..end.max(first)
    }

    /// Every thing a rubber band touches.
    pub fn touched(&self, band: Rectangle) -> Vec<usize> {
        self.within(band.y, band.y + band.height)
            .filter(|&i| {
                let mut r = self.rect(i);
                // What is drawn, not the whole cell.
                let gap = if self.columns > 1 { 6.0 } else { 0.0 };
                r.x += gap;
                r.width -= 2.0 * gap;
                r.intersects(&band)
            })
            .collect()
    }

    /// Where an arrow key goes from `i`: `dx` along the row, `dy` rows.
    pub fn step(&self, i: usize, dx: isize, dy: isize) -> usize {
        if self.count == 0 {
            return 0;
        }
        let last = self.count - 1;
        if dy == 0 {
            return (i as isize + dx).clamp(0, last as isize) as usize;
        }
        let from = self.rect(i);
        let y = from.y + dy as f32 * self.cell.height;
        // The same column one or more rows away; headings are skipped over.
        let want = Point::new(from.center_x(), y + self.cell.height / 2.0);
        if let Some(j) = self.hit(want) {
            return j;
        }
        let near = self.within(want.y - HEADER, want.y + HEADER);
        near.filter(|&j| {
            let y = self.rect(j).y;
            if dy > 0 { y > from.y } else { y < from.y }
        })
        .min_by(|&a, &b| {
            let d = |j: usize| {
                let r = self.rect(j);
                (r.center_y() - want.y).abs() * 1000.0 + (r.x - from.x).abs()
            };
            d(a).total_cmp(&d(b))
        })
        .unwrap_or(if dy > 0 { last } else { 0 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_hits_and_bands() {
        let groups = [
            Group {
                label: "A".into(),
                first: 0,
                count: 5,
            },
            Group {
                label: "B".into(),
                first: 5,
                count: 3,
            },
        ];
        let g = Geometry::new(Mode::Small, 1.0, 500.0, 8, &groups);
        assert_eq!(g.columns, 2);
        for i in 0..8 {
            assert_eq!(g.hit(g.rect(i).center()), Some(i));
        }
        assert_eq!(g.step(0, 1, 0), 1);
        assert_eq!(g.step(1, 0, 1), 3);
        // Over the heading into the next group.
        assert_eq!(g.step(4, 0, 1), 5);
        assert_eq!(g.step(6, 0, -1), 4);
        let all = Rectangle::new(Point::ORIGIN, Size::new(500.0, g.height));
        assert_eq!(g.touched(all).len(), 8);
        assert_eq!(g.hit(Point::new(2.0, 2.0)), None);
        let big = Geometry::new(Mode::Details, 1.0, 800.0, 100_000, &[]);
        let seen = big.within(900_000.0, 900_600.0);
        assert!(seen.len() < 25 && seen.start > 29_000);
        assert_eq!(big.step(99_999, 0, 1), 99_999);
    }
}
