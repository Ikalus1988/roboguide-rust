//! 网格导入：STL（二进制/ASCII）、OBJ（`v` / `f`）与 glTF/GLB（见 [`crate::gltf`]）。
//!
//! 为什么需要：碰撞检查目前只能吃本仓自造的 JSON 网格；真实工位数据是 STL/OBJ
//! （ROBOGUIDE 可以直接导出连杆实体）。有了这一层，夹具/防护罩/连杆本体都能直接
//! 进来，不必等 `.csb` 私有格式逆推。**「机器人动起来」还需要节点图**，那一条走
//! glTF/GLB（`crate::gltf`）：STL/OBJ 没有层级，glTF 有。
//!
//! ## 纪律
//!
//! - **单位不改**（STL 无量纲、OBJ 亦然；glTF 是米、Y 上也不换算）：调用方负责在导入后
//!   缩放/翻轴，我们要不自作主张。
//! - 退化三角形（零面积/重复索引）**不静默丢**：默认报错；确需吞掉用
//!   [`ImportOptions::drop_degenerate`]，此时返回被丢弃的数量，绝不无声无息。
//! - 二进制 STL 的三角形数会与文件长度**交叉校验**；对不上就报错（避免把 ASCII 当二进制）。
//!   同理 GLB 头的声明长度与 chunk 长度都要对上（见 [`crate::gltf::import_gltf_bytes`]）。
//! - 顶点合并（[`ImportOptions::weld_vertices`]）默认关闭：焊接会改变拓扑，
//!   而 BVH/窄相对「同一顶点重复」没有要求；需要更小的网格时显式打开。

use std::collections::HashMap;
use std::fmt;

use crate::Triangle;
use crate::mesh::TriMesh;

/// 导入选项（默认不焊接、退化三角形报错）。
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ImportOptions {
    /// 顶点合并容差（mm）；`None` = 不合并（每个三角形三个独立顶点）。
    pub weld_tolerance: Option<f64>,
    /// 扔掉退化三角形（零面积/重复索引），并返回丢弃数量。
    pub drop_degenerate: bool,
}

/// 导入结果（含「被丢掉多少」这类必须让调用方看见的计数）。
#[derive(Debug, Clone, PartialEq)]
pub struct Imported {
    pub mesh: TriMesh,
    /// 丢弃的退化三角形数量（`drop_degenerate = false` 时恒为 0）。
    pub dropped_degenerate: usize,
    /// 源文件里的三角形总数（含被丢弃的）。
    pub source_triangles: usize,
}

/// 导入错误。
#[derive(Debug, Clone, PartialEq)]
pub enum ImportError {
    /// 文件后缀不认识（支持 stl / obj / gltf / glb）。
    UnsupportedFormat(String),
    /// 文件内容为空。
    Empty,
    /// 二进制 STL 头部声明与实际长度不符。
    BinaryStlSizeMismatch { declared: u32, bytes: usize },
    /// 二进制 STL 的三角形数据不完整。
    BinaryStlTruncated,
    /// 文本格式里出现无法解析的行。
    BadLine { line: usize, reason: String },
    /// 顶点坐标非有限（NaN/±Inf）；损坏几何不得进入网格/BVH。
    NonFiniteCoordinate(String),
    /// 面索引越界或面点数不足。
    BadFace { line: usize, reason: String },
    /// 网格校验失败（由 [`TriMesh::new`] 报的具体原因，转成字符串保留原文）。
    Mesh(String),
    /// glTF/GLB 结构错误（JSON、容器、accessor、不支持的扩展……原文见载荷）。
    Gltf(String),
    /// 导入选项非法（如 `weld_tolerance` 非有限或 ≤ 0）。
    InvalidOption(String),
    /// 读取文件失败（含路径与底层 IO 原因）。
    Io(String),
}

