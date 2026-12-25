//! 合成工程单文件快照（`*.rgxproj.json`，`StudioProjectV1`）。
//!
//! ## 存什么 / 不存什么
//!
//! 只存**合成模型标识**（`SYNTHETIC_MODEL_ID`）、多障碍物参数（Box / Cylinder）、
//! 点位表与程序名。**不存**厂商 `.def` 内容、不存 CAD/产线真源网格、不存绝对路径；
//! 载入时只接受内置合成 6 轴模型（`template::builtin_model`），其它模型标识一律拒绝。
//!
//! ## 严格校验
//!
//! - `schema_version` 必须为 1（未来版本明确拒绝）；
//! - 每一层对象都**拒绝未知字段**、缺字段、错类型；未知障碍物 `kind` 拒绝；
//! - `NaN`/`Inf`、非有限数、超大坐标/尺寸/角度、`MAX_POINTS`/`MAX_OBSTACLES` 上限、
//!   重名点位、非法程序名都在任何状态修改前拒绝。

use std::collections::HashSet;

use serde_json::{Map, Value};

use super::Studio;
use super::edit::{MAX_POINTS, PointRow, PointTable, validate_point_name, validate_program_name};
use super::ik_live::ObstacleModel;
use super::ops::{MAX_ANGLE_DEG, MAX_COORD_MM, MAX_OBSTACLE_DIM_MM, MAX_OBSTACLES};

/// 工程快照 schema 版本（当前唯一支持版本）。
pub const STUDIO_PROJECT_SCHEMA_VERSION: u32 = 1;

/// 唯一允许存档的合成模型标识（内置 `tests/fixtures/synth6-3d.def` 的 `RobotCadFile/@Name`）。
pub const SYNTHETIC_MODEL_ID: &str = "SYNTH 6AX";

/// 工程 JSON 文本大小上限（字节）——防超大输入拖垮解析/内存。
pub const MAX_PROJECT_JSON_BYTES: usize = 4 * 1024 * 1024;

/// 可存档的合成障碍物参数（不支持任意网格障碍）。
#[derive(Debug, Clone, PartialEq)]
pub enum ProjectObstacle {
    /// 轴对齐立方体：中心 mm + 半边长 mm。
    Box { center: [f64; 3], half_mm: f64 },
    /// 沿 Z 轴的圆柱体：中心 mm + 半径/高度 mm。
    Cylinder {
        center: [f64; 3],
        radius_mm: f64,
        height_mm: f64,
    },
}

