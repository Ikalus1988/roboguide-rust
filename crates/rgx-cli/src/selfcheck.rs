//! 本体自碰撞子命令：`rgx selfcheck <program.ls> --model <M> --robot-mesh <rig.json>`。
//!
//! 单独成模块而不是塞进 `kin_plan`：这样 CLI 主文件的改动面只有「一行 mod + 一行分发」，
//! 逻辑集中在这里可整体 review。
//!
//! rig.json（连杆网格 ↔ 关节绑定；真机连杆网格属厂商数据，不入库）：
//!
//! ```json
//! { "links": [
//!     {"link_index": 1, "mesh": {"file": "axis1.stl"}},
//!     {"link_index": 2, "mesh": {"triangle_soup": [[[0,0,0],[1,0,0],[0,1,0]]]},
//!      "local": {"translate": [10, 0, 0]}}
//! ]}
//! ```
//!
//! `link_index` = `rgx_kin::fk::Chain::frames` 的下标（0=LinkBase, 1..6=Axis1..6, 7=FacePlate）。

use std::path::Path;
use std::process::ExitCode;

use rgx_geom::{LinkMesh, RobotMesh, SelfCollisionOptions, Transform, TriMesh};

/// 一块连杆的规格。
pub(crate) struct RigSpec {
    pub(crate) link_index: usize,
    pub(crate) mesh: TriMesh,
    pub(crate) local: Transform,
}

/// 读 rig.json。
pub(crate) fn load_rig(path: &Path) -> Result<Vec<RigSpec>, String> {
    let text =
        std::fs::read_to_string(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    let doc: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("INVALID {}: {e}", path.display()))?;
    let base_dir = path.parent().unwrap_or_else(|| Path::new("."));
    let root = doc
        .as_object()
        .ok_or_else(|| format!("{}: rig JSON top-level must be an object", path.display()))?;
    let links = root
        .get("links")
        .and_then(|l| l.as_array())
        .ok_or_else(|| format!("{}: 'links' must be an array", path.display()))?;
    let mut out = Vec::with_capacity(links.len());
    for (idx, item) in links.iter().enumerate() {
        let item_obj = item
            .as_object()
            .ok_or_else(|| format!("link {idx}: must be a JSON object"))?;
        let link_index = item_obj
            .get("link_index")
            .and_then(|v| v.as_u64())
            .ok_or_else(|| format!("link {idx}: missing 'link_index'"))?
            as usize;
        let mesh_spec = item_obj
            .get("mesh")
            .ok_or_else(|| format!("link {idx}: missing 'mesh'"))?
            .as_object()
            .ok_or_else(|| format!("link {idx}: 'mesh' must be a JSON object"))?;
        let file = match mesh_spec.get("file") {
            None | Some(serde_json::Value::Null) => None,
            Some(v) => {
                let s = v
                    .as_str()
                    .ok_or_else(|| format!("link {idx}: mesh.file must be a non-empty string"))?;
                if s.trim().is_empty() {
                    return Err(format!("link {idx}: mesh.file must be a non-empty string"));
                }
                Some(s)
            }
        };
        let soup = match mesh_spec.get("triangle_soup") {
            None | Some(serde_json::Value::Null) => None,
            Some(v) if v.is_array() => Some(v),
            Some(_) => {
                return Err(format!(
                    "link {idx}: mesh.triangle_soup must be an array of triangles"
                ));
            }
        };
        // 存在就做 shape 校验，避免 file 有效时坏的 triangle_soup 被静默忽略。
        let parsed_soup = match soup {
            Some(v) => {
                Some(parse_triangle_soup(v).map_err(|e| format!("link {idx} triangle_soup: {e}"))?)
            }
            None => None,
        };
        let mesh = if let Some(file) = file {
            let mesh_path = base_dir.join(file);
            rgx_geom::import_path(&mesh_path, &rgx_geom::ImportOptions::default())
                .map_err(|e| format!("link {idx} ({}): {e}", mesh_path.display()))?
                .mesh
        } else if let Some(tris) = parsed_soup {
            rgx_geom::link_from_soup(link_index, &tris)
                .map_err(|e| format!("link {idx}: {e}"))?
                .mesh
        } else {
            return Err(format!(
                "link {idx}: mesh needs 'file' (stl/obj) or 'triangle_soup'"
            ));
        };
        let local = parse_local(item_obj.get("local"), idx)?;
        out.push(RigSpec {
            link_index,
            mesh,
            local,
        });
    }
    if out.is_empty() {
        return Err(format!("{}: 'links' is empty", path.display()));
    }
    Ok(out)
}

