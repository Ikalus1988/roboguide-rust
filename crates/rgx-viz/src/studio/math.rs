//! 零依赖小数学库：3 维向量 + 4×4 齐次矩阵（行主序、列向量约定 `p' = M·p`）。
//!
//! 为什么要自己写这几十行：软光栅与轨道相机原本用的是 `glam`，而 `rgx-viz` **自己没有
//! glam 依赖**（Bevy 的 glam 在 `--features workbench` 后面），为两个纯数学模块再引一条
//! 依赖边不值当（Lead 的硬约束：不许引入新依赖）。这里只有初等公式，没有 SVD/四元数。
//!
//! 口径：单位 mm、右手系、**Z 向上**（与 `rgx-kin` 的 def/FK 世界系一致）。

use std::ops::{Add, Div, Mul, Sub};

/// 3 维向量（f32；渲染精度足够，机器人尺度是毫米级）。
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct V3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl V3 {
    pub const ZERO: V3 = V3 {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    };

    pub fn new(x: f32, y: f32, z: f32) -> V3 {
        V3 { x, y, z }
    }

    /// 从 `[f32; 3]` 建（顶点表就是这种形态）。
    pub fn from_array(a: [f32; 3]) -> V3 {
        V3 {
            x: a[0],
            y: a[1],
            z: a[2],
        }
    }

    pub fn cross(self, o: V3) -> V3 {
        V3 {
            x: self.y * o.z - self.z * o.y,
            y: self.z * o.x - self.x * o.z,
            z: self.x * o.y - self.y * o.x,
        }
    }

    pub fn dot(self, o: V3) -> f32 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }

    pub fn length(self) -> f32 {
        self.dot(self).sqrt()
    }

    /// 归一化；零向量给 +Z（避免 NaN 污染整帧）。
    pub fn normalize(self) -> V3 {
        let n = self.length();
        if n <= 1e-12 || !n.is_finite() {
            return V3::new(0.0, 0.0, 1.0);
        }
        self / n
    }
}

impl Add for V3 {
    type Output = V3;

    fn add(self, o: V3) -> V3 {
        V3::new(self.x + o.x, self.y + o.y, self.z + o.z)
    }
}

impl Sub for V3 {
    type Output = V3;

    fn sub(self, o: V3) -> V3 {
        V3::new(self.x - o.x, self.y - o.y, self.z - o.z)
    }
}

impl Mul<f32> for V3 {
    type Output = V3;

    fn mul(self, k: f32) -> V3 {
        V3::new(self.x * k, self.y * k, self.z * k)
    }
}

impl Mul<V3> for f32 {
    type Output = V3;

    fn mul(self, v: V3) -> V3 {
        v * self
    }
}

impl Div<f32> for V3 {
    type Output = V3;

    fn div(self, k: f32) -> V3 {
        V3::new(self.x / k, self.y / k, self.z / k)
    }
}

/// 4×4 矩阵（行主序：`m[row][col]`）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct M4 {
    pub m: [[f32; 4]; 4],
}

impl M4 {
    pub const IDENTITY: M4 = M4 {
        m: [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ],
    };

    /// `self · other`（列向量约定：先做 other，再做 self）。
    ///
    /// 叫 `matrix_mul` 而不是 `mul`：固有方法若叫 `mul` 会被 clippy
    /// `should_implement_trait` 抓（门禁 `-D warnings`），而真正的乘法在
    /// `impl Mul for M4` 里（见下）。
    fn matrix_mul(self, other: M4) -> M4 {
        let mut out = [[0.0f32; 4]; 4];
        for (r, row) in out.iter_mut().enumerate() {
            for (c, cell) in row.iter_mut().enumerate() {
                let mut acc = 0.0f32;
                for (k, a) in self.m[r].iter().enumerate() {
                    acc += a * other.m[k][c];
                }
                *cell = acc;
            }
        }
        M4 { m: out }
    }

    /// `self · [x, y, z, w]`（齐次顶点变换）。
    pub fn mul_vec4(self, v: [f32; 4]) -> [f32; 4] {
        let mut out = [0.0f32; 4];
        for (r, cell) in out.iter_mut().enumerate() {
            *cell = self.m[r][0] * v[0]
                + self.m[r][1] * v[1]
                + self.m[r][2] * v[2]
                + self.m[r][3] * v[3];
        }
        out
    }

