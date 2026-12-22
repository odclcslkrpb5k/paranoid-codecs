//! Points and transforms.

/// No coordinate is farther than this from 0: far past any image, near enough for exact pixels.
const FAR: f64 = 1e9;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

impl Point {
    #[must_use]
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }

    /// This point, brought within reach and finite.
    pub(crate) fn tamed(self) -> Self {
        let tame = |v: f64| if v.is_nan() { 0.0 } else { v.clamp(-FAR, FAR) };
        Self { x: tame(self.x), y: tame(self.y) }
    }

    pub(crate) fn plus(self, other: Self) -> Self {
        Self { x: self.x + other.x, y: self.y + other.y }
    }

    pub(crate) fn minus(self, other: Self) -> Self {
        Self { x: self.x - other.x, y: self.y - other.y }
    }

    pub(crate) fn times(self, by: f64) -> Self {
        Self { x: self.x * by, y: self.y * by }
    }

    pub(crate) fn length(self) -> f64 {
        self.x.hypot(self.y)
    }

    /// Part of the way to `other`: none at 0, all at 1.
    pub(crate) fn toward(self, other: Self, part: f64) -> Self {
        self.plus(other.minus(self).times(part))
    }

    pub(crate) fn dot(self, other: Self) -> f64 {
        self.x * other.x + self.y * other.y
    }

    pub(crate) fn cross(self, other: Self) -> f64 {
        self.x * other.y - self.y * other.x
    }
}

/// An affine transform: `x' = a·x + c·y + e`, `y' = b·x + d·y + f`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transform {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub d: f64,
    pub e: f64,
    pub f: f64,
}

impl Default for Transform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Transform {
    pub const IDENTITY: Self = Self { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: 0.0, f: 0.0 };

    #[must_use]
    pub const fn new(of: [f64; 6]) -> Self {
        Self { a: of[0], b: of[1], c: of[2], d: of[3], e: of[4], f: of[5] }
    }

    #[must_use]
    pub const fn translate(x: f64, y: f64) -> Self {
        Self { e: x, f: y, ..Self::IDENTITY }
    }

    #[must_use]
    pub const fn scale(x: f64, y: f64) -> Self {
        Self { a: x, d: y, ..Self::IDENTITY }
    }

    /// Clockwise on a page whose y goes down, by `degrees`.
    #[must_use]
    pub fn rotate(degrees: f64) -> Self {
        let (sin, cos) = degrees.to_radians().sin_cos();
        Self { a: cos, b: sin, c: -sin, d: cos, e: 0.0, f: 0.0 }
    }

    /// This transform done after `inner`: what an element's own does within its parent's.
    #[must_use]
    pub fn after(&self, inner: &Self) -> Self {
        Self {
            a: self.a * inner.a + self.c * inner.b,
            b: self.b * inner.a + self.d * inner.b,
            c: self.a * inner.c + self.c * inner.d,
            d: self.b * inner.c + self.d * inner.d,
            e: self.a * inner.e + self.c * inner.f + self.e,
            f: self.b * inner.e + self.d * inner.f + self.f,
        }
    }

    #[must_use]
    pub fn apply(&self, p: Point) -> Point {
        Point { x: self.a * p.x + self.c * p.y + self.e, y: self.b * p.x + self.d * p.y + self.f }
    }

    /// What undoes this one; `None` when it flattens everything to a line or a point, or is not
    /// finite.
    #[must_use]
    pub fn inverse(&self) -> Option<Self> {
        let det = self.a * self.d - self.b * self.c;
        let by = 1.0 / det;
        let out = Self {
            a: self.d * by,
            b: -self.b * by,
            c: -self.c * by,
            d: self.a * by,
            e: (self.c * self.f - self.d * self.e) * by,
            f: (self.b * self.e - self.a * self.f) * by,
        };
        (det != 0.0 && out.is_finite()).then_some(out)
    }

    #[must_use]
    pub fn is_finite(&self) -> bool {
        [self.a, self.b, self.c, self.d, self.e, self.f].iter().all(|v| v.is_finite())
    }

    /// The most this makes any length grow.
    #[must_use]
    pub fn stretch(&self) -> f64 {
        // The larger singular value of the 2 by 2 part.
        let (sum, difference) = (self.a + self.d, self.a - self.d);
        let (cross, uncross) = (self.b + self.c, self.b - self.c);
        f64::midpoint(sum.hypot(uncross), difference.hypot(cross))
    }
}
