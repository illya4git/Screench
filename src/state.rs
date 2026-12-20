//! Corner state machine. Corners persist after a capture so the same region
//! can be shot again with a single keypress.

use crate::geom::{Point, Rect};

#[derive(Debug, Default)]
pub struct Corners {
    a: Option<Point>,
    b: Option<Point>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum RegionError {
    MissingA,
    MissingB,
    MissingBoth,
}

impl std::fmt::Display for RegionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            RegionError::MissingA => "corner A not set",
            RegionError::MissingB => "corner B not set",
            RegionError::MissingBoth => "corners A and B not set",
        })
    }
}

impl std::error::Error for RegionError {}

impl Corners {
    pub fn set_a(&mut self, p: Point) {
        self.a = Some(p);
    }

    pub fn set_b(&mut self, p: Point) {
        self.b = Some(p);
    }

    pub fn region(&self) -> Result<Rect, RegionError> {
        match (self.a, self.b) {
            (Some(a), Some(b)) => Ok(Rect::from_corners(a, b)),
            (None, Some(_)) => Err(RegionError::MissingA),
            (Some(_), None) => Err(RegionError::MissingB),
            (None, None) => Err(RegionError::MissingBoth),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn needs_both_corners() {
        let mut c = Corners::default();
        assert_eq!(c.region(), Err(RegionError::MissingBoth));
        c.set_a(Point { x: 0, y: 0 });
        assert_eq!(c.region(), Err(RegionError::MissingB));
        c.set_b(Point { x: 9, y: 9 });
        assert_eq!(c.region().unwrap().width, 10);
    }

    #[test]
    fn corners_persist_and_can_be_replaced() {
        let mut c = Corners::default();
        c.set_a(Point { x: 0, y: 0 });
        c.set_b(Point { x: 9, y: 9 });
        assert!(c.region().is_ok());
        assert!(c.region().is_ok());
        c.set_b(Point { x: 19, y: 4 });
        let r = c.region().unwrap();
        assert_eq!((r.width, r.height), (20, 5));
    }
}