impl fmt::Display for ImportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ImportError::UnsupportedFormat(ext) => {
                write!(
                    f,
                    "unsupported mesh format '{ext}' (supported: stl, obj, gltf, glb)"
                )
            }
            ImportError::Empty => write!(f, "mesh file contains no triangles"),
            ImportError::BinaryStlSizeMismatch { declared, bytes } => write!(
                f,
                "binary STL declares {declared} triangles but file has {bytes} bytes \
                 (expected {}); is this actually an ASCII STL?",
                84u64 + 50u64 * u64::from(*declared)
            ),
            ImportError::BinaryStlTruncated => write!(f, "binary STL is truncated"),
            ImportError::BadLine { line, reason } => write!(f, "line {line}: {reason}"),
            ImportError::NonFiniteCoordinate(reason) => {
                write!(f, "non-finite vertex coordinate: {reason}")
            }
            ImportError::BadFace { line, reason } => write!(f, "line {line}: {reason}"),
            ImportError::Mesh(msg) => write!(f, "{msg}"),
            ImportError::Gltf(reason) => write!(f, "glTF: {reason}"),
            ImportError::InvalidOption(reason) => write!(f, "invalid import option: {reason}"),
            ImportError::Io(reason) => write!(f, "cannot read mesh file: {reason}"),
        }
    }
}

impl std::error::Error for ImportError {}

/// 校验导入选项（在所有解析/分配/读文件之前调用，非法选项不得静默降级）。
fn validate_options(options: &ImportOptions) -> Result<(), ImportError> {
    if let Some(tol) = options
        .weld_tolerance
        .filter(|tol| !tol.is_finite() || *tol <= 0.0)
    {
        return Err(ImportError::InvalidOption(format!(
            "weld_tolerance must be finite and > 0, got {tol:?}"
        )));
    }
    Ok(())
}

/// 按扩展名导入。
pub fn import_path(
    path: &std::path::Path,
    options: &ImportOptions,
) -> Result<Imported, ImportError> {
    validate_options(options)?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let bytes =
        std::fs::read(path).map_err(|e| ImportError::Io(format!("{}: {e}", path.display())))?;
    match ext.as_str() {
        "stl" => import_stl(&bytes, options),
        "obj" => import_obj(
            std::str::from_utf8(&bytes).map_err(|e| ImportError::BadLine {
                line: 0,
                reason: format!("OBJ is not UTF-8: {e}"),
            })?,
            options,
        ),
        // glTF/GLB：节点图 + 每节点网格；这里只返回**烘平后的并集网格**（与 STL/OBJ 同构），
        // 需要层级/绑定的调用方走 [`crate::gltf::import_gltf_path`]。
        "gltf" | "glb" => Ok(crate::gltf::import_gltf_bytes(&bytes, path.parent(), options)?.union),
        other => Err(ImportError::UnsupportedFormat(other.to_string())),
    }
}

/// STL：按内容自动判别 ASCII / 二进制（不信任扩展名之外的任何线索）。
pub fn import_stl(bytes: &[u8], options: &ImportOptions) -> Result<Imported, ImportError> {
    validate_options(options)?;
    if bytes.is_empty() {
        return Err(ImportError::Empty);
    }
    // 二进制 STL：84 字节头 + 50 字节/三角形；对角线校验优先。
    if bytes.len() >= 84 {
        let declared = u32::from_le_bytes([bytes[80], bytes[81], bytes[82], bytes[83]]);
        // checked 算术：declared = u32::MAX 等超大值不得溢出 panic，也不得在校验前分配容量。
        let expected = (declared as usize)
            .checked_mul(50)
            .and_then(|n| n.checked_add(84));
        if declared > 0 && expected == Some(bytes.len()) {
            return import_stl_binary(bytes, declared, options);
        }
        // 有明确 "solid" 前缀且能按 ASCII 解析时优先 ASCII（有的二进制文件也写 solid）
        let looks_ascii = bytes
            .iter()
            .take(512)
            .copied()
            .map(|b| b as char)
            .collect::<String>()
            .trim_start()
            .starts_with("solid");
        if looks_ascii {
            // 已经确认是 ASCII 前缀：解析失败时如实返回文本解析错误（如非有限坐标），
            // 不要落进二进制长度不符分支，把真正的病因盖掉。
            return import_stl_ascii(bytes, options);
        }
        if declared > 0 {
            return Err(ImportError::BinaryStlSizeMismatch {
                declared,
                bytes: bytes.len(),
            });
        }
    }
    import_stl_ascii(bytes, options)
}

