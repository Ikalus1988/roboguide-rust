//! STL 分节网格 → `rig.json`（`triangle_soup`）转换与校验（纯 Rust，零新增依赖）。
//!
//! 用途：把按节导出的 STL（例如 `examples/m900ib/meshes/*.stl`，ROS-Industrial
//! 惯例单位为米）显式缩放到毫米并合成为 rgx-gui 可载入的多节 `rig.json`。
//!
//! 纪律：
//! - **不做隐式单位猜测**：缩放倍率由调用方显式给；
//! - 坏输入（非有限坐标、退化三角形、截断 STL、非法 JSON）一律显式报错，不静默兜底；
//! - 仅服务公网开源许可示例资产（见 `CLAUDE.md` 数据政策），不读厂商私有格式。

use std::collections::HashSet;
use std::fmt;
use std::fmt::Write as _;
use std::fs;
use std::fs::OpenOptions;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::Triangle;
use crate::gltf::json;
use crate::import::{ImportError, ImportOptions, import_stl};

/// 生成 rig JSON 时写入的默认说明。
pub const DEFAULT_RIG_COMMENT: &str = "M-900iB/700 visual meshes (ros-industrial/fanuc, BSD-3-Clause), scaled m->mm by rgx-geom stl_rig";

/// 默认保留的小数位数（0.001 mm）。
pub const DEFAULT_DECIMALS: u32 = 3;

/// 允许的最大小数位数（避免 10^decimals 溢出/无意义量化）。
const MAX_DECIMALS: u32 = 12;

/// 一节连杆的 `triangle_soup` 数据。
#[derive(Debug, Clone, PartialEq)]
pub struct RigLink {
    pub link_index: usize,
    pub triangles: Vec<Triangle>,
}

/// 一次 STL→rig 转换中每节的摘要（给 CLI/日志用）。
#[derive(Debug, Clone, PartialEq)]
pub struct RigLinkReport {
    pub name: String,
    pub link_index: usize,
    pub triangles: usize,
    pub min: [f64; 3],
    pub max: [f64; 3],
}

/// STL→rig 转换/读取错误。
#[derive(Debug, Clone, PartialEq)]
pub enum StlRigError {
    /// 缩放倍率非有限或非正。
    InvalidScale(f64),
    /// 小数位数超出支持范围。
    InvalidDecimals(u32),
    /// 读写文件失败。
    Io { path: PathBuf, message: String },
    /// STL 导入失败（非有限坐标/截断/退化等，保留原始错误）。
    Import { path: PathBuf, source: ImportError },
    /// 缩放后坐标溢出成非有限值。
    NonFiniteCoordinate {
        path: PathBuf,
        triangle: usize,
        vertex: usize,
    },
    /// rig JSON 语法解析失败。
    Json(String),
    /// rig JSON 结构/数值非法。
    InvalidRig(String),
}

impl fmt::Display for StlRigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StlRigError::InvalidScale(scale) => {
                write!(f, "scale must be finite and > 0, got {scale}")
            }
            StlRigError::InvalidDecimals(decimals) => write!(
                f,
                "decimals must be between 0 and {MAX_DECIMALS}, got {decimals}"
            ),
            StlRigError::Io { path, message } => {
                write!(f, "I/O error on {}: {message}", path.display())
            }
            StlRigError::Import { path, source } => {
                write!(f, "STL import failed for {}: {source}", path.display())
            }
            StlRigError::NonFiniteCoordinate {
                path,
                triangle,
                vertex,
            } => write!(
                f,
                "{}: scaled coordinate is not finite at triangle {triangle} vertex {vertex}",
                path.display()
            ),
            StlRigError::Json(message) => write!(f, "rig JSON parse error: {message}"),
            StlRigError::InvalidRig(message) => write!(f, "invalid rig JSON: {message}"),
        }
    }
}

impl std::error::Error for StlRigError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            StlRigError::Import { source, .. } => Some(source),
            _ => None,
        }
    }
}