impl ProjectObstacle {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Box { .. } => "box",
            Self::Cylinder { .. } => "cylinder",
        }
    }

    /// 有限数 + 坐标/尺寸上界校验。
    pub fn validate(&self) -> Result<(), String> {
        match self {
            Self::Box { center, half_mm } => {
                validate_center("obstacle.box", *center)?;
                validate_dim("obstacle.box.half_mm", *half_mm)
            }
            Self::Cylinder {
                center,
                radius_mm,
                height_mm,
            } => {
                validate_center("obstacle.cylinder", *center)?;
                validate_dim("obstacle.cylinder.radius_mm", *radius_mm)?;
                validate_dim("obstacle.cylinder.height_mm", *height_mm)
            }
        }
    }

    /// 从 `Studio` 的 [`ObstacleModel`] 反解参数（只支持规范标签的 Box/Cylinder）。
    pub fn from_obstacle_model(ob: &ObstacleModel) -> Result<Self, String> {
        let label = ob.label();
        let parsed = if label.starts_with("box@") {
            Self::parse_box_label(label)?
        } else if label.starts_with("cylinder@") {
            Self::parse_cylinder_label(label)?
        } else {
            return Err(format!(
                "障碍物 {label:?} 不是可存档的合成 Box/Cylinder（数据政策：不内嵌任意网格）"
            ));
        };
        parsed.validate()?;
        Ok(parsed)
    }

    /// 还原为 `rgx-geom`/`ik_live` 用的障碍物模型（走现有 BVH 构造）。
    pub fn to_obstacle_model(&self) -> Result<ObstacleModel, String> {
        self.validate()?;
        match self {
            Self::Box { center, half_mm } => ObstacleModel::box_at(*center, *half_mm),
            Self::Cylinder {
                center,
                radius_mm,
                height_mm,
            } => ObstacleModel::cylinder_at(*center, *radius_mm, *height_mm),
        }
    }

    fn parse_box_label(label: &str) -> Result<Self, String> {
        let rest = label
            .strip_prefix("box@")
            .ok_or_else(|| format!("障碍盒标签格式不符：{label:?}"))?;
        let (center_part, half_part) = rest
            .split_once('±')
            .ok_or_else(|| format!("障碍盒标签缺少 ± 分隔：{label:?}"))?;
        let center = parse_center_label(center_part, label)?;
        let half_mm = half_part
            .strip_suffix("mm")
            .ok_or_else(|| format!("障碍盒半边长缺少 mm 后缀：{label:?}"))?
            .parse::<f64>()
            .map_err(|_| format!("障碍盒半边长解析失败：{label:?}"))?;
        if !half_mm.is_finite() {
            return Err(format!("障碍盒半边长不是有限值：{label:?}"));
        }
        Ok(Self::Box { center, half_mm })
    }

    fn parse_cylinder_label(label: &str) -> Result<Self, String> {
        let rest = label
            .strip_prefix("cylinder@")
            .and_then(|s| s.strip_suffix("mm"))
            .ok_or_else(|| format!("障碍圆柱标签格式不符：{label:?}"))?;
        let close = rest
            .find(']')
            .ok_or_else(|| format!("障碍圆柱标签缺少中心括号：{label:?}"))?;
        let (center_part, dims_and_rest) = rest.split_at(close + 1);
        let center = parse_center_label(center_part, label)?;
        let dims = dims_and_rest
            .strip_prefix('r')
            .ok_or_else(|| format!("障碍圆柱标签缺少半径前缀 r：{label:?}"))?;
        let (radius_s, height_s) = dims
            .split_once('h')
            .ok_or_else(|| format!("障碍圆柱标签缺少高度分隔 h：{label:?}"))?;
        let radius_mm = radius_s
            .parse::<f64>()
            .map_err(|_| format!("障碍圆柱半径解析失败：{label:?}"))?;
        let height_mm = height_s
            .parse::<f64>()
            .map_err(|_| format!("障碍圆柱高度解析失败：{label:?}"))?;
        if !radius_mm.is_finite() || !height_mm.is_finite() {
            return Err(format!("障碍圆柱半径/高度不是有限值：{label:?}"));
        }
        Ok(Self::Cylinder {
            center,
            radius_mm,
            height_mm,
        })
    }

    fn to_json_value(&self) -> Value {
        match self {
            Self::Box { center, half_mm } => serde_json::json!({
                "kind": "box",
                "center": center,
                "half_mm": half_mm,
            }),
            Self::Cylinder {
                center,
                radius_mm,
                height_mm,
            } => serde_json::json!({
                "kind": "cylinder",
                "center": center,
                "radius_mm": radius_mm,
                "height_mm": height_mm,
            }),
        }
    }

    fn from_json_value(value: &Value, label: &str) -> Result<Self, String> {
        let obj = expect_object(value, label)?;
        let kind = obj
            .get("kind")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("{label} 缺字符串字段 kind"))?;
        let parsed = match kind {
            "box" => {
                check_keys(obj, &["kind", "center", "half_mm"], label)?;
                let center = parse_f64_array::<3>(
                    obj.get("center")
                        .ok_or_else(|| format!("{label} 缺 center"))?,
                    &format!("{label}.center"),
                )?;
                let half_mm = parse_number(
                    obj.get("half_mm")
                        .ok_or_else(|| format!("{label} 缺 half_mm"))?,
                    &format!("{label}.half_mm"),
                )?;
                Self::Box { center, half_mm }
            }
            "cylinder" => {
                check_keys(obj, &["kind", "center", "radius_mm", "height_mm"], label)?;
                let center = parse_f64_array::<3>(
                    obj.get("center")
                        .ok_or_else(|| format!("{label} 缺 center"))?,
                    &format!("{label}.center"),
                )?;
                let radius_mm = parse_number(
                    obj.get("radius_mm")
                        .ok_or_else(|| format!("{label} 缺 radius_mm"))?,
                    &format!("{label}.radius_mm"),
                )?;
                let height_mm = parse_number(
                    obj.get("height_mm")
                        .ok_or_else(|| format!("{label} 缺 height_mm"))?,
                    &format!("{label}.height_mm"),
                )?;
                Self::Cylinder {
                    center,
                    radius_mm,
                    height_mm,
                }
            }
            other => {
                return Err(format!(
                    "{label} 含未知障碍物 kind {other:?}（仅支持 box/cylinder）"
                ));
            }
        };
        parsed.validate()?;
        Ok(parsed)
    }
}

/// 合成工程快照 v1。
#[derive(Debug, Clone, PartialEq)]
pub struct StudioProjectV1 {
    pub schema_version: u32,
    pub model_id: String,
    pub program_name: String,
    pub obstacles: Vec<ProjectObstacle>,
    pub points: Vec<PointRow>,
}

