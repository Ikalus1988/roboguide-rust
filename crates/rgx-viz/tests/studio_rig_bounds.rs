//! `StudioModel::load_rig_json` 的原子性与坏输入边界：
//! 全部 link 预校验通过后才提交，失败不得半改 `links`/`notes`；
//! 重复或越界 `link_index`、坏 mesh 必须报出可读错误。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use rgx_viz::studio::model::StudioModel;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
}

fn studio() -> StudioModel {
    StudioModel::from_def(&fixture("synth6-3d.def")).expect("仓内合成 def 必须能解析")
}

static TEMP_SEQ: AtomicUsize = AtomicUsize::new(0);

struct TempJson {
    path: PathBuf,
}

impl TempJson {
    fn new(name: &str, content: &str) -> Self {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "rgx-t28-{}-{}-{name}.json",
            std::process::id(),
            seq
        ));
        std::fs::write(&path, content).expect("write temp rig json");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempJson {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn link_snapshot(m: &StudioModel) -> Vec<(usize, usize)> {
    m.links
        .iter()
        .map(|l| (l.link_index, l.mesh.triangle_count()))
        .collect()
}

/// 固定 4 个三角面的非退化四面体 soup（与占位棱柱 48 面不同，便于断言已替换/未替换）。
fn tetra_soup(scale: f64) -> String {
    let s = scale;
    let v = format!(
        r#"[
            [[0,0,0],[{s},0,0],[0,{s},0]],
            [[0,0,0],[0,{s},0],[0,0,{s}]],
            [[0,0,0],[0,0,{s}],[{s},0,0]],
            [[{s},0,0],[0,0,{s}],[0,{s},0]]
        ]"#
    );
    v
}