/// 校验缩放倍率：必须有限且 > 0。
fn validate_scale(scale: f64) -> Result<(), StlRigError> {
    if !(scale.is_finite() && scale > 0.0) {
        return Err(StlRigError::InvalidScale(scale));
    }
    Ok(())
}

/// 校验小数位数上限。
fn validate_decimals(decimals: u32) -> Result<(), StlRigError> {
    if decimals > MAX_DECIMALS {
        return Err(StlRigError::InvalidDecimals(decimals));
    }
    Ok(())
}

/// 读取并校验一个 STL，返回乘以 `scale` 后的三角形列表。
///
/// 校验沿用 [`import_stl`]（长度交叉校验、退化/非有限坐标拒绝），缩放后再确认
/// 每个坐标仍为有限值。
pub fn import_scaled_stl(path: &Path, scale: f64) -> Result<Vec<Triangle>, StlRigError> {
    validate_scale(scale)?;
    let bytes = fs::read(path).map_err(|e| StlRigError::Io {
        path: path.to_path_buf(),
        message: e.to_string(),
    })?;
    let imported =
        import_stl(&bytes, &ImportOptions::default()).map_err(|e| StlRigError::Import {
            path: path.to_path_buf(),
            source: e,
        })?;
    let mut triangles = Vec::with_capacity(imported.mesh.triangle_count());
    for ti in 0..imported.mesh.triangle_count() {
        let source = imported.mesh.triangle_vertices(ti);
        let mut scaled = [[0.0f64; 3]; 3];
        for (vi, point) in source.iter().enumerate() {
            for (c, value) in point.iter().enumerate() {
                let scaled_value = value * scale;
                if !scaled_value.is_finite() {
                    return Err(StlRigError::NonFiniteCoordinate {
                        path: path.to_path_buf(),
                        triangle: ti,
                        vertex: vi,
                    });
                }
                scaled[vi][c] = scaled_value;
            }
        }
        triangles.push(scaled);
    }
    Ok(triangles)
}

/// 把一组连杆的三角形列表序列化为紧凑 rig JSON（可被 rgx-gui 的 `load_rig_json` 载入）。
pub fn make_rig_json(
    comment: &str,
    links: &[RigLink],
    decimals: u32,
) -> Result<String, StlRigError> {
    validate_decimals(decimals)?;
    if links.is_empty() {
        return Err(StlRigError::InvalidRig(
            "cannot write rig JSON with no links".into(),
        ));
    }
    let mut seen = HashSet::new();
    for link in links {
        if !seen.insert(link.link_index) {
            return Err(StlRigError::InvalidRig(format!(
                "duplicate link_index {}",
                link.link_index
            )));
        }
        if link.triangles.is_empty() {
            return Err(StlRigError::InvalidRig(format!(
                "link_index {} has no triangles",
                link.link_index
            )));
        }
    }

    let mut out = String::new();
    out.push_str("{\"_comment\":");
    push_json_string(&mut out, comment);
    out.push_str(",\"links\":[");
    for (li, link) in links.iter().enumerate() {
        if li > 0 {
            out.push(',');
        }
        write!(
            out,
            "{{\"link_index\":{},\"mesh\":{{\"triangle_soup\":[",
            link.link_index
        )
        .expect("writing to String cannot fail");
        for (ti, tri) in link.triangles.iter().enumerate() {
            if ti > 0 {
                out.push(',');
            }
            out.push('[');
            for (vi, point) in tri.iter().enumerate() {
                if vi > 0 {
                    out.push(',');
                }
                out.push('[');
                for (c, value) in point.iter().enumerate() {
                    if c > 0 {
                        out.push(',');
                    }
                    push_rig_number(&mut out, *value, decimals, link.link_index, ti, vi, c)?;
                }
                out.push(']');
            }
            out.push(']');
        }
        out.push_str("]}}");
    }
    out.push_str("]}");
    Ok(out)
}