impl StudioProjectV1 {
    /// 从当前 `Studio` 状态构造快照（仅允许内置合成模型与 Box/Cylinder 障碍）。
    pub fn from_studio(studio: &Studio) -> Result<Self, String> {
        let model = studio.model.as_ref().ok_or("先载入模型（.def）")?;
        if model.model.name != SYNTHETIC_MODEL_ID {
            return Err(format!(
                "模型 {:?} 不是可存档的合成模型 {SYNTHETIC_MODEL_ID:?}（数据政策：不内嵌厂商 .def）",
                model.model.name
            ));
        }
        if model.model.joint_count() != 6 {
            return Err(format!(
                "合成模型应为 6 轴，实得 {} 轴",
                model.model.joint_count()
            ));
        }
        let points = studio.points.as_ref().ok_or("没有点位表：先载入轨迹")?;
        let obstacles = studio
            .obstacles
            .iter()
            .enumerate()
            .map(|(i, ob)| {
                ProjectObstacle::from_obstacle_model(ob)
                    .map_err(|e| format!("第 {i} 个障碍物不可存档：{e}"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let project = Self {
            schema_version: STUDIO_PROJECT_SCHEMA_VERSION,
            model_id: SYNTHETIC_MODEL_ID.to_string(),
            program_name: points.program_name.clone(),
            obstacles,
            points: points.rows.clone(),
        };
        project.validate()?;
        Ok(project)
    }

    /// 全字段严格校验（解析与序列化共用同一判据）。
    pub fn validate(&self) -> Result<(), String> {
        if self.schema_version != STUDIO_PROJECT_SCHEMA_VERSION {
            return Err(format!(
                "不支持的 schema_version：{}（仅支持 {}）",
                self.schema_version, STUDIO_PROJECT_SCHEMA_VERSION
            ));
        }
        if self.model_id != SYNTHETIC_MODEL_ID {
            return Err(format!(
                "不支持的 model_id {:?}（仅支持合成模型 {SYNTHETIC_MODEL_ID:?}）",
                self.model_id
            ));
        }
        let name_check = validate_program_name(&self.program_name);
        if !name_check.valid {
            return Err(format!(
                "程序名 {:?} 不合规：{}；建议改为 {}",
                self.program_name,
                name_check.issues.join("；"),
                super::edit::SUGGESTED_PROGRAM_NAME
            ));
        }
        if self.obstacles.len() > MAX_OBSTACLES {
            return Err(format!(
                "障碍物数量 {} 超过上限 {MAX_OBSTACLES}",
                self.obstacles.len()
            ));
        }
        for (i, ob) in self.obstacles.iter().enumerate() {
            ob.validate()
                .map_err(|e| format!("第 {i} 个障碍物非法：{e}"))?;
        }
        if self.points.is_empty() {
            return Err("点位表至少需要 1 行".to_string());
        }
        if self.points.len() > MAX_POINTS {
            return Err(format!(
                "点位数量 {} 超过上限 {MAX_POINTS}",
                self.points.len()
            ));
        }
        let mut seen = HashSet::new();
        for (i, row) in self.points.iter().enumerate() {
            validate_point_row(row).map_err(|e| format!("第 {i} 行点位非法：{e}"))?;
            if !seen.insert(row.name.clone()) {
                return Err(format!("点位名 {:?} 重复（第 {i} 行）", row.name));
            }
        }
        Ok(())
    }

    /// 结构/名称/程序名精确相等、浮点字段按 `1e-9` 容差相等的比较
    /// （`serde_json` 默认浮点解析可能有 ±1 ulp，不能要求逐 bit 相等）。
    pub fn is_approx_equal(&self, other: &Self) -> bool {
        self.is_approx_equal_tol(other, 1e-9)
    }

    /// 同上，容差可指定。
    pub fn is_approx_equal_tol(&self, other: &Self, tol: f64) -> bool {
        if self.schema_version != other.schema_version
            || self.model_id != other.model_id
            || self.program_name != other.program_name
            || self.obstacles.len() != other.obstacles.len()
            || self.points.len() != other.points.len()
        {
            return false;
        }
        for (a, b) in self.obstacles.iter().zip(other.obstacles.iter()) {
            let ok = match (a, b) {
                (
                    ProjectObstacle::Box {
                        center: ca,
                        half_mm: ha,
                    },
                    ProjectObstacle::Box {
                        center: cb,
                        half_mm: hb,
                    },
                ) => close_slice(ca, cb, tol) && close(*ha, *hb, tol),
                (
                    ProjectObstacle::Cylinder {
                        center: ca,
                        radius_mm: ra,
                        height_mm: hma,
                    },
                    ProjectObstacle::Cylinder {
                        center: cb,
                        radius_mm: rb,
                        height_mm: hmb,
                    },
                ) => close_slice(ca, cb, tol) && close(*ra, *rb, tol) && close(*hma, *hmb, tol),
                _ => false,
            };
            if !ok {
                return false;
            }
        }
        for (a, b) in self.points.iter().zip(other.points.iter()) {
            if a.name != b.name
                || a.move_index != b.move_index
                || a.comment != b.comment
                || !close(a.t_s, b.t_s, tol)
                || !close_slice(&a.joints, &b.joints, tol)
                || !close_slice(&a.tcp, &b.tcp, tol)
                || !close_slice(&a.tcp_wpr, &b.tcp_wpr, tol)
            {
                return false;
            }
        }
        true
    }

    /// 解析并严格校验 JSON 文本（未知字段/未知障碍 kind/未来版本/NaN/超限全拒）。
    pub fn from_json(text: &str) -> Result<Self, String> {
        if text.len() > MAX_PROJECT_JSON_BYTES {
            return Err(format!(
                "工程 JSON 过大：{} 字节（上限 {MAX_PROJECT_JSON_BYTES}）",
                text.len()
            ));
        }
        let value: Value =
            serde_json::from_str(text).map_err(|e| format!("工程 JSON 解析失败：{e}"))?;
        let obj = expect_object(&value, "工程根对象")?;
        check_keys(
            obj,
            &[
                "schema_version",
                "model_id",
                "program_name",
                "obstacles",
                "points",
            ],
            "工程根对象",
        )?;
        let version_u64 = obj
            .get("schema_version")
            .and_then(Value::as_u64)
            .ok_or_else(|| "schema_version 必须是非负整数".to_string())?;
        let version = u32::try_from(version_u64)
            .map_err(|_| format!("schema_version={version_u64} 超出范围"))?;
        if version != STUDIO_PROJECT_SCHEMA_VERSION {
            return Err(format!(
                "不支持的 schema_version：{version}（仅支持 {STUDIO_PROJECT_SCHEMA_VERSION}）"
            ));
        }
        let model_id = obj
            .get("model_id")
            .and_then(Value::as_str)
            .ok_or_else(|| "model_id 必须是字符串".to_string())?
            .to_string();
        let program_name = obj
            .get("program_name")
            .and_then(Value::as_str)
            .ok_or_else(|| "program_name 必须是字符串".to_string())?
            .to_string();
        let obstacles_arr = obj
            .get("obstacles")
            .and_then(Value::as_array)
            .ok_or_else(|| "obstacles 必须是数组".to_string())?;
        let mut obstacles = Vec::with_capacity(obstacles_arr.len());
        for (i, item) in obstacles_arr.iter().enumerate() {
            obstacles.push(ProjectObstacle::from_json_value(
                item,
                &format!("obstacles[{i}]"),
            )?);
        }
        let points_arr = obj
            .get("points")
            .and_then(Value::as_array)
            .ok_or_else(|| "points 必须是数组".to_string())?;
        let mut points = Vec::with_capacity(points_arr.len());
        for (i, item) in points_arr.iter().enumerate() {
            points.push(point_row_from_json(item, i)?);
        }
        let project = Self {
            schema_version: version,
            model_id,
            program_name,
            obstacles,
            points,
        };
        project.validate()?;
        Ok(project)
    }

    /// 校验并序列化为 pretty JSON 文本。
    pub fn to_json(&self) -> Result<String, String> {
        self.validate()?;
        let obstacles: Vec<Value> = self
            .obstacles
            .iter()
            .map(ProjectObstacle::to_json_value)
            .collect();
        let points: Vec<Value> = self.points.iter().map(point_row_to_json).collect();
        let value = serde_json::json!({
            "schema_version": self.schema_version,
            "model_id": self.model_id,
            "program_name": self.program_name,
            "obstacles": obstacles,
            "points": points,
        });
        serde_json::to_string_pretty(&value).map_err(|e| format!("工程 JSON 序列化失败：{e}"))
    }

    /// 还原障碍物模型列表（Box/Cylinder 走现有 BVH 构造）。
    pub fn to_obstacles(&self) -> Result<Vec<ObstacleModel>, String> {
        self.validate()?;
        self.obstacles
            .iter()
            .enumerate()
            .map(|(i, ob)| {
                ob.to_obstacle_model()
                    .map_err(|e| format!("第 {i} 个障碍物还原失败：{e}"))
            })
            .collect()
    }

    /// 还原干净的点位表（baseline = 当前快照，无 undo/redo 历史）。
    pub fn to_point_table(&self) -> Result<PointTable, String> {
        self.validate()?;
        PointTable::from_rows(self.program_name.clone(), self.points.clone())
            .map_err(|e| format!("点位表还原失败：{e}"))
    }
}

fn expect_object<'a>(value: &'a Value, what: &str) -> Result<&'a Map<String, Value>, String> {
    value
        .as_object()
        .ok_or_else(|| format!("{what} 必须是 JSON 对象"))
}

fn check_keys(obj: &Map<String, Value>, allowed: &[&str], what: &str) -> Result<(), String> {
    for key in obj.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(format!("{what} 含未知字段 {key:?}"));
        }
    }
    for key in allowed {
        if !obj.contains_key(*key) {
            return Err(format!("{what} 缺字段 {key:?}"));
        }
    }
    Ok(())
}