/// 解析 `local`：`translate`（mm）、`wpr_deg`（FANUC XYZWPR 口径的旋转）、
/// `scale`（等比例）。三者按 `T · R · S` 顺序复合——导出件常见的是「先缩放、再翻轴系、最后偏移」。
fn parse_local(loc: Option<&serde_json::Value>, idx: usize) -> Result<Transform, String> {
    let Some(loc) = loc else {
        return Ok(Transform::identity());
    };
    if loc.is_null() {
        return Ok(Transform::identity());
    }
    let obj = loc
        .as_object()
        .ok_or_else(|| format!("link {idx}: local must be a JSON object"))?;
    let mut out = Transform::identity();
    match obj.get("scale") {
        None | Some(serde_json::Value::Null) => {}
        Some(v) => {
            let s = v
                .as_f64()
                .ok_or_else(|| format!("link {idx}: local.scale must be a positive number"))?;
            if !s.is_finite() || s <= 0.0 {
                return Err(format!("link {idx}: local.scale must be a positive number"));
            }
            out = Transform::from_parts([[s, 0.0, 0.0], [0.0, s, 0.0], [0.0, 0.0, s]], [0.0; 3])
                .map_err(|e| format!("link {idx}: {e}"))?;
        }
    }
    match obj.get("wpr_deg") {
        None | Some(serde_json::Value::Null) => {}
        Some(v) => {
            let w = v.as_array().ok_or_else(|| {
                format!("link {idx}: local.wpr_deg must be an array of 3 finite numbers")
            })?;
            if w.len() != 3 {
                return Err(format!("link {idx}: local.wpr_deg needs 3 numbers (W,P,R)"));
            }
            let mut a = [0.0f64; 3];
            for (k, v) in w.iter().enumerate() {
                let x = v
                    .as_f64()
                    .ok_or_else(|| format!("link {idx}: local.wpr_deg must be finite numbers"))?;
                if !x.is_finite() {
                    return Err(format!("link {idx}: local.wpr_deg must be finite numbers"));
                }
                a[k] = x;
            }
            let rot = Transform::from_wpr_deg(a[0], a[1], a[2])
                .map_err(|e| format!("link {idx}: {e}"))?;
            out = out.compose(&rot);
        }
    }
    match obj.get("translate") {
        None | Some(serde_json::Value::Null) => {}
        Some(v) => {
            let t = v.as_array().ok_or_else(|| {
                format!("link {idx}: local.translate must be an array of 3 finite numbers")
            })?;
            if t.len() != 3 {
                return Err(format!("link {idx}: local.translate needs 3 numbers"));
            }
            let mut tr = [0.0f64; 3];
            for (k, v) in t.iter().enumerate() {
                let x = v
                    .as_f64()
                    .ok_or_else(|| format!("link {idx}: local.translate must be finite numbers"))?;
                if !x.is_finite() {
                    return Err(format!(
                        "link {idx}: local.translate must be finite numbers"
                    ));
                }
                tr[k] = x;
            }
            let trn = Transform::from_translation(tr).map_err(|e| format!("link {idx}: {e}"))?;
            out = trn.compose(&out);
        }
    }
    Ok(out)
}