fn push_json_string(out: &mut String, value: &str) {
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                write!(out, "\\u{:04x}", c as u32).expect("writing to String cannot fail");
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn push_rig_number(
    out: &mut String,
    value: f64,
    decimals: u32,
    link_index: usize,
    triangle: usize,
    vertex: usize,
    coord: usize,
) -> Result<(), StlRigError> {
    if !value.is_finite() {
        return Err(StlRigError::InvalidRig(format!(
            "link_index {link_index} triangle {triangle} vertex {vertex} coord {coord} is not finite"
        )));
    }
    let rounded = round_coordinate(value, decimals);
    if !rounded.is_finite() {
        return Err(StlRigError::InvalidRig(format!(
            "link_index {link_index} triangle {triangle} vertex {vertex} coord {coord} overflows while rounding"
        )));
    }
    write!(out, "{rounded}").expect("writing to String cannot fail");
    Ok(())
}

fn round_coordinate(value: f64, decimals: u32) -> f64 {
    let factor = 10f64.powi(decimals as i32);
    let rounded = (value * factor).round() / factor;
    if rounded == 0.0 { 0.0 } else { rounded }
}

/// 把目录里的分节 STL 按 `(name, link_index)` 映射合并写入 `out_path`。
pub fn convert_stl_dir(
    meshes_dir: &Path,
    out_path: &Path,
    scale: f64,
    mapping: &[(&str, usize)],
    decimals: u32,
    comment: &str,
) -> Result<Vec<RigLinkReport>, StlRigError> {
    validate_scale(scale)?;
    validate_decimals(decimals)?;
    if mapping.is_empty() {
        return Err(StlRigError::InvalidRig(
            "link mapping must not be empty".into(),
        ));
    }
    let mut links = Vec::with_capacity(mapping.len());
    let mut reports = Vec::with_capacity(mapping.len());
    for &(name, link_index) in mapping {
        let path = meshes_dir.join(format!("{name}.stl"));
        let triangles = import_scaled_stl(&path, scale)?;
        let mut min = [f64::INFINITY; 3];
        let mut max = [f64::NEG_INFINITY; 3];
        for tri in &triangles {
            for point in tri {
                for (c, value) in point.iter().enumerate() {
                    min[c] = min[c].min(*value);
                    max[c] = max[c].max(*value);
                }
            }
        }
        reports.push(RigLinkReport {
            name: name.to_string(),
            link_index,
            triangles: triangles.len(),
            min,
            max,
        });
        links.push(RigLink {
            link_index,
            triangles,
        });
    }
    let text = make_rig_json(comment, &links, decimals)?;
    write_file_atomically(out_path, text.as_bytes())?;
    Ok(reports)
}

/// 同目录临时文件 + `rename` 原子替换目标文件。
///
/// 任何 create/write/sync/rename 失败都会尽力删除临时文件，并返回指向
/// `out_path` 的 [`StlRigError::Io`]；既有 `out_path` 在失败时保持原字节。
fn write_file_atomically(out_path: &Path, bytes: &[u8]) -> Result<(), StlRigError> {
    let parent = match out_path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let stem = out_path
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .unwrap_or("rig.json");
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    const MAX_ATTEMPTS: u32 = 64;

    for _ in 0..MAX_ATTEMPTS {
        let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
        let temp_path = parent.join(format!(".{stem}.{pid}.{nanos}.{seq}.tmp"));
        let mut file = match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp_path)
        {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(StlRigError::Io {
                    path: out_path.to_path_buf(),
                    message: error.to_string(),
                });
            }
        };
        let staged = (|| -> std::io::Result<()> {
            file.write_all(bytes)?;
            file.sync_all()?;
            Ok(())
        })();
        drop(file);
        if let Err(error) = staged {
            let _ = fs::remove_file(&temp_path);
            return Err(StlRigError::Io {
                path: out_path.to_path_buf(),
                message: error.to_string(),
            });
        }
        if let Err(error) = fs::rename(&temp_path, out_path) {
            let _ = fs::remove_file(&temp_path);
            return Err(StlRigError::Io {
                path: out_path.to_path_buf(),
                message: error.to_string(),
            });
        }
        return Ok(());
    }
    Err(StlRigError::Io {
        path: out_path.to_path_buf(),
        message: format!(
            "failed to create a unique temporary file in {}",
            parent.display()
        ),
    })
}