fn one_link_rig(link_index: usize, soup_body: &str) -> String {
    format!(r#"{{"links":[{{"link_index":{link_index},"mesh":{{"triangle_soup":{soup_body}}}}}]}}"#)
}

fn assert_err_unchanged(mut model: StudioModel, json: &str, needle: &str) -> String {
    let links_before = link_snapshot(&model);
    let notes_before = model.notes.clone();
    let tmp = TempJson::new("bad", json);
    let err = model
        .load_rig_json(tmp.path())
        .expect_err("坏 rig 输入必须返回 Err");
    assert!(
        err.contains(needle),
        "错误信息应包含 {needle:?}，实得：{err}"
    );
    assert!(
        !err.contains("里没有可用的 links") || needle.contains("没有可用"),
        "错误不应混淆成「没有可用 links」：{err}"
    );
    assert_eq!(
        link_snapshot(&model),
        links_before,
        "失败后 links 网格不得改变（{err}）"
    );
    assert_eq!(model.notes, notes_before, "失败后 notes 不得改变");
    err
}

#[test]
fn later_bad_link_does_not_half_mutate_earlier_valid_link_or_notes() {
    let model = studio();
    let original = link_snapshot(&model);
    let notes_before = model.notes.clone();
    assert_ne!(original[0].1, 4, "占位第 0 节不应恰好是 4 面");
    assert_ne!(original[1].1, 4, "占位第 1 节不应恰好是 4 面");
    assert_ne!(original[2].1, 4, "占位第 2 节不应恰好是 4 面");

    // 1) 第 1 个 link 合法（会换成 4 面），第 2 个 link 越界。
    let out_of_bounds = format!(
        r#"{{"links":[
            {{"link_index":0,"mesh":{{"triangle_soup":{s0}}}}},
            {{"link_index":999,"mesh":{{"triangle_soup":{s1}}}}}
        ]}}"#,
        s0 = tetra_soup(40.0),
        s1 = tetra_soup(40.0),
    );
    let err = assert_err_unchanged(studio(), &out_of_bounds, "越界");
    assert!(err.contains("links[1].link_index=999"), "{err}");
    assert!(
        err.contains("模型只有 6 节") || err.contains("模型只有"),
        "{err}"
    );
    assert_eq!(
        link_snapshot(&studio()),
        original,
        "越界失败不应改变任何 link"
    );

    // 2) 第 1 个 link 合法（米制 0.4，旧实现会立刻应用并记 note），第 2 个 link 坏 mesh。
    let metre_then_bad_mesh = format!(
        r#"{{"links":[
            {{"link_index":1,"mesh":{{"triangle_soup":{s0}}}}},
            {{"link_index":2,"mesh":{{"triangle_soup":[]}}}}
        ]}}"#,
        s0 = tetra_soup(0.4),
    );
    let err = assert_err_unchanged(studio(), &metre_then_bad_mesh, "三角形");
    assert!(err.contains("links[2]"), "{err}");
    let mut check = studio();
    let tmp = TempJson::new("metre-then-bad", &metre_then_bad_mesh);
    assert!(check.load_rig_json(tmp.path()).is_err());
    assert_eq!(check.notes, notes_before, "失败后不得留下疑似米制 note");
    assert_eq!(link_snapshot(&check), original);

    // 3) 第 1 个 link 合法，第 2 个 link 缺 mesh / mesh 非对象 / 坐标坏。
    let missing_mesh = format!(
        r#"{{"links":[
            {{"link_index":1,"mesh":{{"triangle_soup":{s0}}}}},
            {{"link_index":2}}
        ]}}"#,
        s0 = tetra_soup(40.0),
    );
    assert_err_unchanged(studio(), &missing_mesh, "缺 'mesh'");
    let non_object_mesh = format!(
        r#"{{"links":[
            {{"link_index":1,"mesh":{{"triangle_soup":{s0}}}}},
            {{"link_index":2,"mesh":[]}}
        ]}}"#,
        s0 = tetra_soup(40.0),
    );
    assert_err_unchanged(studio(), &non_object_mesh, "必须是对象");
    let bad_coordinate = format!(
        r#"{{"links":[
            {{"link_index":1,"mesh":{{"triangle_soup":{s0}}}}},
            {{"link_index":2,"mesh":{{"triangle_soup":[[[0,0,0],["x",0,0],[0,1,0]]]}}}}
        ]}}"#,
        s0 = tetra_soup(40.0),
    );
    assert_err_unchanged(studio(), &bad_coordinate, "不是数字");

    // 确认正控：同一份 4 面 soup 单独载入确实会替换（说明上面的不变断言非空转）。
    let mut ok = studio();
    let good = TempJson::new("good-link0", &one_link_rig(0, &tetra_soup(40.0)));
    let (applied, unit_notes) = ok.load_rig_json(good.path()).expect("合法 rig 必须成功");
    assert_eq!(applied, 1);
    assert!(unit_notes.is_empty());
    assert_eq!(ok.mesh_triangle_count(0), 4);
    assert_eq!(ok.notes, notes_before);
}