fn parse_number(value: &Value, label: &str) -> Result<f64, String> {
    let x = value
        .as_f64()
        .ok_or_else(|| format!("{label} 必须是数字"))?;
    if !x.is_finite() {
        return Err(format!("{label} 必须是有限数（NaN/Inf 不允许）"));
    }
    Ok(x)
}

fn parse_f64_array<const N: usize>(value: &Value, label: &str) -> Result<[f64; N], String> {
    let arr = value
        .as_array()
        .ok_or_else(|| format!("{label} 必须是数组"))?;
    if arr.len() != N {
        return Err(format!("{label} 长度必须为 {N}，实得 {}", arr.len()));
    }
    let mut out = [0.0f64; N];
    for (i, item) in arr.iter().enumerate() {
        out[i] = parse_number(item, &format!("{label}[{i}]"))?;
    }
    Ok(out)
}

fn point_row_to_json(row: &PointRow) -> Value {
    serde_json::json!({
        "name": row.name,
        "move_index": row.move_index,
        "t_s": row.t_s,
        "joints": row.joints,
        "tcp": row.tcp,
        "tcp_wpr": row.tcp_wpr,
        "comment": row.comment,
    })
}

fn point_row_from_json(value: &Value, index: usize) -> Result<PointRow, String> {
    let label = format!("points[{index}]");
    let obj = expect_object(value, &label)?;
    check_keys(
        obj,
        &[
            "name",
            "move_index",
            "t_s",
            "joints",
            "tcp",
            "tcp_wpr",
            "comment",
        ],
        &label,
    )?;
    let name = obj
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{label}.name 必须是字符串"))?
        .to_string();
    let move_index = usize::try_from(
        obj.get("move_index")
            .and_then(Value::as_u64)
            .ok_or_else(|| format!("{label}.move_index 必须是非负整数"))?,
    )
    .map_err(|_| format!("{label}.move_index 超出 usize 范围"))?;
    let t_s = parse_number(
        obj.get("t_s").ok_or_else(|| format!("{label} 缺 t_s"))?,
        &format!("{label}.t_s"),
    )?;
    let joints = parse_f64_array::<6>(
        obj.get("joints")
            .ok_or_else(|| format!("{label} 缺 joints"))?,
        &format!("{label}.joints"),
    )?;
    let tcp = parse_f64_array::<3>(
        obj.get("tcp").ok_or_else(|| format!("{label} 缺 tcp"))?,
        &format!("{label}.tcp"),
    )?;
    let tcp_wpr = parse_f64_array::<3>(
        obj.get("tcp_wpr")
            .ok_or_else(|| format!("{label} 缺 tcp_wpr"))?,
        &format!("{label}.tcp_wpr"),
    )?;
    let comment = obj
        .get("comment")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{label}.comment 必须是字符串"))?
        .to_string();
    Ok(PointRow {
        name,
        move_index,
        t_s,
        joints,
        tcp,
        tcp_wpr,
        comment,
    })
}