/// 从 rig JSON 文本载入全部连杆（校验结构、索引非负且唯一、坐标有限）。
pub fn load_rig_json(text: &str) -> Result<Vec<RigLink>, StlRigError> {
    let doc = json::parse(text).map_err(StlRigError::Json)?;
    let list = doc
        .get("links")
        .and_then(|value| value.as_array())
        .ok_or_else(|| StlRigError::InvalidRig("missing 'links' array".into()))?;
    if list.is_empty() {
        return Err(StlRigError::InvalidRig("'links' array is empty".into()));
    }
    let mut seen = HashSet::new();
    let mut links = Vec::with_capacity(list.len());
    for (li, item) in list.iter().enumerate() {
        let link_index = item
            .get("link_index")
            .and_then(|value| value.as_usize())
            .ok_or_else(|| {
                StlRigError::InvalidRig(format!("links[{li}].link_index missing or not integer"))
            })?;
        if !seen.insert(link_index) {
            return Err(StlRigError::InvalidRig(format!(
                "duplicate link_index {link_index}"
            )));
        }
        let mesh = item
            .get("mesh")
            .ok_or_else(|| StlRigError::InvalidRig(format!("links[{li}] missing 'mesh'")))?;
        let soup = mesh
            .get("triangle_soup")
            .and_then(|value| value.as_array())
            .ok_or_else(|| {
                StlRigError::InvalidRig(format!("links[{li}].mesh missing 'triangle_soup' array"))
            })?;
        if soup.is_empty() {
            return Err(StlRigError::InvalidRig(format!(
                "links[{li}].mesh.triangle_soup is empty"
            )));
        }
        let mut triangles = Vec::with_capacity(soup.len());
        for (ti, tri) in soup.iter().enumerate() {
            let points = tri.as_array().ok_or_else(|| {
                StlRigError::InvalidRig(format!("links[{li}].triangle_soup[{ti}] is not an array"))
            })?;
            if points.len() != 3 {
                return Err(StlRigError::InvalidRig(format!(
                    "links[{li}].triangle_soup[{ti}] has {} vertices (need 3)",
                    points.len()
                )));
            }
            let mut triangle = [[0.0f64; 3]; 3];
            for (vi, point) in points.iter().enumerate() {
                let coords = point.as_array().ok_or_else(|| {
                    StlRigError::InvalidRig(format!(
                        "links[{li}].triangle_soup[{ti}][{vi}] is not an array"
                    ))
                })?;
                if coords.len() != 3 {
                    return Err(StlRigError::InvalidRig(format!(
                        "links[{li}].triangle_soup[{ti}][{vi}] has {} coordinates (need 3)",
                        coords.len()
                    )));
                }
                for (c, value) in coords.iter().enumerate() {
                    let number = value.as_f64().ok_or_else(|| {
                        StlRigError::InvalidRig(format!(
                            "links[{li}].triangle_soup[{ti}][{vi}][{c}] is not a number"
                        ))
                    })?;
                    if !number.is_finite() {
                        return Err(StlRigError::InvalidRig(format!(
                            "links[{li}].triangle_soup[{ti}][{vi}][{c}] is not finite"
                        )));
                    }
                    triangle[vi][c] = number;
                }
            }
            triangles.push(triangle);
        }
        links.push(RigLink {
            link_index,
            triangles,
        });
    }
    Ok(links)
}

/// 读文件并调用 [`load_rig_json`]。
pub fn load_rig_json_path(path: &Path) -> Result<Vec<RigLink>, StlRigError> {
    let text = fs::read_to_string(path).map_err(|e| StlRigError::Io {
        path: path.to_path_buf(),
        message: e.to_string(),
    })?;
    load_rig_json(&text)
}
