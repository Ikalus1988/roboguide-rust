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
}