fn parse_center_label(center_part: &str, full_label: &str) -> Result<[f64; 3], String> {
    let inner = center_part
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .ok_or_else(|| format!("障碍标签中心括号格式不符：{full_label:?}"))?;
    let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
    if parts.len() != 3 {
        return Err(format!("障碍标签中心必须有 3 个坐标：{full_label:?}"));
    }
    let mut center = [0.0f64; 3];
    for (i, part) in parts.iter().enumerate() {
        let v = part
            .parse::<f64>()
            .map_err(|_| format!("障碍标签中心[{i}] 解析失败：{full_label:?}"))?;
        if !v.is_finite() {
            return Err(format!("障碍标签中心[{i}] 不是有限值：{full_label:?}"));
        }
        center[i] = v;
    }
    Ok(center)
}

fn close(a: f64, b: f64, tol: f64) -> bool {
    a == b
        || (a.is_finite() && b.is_finite() && (a - b).abs() <= tol * (1.0 + a.abs().max(b.abs())))
}

fn close_slice(a: &[f64], b: &[f64], tol: f64) -> bool {
    a.len() == b.len() && a.iter().zip(b.iter()).all(|(x, y)| close(*x, *y, tol))
}

fn validate_center(label: &str, center: [f64; 3]) -> Result<(), String> {
    if !center.iter().all(|v| v.is_finite()) {
        return Err(format!("{label} 中心必须是有限值：{center:?}"));
    }
    if let Some((axis, v)) = center
        .iter()
        .enumerate()
        .find(|(_, v)| v.abs() > MAX_COORD_MM)
    {
        return Err(format!(
            "{label} 中心[{axis}]={v} 超出上界 ±{MAX_COORD_MM}mm"
        ));
    }
    Ok(())
}

fn validate_dim(label: &str, value: f64) -> Result<(), String> {
    if !value.is_finite() {
        return Err(format!("{label} 必须是有限值，实得 {value}"));
    }
    if value <= 0.0 {
        return Err(format!("{label} 必须 > 0，实得 {value}"));
    }
    if value > MAX_OBSTACLE_DIM_MM {
        return Err(format!("{label}={value} 超过上界 {MAX_OBSTACLE_DIM_MM}mm"));
    }
    Ok(())
}

