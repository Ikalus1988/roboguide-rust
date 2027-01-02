//! `rgx-replay` / `rgx-plan-rrd` CLI 输入边界回归：坏 golden / 坏 plan JSONL
//! 必须 exit 非 0、不产出/不清留假 `.rrd`，不得 panic；合法输入仍 exit 0 且字节 > 0。

use std::path::PathBuf;
use std::process::{Command, Output};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
}

fn tmpdir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "rgx-replay-cli-bounds-{}-{tag}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("mkdir temp");
    dir
}

fn out_text(o: &Output) -> (String, String, Option<i32>) {
    (
        String::from_utf8_lossy(&o.stdout).into_owned(),
        String::from_utf8_lossy(&o.stderr).into_owned(),
        o.status.code(),
    )
}

fn no_panic(text: &str) {
    assert!(
        !text.contains("panicked at") && !text.contains("RUST_BACKTRACE"),
        "must not panic:\n{text}"
    );
}

#[test]
fn rgx_replay_rejects_invalid_golden_without_keeping_rrd() {
    let dir = tmpdir("golden");
    // 合成模型库：golden_synth 的 robot_model `M-10iA/12` → 候选 M-10iA_12 / M10iA_12。
    let lib = dir.join("lib");
    std::fs::create_dir_all(&lib).expect("mkdir lib");
    std::fs::copy(fixture("synth6-3d.def"), lib.join("M10iA_12-3d.def")).expect("copy synth def");

    let good_golden = fixture("golden_synth.json");
    let bad_schema = dir.join("bad_schema.json");
    let text = std::fs::read_to_string(&good_golden).expect("read golden fixture");
    let bad = text.replace("rgx-golden/v0.1", "rgx-golden/v9.9");
    std::fs::write(&bad_schema, bad).expect("write bad golden");

    // 负控：坏 schema 的 golden 旧实现只检查空样本 ⇒ 照样写 .rrd exit 0；
    // 现在必须 FAIL 且不留下 .rrd。
    let out_bad = dir.join("bad.rrd");
    let out = Command::new(env!("CARGO_BIN_EXE_rgx-replay"))
        .env("RGX_ROBOT_LIB", &lib)
        .arg(&out_bad)
        .arg(&bad_schema)
        .output()
        .expect("spawn rgx-replay");
    let (stdout, stderr, code) = out_text(&out);
    assert_eq!(
        code,
        Some(1),
        "坏 golden 必须失败；stdout={stdout} stderr={stderr}"
    );
    assert!(!stdout.contains("wrote "), "{stdout}");
    assert!(
        stderr.contains("FAIL") && stderr.contains("schema_version"),
        "{stderr}"
    );
    assert!(
        !out_bad.exists(),
        "失败不得留下假 .rrd：{}",
        out_bad.display()
    );
    no_panic(&stderr);

    // 正控：合法 golden 仍写 .rrd，退出 0 且字节 > 0。
    let out_good = dir.join("good.rrd");
    let out = Command::new(env!("CARGO_BIN_EXE_rgx-replay"))
        .env("RGX_ROBOT_LIB", &lib)
        .arg(&out_good)
        .arg(&good_golden)
        .output()
        .expect("spawn rgx-replay good");
    let (stdout, stderr, code) = out_text(&out);
    assert_eq!(
        code,
        Some(0),
        "合法 golden 必须成功；stdout={stdout} stderr={stderr}"
    );
    assert!(stdout.contains("wrote "), "{stdout}");
    let bytes = std::fs::metadata(&out_good).map(|m| m.len()).unwrap_or(0);
    assert!(bytes > 0, "合法输出必须非空");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn rgx_plan_rrd_rejects_malformed_tcp_and_keeps_valid_plan() {
    let dir = tmpdir("plan");
    let bad_plan = dir.join("bad.jsonl");
    std::fs::write(
        &bad_plan,
        "{\"t_s\":0.0,\"joints\":[0,0,0,0,0,0],\"tcp\":{\"x\":1,\"y\":2}}\n",
    )
    .expect("write bad plan");
    let out_bad = dir.join("bad.rrd");
    let out = Command::new(env!("CARGO_BIN_EXE_rgx-plan-rrd"))
        .arg(&bad_plan)
        .arg(&out_bad)
        .output()
        .expect("spawn rgx-plan-rrd");
    let (stdout, stderr, code) = out_text(&out);
    assert_eq!(
        code,
        Some(2),
        "缺 tcp.z 必须输入错 exit 2；stdout={stdout} stderr={stderr}"
    );
    assert!(stdout.trim().is_empty(), "{stdout}");
    assert!(
        stderr.contains("FAIL") && stderr.contains("tcp"),
        "{stderr}"
    );
    assert!(!out_bad.exists(), "输入错不得写 .rrd");
    no_panic(&stderr);

    // 正控：六键 tcp 的合法 plan 行仍可写回放文件。
    let good_plan = dir.join("good.jsonl");
    std::fs::write(
        &good_plan,
        "{\"t_s\":0.0,\"joints\":[0,0,0,0,0,0],\"tcp\":{\"x\":1,\"y\":2,\"z\":3,\"w\":4,\"p\":5,\"r\":6}}\n",
    )
    .expect("write good plan");
    let out_good = dir.join("good.rrd");
    let out = Command::new(env!("CARGO_BIN_EXE_rgx-plan-rrd"))
        .arg(&good_plan)
        .arg(&out_good)
        .output()
        .expect("spawn rgx-plan-rrd good");
    let (stdout, stderr, code) = out_text(&out);
    assert_eq!(
        code,
        Some(0),
        "合法 plan 必须成功；stdout={stdout} stderr={stderr}"
    );
    assert!(stdout.contains("wrote "), "{stdout}");
    let bytes = std::fs::metadata(&out_good).map(|m| m.len()).unwrap_or(0);
    assert!(bytes > 0, "合法 .rrd 必须非空");
    let _ = std::fs::remove_dir_all(&dir);
}
