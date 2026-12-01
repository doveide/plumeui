//! Layout on [`Ui`]: the cursor, allocation, rows and columns, child uis and indentation.

use super::{Id, Ui};
use crate::geom::{vec2, Rect, Vec2};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Dir {
    Vertical,
    Horizontal,
    RightToLeft,
}

impl<'a> Ui<'a> {
    // --- Layout -----------------------------------------------------------

    /// The full region of this ui.
    pub fn max_rect(&self) -> Rect {
        self.max_rect
    }

    /// Space left for the next widget.
    pub fn available_rect(&self) -> Rect {
        match self.dir {
            Dir::RightToLeft => Rect::from_min_max(vec2(self.max_rect.min.x, self.cursor.y), vec2(self.cursor.x, self.max_rect.max.y)),
            _ => Rect::from_min_max(self.cursor, self.max_rect.max),
        }
    }

    /// Width of [`Ui::available_rect`] (never negative).
    pub fn available_width(&self) -> f32 {
        self.available_rect().width().max(0.0)
    }

    /// Bounding rect of everything allocated so far.
    pub fn min_rect(&self) -> Rect {
        self.used.unwrap_or(Rect::from_min_size(self.max_rect.min, Vec2::ZERO))
    }

    fn mark_used(&mut self, r: Rect) {
        self.used = Some(match self.used {
            Some(u) => u.union(&r),
            None => r,
        });
    }

    /// True in vertical layouts (where full-width widgets stretch).
    pub(super) fn is_vertical(&self) -> bool {
        self.dir == Dir::Vertical
    }

    /// Allocates a widget of `size` at the layout cursor and returns its rect.
    /// In horizontal layouts rows are at least `interact_height` tall and the
    /// widget is centered vertically in its row.
    pub fn allocate(&mut self, size: Vec2) -> Rect {
        let spacing = self.ctx.style.spacing;
        let row_min = self.ctx.style.interact_height;
        match self.dir {
            Dir::Vertical => {
                let r = Rect::from_min_size(self.cursor, size);
                self.cursor.y += size.y + spacing.y;
                self.mark_used(r);
                r
            }
            Dir::Horizontal => {
                if self.wrap && self.cursor.x > self.max_rect.min.x && self.cursor.x + size.x > self.max_rect.max.x {
                    self.cursor.x = self.max_rect.min.x;
                    self.cursor.y += self.row_height + spacing.y;
                    self.row_height = 0.0;
                }
                let slot = Rect::from_min_size(self.cursor, vec2(size.x, size.y.max(row_min)));
                self.row_height = self.row_height.max(slot.height());
                self.cursor.x += size.x + spacing.x;
                self.mark_used(slot);
                Rect::from_center_size(slot.center(), size)
            }
            Dir::RightToLeft => {
                let slot = Rect::from_min_size(vec2(self.cursor.x - size.x, self.cursor.y), vec2(size.x, size.y.max(row_min)));
                self.row_height = self.row_height.max(slot.height());
                self.cursor.x -= size.x + spacing.x;
                self.mark_used(slot);
                Rect::from_center_size(slot.center(), size)
            }
        }
    }

    /// Marks `rect` as used and moves the cursor past it.
    pub fn allocate_rect(&mut self, rect: Rect) {
        let spacing = self.ctx.style.spacing;
        self.mark_used(rect);
        match self.dir {
            Dir::Vertical => self.cursor.y = self.cursor.y.max(rect.max.y + spacing.y),
            Dir::Horizontal => {
                self.cursor.x = self.cursor.x.max(rect.max.x + spacing.x);
                self.row_height = self.row_height.max(rect.height());
            }
            Dir::RightToLeft => {
                self.cursor.x = self.cursor.x.min(rect.min.x - spacing.x);
                self.row_height = self.row_height.max(rect.height());
            }
        }
    }

    /// Empty space along the layout direction.
    pub fn add_space(&mut self, amount: f32) {
        match self.dir {
            Dir::Vertical => self.cursor.y += amount,
            Dir::Horizontal => self.cursor.x += amount,
            Dir::RightToLeft => self.cursor.x -= amount,
        }
    }

    fn layout_child<R>(&mut self, dir: Dir, wrap: bool, f: impl FnOnce(&mut Ui) -> R) -> R {
        let rect = self.available_rect();
        let id = self.next_auto_id();
        let (r, used) = {
            let mut child = self.sub(id, rect, dir);
            child.wrap = wrap;
            let r = f(&mut child);
            (r, child.used)
        };
        if let Some(used) = used {
            self.allocate_rect(used);
        }
        r
    }

    /// Lays out widgets left to right.
    pub fn horizontal<R>(&mut self, f: impl FnOnce(&mut Ui) -> R) -> R {
        self.layout_child(Dir::Horizontal, false, f)
    }
    /// Left to right, wrapping to a new row when out of width (chips, tags).
    pub fn horizontal_wrapped<R>(&mut self, f: impl FnOnce(&mut Ui) -> R) -> R {
        self.layout_child(Dir::Horizontal, true, f)
    }
    /// Right to left from the right edge (first widget is the rightmost).
    pub fn right_to_left<R>(&mut self, f: impl FnOnce(&mut Ui) -> R) -> R {
        self.layout_child(Dir::RightToLeft, false, f)
    }
    /// Top to bottom (e.g. a column inside a horizontal layout).
    pub fn vertical<R>(&mut self, f: impl FnOnce(&mut Ui) -> R) -> R {
        self.layout_child(Dir::Vertical, false, f)
    }

    /// Ui over a fixed rect (vertical layout). Doesn't move this ui's cursor.
    pub fn child<R>(&mut self, rect: Rect, f: impl FnOnce(&mut Ui) -> R) -> R {
        let id = self.next_auto_id();
        let mut child = self.sub(id, rect, Dir::Vertical);
        f(&mut child)
    }

    /// Like [`Ui::child`] but clipped to `rect` (painting and input).
    pub fn child_clipped<R>(&mut self, rect: Rect, f: impl FnOnce(&mut Ui) -> R) -> R {
        let id = self.next_auto_id();
        self.clipped_child(id, rect, rect, f)
    }

    /// Child ui laid out in `rect`, clipped to `clip ∩ current clip`.
    pub(super) fn clipped_child<R>(&mut self, id: Id, rect: Rect, clip: Rect, f: impl FnOnce(&mut Ui) -> R) -> R {
        let clip = clip.intersect(&self.clip);
        self.painter().push_clip(clip);
        let r = {
            let mut child = self.sub(id, rect, Dir::Vertical);
            child.clip = clip;
            f(&mut child)
        };
        self.painter().pop_clip();
        r
    }

    /// Indented vertical block.
    pub fn indent<R>(&mut self, f: impl FnOnce(&mut Ui) -> R) -> R {
        let indent = self.ctx.style.indent;
        let mut rect = self.available_rect();
        rect.min.x += indent;
        let id = self.next_auto_id();
        let (r, used) = {
            let mut child = self.sub(id, rect, Dir::Vertical);
            let r = f(&mut child);
            (r, child.used)
        };
        if let Some(used) = used {
            self.allocate_rect(used);
        }
        r
    }
}