fn import_stl_binary(
    bytes: &[u8],
    declared: u32,
    options: &ImportOptions,
) -> Result<Imported, ImportError> {
    let mut triangles: Vec<Triangle> = Vec::with_capacity(declared as usize);
    for i in 0..declared as usize {
        let base = 84usize
            .checked_add(
                50usize
                    .checked_mul(i)
                    .ok_or(ImportError::BinaryStlTruncated)?,
            )
            .ok_or(ImportError::BinaryStlTruncated)?;
        let end = base
            .checked_add(50)
            .ok_or(ImportError::BinaryStlTruncated)?;
        if end > bytes.len() {
            return Err(ImportError::BinaryStlTruncated);
        }
        let mut tri = [[0.0f64; 3]; 3];
        for (k, v) in tri.iter_mut().enumerate() {
            let off = base + 12 + 12 * k;
            for (c, x) in v.iter_mut().enumerate() {
                let o = off + 4 * c;
                *x =
                    f32::from_le_bytes([bytes[o], bytes[o + 1], bytes[o + 2], bytes[o + 3]]).into();
                if !x.is_finite() {
                    return Err(ImportError::NonFiniteCoordinate(format!(
                        "binary STL triangle {i} vertex {k} coordinate {c} is {x}"
                    )));
                }
            }
        }
        triangles.push(tri);
    }
    build_from_triangles(triangles, options)
}

fn import_stl_ascii(bytes: &[u8], options: &ImportOptions) -> Result<Imported, ImportError> {
    let text = String::from_utf8_lossy(bytes);
    let mut triangles: Vec<Triangle> = Vec::new();
    let mut current: Vec<[f64; 3]> = Vec::new();
    for (idx, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if let Some(rest) = line.strip_prefix("vertex ") {
            let nums: Vec<f64> = rest
                .split_whitespace()
                .map(|t| t.parse::<f64>())
                .collect::<Result<_, _>>()
                .map_err(|_| ImportError::BadLine {
                    line: idx + 1,
                    reason: format!("vertex line is not 3 numbers: '{line}'"),
                })?;
            if nums.len() != 3 {
                return Err(ImportError::BadLine {
                    line: idx + 1,
                    reason: format!("vertex needs 3 coordinates, got {}", nums.len()),
                });
            }
            if !(nums[0].is_finite() && nums[1].is_finite() && nums[2].is_finite()) {
                return Err(ImportError::NonFiniteCoordinate(format!(
                    "ASCII STL line {}: '{}'",
                    idx + 1,
                    line
                )));
            }
            current.push([nums[0], nums[1], nums[2]]);
        } else if line.starts_with("endloop") {
            if current.len() != 3 {
                return Err(ImportError::BadLine {
                    line: idx + 1,
                    reason: format!("facet has {} vertices (need 3)", current.len()),
                });
            }
            triangles.push([current[0], current[1], current[2]]);
            current.clear();
        }
    }
    if triangles.is_empty() {
        return Err(ImportError::Empty);
    }
    build_from_triangles(triangles, options)
}

/// OBJ：只用 `v` 与 `f`（`vn`/`vt`/`g`/`o`/`s`/`mtllib` 忽略；`f` 支持 `v`、`v/vt`、`v//vn`、
/// `v/vt/vn` 四种写法，点数 >3 时按扇形三角化）。
pub fn import_obj(text: &str, options: &ImportOptions) -> Result<Imported, ImportError> {
    validate_options(options)?;
    let mut vertices: Vec<[f64; 3]> = Vec::new();
    let mut faces: Vec<[usize; 3]> = Vec::new();
    for (idx, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        match parts.next() {
            Some("v") => {
                let nums: Vec<f64> = parts
                    .take(3)
                    .map(|t| t.parse::<f64>())
                    .collect::<Result<_, _>>()
                    .map_err(|_| ImportError::BadLine {
                        line: idx + 1,
                        reason: format!("vertex line is not 3 numbers: '{line}'"),
                    })?;
                if nums.len() < 3 {
                    return Err(ImportError::BadLine {
                        line: idx + 1,
                        reason: format!("vertex needs 3 coordinates, got {}", nums.len()),
                    });
                }
                if !(nums[0].is_finite() && nums[1].is_finite() && nums[2].is_finite()) {
                    return Err(ImportError::NonFiniteCoordinate(format!(
                        "OBJ line {}: '{}'",
                        idx + 1,
                        line
                    )));
                }
                vertices.push([nums[0], nums[1], nums[2]]);
            }
            Some("f") => {
                let mut idxs: Vec<usize> = Vec::new();
                for token in parts {
                    let first = token.split('/').next().unwrap_or("");
                    let n: isize = first.parse().map_err(|_| ImportError::BadFace {
                        line: idx + 1,
                        reason: format!("bad face vertex '{token}'"),
                    })?;
                    if n == 0 {
                        return Err(ImportError::BadFace {
                            line: idx + 1,
                            reason: "OBJ indices are 1-based, 0 is invalid".into(),
                        });
                    }
                    let resolved = if n > 0 {
                        n as usize - 1
                    } else {
                        // 负索引按 OBJ 语义从**当前已见**顶点末尾回数；越界必须报错，
                        // 不能用 saturating_sub 静默饱和到 0（那会把非法面连到顶点 0）。
                        match vertices.len().checked_sub(n.unsigned_abs()) {
                            Some(r) => r,
                            None => {
                                return Err(ImportError::BadFace {
                                    line: idx + 1,
                                    reason: format!(
                                        "face references vertex {n} but only {} vertices seen so far",
                                        vertices.len()
                                    ),
                                });
                            }
                        }
                    };
                    if resolved >= vertices.len() {
                        return Err(ImportError::BadFace {
                            line: idx + 1,
                            reason: format!(
                                "face references vertex {n} but only {} vertices seen so far",
                                vertices.len()
                            ),
                        });
                    }
                    idxs.push(resolved);
                }
                if idxs.len() < 3 {
                    return Err(ImportError::BadFace {
                        line: idx + 1,
                        reason: format!("face has {} vertices (need >= 3)", idxs.len()),
                    });
                }
                for k in 1..idxs.len() - 1 {
                    faces.push([idxs[0], idxs[k], idxs[k + 1]]);
                }
            }
            _ => {}
        }
    }
    if faces.is_empty() {
        return Err(ImportError::Empty);
    }
    let triangles: Vec<Triangle> = faces
        .iter()
        .map(|f| [vertices[f[0]], vertices[f[1]], vertices[f[2]]])
        .collect();
    build_from_triangles(triangles, options)
}

