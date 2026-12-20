//! Screen geometry in physical pixels, virtual-desktop coordinates
//! (may be negative when a monitor sits left of / above the primary one).

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

/// Axis-aligned rectangle. `width`/`height` are always > 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
}

impl Rect {
    /// Rectangle spanned by two corner pixels, both included, in any order.
    pub fn from_corners(a: Point, b: Point) -> Rect {
        let (left, right) = (a.x.min(b.x), a.x.max(b.x));
        let (top, bottom) = (a.y.min(b.y), a.y.max(b.y));
        Rect {
            left,
            top,
            width: right - left + 1,
            height: bottom - top + 1,
        }
    }

    fn right(&self) -> i32 {
        self.left + self.width
    }

    fn bottom(&self) -> i32 {
        self.top + self.height
    }

    /// Overlap of two rectangles, or `None` if they don't overlap.
    pub fn intersect(&self, other: &Rect) -> Option<Rect> {
        let left = self.left.max(other.left);
        let top = self.top.max(other.top);
        let right = self.right().min(other.right());
        let bottom = self.bottom().min(other.bottom());
        (right > left && bottom > top).then(|| Rect {
            left,
            top,
            width: right - left,
            height: bottom - top,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(x: i32, y: i32) -> Point {
        Point { x, y }
    }

    #[test]
    fn corners_any_order_inclusive() {
        let expected = Rect {
            left: 10,
            top: 20,
            width: 91,
            height: 31,
        };
        assert_eq!(Rect::from_corners(p(10, 20), p(100, 50)), expected);
        assert_eq!(Rect::from_corners(p(100, 50), p(10, 20)), expected);
        assert_eq!(Rect::from_corners(p(10, 50), p(100, 20)), expected);
    }

    #[test]
    fn same_corner_is_one_pixel() {
        let r = Rect::from_corners(p(-5, -5), p(-5, -5));
        assert_eq!((r.width, r.height), (1, 1));
    }

    #[test]
    fn negative_coordinates() {
        let r = Rect::from_corners(p(-1920, 100), p(-1, 300));
        assert_eq!(
            r,
            Rect {
                left: -1920,
                top: 100,
                width: 1920,
                height: 201
            }
        );
    }

    #[test]
    fn intersect_clips_and_rejects() {
        let screen = Rect {
            left: 0,
            top: 0,
            width: 1920,
            height: 1080,
        };
        let r = Rect {
            left: 1900,
            top: -10,
            width: 100,
            height: 50,
        };
        assert_eq!(
            r.intersect(&screen),
            Some(Rect {
                left: 1900,
                top: 0,
                width: 20,
                height: 40
            })
        );
        let outside = Rect {
            left: 2000,
            top: 0,
            width: 10,
            height: 10,
        };
        assert_eq!(outside.intersect(&screen), None);
    }
}