    /// 右手观察矩阵（相机看向 **-Z**，`up` 为上方向）。
    pub fn look_at_rh(eye: V3, center: V3, up: V3) -> M4 {
        let f = (center - eye).normalize();
        let s = f.cross(up).normalize();
        let u = s.cross(f);
        M4 {
            m: [
                [s.x, s.y, s.z, -s.dot(eye)],
                [u.x, u.y, u.z, -u.dot(eye)],
                [-f.x, -f.y, -f.z, f.dot(eye)],
                [0.0, 0.0, 0.0, 1.0],
            ],
        }
    }

    /// 透视投影（与 `gluPerspective` 同口径，OpenGL 的 `z ∈ [-1, 1]`）。
    pub fn perspective_rh_gl(fov_y_rad: f32, aspect: f32, near: f32, far: f32) -> M4 {
        let t = 1.0 / (fov_y_rad * 0.5).tan();
        let a = aspect.max(0.01);
        M4 {
            m: [
                [t / a, 0.0, 0.0, 0.0],
                [0.0, t, 0.0, 0.0],
                [
                    0.0,
                    0.0,
                    (far + near) / (near - far),
                    2.0 * far * near / (near - far),
                ],
                [0.0, 0.0, -1.0, 0.0],
            ],
        }
    }
}

impl Mul for M4 {
    type Output = M4;

    fn mul(self, other: M4) -> M4 {
        self.matrix_mul(other)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vector_basics() {
        let a = V3::new(1.0, 0.0, 0.0);
        let b = V3::new(0.0, 1.0, 0.0);
        let c = a.cross(b);
        assert!((c.z - 1.0).abs() < 1e-6, "x × y 应是 +z：{c:?}");
        assert!((a.dot(b)).abs() < 1e-6);
        assert!((V3::new(3.0, 4.0, 0.0).length() - 5.0).abs() < 1e-6);
        assert_eq!(
            V3::ZERO.normalize(),
            V3::new(0.0, 0.0, 1.0),
            "零向量不能出 NaN"
        );
    }

    #[test]
    fn identity_and_multiplication() {
        let v = [1.0f32, 2.0, 3.0, 1.0];
        assert_eq!(M4::IDENTITY.mul_vec4(v), v);
        let t = M4 {
            m: [
                [1.0, 0.0, 0.0, 10.0],
                [0.0, 1.0, 0.0, 20.0],
                [0.0, 0.0, 1.0, 30.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
        };
        let got = t.mul_vec4(v);
        assert_eq!([got[0], got[1], got[2]], [11.0, 22.0, 33.0]);
        // 先平移再平移 = 两次平移叠加（乘法顺序不能反）
        let twice = t * t;
        let g2 = twice.mul_vec4([0.0, 0.0, 0.0, 1.0]);
        assert_eq!([g2[0], g2[1], g2[2]], [20.0, 40.0, 60.0]);
    }

    #[test]
    fn look_at_puts_eye_at_origin_and_target_on_negative_z() {
        let eye = V3::new(0.0, 0.0, 1000.0);
        let target = V3::new(0.0, 0.0, 0.0);
        let view = M4::look_at_rh(eye, target, V3::new(0.0, 1.0, 0.0));
        let p_eye = view.mul_vec4([eye.x, eye.y, eye.z, 1.0]);
        assert!(p_eye[0].abs() < 1e-3 && p_eye[1].abs() < 1e-3 && p_eye[2].abs() < 1e-3);
        let p_target = view.mul_vec4([0.0, 0.0, 0.0, 1.0]);
        assert!(p_target[2] < -900.0, "目标应在 -Z 前方：{p_target:?}");
    }

    #[test]
    fn perspective_keeps_near_plane_between_minus_one_and_one() {
        let proj = M4::perspective_rh_gl(40f32.to_radians(), 1.0, 10.0, 60_000.0);
        let near = proj.mul_vec4([0.0, 0.0, -10.0, 1.0]);
        let far = proj.mul_vec4([0.0, 0.0, -60_000.0, 1.0]);
        assert!(
            (near[2] / near[3] + 1.0).abs() < 1e-3,
            "近平面 → z=-1：{near:?}"
        );
        assert!(
            (far[2] / far[3] - 1.0).abs() < 1e-2,
            "远平面 → z=+1：{far:?}"
        );
    }
}