#[test]
fn duplicate_link_index_is_rejected_atomically_and_distinct_links_succeed() {
    let mut model = studio();
    let links_before = link_snapshot(&model);
    let notes_before = model.notes.clone();
    let duplicate = format!(
        r#"{{"links":[
            {{"link_index":1,"mesh":{{"triangle_soup":{s1}}}}},
            {{"link_index":1,"mesh":{{"triangle_soup":{s2}}}}}
        ]}}"#,
        s1 = tetra_soup(40.0),
        s2 = tetra_soup(80.0),
    );
    let tmp = TempJson::new("duplicate", &duplicate);
    let err = model
        .load_rig_json(tmp.path())
        .expect_err("重复 link_index 必须报错");
    assert!(
        err.contains("重复") || err.contains("duplicate"),
        "错误应指出重复：{err}"
    );
    assert!(err.contains("link_index"), "错误应包含 link_index：{err}");
    assert!(err.contains('1'), "{err}");
    assert!(
        !err.contains("里没有可用的 links"),
        "重复错误不得混成「没有可用 links」：{err}"
    );
    assert_eq!(
        link_snapshot(&model),
        links_before,
        "重复失败后模型不得改变"
    );
    assert_eq!(model.notes, notes_before, "重复失败后 notes 不得改变");

    // 越界错误应与重复错误区分开。
    let oob = one_link_rig(999, &tetra_soup(40.0));
    let err_cross = assert_err_unchanged(studio(), &oob, "越界");
    assert_ne!(err_cross, err, "越界与重复应给出不同错误");
    assert!(!err_cross.contains("重复"), "{err_cross}");

    // 正控：不同 link 1/2 全部提交成功。
    let distinct = format!(
        r#"{{"links":[
            {{"link_index":2,"mesh":{{"triangle_soup":{s2}}}}},
            {{"link_index":1,"mesh":{{"triangle_soup":{s1}}}}}
        ]}}"#,
        s1 = tetra_soup(40.0),
        s2 = tetra_soup(80.0),
    );
    let tmp = TempJson::new("distinct", &distinct);
    let (applied, unit_notes) = model.load_rig_json(tmp.path()).expect("不同 link 必须成功");
    assert_eq!(applied, 2);
    assert!(unit_notes.is_empty(), "{unit_notes:?}");
    assert_eq!(model.mesh_triangle_count(1), 4);
    assert_eq!(model.mesh_triangle_count(2), 4);
    assert_eq!(model.notes, notes_before, "无零面积/无米制时不应追加 notes");
    let indices: Vec<usize> = model.links.iter().map(|l| l.link_index).collect();
    let mut sorted = indices.clone();
    sorted.sort_unstable();
    assert_eq!(indices, sorted, "links 应保持按 link_index 升序");

    // 仓内既有夹具仍成功。
    let mut fixture_model = studio();
    let (applied, unit_notes) = fixture_model
        .load_rig_json(&fixture("rig_synth_clear.json"))
        .expect("rig_synth_clear.json 必须成功");
    assert!(applied >= 2, "夹具里有两节网格，实得 {applied}");
    assert!(
        unit_notes.is_empty(),
        "40mm 夹具不该触发换算：{unit_notes:?}"
    );
    assert_eq!(fixture_model.mesh_triangle_count(1), 12);
    let dummy = rgx_geom::TriMesh::new(
        vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        vec![[0, 1, 2]],
    )
    .expect("合法三角面");
    assert!(
        fixture_model.set_link_mesh(999, dummy).is_err(),
        "set_link_mesh(999) 既有错误必须保持"
    );
}

#[test]
fn notes_order_and_metre_skipped_behavior_match_legacy() {
    let mut model = studio();
    let notes_before = model.notes.clone();
    let rig = r#"{"links":[
        {"link_index":1,"mesh":{"triangle_soup":[
            [[0,0,0],[0.4,0,0],[0,0.5,0]]
        ]}},
        {"link_index":2,"mesh":{"triangle_soup":[
            [[0,0,0],[0,0,0],[10,0,0]],
            [[0,0,0],[40,0,0],[0,60,0]]
        ]}}
    ]}"#;
    let tmp = TempJson::new("metre-skipped", rig);
    let (applied, unit_notes) = model.load_rig_json(tmp.path()).expect("混合 rig 必须成功");
    assert_eq!(applied, 2);
    assert_eq!(unit_notes.len(), 1, "只有第 1 节疑似米制：{unit_notes:?}");
    assert!(
        unit_notes[0].starts_with("第 1 节：检测到疑似米制网格") && unit_notes[0].contains("×1000"),
        "{unit_notes:?}"
    );
    let expected_notes: Vec<String> = notes_before
        .iter()
        .cloned()
        .chain(["rig JSON 里丢弃了 1 个零面积三角形".to_string()])
        .chain(unit_notes.iter().cloned())
        .collect();
    assert_eq!(
        model.notes, expected_notes,
        "notes 应保持「skipped 提示在前、unit_notes 在后」的旧顺序"
    );
    // 第 1 节只有 1 个三角面但被 ×1000；第 2 节丢了 1 个退化面后剩 1 个。
    assert_eq!(model.mesh_triangle_count(1), 1);
    assert_eq!(model.mesh_triangle_count(2), 1);
    let l1 = model.links.iter().find(|l| l.link_index == 1).unwrap();
    assert!((rgx_geom::mesh_bbox_max_extent(&l1.mesh) - 500.0).abs() < 1e-6);
}