fn parse_triangle_soup(v: &serde_json::Value) -> Result<Vec<rgx_geom::Triangle>, String> {
    let arr = v
        .as_array()
        .ok_or("triangle_soup must be an array of triangles")?;
    let mut out = Vec::with_capacity(arr.len());
    for (i, tri) in arr.iter().enumerate() {
        let pts = tri.as_array().ok_or("triangle must be 3 points")?;
        if pts.len() != 3 {
            return Err(format!("triangle {i} needs 3 points"));
        }
        let mut t = [[0.0f64; 3]; 3];
        for (k, p) in pts.iter().enumerate() {
            let xyz = p.as_array().ok_or("point must be [x,y,z]")?;
            if xyz.len() != 3 {
                return Err(format!("triangle {i} point {k} needs 3 coordinates"));
            }
            for (c, x) in xyz.iter().enumerate() {
                let v = x.as_f64().ok_or("coordinate must be a number")?;
                if !v.is_finite() {
                    return Err(format!(
                        "triangle {i} point {k} coordinate {c} must be finite"
                    ));
                }
                t[k][c] = v;
            }
        }
        out.push(t);
    }
    Ok(out)
}

/// `rgx selfcheck <program.ls|moves.json> --model <M> --robot-mesh <rig.json>
///  [--dt ms] [--gap mm] [--check-adjacent] [--assume-seconds d] [--json]`
pub fn run(spec: &Path, args: &[&str]) -> ExitCode {
    let mut model_spec: Option<&str> = None;
    let mut rig_path: Option<&str> = None;
    let mut dt_ms = 50.0_f64;
    let mut gap = 0.0_f64;
    let mut check_adjacent = false;
    let mut assume_seconds: Option<f64> = None;
    let mut json = false;
    let mut i = 0usize;
    while i < args.len() {
        match args[i] {
            "--model" | "-m" => {
                i += 1;
                match args.get(i) {
                    Some(v) => model_spec = Some(v),
                    None => {
                        eprintln!("--model needs a value");
                        return ExitCode::from(2);
                    }
                }
            }
            "--robot-mesh" => {
                i += 1;
                match args.get(i) {
                    Some(v) => rig_path = Some(v),
                    None => {
                        eprintln!("--robot-mesh needs a rig.json path");
                        return ExitCode::from(2);
                    }
                }
            }
            "--dt" => {
                i += 1;
                match args.get(i).and_then(|s| s.parse::<f64>().ok()) {
                    Some(v) => dt_ms = v,
                    None => {
                        eprintln!("--dt needs milliseconds");
                        return ExitCode::from(2);
                    }
                }
            }
            "--gap" => {
                i += 1;
                match args.get(i).and_then(|s| s.parse::<f64>().ok()) {
                    Some(v) => gap = v,
                    None => {
                        eprintln!("--gap needs mm");
                        return ExitCode::from(2);
                    }
                }
            }
            "--check-adjacent" => check_adjacent = true,
            "--assume-seconds" => {
                i += 1;
                match args.get(i).and_then(|s| s.parse::<f64>().ok()) {
                    Some(v) => assume_seconds = Some(v),
                    None => {
                        eprintln!("--assume-seconds needs a number");
                        return ExitCode::from(2);
                    }
                }
            }
            "--json" => json = true,
            other => {
                eprintln!("unknown flag {other}");
                eprintln!(
                    "usage: rgx selfcheck <program.ls|moves.json> --model <label|def> \
                     --robot-mesh <rig.json> [--dt ms] [--gap mm] [--check-adjacent] \
                     [--assume-seconds d] [--json]"
                );
                return ExitCode::from(2);
            }
        }
        i += 1;
    }
    if !dt_ms.is_finite() || dt_ms <= 0.0 {
        eprintln!("--dt 必须是有限正数（毫秒，> 0），got {dt_ms}");
        return ExitCode::from(2);
    }
    if !gap.is_finite() || gap < 0.0 {
        eprintln!("--gap 必须是有限非负数（mm，>= 0），got {gap}");
        return ExitCode::from(2);
    }
    if let Some(v) = assume_seconds
        && (!v.is_finite() || v <= 0.0)
    {
        eprintln!("--assume-seconds 必须是有限正数（秒，> 0），got {v}");
        return ExitCode::from(2);
    }
    let Some(model_spec) = model_spec else {
        eprintln!("rgx selfcheck 需要 --model（要用 FK 把连杆摆到世界系）");
        return ExitCode::from(2);
    };
    let Some(rig_path) = rig_path else {
        eprintln!("rgx selfcheck 需要 --robot-mesh <rig.json>（连杆网格 ↔ 关节绑定）");
        return ExitCode::from(2);
    };

    let model = match crate::kin_resolve_model(model_spec) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    let rig = match load_rig(Path::new(rig_path)) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    let (moves, notes, unresolved) = match crate::load_moves(spec, assume_seconds, Some(&model)) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    for note in &notes {
        println!("note: {note}");
    }
    for u in &unresolved {
        let at = match u.line_no {
            Some(n) => format!("line {n}"),
            None => "line ?".to_string(),
        };
        println!("unresolved: {at}: {} ({})", u.raw, u.reason);
    }

    // 逐段采样，并保证每个采样都有 joints（L/C 段用 IK 补，种子取上一段末端）。
    // 采样口径与 `rgx check` 共用（program::sample_program）——同一程序两条命令两个结论
    // 的病根就是采样口径分叉。
    let dt_s = dt_ms / 1000.0;
    if !dt_s.is_finite() || dt_s <= 0.0 {
        eprintln!("--dt must be a positive number of milliseconds");
        return ExitCode::from(2);
    }
    let sampled = match crate::program::sample_program(&model, &moves, dt_s) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    let ik_filled = sampled.ik_filled;
    let mut chains: Vec<Vec<[[f64; 4]; 4]>> = Vec::new();
    for s in &sampled.samples {
        if let Some(j) = s.joints {
            match rgx_kin::fk::forward(&model, &j) {
                Ok(c) => chains.push(c.frames),
                Err(e) => {
                    eprintln!("FK failed: {e}");
                    return ExitCode::FAILURE;
                }
            }
        }
    }
    if chains.is_empty() {
        eprintln!("no samples to check");
        return ExitCode::FAILURE;
    }

    let robot = RobotMesh::new(
        rig.iter()
            .map(|s| LinkMesh::with_local(s.link_index, clone_mesh(&s.mesh), s.local))
            .collect(),
    );
    let options = SelfCollisionOptions {
        gap,
        check_adjacent,
    };
    let report = match robot.check(&chains, options) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("self-collision failed: {e}");
            return ExitCode::FAILURE;
        }
    };

    if json {
        let out = serde_json::json!({
            "program": spec.display().to_string(),
            "model": model.name,
            "robot_mesh": rig_path,
            "samples": report.samples,
            "pairs_checked": report.pairs_checked,
            "links_with_mesh": report.links_with_mesh,
            "missing_links": report.missing_links,
            "frames_missing_link": report.frames_missing_link,
            "gap_mm": gap,
            "check_adjacent": check_adjacent,
            "ik_filled_samples": ik_filled,
            "clear": report.is_clear(),
            // 取值在控制器（PR/偏移）而被跳过的运动语句：结论只覆盖剩下那些条。
            "unresolved": unresolved.iter().map(|u| serde_json::json!({
                "line": u.line_no, "raw": u.raw, "reason": u.reason,
            })).collect::<Vec<_>>(),
            "hits": report.hits.iter().map(|h| serde_json::json!({
                "a_link": h.a_link, "b_link": h.b_link,
                "samples": h.samples, "first_sample": h.first_sample,
                "first_kind": h.first_kind,
            })).collect::<Vec<_>>(),
        });
        println!("{out}");
    } else {
        println!(
            "selfcheck: model={} rig={} samples={} pairs_checked={} gap={gap}mm{}",
            model.name,
            rig_path,
            report.samples,
            report.pairs_checked,
            if check_adjacent {
                " (含相邻节)"
            } else {
                ""
            }
        );
        println!(
            "  有网格的节 = {:?}；缺网格的节 = {:?}；帧不足次数 = {}",
            report.links_with_mesh, report.missing_links, report.frames_missing_link
        );
        if ik_filled > 0 {
            println!("  其中 {ik_filled} 个采样的关节角由 IK 补出（L/C 段），种子取上一段末端");
        }
        if report.is_clear() {
            println!("  CONTINUOUS (本体无干涉)");
        } else {
            println!("  本体干涉 {} 对：", report.hits.len());
            for h in report.hits.iter().take(10) {
                println!(
                    "    link {} ↔ {}：{} 个采样撞过（首次 sample {}，{}）",
                    h.a_link, h.b_link, h.samples, h.first_sample, h.first_kind
                );
            }
        }
        println!(
            "  note: FK 未与 ROBOGUIDE 校准（issue #2 S4）⇒ 结论只意味着「这套运动学下{}」",
            if report.is_clear() {
                "无干涉"
            } else {
                "有干涉，且真实机型可能不同"
            }
        );
    }

    if report.is_clear() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// `TriMesh` 没有 Clone（借用式 API），按顶点/索引重建一份。
