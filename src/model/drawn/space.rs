//! Places, directions and turns in three dimensions.

pub type V3 = [f32; 3];

pub fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

pub fn times(a: V3, by: f32) -> V3 {
    a.map(|v| v * by)
}

pub fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

pub fn long(a: V3) -> f32 {
    dot(a, a).sqrt()
}

/// The direction of `a`, or up when it has none.
pub fn unit(a: V3) -> V3 {
    let l = long(a);
    if l > 0.0 && l.is_finite() { times(a, 1.0 / l) } else { [0.0, 1.0, 0.0] }
}

/// The direction of a triangle's face, as long as twice its area.
pub fn face([a, b, c]: [V3; 3]) -> V3 {
    cross(sub(b, a), sub(c, a))
}

/// Four columns of four numbers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mat(pub [f32; 16]);

impl Mat {
    pub const ONE: Mat = Mat([1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0]);

    /// `other` first, and then this.
    pub fn after(&self, other: &Mat) -> Mat {
        let (a, b) = (&self.0, &other.0);
        Mat(std::array::from_fn(|i| (0..4).map(|k| a[k * 4 + i % 4] * b[i / 4 * 4 + k]).sum()))
    }

    pub fn place(&self, [x, y, z]: V3) -> V3 {
        let m = &self.0;
        std::array::from_fn(|i| m[i] * x + m[4 + i] * y + m[8 + i] * z + m[12 + i])
    }

    /// Where a direction goes, without what is moved.
    pub fn turn(&self, [x, y, z]: V3) -> V3 {
        let m = &self.0;
        std::array::from_fn(|i| m[i] * x + m[4 + i] * y + m[8 + i] * z)
    }

    /// Below zero when it makes a mirror image.
    pub fn volume(&self) -> f32 {
        let m = &self.0;
        dot([m[0], m[1], m[2]], cross([m[4], m[5], m[6]], [m[8], m[9], m[10]]))
    }

    /// What turns the directions of faces, which don't stretch as places do.
    pub fn normals(&self) -> Mat {
        let m = &self.0;
        let (x, y, z) = ([m[0], m[1], m[2]], [m[4], m[5], m[6]], [m[8], m[9], m[10]]);
        let by = if self.volume() < 0.0 { -1.0 } else { 1.0 };
        let [a, b, c] = [cross(y, z), cross(z, x), cross(x, y)].map(|v| times(v, by));
        Mat([a[0], a[1], a[2], 0.0, b[0], b[1], b[2], 0.0, c[0], c[1], c[2], 0.0, 0.0, 0.0, 0.0, 1.0])
    }

    pub fn scale(by: f32) -> Mat {
        Mat([by, 0.0, 0.0, 0.0, 0.0, by, 0.0, 0.0, 0.0, 0.0, by, 0.0, 0.0, 0.0, 0.0, 1.0])
    }

    /// Around the first axis.
    pub fn tilt(angle: f32) -> Mat {
        let (s, c) = angle.sin_cos();
        Mat([1.0, 0.0, 0.0, 0.0, 0.0, c, s, 0.0, 0.0, -s, c, 0.0, 0.0, 0.0, 0.0, 1.0])
    }

    /// Stands a model on the bottom of its third axis.
    pub fn upright() -> Mat {
        Mat([1.0, 0.0, 0.0, 0.0, 0.0, 0.0, -1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0])
    }

    /// From the back of `eye` to `to`, with `up` above.
    pub fn look(eye: V3, to: V3, up: V3) -> Mat {
        let back = unit(sub(eye, to));
        let right = unit(cross(up, back));
        let up = cross(back, right);
        Mat([
            right[0],
            up[0],
            back[0],
            0.0,
            right[1],
            up[1],
            back[1],
            0.0,
            right[2],
            up[2],
            back[2],
            0.0,
            -dot(right, eye),
            -dot(up, eye),
            -dot(back, eye),
            1.0,
        ])
    }

    /// What is far looks small. `tall` is the angle from the bottom to the top.
    pub fn perspective(tall: f32, aspect: f32, near: f32, far: f32) -> Mat {
        let f = 1.0 / (tall / 2.0).tan();
        let depth = far / (near - far);
        Mat([f / aspect, 0.0, 0.0, 0.0, 0.0, f, 0.0, 0.0, 0.0, 0.0, depth, -1.0, 0.0, 0.0, depth * near, 0.0])
    }
}

/// Where a part is, how it is turned (as a quaternion) and how large it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub at: V3,
    pub turn: [f32; 4],
    pub size: V3,
}

impl Pose {
    pub const REST: Pose = Pose { at: [0.0; 3], turn: [0.0, 0.0, 0.0, 1.0], size: [1.0; 3] };