#[test]
fn malformed_documents_and_invalid_links_reject_readably_without_mutation() {
    let cases: &[(&str, &str)] = &[
        ("not json", "不是 JSON"),
        (r#"[1,2]"#, "顶层必须是对象"),
        (r#""x""#, "顶层必须是对象"),
        (r#"{}"#, "缺 'links' 数组"),
        (r#"{"links":[]}"#, "里没有可用的 links"),
        (r#"{"links":42}"#, "缺 'links' 数组"),
        (r#"{"links":[1]}"#, "必须是对象"),
        (
            r#"{"links":[{"mesh":{"triangle_soup":[[[0,0,0],[1,0,0],[0,1,0]]]}}]}"#,
            "link_index",
        ),
        (
            r#"{"links":[{"link_index":1.5,"mesh":{"triangle_soup":[[[0,0,0],[1,0,0],[0,1,0]]]}}]}"#,
            "link_index",
        ),
        (
            r#"{"links":[{"link_index":"1","mesh":{"triangle_soup":[[[0,0,0],[1,0,0],[0,1,0]]]}}]}"#,
            "link_index",
        ),
        (
            r#"{"links":[{"link_index":-1,"mesh":{"triangle_soup":[[[0,0,0],[1,0,0],[0,1,0]]]}}]}"#,
            "link_index",
        ),
        (
            r#"{"links":[{"link_index":999,"mesh":{"triangle_soup":[[[0,0,0],[1,0,0],[0,1,0]]]}}]}"#,
            "越界",
        ),
        (r#"{"links":[{"link_index":1}]}"#, "缺 'mesh'"),
        (r#"{"links":[{"link_index":1,"mesh":null}]}"#, "必须是对象"),
        (r#"{"links":[{"link_index":1,"mesh":{}}]}"#, "triangle_soup"),
        (
            r#"{"links":[{"link_index":1,"mesh":{"triangle_soup":"bad"}}]}"#,
            "triangle_soup",
        ),
        (
            r#"{"links":[{"link_index":1,"mesh":{"triangle_soup":[[[0,0,0],[1,0,0]]]}}]}"#,
            "3 个点",
        ),
        (
            r#"{"links":[{"link_index":1,"mesh":{"triangle_soup":[[[0,0,0],[1,"x",0],[0,1,0]]]}}]}"#,
            "不是数字",
        ),
        (
            r#"{"links":[{"link_index":1,"mesh":{"triangle_soup":[[[0,0,0],[0,0,0],[1,0,0]]]}}]}"#,
            "没有合法三角形",
        ),
        (
            r#"{"links":[{"link_index":1,"mesh":{"triangle_soup":[]}}]}"#,
            "没有合法三角形",
        ),
    ];

    for (json, needle) in cases {
        let mut model = studio();
        let links_before = link_snapshot(&model);
        let notes_before = model.notes.clone();
        let tmp = TempJson::new("case", json);
        let err = model
            .load_rig_json(tmp.path())
            .expect_err(&format!("坏形必须 Err: {json}"));
        assert!(
            !err.is_empty() && err.contains(needle),
            "输入 {json} 的错误应包含 {needle:?}，实得：{err}"
        );
        assert_eq!(
            link_snapshot(&model),
            links_before,
            "输入 {json} 不得改模型"
        );
        assert_eq!(model.notes, notes_before, "输入 {json} 不得改 notes");
    }
}