/// 退化三角形判定（重复顶点或叉积恰为零）。
///
/// 大坐标（如 1e200 共线点）下差分叉积会溢出成 `Inf - Inf = NaN`，单纯 `c == 0.0`
/// 会漏判并把退化三角形放进 `TriMesh`。这里对超大/超小坐标先用 2 的整数次幂
/// 归一化（乘法精确、不改变共线性），再检查叉积是否有限且为零。
fn is_degenerate_triangle(tri: &Triangle) -> bool {
    if tri[0] == tri[1] || tri[1] == tri[2] || tri[0] == tri[2] {
        return true;
    }
    let max_abs = tri
        .iter()
        .flat_map(|p| p.iter())
        .fold(0.0f64, |m, v| m.max(v.abs()));
    let scale =
        if (max_abs > 1.0e150 || (max_abs > 0.0 && max_abs < 1.0e-150)) && max_abs.is_finite() {
            let exp = max_abs.log2().floor() as i32;
            if (-1022..=1023).contains(&exp) {
                2.0_f64.powi(-exp)
            } else {
                1.0
            }
        } else {
            1.0
        };
    let a = [tri[0][0] * scale, tri[0][1] * scale, tri[0][2] * scale];
    let b = [tri[1][0] * scale, tri[1][1] * scale, tri[1][2] * scale];
    let d = [tri[2][0] * scale, tri[2][1] * scale, tri[2][2] * scale];
    let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let v = [d[0] - a[0], d[1] - a[1], d[2] - a[2]];
    let cross = [
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    ];
    if !(cross[0].is_finite() && cross[1].is_finite() && cross[2].is_finite()) {
        return true;
    }
    cross[0] == 0.0 && cross[1] == 0.0 && cross[2] == 0.0
}

