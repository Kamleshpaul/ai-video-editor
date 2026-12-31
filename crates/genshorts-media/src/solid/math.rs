//! The little geometry 3D needs. x goes right, y up and z towards the viewer.
pub type V3 = [f32; 3];

pub fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
pub fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub fn times(a: V3, k: f32) -> V3 {
    a.map(|v| v * k)
}
pub fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
pub fn unit(a: V3) -> V3 {
    times(a, 1.0 / dot(a, a).sqrt().max(1e-9))
}

/// Turns, stretches and moves: the three columns of a matrix, and where the middle goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub x: V3,
    pub y: V3,
    pub z: V3,
    pub at: V3,
}

impl Pose {
    pub const STILL: Self = Self { x: [1.0, 0.0, 0.0], y: [0.0, 1.0, 0.0], z: [0.0, 0.0, 1.0], at: [0.0; 3] };

    pub fn at(at: V3) -> Self {
        Self { at, ..Self::STILL }
    }

    pub fn scaled(k: V3) -> Self {
        Self { x: [k[0], 0.0, 0.0], y: [0.0, k[1], 0.0], z: [0.0, 0.0, k[2]], at: [0.0; 3] }
    }

    /// Degrees: nodding, turning, and rolling like a wheel, the last of these first.
    pub fn turned(turn: V3) -> Self {
        let [(sx, cx), (sy, cy), (sz, cz)] = turn.map(|d| d.to_radians().sin_cos());
        let roll = Self { x: [cz, sz, 0.0], y: [-sz, cz, 0.0], ..Self::STILL };
        let nod = Self { y: [0.0, cx, sx], z: [0.0, -sx, cx], ..Self::STILL };
        let spin = Self { x: [cy, 0.0, -sy], z: [sy, 0.0, cy], ..Self::STILL };
        spin.of(&nod).of(&roll)
    }

    /// `inner` first, then this.
    pub fn of(&self, inner: &Self) -> Self {
        Self { x: self.way(inner.x), y: self.way(inner.y), z: self.way(inner.z), at: self.point(inner.at) }
    }

    pub fn way(&self, v: V3) -> V3 {
        std::array::from_fn(|i| self.x[i] * v[0] + self.y[i] * v[1] + self.z[i] * v[2])
    }

    pub fn point(&self, v: V3) -> V3 {
        add(self.way(v), self.at)
    }

    /// The matrix that keeps normals upright on their surface, however it is stretched.
    pub fn for_normals(&self) -> Self {
        // Mirrored, they would point inwards.
        let k = if dot(self.x, cross(self.y, self.z)) < 0.0 { -1.0 } else { 1.0 };
        Self { x: times(cross(self.y, self.z), k), y: times(cross(self.z, self.x), k), z: times(cross(self.x, self.y), k), at: [0.0; 3] }
    }

    /// Flat, or gone altogether.
    pub fn is_nothing(&self) -> bool {
        dot(self.x, cross(self.y, self.z)).abs() < 1e-9
    }
}
