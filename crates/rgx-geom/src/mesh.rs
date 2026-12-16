//! 三角形网格：顶点 + 三角形索引，构造时全量校验。
//!
//! 数据政策（CLAUDE.md 红线）：本库只吃代码与**合成夹具**；产线/供应商网格
//! 真源在 `D:\roboguide-rust-data\`，永不入库。网格加载（vendor 格式）明确
//! 超出本切片范围。

use crate::GeomError;
use crate::Triangle;

/// 三角形网格（f64 顶点，u32 索引）。
///
/// [`TriMesh::new`] 拒绝一切退化输入（见 [`GeomError`]）：
/// 非有限坐标、索引越界、重复顶点索引、零面积三角形（叉积模长恰好为 0）、
/// 空网格。近退化（面积极小但非零）三角形是合法输入——其几何定义良好，
/// 数值风险由调用方按场景负责。
#[derive(Debug, Clone, PartialEq)]
pub struct TriMesh {
    vertices: Vec<[f64; 3]>,
    triangles: Vec<[u32; 3]>,
}

impl TriMesh {
    /// 构造并全量校验。
    pub fn new(vertices: Vec<[f64; 3]>, triangles: Vec<[u32; 3]>) -> Result<TriMesh, GeomError> {
        if triangles.is_empty() {
            return Err(GeomError::EmptyMesh);
        }
        for p in &vertices {
            if !(p[0].is_finite() && p[1].is_finite() && p[2].is_finite()) {
                return Err(GeomError::NonFiniteCoordinate);
            }
        }
        let n = vertices.len() as u32;
        for (ti, tri) in triangles.iter().enumerate() {
            for &vi in tri {
                if vi >= n {
                    return Err(GeomError::IndexOutOfRange {
                        triangle: ti,
                        vertex: vi,
                        vertex_count: vertices.len(),
                    });
                }
            }
            if tri[0] == tri[1] || tri[1] == tri[2] || tri[0] == tri[2] {
                return Err(GeomError::DegenerateTriangle {
                    triangle: ti,
                    reason: "repeated vertex indices",
                });
            }
            let [a, b, c] = [
                vertices[tri[0] as usize],
                vertices[tri[1] as usize],
                vertices[tri[2] as usize],
            ];
            let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
            let v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
            let cross = [
                u[1] * v[2] - u[2] * v[1],
                u[2] * v[0] - u[0] * v[2],
                u[0] * v[1] - u[1] * v[0],
            ];
            let cross_sq = cross[0] * cross[0] + cross[1] * cross[1] + cross[2] * cross[2];
            if cross_sq == 0.0 {
                return Err(GeomError::DegenerateTriangle {
                    triangle: ti,
                    reason: "zero area (cross product is exactly zero)",
                });
            }
        }
        Ok(TriMesh {
            vertices,
            triangles,
        })
    }

    /// 顶点表。
    pub fn vertices(&self) -> &[[f64; 3]] {
        &self.vertices
    }

    /// 三角形索引表。
    pub fn triangles(&self) -> &[[u32; 3]] {
        &self.triangles
    }

    /// 三角形数量。
    pub fn triangle_count(&self) -> usize {
        self.triangles.len()
    }

    /// 第 `i` 个三角形的三个顶点。
    pub fn triangle_vertices(&self, i: usize) -> Triangle {
        let t = self.triangles[i];
        [
            self.vertices[t[0] as usize],
            self.vertices[t[1] as usize],
            self.vertices[t[2] as usize],
        ]
    }
}

/// 疑似米制网格判定阈值（mm 口径）：包围盒最长边 **严格小于** 它才判疑似米制。
///
/// 依据：ROS/URDF/ROS-Industrial 的 STL 顶点惯例是**米**，而本仓及 GUI 的连杆
/// 几何约定是**毫米**；一个真实工业机器人连杆网格在米制下最长边通常 < 5
/// （而毫米制连杆网格通常 ≥ 数十 mm）。只用于**调用方显式选择**的导入适配，
/// [`crate::import`] 的底层解析器保持单位无关。
pub const SUSPECTED_METRE_MAX_EXTENT: f64 = 5.0;

/// 米 → 毫米换算倍率。
pub const METRE_TO_MM: f64 = 1000.0;

/// 网格顶点的包围盒最长边（与输入坐标同量纲；无顶点时返回 0）。
pub fn mesh_bbox_max_extent(mesh: &TriMesh) -> f64 {
    let mut min = [f64::INFINITY; 3];
    let mut max = [f64::NEG_INFINITY; 3];
    for p in mesh.vertices() {
        for i in 0..3 {
            min[i] = min[i].min(p[i]);
            max[i] = max[i].max(p[i]);
        }
    }
    (0..3).map(|i| max[i] - min[i]).fold(0.0, f64::max)
}