/// 三角形汤 → 网格（可选焊接 + 可选丢退化），并统计丢弃数。
///
/// `pub(crate)`：glTF 导入（[`crate::gltf`]）复用它做烘焙后的同一套校验/丢弃口径。
pub(crate) fn build_from_triangles(
    triangles: Vec<Triangle>,
    options: &ImportOptions,
) -> Result<Imported, ImportError> {
    validate_options(options)?;
    let source_triangles = triangles.len();
    let mut vertices: Vec<[f64; 3]> = Vec::new();
    let mut indices: Vec<[u32; 3]> = Vec::new();
    let mut dropped = 0usize;
    let mut weld: Option<HashMap<(i64, i64, i64), u32>> =
        options.weld_tolerance.map(|_| HashMap::new());
    let quantize = |p: [f64; 3], tol: f64| -> Option<(i64, i64, i64)> {
        let mut key = [0i64; 3];
        for (i, out) in key.iter_mut().enumerate() {
            let q = (p[i] / tol).round();
            const I64_MIN_AS_F64: f64 = -9_223_372_036_854_775_808.0;
            const I64_MAX_EXCLUSIVE_AS_F64: f64 = 9_223_372_036_854_775_808.0;
            if !q.is_finite() || !(I64_MIN_AS_F64..I64_MAX_EXCLUSIVE_AS_F64).contains(&q) {
                // 超出 i64 精确表示范围：不饱和折叠，按「不参与焊接」处理。
                return None;
            }
            *out = q as i64;
        }
        Some((key[0], key[1], key[2]))
    };
    for (ti, tri) in triangles.into_iter().enumerate() {
        for (vi, p) in tri.iter().enumerate() {
            if !(p[0].is_finite() && p[1].is_finite() && p[2].is_finite()) {
                return Err(ImportError::NonFiniteCoordinate(format!(
                    "triangle {ti} vertex {vi}: {p:?}"
                )));
            }
        }
        let degenerate = is_degenerate_triangle(&tri);
        if degenerate {
            if options.drop_degenerate {
                dropped += 1;
                continue;
            }
            return Err(ImportError::Mesh(format!(
                "degenerate triangle (repeated vertex or zero area) among {source_triangles} triangles; \
                 pass drop_degenerate to skip them"
            )));
        }
        let mut idx = [0u32; 3];
        for (k, p) in tri.iter().enumerate() {
            idx[k] = match &mut weld {
                Some(map) => {
                    match quantize(*p, options.weld_tolerance.unwrap_or(1e-6)) {
                        Some(key) => *map.entry(key).or_insert_with(|| {
                            vertices.push(*p);
                            (vertices.len() - 1) as u32
                        }),
                        None => {
                            // 极端大坐标：不焊接，避免饱和键把不同顶点错并成一个。
                            vertices.push(*p);
                            (vertices.len() - 1) as u32
                        }
                    }
                }
                None => {
                    vertices.push(*p);
                    (vertices.len() - 1) as u32
                }
            };
        }
        indices.push(idx);
    }
    if indices.is_empty() {
        return Err(ImportError::Empty);
    }
    let mesh = TriMesh::new(vertices, indices).map_err(|e| ImportError::Mesh(e.to_string()))?;
    Ok(Imported {
        mesh,
        dropped_degenerate: dropped,
        source_triangles,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 一个四面体（合成，4 三角形）。
    const TETRA_ASCII_STL: &str = "solid tetra
  facet normal 0 0 1
    outer loop
      vertex 0 0 0
      vertex 1 0 0
      vertex 0 1 0
    endloop
  endfacet
  facet normal 0 -1 0
    outer loop
      vertex 0 0 0
      vertex 0 1 0
      vertex 0 0 1
    endloop
  endfacet
  facet normal 1 0 0
    outer loop
      vertex 0 0 0
      vertex 0 0 1
      vertex 1 0 0
    endloop
  endfacet
  facet normal 0 0 1
    outer loop
      vertex 1 0 0
      vertex 0 1 0
      vertex 0 0 1
    endloop
  endfacet
endsolid tetra
";

    fn binary_stl(tris: &[Triangle]) -> Vec<u8> {
        let mut out = vec![0u8; 80];
        out.extend_from_slice(&(tris.len() as u32).to_le_bytes());
        for tri in tris {
            out.extend_from_slice(&[0u8; 12]); // normal
            for v in tri {
                for x in v {
                    out.extend_from_slice(&(*x as f32).to_le_bytes());
                }
            }
            out.extend_from_slice(&0u16.to_le_bytes()); // attribute
        }
        out
    }

    fn tetra() -> Vec<Triangle> {
        vec![
            [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            [[0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            [[0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]],
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        ]
    }

    #[test]
    fn ascii_stl_imports_all_facets() {
        let r = import_stl(TETRA_ASCII_STL.as_bytes(), &ImportOptions::default()).expect("ascii");
        assert_eq!(r.mesh.triangle_count(), 4);
        assert_eq!(r.source_triangles, 4);
        assert_eq!(r.dropped_degenerate, 0);
        assert_eq!(r.mesh.vertices().len(), 12, "默认不焊接：12 个独立顶点");
    }

    #[test]
    fn binary_stl_imports_and_cross_checks_length() {
        let bytes = binary_stl(&tetra());
        let r = import_stl(&bytes, &ImportOptions::default()).expect("binary");
        assert_eq!(r.mesh.triangle_count(), 4);

        // 截断 10 字节：必须报错（不许把半个三角形当数据）
        let mut broken = bytes.clone();
        broken.truncate(bytes.len() - 10);
        assert!(matches!(
            import_stl(&broken, &ImportOptions::default()),
            Err(ImportError::BinaryStlSizeMismatch { .. }) | Err(ImportError::BinaryStlTruncated)
        ));
    }

    #[test]
    fn welding_collapses_shared_vertices() {
        let opts = ImportOptions {
            weld_tolerance: Some(1e-6),
            ..ImportOptions::default()
        };
        let r = import_stl(TETRA_ASCII_STL.as_bytes(), &opts).expect("ascii");
        assert_eq!(r.mesh.triangle_count(), 4);
        assert_eq!(r.mesh.vertices().len(), 4, "四面体焊接后应是 4 个顶点");
    }

    #[test]
    fn degenerate_facet_errors_or_is_counted() {
        // 直接在三角形汤层面构造退化（重复顶点索引），不玩字符串替换
        let mut tris = tetra();
        tris.push([[0.0, 0.0, 0.0], [0.0, 0.0, 0.0], [1.0, 0.0, 0.0]]);
        assert!(matches!(
            build_from_triangles(tris.clone(), &ImportOptions::default()),
            Err(ImportError::Mesh(_))
        ));
        let opts = ImportOptions {
            drop_degenerate: true,
            ..ImportOptions::default()
        };
        let r = build_from_triangles(tris, &opts).expect("dropped");
        assert_eq!(r.dropped_degenerate, 1);
        assert_eq!(r.mesh.triangle_count(), 4);
        assert_eq!(r.source_triangles, 5, "源三角形总数要如实报告");
    }

    #[test]
    fn obj_handles_slash_forms_and_polygons() {
        let obj = "\
# quad + triangle, with vt/vn forms
v 0 0 0
v 1 0 0
v 1 1 0
v 0 1 0
v 0 0 1
vn 0 0 1
f 1/1/1 2/1/1 3/1/1 4/1/1
f 1//1 4//1 5//1
f -5 -4 -1
";
        let r = import_obj(obj, &ImportOptions::default()).expect("obj");
        // 四边形扇形三角化 = 2，另两个三角形 = 2
        assert_eq!(r.mesh.triangle_count(), 4);
        assert_eq!(r.source_triangles, 4);
    }

    #[test]
    fn obj_rejects_bad_faces_and_empty_files() {
        assert!(matches!(
            import_obj("v 0 0 0\nf 1 2 3\n", &ImportOptions::default()),
            Err(ImportError::BadFace { .. })
        ));
        assert!(matches!(
            import_obj("v 0 0 0\n", &ImportOptions::default()),
            Err(ImportError::Empty)
        ));
        assert!(matches!(
            import_obj(
                "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 0 1 2\n",
                &ImportOptions::default()
            ),
            Err(ImportError::BadFace { .. })
        ));
    }

    #[test]
    fn unsupported_extension_is_named() {
        // 先写一个真实存在的文件，确保失败原因是「格式不支持」而不是「读不到」。
        // 注：`.gltf` 曾经是这条测试的样例格式；glTF 现已支持，故改用真正不支持的 `.ply`
        // （glTF 的真导入由 `gltf.rs` 的 `synth_arm_glb_imports_with_bench_counts` 覆盖）。
        let dir = std::env::temp_dir().join(format!("rgx-geom-import-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("tmp dir");
        let path = dir.join("mesh.ply");
        std::fs::write(&path, b"whatever").expect("write");
        let err = import_path(&path, &ImportOptions::default()).expect_err("unsupported");
        assert!(matches!(err, ImportError::UnsupportedFormat(ref e) if e == "ply"));
        assert!(
            err.to_string().contains("stl, obj, gltf, glb"),
            "错误信息要如实列出支持的格式：{err}"
        );
        let _ = std::fs::remove_file(&path);

        // 空文件仍报 Empty、坏 JSON 的 `.gltf` 报 glTF 错（不是「不支持」）
        let block = dir.join("empties.glb");
        std::fs::write(&block, b"").expect("write");
        assert!(matches!(
            import_path(&block, &ImportOptions::default()),
            Err(ImportError::Empty)
        ));
        std::fs::write(&block, b"not a gltf at all").expect("write");
        assert!(matches!(
            import_path(&block, &ImportOptions::default()),
            Err(ImportError::Gltf(_))
        ));
        let _ = std::fs::remove_file(&block);
    }
}