pub(crate) fn clone_mesh(mesh: &TriMesh) -> TriMesh {
    TriMesh::new(mesh.vertices().to_vec(), mesh.triangles().to_vec())
        .expect("cloning a valid mesh cannot fail")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn valid_mesh() -> Value {
        json!({
            "triangle_soup": [[[0, 0, 0], [1, 0, 0], [0, 1, 0]]]
        })
    }

    fn write_rig(tag: &str, value: &Value) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("rgx-selfcheck-unit-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir tmp");
        let path = dir.join("rig.json");
        std::fs::write(&path, serde_json::to_string(value).expect("serialize rig"))
            .expect("write rig");
        path
    }

    fn load_value(tag: &str, value: &Value) -> Result<Vec<RigSpec>, String> {
        let path = write_rig(tag, value);
        let result = load_rig(&path);
        let _ = std::fs::remove_dir_all(path.parent().expect("rig parent"));
        result
    }

    fn load_err(tag: &str, value: &Value) -> String {
        match load_value(tag, value) {
            Ok(_) => panic!("expected Err for rig: {value}"),
            Err(e) => e,
        }
    }

    fn err_for_local(loc: &Value, idx: usize) -> String {
        match parse_local(Some(loc), idx) {
            Ok(_) => panic!("expected Err for local: {loc}"),
            Err(e) => e,
        }
    }

    fn assert_close(got: [f64; 3], want: [f64; 3]) {
        for k in 0..3 {
            assert!(
                (got[k] - want[k]).abs() < 1e-9,
                "got {got:?}, want {want:?}"
            );
        }
    }

    #[test]
    fn parse_local_rejects_wrong_types_and_bad_values() {
        let cases: Vec<(Value, &str)> = vec![
            (json!("bad"), "local"),
            (json!([]), "local"),
            (json!(42), "local"),
            (json!({"scale": "2"}), "local.scale"),
            (json!({"scale": true}), "local.scale"),
            (json!({"scale": -1}), "local.scale"),
            (json!({"scale": 0}), "local.scale"),
            (json!({"wpr_deg": "x"}), "local.wpr_deg"),
            (json!({"wpr_deg": [1, 2]}), "local.wpr_deg"),
            (json!({"wpr_deg": [1, 2, "x"]}), "local.wpr_deg"),
            (json!({"translate": "x"}), "local.translate"),
            (json!({"translate": [1, 2, 3, 4]}), "local.translate"),
            (json!({"translate": [1, true, 3]}), "local.translate"),
        ];
        for (loc, field) in cases {
            let err = err_for_local(&loc, 2);
            assert!(
                err.contains("link 2") && err.contains(field),
                "local {loc} error must name link idx and {field}, got: {err}"
            );
        }
    }

    #[test]
    fn parse_local_defaults_and_nulls_are_identity() {
        let identity = Transform::identity();
        assert_eq!(parse_local(None, 1).expect("absent local"), identity);
        assert_eq!(
            parse_local(Some(&Value::Null), 1).expect("null local"),
            identity
        );
        let null_fields = json!({"scale": null, "wpr_deg": null, "translate": null});
        assert_eq!(
            parse_local(Some(&null_fields), 1).expect("null fields"),
            identity
        );
        let extras = json!({"note": "ignored", "future": {"x": 1}});
        assert_eq!(
            parse_local(Some(&extras), 1).expect("unknown keys ignored"),
            identity
        );
    }

    #[test]
    fn parse_local_legal_transform_is_applied() {
        let loc = json!({"scale": 2, "wpr_deg": [0, 0, 90], "translate": [10, 0, 0]});
        let t = parse_local(Some(&loc), 3).expect("valid local");
        assert!(t.is_finite());
        // 先缩放（2）→ 绕 Z 转 90° → 平移 (10,0,0)
        assert_close(t.apply_point([1.0, 0.0, 0.0]), [10.0, 2.0, 0.0]);
        assert_close(t.apply_point([0.0, 1.0, 0.0]), [8.0, 0.0, 0.0]);
        let expected = Transform::from_translation([10.0, 0.0, 0.0])
            .unwrap()
            .compose(
                &Transform::from_parts(
                    [[2.0, 0.0, 0.0], [0.0, 2.0, 0.0], [0.0, 0.0, 2.0]],
                    [0.0; 3],
                )
                .unwrap()
                .compose(&Transform::from_wpr_deg(0.0, 0.0, 90.0).unwrap()),
            );
        assert_eq!(t, expected);
    }

    #[test]
    fn load_rig_rejects_malformed_structure() {
        for (tag, value) in [
            ("top_array", json!([])),
            ("top_string", json!("house")),
            ("top_number", json!(7)),
        ] {
            let err = load_err(tag, &value);
            assert!(err.contains("object"), "{tag}: {err}");
        }
        for (tag, value) in [
            ("links_string", json!({"links": "x"})),
            ("links_object", json!({"links": {}})),
            ("links_missing", json!({"note": "x"})),
        ] {
            let err = load_err(tag, &value);
            assert!(
                err.contains("links") && err.contains("array"),
                "{tag}: {err}"
            );
        }
        let err = load_err("links_empty", &json!({"links": []}));
        assert!(err.contains("empty"), "{err}");

        for (tag, value) in [
            ("link_number", json!({"links": [42]})),
            ("link_string", json!({"links": ["x"]})),
            ("link_array", json!({"links": [[]]})),
        ] {
            let err = load_err(tag, &value);
            assert!(
                err.contains("link 0") && err.contains("object"),
                "{tag}: {err}"
            );
        }

        let err = load_err(
            "missing_link_index",
            &json!({"links": [{"mesh": valid_mesh()}]}),
        );
        assert!(
            err.contains("link 0") && err.contains("link_index"),
            "{err}"
        );

        let err = load_err("missing_mesh", &json!({"links": [{"link_index": 1}]}));
        assert!(err.contains("link 0") && err.contains("mesh"), "{err}");

        for (tag, mesh) in [
            ("mesh_number", json!(42)),
            ("mesh_string", json!("x")),
            ("mesh_array", json!([])),
        ] {
            let err = load_err(tag, &json!({"links": [{"link_index": 1, "mesh": mesh}]}));
            assert!(
                err.contains("link 0") && err.contains("mesh") && err.contains("object"),
                "{tag}: {err}"
            );
        }
    }

    #[test]
    fn load_rig_rejects_bad_mesh_file_and_soup_shape() {
        for (tag, value, expected) in [
            (
                "file_number",
                json!({"links": [{"link_index": 1, "mesh": {"file": 123}}]}),
                "mesh.file",
            ),
            (
                "file_empty",
                json!({"links": [{"link_index": 1, "mesh": {"file": ""}}]}),
                "mesh.file",
            ),
            (
                "file_blank",
                json!({"links": [{"link_index": 1, "mesh": {"file": "  "}}]}),
                "mesh.file",
            ),
            (
                "file_number_with_soup",
                json!({"links": [{"link_index": 1, "mesh": {
                    "file": 123, "triangle_soup": [[[0,0,0],[1,0,0],[0,1,0]]]
                }}]}),
                "mesh.file",
            ),
            (
                "soup_string",
                json!({"links": [{"link_index": 1, "mesh": {"triangle_soup": "x"}}]}),
                "triangle_soup",
            ),
            (
                "soup_bad_shape",
                json!({"links": [{"link_index": 1, "mesh": {"triangle_soup": [[[0,0,0],[1,0]]]}}]}),
                "triangle_soup",
            ),
            (
                "soup_bad_coord",
                json!({"links": [{"link_index": 1, "mesh": {"triangle_soup": [[[0,0,0],[1,0,"x"],[0,1,0]]]}}]}),
                "triangle_soup",
            ),
            (
                "file_valid_soup_bad_shape",
                json!({"links": [{"link_index": 1, "mesh": {
                    "file": "whatever.stl", "triangle_soup": "x"
                }}]}),
                "triangle_soup",
            ),
        ] {
            let err = load_err(tag, &value);
            assert!(
                err.contains("link 0") && err.contains(expected),
                "{tag}: expected {expected}, got: {err}"
            );
        }
        // file:null 视作缺省，回落到合法 triangle_soup。
        let loaded = load_value(
            "file_null_with_soup",
            &json!({"links": [{"link_index": 1, "mesh": {
                "file": null,
                "triangle_soup": [[[0,0,0],[1,0,0],[0,1,0]]]
            }}]}),
        )
        .expect("file:null with valid soup should load");
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].link_index, 1);
    }

    #[test]
    fn load_rig_rejects_bad_local_and_accepts_nulls_and_extras() {
        for (tag, loc) in [
            ("rig_local_string", json!("bad")),
            ("rig_local_array", json!([])),
            ("rig_local_number", json!(42)),
            ("rig_local_scale_string", json!({"scale": "2"})),
            ("rig_local_wpr_bad", json!({"wpr_deg": [1, 2, 3, 4]})),
            (
                "rig_local_translate_bad",
                json!({"translate": [1, true, 3]}),
            ),
        ] {
            let err = load_err(
                tag,
                &json!({"links": [{
                    "link_index": 1,
                    "mesh": valid_mesh(),
                    "local": loc,
                }]}),
            );
            assert!(
                err.contains("link 0") && err.contains("local"),
                "{tag}: {err}"
            );
        }

        let loaded = load_value(
            "rig_local_null_and_extras",
            &json!({
                "note": "future key",
                "links": [{
                    "_comment": "ignored",
                    "link_index": 1,
                    "mesh": valid_mesh(),
                    "local": null,
                    "note": "ignored"
                }]
            }),
        )
        .expect("null local + unknown keys should load");
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].local, Transform::identity());

        let legal = json!({"scale": 2, "wpr_deg": [0, 0, 90], "translate": [10, 0, 0]});
        let loaded = load_value(
            "rig_local_legal",
            &json!({"links": [{
                "link_index": 1,
                "mesh": valid_mesh(),
                "local": legal,
            }]}),
        )
        .expect("legal local should load");
        assert_eq!(
            loaded[0].local,
            parse_local(Some(&legal), 0).expect("parse_local reference")
        );
    }

    #[test]
    fn load_rig_accepts_existing_synth_fixtures() {
        for name in ["rig_synth_clear.json", "rig_synth_hit.json"] {
            let path = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../tests/fixtures")
                .join(name);
            let rig = load_rig(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(rig.len(), 2, "{name}");
            assert_eq!(rig[0].link_index, 1);
            assert_eq!(rig[1].link_index, 5);
            assert_eq!(rig[0].local, Transform::identity());
        }
    }
}