    pub fn mat(&self) -> Mat {
        let l = self.turn.iter().map(|v| v * v).sum::<f32>().sqrt();
        let [x, y, z, w] = if l > 0.0 { self.turn.map(|v| v / l) } else { Pose::REST.turn };
        let ([a, b, c], [p, q, r]) = (self.size, self.at);
        Mat([
            (1.0 - 2.0 * (y * y + z * z)) * a,
            2.0 * (x * y + z * w) * a,
            2.0 * (x * z - y * w) * a,
            0.0,
            2.0 * (x * y - z * w) * b,
            (1.0 - 2.0 * (x * x + z * z)) * b,
            2.0 * (y * z + x * w) * b,
            0.0,
            2.0 * (x * z + y * w) * c,
            2.0 * (y * z - x * w) * c,
            (1.0 - 2.0 * (x * x + y * y)) * c,
            0.0,
            p,
            q,
            r,
            1.0,
        ])
    }
}

/// Between two turns, along the shorter way.
pub fn between(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    let same: f32 = a.iter().zip(&b).map(|(a, b)| a * b).sum();
    let (b, same) = if same < 0.0 { (b.map(|v| -v), -same) } else { (b, same) };
    let (p, q) = if same > 0.9995 {
        (1.0 - t, t)
    } else {
        let angle = same.acos();
        (((1.0 - t) * angle).sin() / angle.sin(), (t * angle).sin() / angle.sin())
    };
    std::array::from_fn(|i| a[i] * p + b[i] * q)
}

/// The smallest box around places.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Room {
    pub low: V3,
    pub high: V3,
}

impl Room {
    pub const EMPTY: Room = Room { low: [f32::INFINITY; 3], high: [f32::NEG_INFINITY; 3] };

    pub fn add(&mut self, p: V3) {
        for i in 0..3 {
            self.low[i] = self.low[i].min(p[i]);
            self.high[i] = self.high[i].max(p[i]);
        }
    }

    pub fn is_empty(&self) -> bool {
        !(self.low[0] <= self.high[0] && self.low[1] <= self.high[1] && self.low[2] <= self.high[2])
    }

    pub fn corners(&self) -> [V3; 8] {
        std::array::from_fn(|i| std::array::from_fn(|k| if i >> k & 1 == 0 { self.low[k] } else { self.high[k] }))
    }

    /// The box around this one after it has been moved.
    pub fn moved(&self, by: &Mat) -> Room {
        let mut out = Room::EMPTY;
        if !self.is_empty() {
            self.corners().iter().for_each(|c| out.add(by.place(*c)));
        }
        out
    }

    pub fn join(&mut self, other: &Room) {
        if !other.is_empty() {
            self.add(other.low);
            self.add(other.high);
        }
    }

    pub fn size(&self) -> V3 {
        if self.is_empty() { [0.0; 3] } else { sub(self.high, self.low) }
    }

    pub fn middle(&self) -> V3 {
        if self.is_empty() { [0.0; 3] } else { times(add(self.low, self.high), 0.5) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: V3, b: V3) {
        assert!(long(sub(a, b)) < 1e-5, "{a:?} {b:?}");
    }

    #[test]
    fn parts_go_where_they_should() {
        let quarter = std::f32::consts::FRAC_1_SQRT_2;
        let pose = Pose { at: [1.0, 2.0, 3.0], turn: [0.0, 0.0, quarter, quarter], size: [2.0, 1.0, 1.0] };
        near(pose.mat().place([1.0, 0.0, 0.0]), [1.0, 4.0, 3.0]);
        near(Mat::scale(2.0).after(&pose.mat()).place([1.0, 0.0, 0.0]), [2.0, 8.0, 6.0]);
        near(Mat::upright().place([0.0, 0.0, 1.0]), [0.0, 1.0, 0.0]);
        near(Mat::tilt(-std::f32::consts::FRAC_PI_2).place([1.0, 2.0, 3.0]), Mat::upright().place([1.0, 2.0, 3.0]));
        near(Mat::look([0.0, 0.0, 5.0], [0.0; 3], [0.0, 1.0, 0.0]).place([1.0, 1.0, 0.0]), [1.0, 1.0, -5.0]);
        let mirror = Pose { size: [-1.0, 1.0, 1.0], ..Pose::REST }.mat();
        assert!(mirror.volume() < 0.0);
        near(mirror.normals().turn([1.0, 0.0, 0.0]), [-1.0, 0.0, 0.0]);
        let half = between(Pose::REST.turn, [0.0, 0.0, 1.0, 0.0], 0.5);
        near(Pose { turn: half, ..Pose::REST }.mat().place([1.0, 0.0, 0.0]), [0.0, 1.0, 0.0]);
    }
}