fn validate_point_row(row: &PointRow) -> Result<(), String> {
    validate_point_name(&row.name)?;
    if !row.t_s.is_finite() || row.t_s < 0.0 {
        return Err(format!(
            "点位 {} 的 t_s 必须是非负有限值：{}",
            row.name, row.t_s
        ));
    }
    if !row.joints.iter().all(|v| v.is_finite()) {
        return Err(format!("点位 {} 的 joints 含非有限值", row.name));
    }
    if !row.tcp.iter().all(|v| v.is_finite()) {
        return Err(format!("点位 {} 的 tcp 含非有限值", row.name));
    }
    if let Some((i, v)) = row
        .tcp
        .iter()
        .enumerate()
        .find(|(_, v)| v.abs() > MAX_COORD_MM)
    {
        return Err(format!(
            "点位 {} 的 tcp[{i}]={v} 超出上界 ±{MAX_COORD_MM}mm",
            row.name
        ));
    }
    if !row.tcp_wpr.iter().all(|v| v.is_finite()) {
        return Err(format!("点位 {} 的 tcp_wpr 含非有限值", row.name));
    }
    if let Some((i, v)) = row
        .tcp_wpr
        .iter()
        .enumerate()
        .find(|(_, v)| v.abs() > MAX_ANGLE_DEG)
    {
        return Err(format!(
            "点位 {} 的 tcp_wpr[{i}]={v} 超出上界 ±{MAX_ANGLE_DEG}°",
            row.name
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::studio::{Studio, StudioOp, TeachingTemplateId};
    use rgx_geom::TriMesh;

    fn demo_studio() -> Studio {
        let mut s = Studio::new();
        s.load_template(TeachingTemplateId::SafeHandling)
            .expect("template");
        s.apply_ops(&[
            StudioOp::ClearObstacles,
            StudioOp::AddBoxObstacle {
                center: [-380.0, 0.0, 150.0],
                half_mm: 25.0,
            },
            StudioOp::AddCylinderObstacle {
                center: [-240.0, 0.0, 140.0],
                radius_mm: 45.0,
                height_mm: 12.0,
            },
            StudioOp::GenRectPath {
                center: [-300.0, 0.0, 200.0],
                width_mm: 100.0,
                height_mm: 100.0,
            },
        ])
        .expect("demo ops");
        s
    }

    type MutateCase = (&'static str, Box<dyn Fn(&mut Value)>, &'static str);

    fn temp_path(tag: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "rgx-issue146-{}-{tag}.rgxproj.json",
            std::process::id()
        ))
    }

    fn labels(s: &Studio) -> Vec<String> {
        s.obstacles.iter().map(|o| o.label().to_string()).collect()
    }

    fn edit_table(s: &Studio) -> Option<(Vec<PointRow>, String)> {
        s.points
            .as_ref()
            .map(|p| (p.rows.clone(), p.program_name.clone()))
    }

    #[test]
    fn project_roundtrip_preserves_model_obstacles_points_and_program() {
        let src = demo_studio();
        let project = StudioProjectV1::from_studio(&src).expect("from studio");
        assert_eq!(project.schema_version, 1);
        assert_eq!(project.model_id, SYNTHETIC_MODEL_ID);
        assert_eq!(project.obstacles.len(), 2);
        assert_eq!(
            project.points.len(),
            src.points.as_ref().unwrap().rows.len()
        );

        let text = project.to_json().expect("to json");
        assert!(text.contains("\"schema_version\": 1"));
        // 数据政策：不内嵌厂商 def / 网格。
        assert!(!text.contains("RobotCad"));
        assert!(!text.contains("UnitLink"));
        assert!(!text.contains(".def"));
        let parsed = StudioProjectV1::from_json(&text).expect("from json");
        assert!(
            parsed.is_approx_equal(&project),
            "JSON 往返逐字段一致（浮点 ±1ulp 容差）"
        );
        assert!(
            parsed.is_approx_equal_tol(&project, 1e-12),
            "容差应远小于 1e-9"
        );

        let path = temp_path("roundtrip");
        let _ = std::fs::remove_file(&path);
        src.export_project_json(&path).expect("export file");
        let mut loaded = Studio::new();
        loaded.load_project_json(&path).expect("load file");
        let _ = std::fs::remove_file(&path);

        assert_eq!(
            loaded.model.as_ref().map(|m| m.model.name.as_str()),
            Some(SYNTHETIC_MODEL_ID)
        );
        assert_eq!(labels(&loaded), labels(&src));
        let reloaded = StudioProjectV1::from_studio(&loaded).expect("re-export");
        assert!(
            reloaded.is_approx_equal(&project),
            "重载后的障碍/点位行/程序名与源一致"
        );
        assert_eq!(
            edit_table(&loaded).map(|(_, name)| name),
            edit_table(&src).map(|(_, name)| name),
            "程序名精确一致"
        );
        assert_eq!(loaded.op_undo_depth(), 0);
        assert_eq!(loaded.op_redo_depth(), 0);
        assert!(
            loaded
                .points
                .as_ref()
                .is_some_and(|p| p.export_diff_lines().is_empty()),
            "载入后 baseline 应为当前快照（无幽灵 diff）"
        );
        let reexport_text = loaded.export_project_json_text().expect("re-json");
        let reexport = StudioProjectV1::from_json(&reexport_text).expect("re-parse");
        assert!(reexport.is_approx_equal(&project));
    }

    #[test]
    fn project_json_rejects_future_version_unknown_fields_and_kinds() {
        let base_text = StudioProjectV1::from_studio(&demo_studio())
            .unwrap()
            .to_json()
            .unwrap();

        let v2 = base_text.replacen("\"schema_version\": 1", "\"schema_version\": 2", 1);
        assert_ne!(v2, base_text);
        let err = StudioProjectV1::from_json(&v2).unwrap_err();
        assert!(err.contains("schema_version"), "{err}");

        let unknown_top = base_text.replacen("{", "{ \"extra\": 1,", 1);
        let err = StudioProjectV1::from_json(&unknown_top).unwrap_err();
        assert!(err.contains("未知字段"), "{err}");

        let base_value: Value = serde_json::from_str(&base_text).unwrap();
        let cases: Vec<MutateCase> = vec![
            (
                "obstacle unknown field",
                Box::new(|v| {
                    v["obstacles"][0]["extra"] = serde_json::json!(1);
                }),
                "未知字段",
            ),
            (
                "obstacle missing field",
                Box::new(|v| {
                    v["obstacles"][0].as_object_mut().unwrap().remove("half_mm");
                }),
                "缺字段",
            ),
            (
                "obstacle unknown kind",
                Box::new(|v| {
                    v["obstacles"][0]["kind"] = serde_json::json!("mesh");
                }),
                "未知障碍物",
            ),
            (
                "point unknown field",
                Box::new(|v| {
                    v["points"][0]["extra"] = serde_json::json!(1);
                }),
                "未知字段",
            ),
            (
                "point missing field",
                Box::new(|v| {
                    v["points"][0].as_object_mut().unwrap().remove("comment");
                }),
                "缺字段",
            ),
            (
                "top missing field",
                Box::new(|v| {
                    v.as_object_mut().unwrap().remove("program_name");
                }),
                "缺字段",
            ),
            (
                "model id mismatch",
                Box::new(|v| {
                    v["model_id"] = serde_json::json!("VENDOR-X");
                }),
                "model_id",
            ),
        ];
        for (name, mutate, needle) in cases {
            let mut v = base_value.clone();
            mutate(&mut v);
            let text = v.to_string();
            let err =
                StudioProjectV1::from_json(&text).expect_err(&format!("case {name} 必须拒绝"));
            assert!(
                err.contains(needle),
                "{name}: 期望含 {needle:?}，实得 {err}"
            );
        }
    }

    #[test]
    fn project_json_rejects_nan_oversized_and_bad_rows() {
        let base_value: Value = serde_json::from_str(
            &StudioProjectV1::from_studio(&demo_studio())
                .unwrap()
                .to_json()
                .unwrap(),
        )
        .unwrap();
        let cases: Vec<MutateCase> = vec![
            (
                "oversized half_mm",
                Box::new(|v| {
                    v["obstacles"][0]["half_mm"] = serde_json::json!(1e9);
                }),
                "超过上界",
            ),
            (
                "oversized center",
                Box::new(|v| {
                    v["obstacles"][0]["center"] = serde_json::json!([1e9, 0.0, 0.0]);
                }),
                "超出上界",
            ),
            (
                "zero radius",
                Box::new(|v| {
                    v["obstacles"][1]["radius_mm"] = serde_json::json!(0.0);
                }),
                "必须 > 0",
            ),
            (
                "nan as string",
                Box::new(|v| {
                    v["points"][0]["t_s"] = serde_json::json!("NaN");
                }),
                "必须是数字",
            ),
            (
                "oversized tcp",
                Box::new(|v| {
                    v["points"][0]["tcp"] = serde_json::json!([1e9, 0.0, 0.0]);
                }),
                "超出上界",
            ),
            (
                "oversized angle",
                Box::new(|v| {
                    v["points"][0]["tcp_wpr"] = serde_json::json!([4000.0, 0.0, 0.0]);
                }),
                "超出上界",
            ),
            (
                "duplicate point name",
                Box::new(|v| {
                    let name = v["points"][0]["name"].clone();
                    v["points"][1]["name"] = name;
                }),
                "重复",
            ),
            (
                "invalid program name",
                Box::new(|v| {
                    v["program_name"] = serde_json::json!("_BAD_NAME");
                }),
                "不合规",
            ),
            (
                "empty points",
                Box::new(|v| {
                    v["points"] = serde_json::json!([]);
                }),
                "至少需要 1 行",
            ),
            (
                "too many obstacles",
                Box::new(|v| {
                    let ob = v["obstacles"][0].clone();
                    v["obstacles"] = Value::Array(vec![ob; MAX_OBSTACLES + 1]);
                }),
                "超过上限",
            ),
        ];
        for (name, mutate, needle) in cases {
            let mut v = base_value.clone();
            mutate(&mut v);
            let err = StudioProjectV1::from_json(&v.to_string())
                .expect_err(&format!("case {name} 必须拒绝"));
            assert!(
                err.contains(needle),
                "{name}: 期望含 {needle:?}，实得 {err}"
            );
        }
        // 非法 JSON / 非法字面量 NaN / 程序层 NaN。
        let err = StudioProjectV1::from_json("{ not json").unwrap_err();
        assert!(err.contains("解析失败"), "{err}");
        let err = StudioProjectV1::from_json("{\"schema_version\":NaN}").unwrap_err();
        assert!(err.contains("解析失败"), "{err}");
        let mut project = StudioProjectV1::from_studio(&demo_studio()).unwrap();
        project.points[0].joints[0] = f64::NAN;
        let err = project.validate().unwrap_err();
        assert!(err.contains("非有限"), "{err}");
        project.points[0].joints[0] = 0.0;
        project.points[0].name = "   ".to_string();
        assert!(project.validate().is_err());
    }

    #[test]
    fn project_load_failure_is_atomic_with_zero_pollution() {
        let valid_text = StudioProjectV1::from_studio(&demo_studio())
            .unwrap()
            .to_json()
            .unwrap();
        let mut s = Studio::new();
        s.load_project_json_text(&valid_text).expect("initial load");
        s.apply_ops(&[StudioOp::AddBoxObstacle {
            center: [1200.0, 0.0, 300.0],
            half_mm: 20.0,
        }])
        .expect("seed transaction");
        assert_eq!(s.op_undo_depth(), 1);
        let stable_obstacles = labels(&s);
        let stable_edit = edit_table(&s);
        let stable_undo = s.op_undo_depth();
        let stable_redo = s.op_redo_depth();
        let stable_joints = s.joints.clone();
        let stable_diff = s.export_diff_lines();
        let stable_model = s.model.as_ref().map(|m| m.model.name.clone());

        let future = valid_text.replacen("\"schema_version\": 1", "\"schema_version\": 2", 1);
        let unknown = valid_text.replacen("{", "{ \"unknown\": 1,", 1);
        let mut huge_value: Value = serde_json::from_str(&valid_text).unwrap();
        huge_value["obstacles"][0]["half_mm"] = serde_json::json!(1e9);
        let huge = huge_value.to_string();
        let bad_inputs: Vec<(&str, String)> = vec![
            ("bad json", "{ broken".to_string()),
            ("future schema", future),
            ("unknown field", unknown),
            ("oversized dim", huge),
        ];
        for (name, bad) in bad_inputs {
            assert!(
                s.load_project_json_text(&bad).is_err(),
                "负面用例 {name} 必须拒绝"
            );
            assert_eq!(labels(&s), stable_obstacles, "{name}: obstacles 污染");
            assert_eq!(edit_table(&s), stable_edit, "{name}: edit_table 污染");
            assert_eq!(s.op_undo_depth(), stable_undo, "{name}: op_undo_depth 污染");
            assert_eq!(s.op_redo_depth(), stable_redo, "{name}: op_redo_depth 污染");
            assert_eq!(s.joints, stable_joints, "{name}: joints 污染");
            assert_eq!(s.export_diff_lines(), stable_diff, "{name}: diff 污染");
            assert_eq!(
                s.model.as_ref().map(|m| m.model.name.clone()),
                stable_model,
                "{name}: model 污染"
            );
        }
    }

    #[test]
    fn project_export_rejects_vendor_model_and_non_box_cylinder_obstacles() {
        let mut s = demo_studio();
        s.model.as_mut().unwrap().model.name = "M-10iA 12".to_string();
        let err = StudioProjectV1::from_studio(&s).unwrap_err();
        assert!(err.contains("合成模型"), "{err}");
        assert!(s.export_project_json_text().is_err());

        s.model.as_mut().unwrap().model.name = SYNTHETIC_MODEL_ID.to_string();
        let mesh = TriMesh::new(
            vec![[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]],
            vec![[0, 1, 2]],
        )
        .expect("mesh");
        s.obstacles
            .push(crate::studio::ObstacleModel::from_mesh("custom mesh", mesh).expect("obstacle"));
        let err = StudioProjectV1::from_studio(&s).unwrap_err();
        assert!(err.contains("不可存档"), "{err}");
    }
}