/// 纯函数单位启发式：**仅当包围盒最长边 < 5（mm 口径）** 时判疑似米制并 ×1000。
///
/// 返回 `(网格, Some(换算前最长边))` 表示已换算；返回 `(原网格, None)` 表示按 mm
/// 原样保留（零改动）。缩放是正倍率 ⇒ 不改变退化/定向判据；若缩放后坐标溢出到
/// 非有限值则由 [`TriMesh::new`] 如实报错。
pub fn normalize_suspected_metre(mesh: TriMesh) -> Result<(TriMesh, Option<f64>), GeomError> {
    let extent = mesh_bbox_max_extent(&mesh);
    if extent.is_nan() || extent >= SUSPECTED_METRE_MAX_EXTENT {
        return Ok((mesh, None));
    }
    let scaled_vertices: Vec<[f64; 3]> = mesh
        .vertices()
        .iter()
        .map(|p| [p[0] * METRE_TO_MM, p[1] * METRE_TO_MM, p[2] * METRE_TO_MM])
        .collect();
    let scaled = TriMesh::new(scaled_vertices, mesh.triangles().to_vec())?;
    Ok((scaled, Some(extent)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit_square_mesh() -> (Vec<[f64; 3]>, Vec<[u32; 3]>) {
        (
            vec![
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [1.0, 1.0, 0.0],
                [0.0, 1.0, 0.0],
            ],
            vec![[0, 1, 2], [0, 2, 3]],
        )
    }

    #[test]
    fn valid_mesh_ok() {
        let (v, t) = unit_square_mesh();
        let m = TriMesh::new(v, t).unwrap();
        assert_eq!(m.triangle_count(), 2);
        assert_eq!(
            m.triangle_vertices(0),
            [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0]]
        );
    }

    #[test]
    fn empty_mesh_err() {
        assert_eq!(
            TriMesh::new(vec![[0.0; 3]], vec![]),
            Err(GeomError::EmptyMesh)
        );
    }

    #[test]
    fn non_finite_vertex_err() {
        assert_eq!(
            TriMesh::new(
                vec![[0.0, 0.0, 0.0], [f64::INFINITY, 0.0, 0.0], [0.0, 1.0, 0.0]],
                vec![[0, 1, 2]],
            ),
            Err(GeomError::NonFiniteCoordinate)
        );
    }

    #[test]
    fn index_out_of_range_err() {
        assert_eq!(
            TriMesh::new(
                vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
                vec![[0, 1, 3]]
            ),
            Err(GeomError::IndexOutOfRange {
                triangle: 0,
                vertex: 3,
                vertex_count: 3,
            })
        );
    }

    #[test]
    fn repeated_indices_err() {
        assert_eq!(
            TriMesh::new(
                vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
                vec![[0, 1, 1]]
            ),
            Err(GeomError::DegenerateTriangle {
                triangle: 0,
                reason: "repeated vertex indices",
            })
        );
    }

    #[test]
    fn zero_area_err() {
        // 三点共线 → 叉积恰好为 0
        assert_eq!(
            TriMesh::new(
                vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [2.0, 0.0, 0.0]],
                vec![[0, 1, 2]],
            ),
            Err(GeomError::DegenerateTriangle {
                triangle: 0,
                reason: "zero area (cross product is exactly zero)",
            })
        );
        // 不同索引但同位置 → 同样零面积
        assert_eq!(
            TriMesh::new(
                vec![[0.0, 0.0, 0.0], [0.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
                vec![[0, 1, 2]],
            ),
            Err(GeomError::DegenerateTriangle {
                triangle: 0,
                reason: "zero area (cross product is exactly zero)",
            })
        );
    }

    fn tetra(extent: f64) -> TriMesh {
        let v = vec![
            [0.0, 0.0, 0.0],
            [extent, 0.0, 0.0],
            [0.0, extent, 0.0],
            [0.0, 0.0, extent],
        ];
        let t = vec![[0, 1, 2], [0, 1, 3], [0, 2, 3], [1, 2, 3]];
        TriMesh::new(v, t).expect("valid tetra")
    }

    #[test]
    fn suspected_metre_mesh_is_scaled_by_1000() {
        let (out, converted) = normalize_suspected_metre(tetra(0.4)).expect("scale");
        assert_eq!(converted, Some(0.4));
        assert!((mesh_bbox_max_extent(&out) - 400.0).abs() < 1e-9);
        assert_eq!(out.triangle_count(), 4);
    }

    #[test]
    fn millimetre_mesh_is_left_untouched() {
        let (out, converted) = normalize_suspected_metre(tetra(120.0)).expect("no scale");
        assert_eq!(converted, None);
        assert_eq!(out, tetra(120.0));
    }

    #[test]
    fn threshold_is_strictly_less_than_five_mm() {
        let (out5, c5) = normalize_suspected_metre(tetra(5.0)).expect("boundary 5");
        assert_eq!(c5, None, "最长边恰好 5.0 不换算");
        assert!((mesh_bbox_max_extent(&out5) - 5.0).abs() < 1e-9);

        let (out49, c49) = normalize_suspected_metre(tetra(4.999)).expect("4.999");
        assert_eq!(c49, Some(4.999));
        assert!((mesh_bbox_max_extent(&out49) - 4999.0).abs() < 1e-6);
    }
}
