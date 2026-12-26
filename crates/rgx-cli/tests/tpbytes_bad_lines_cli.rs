//! `rgx fmt tpbytes` 不得静默跳过坏行：解析失败 / 缺 tp_path / error 记录
//! 均计入 `bad_lines=`，且 `bad_lines>0` 必须使命令失败（exit 非 0）。

use std::path::PathBuf;
use std::process::Command;

fn run(args: &[&str]) -> (Option<i32>, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_rgx"))
        .args(args)
        .output()
        .expect("spawn rgx");
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// 合成一份最小可解析 .tp：1 个位置，字段与 `verify_bytes` 往返一致。
fn synth_valid_tp() -> Vec<u8> {
    let mut b = vec![0x00, 0x00, 0x06, 0x00];
    let mut name = vec![0u8; 38];
    name[..8].copy_from_slice(b"TESTPROG");
    b.extend_from_slice(&name);
    b.extend_from_slice(&[0xff, 0xff, 0x01, 0x00, 76]);
    let mut attr = vec![0u8; 76];
    attr[..8].copy_from_slice(b"MNEDITOR");
    attr[46..48].copy_from_slice(&0u16.to_be_bytes());
    b.extend_from_slice(&attr);
    b.extend_from_slice(&[0xff, 0xff, 0x02]);
    b.extend_from_slice(&[0xff, 0xff, 0x03]);
    let mut pb = vec![0u8; 44];
    pb[0..2].copy_from_slice(&1u16.to_be_bytes());
    pb[2] = 0x01;
    pb[8] = 0;
    pb[9] = 1;
    for (v, off) in [
        (465.0f32, 12usize),
        (0.0, 16),
        (365.0, 20),
        (180.0, 24),
        (-90.0, 28),
        (0.0, 32),
    ] {
        pb[off..off + 4].copy_from_slice(&v.to_be_bytes());
    }
    pb[39] = 0x30;
    b.extend_from_slice(&(pb.len() as u16).to_be_bytes());
    b.extend_from_slice(&pb);
    b.extend_from_slice(&[0xff, 0xff, 0x04, 0x00, 0x00, 0xff, 0xff]);
    b
}

struct Case {
    dir: PathBuf,
    jsonl: PathBuf,
}

impl Case {
    fn new(tag: &str, extra_lines: &[String]) -> Self {
        let dir = std::env::temp_dir().join(format!("rgx_tpbytes_{tag}_{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let tp = dir.join("good.tp");
        std::fs::write(&tp, synth_valid_tp()).expect("write tp");
        let good = serde_json::json!({ "tp_path": tp.to_string_lossy() }).to_string();
        let mut lines = vec![good];
        lines.extend(extra_lines.iter().cloned());
        let jsonl = dir.join("corpus.jsonl");
        std::fs::write(&jsonl, lines.join("\n") + "\n").expect("write jsonl");
        Self { dir, jsonl }
    }

    fn run(&self) -> (Option<i32>, String, String) {
        let jsonl = self.jsonl.to_string_lossy().into_owned();
        run(&["fmt", "tpbytes", &jsonl])
    }
}

impl Drop for Case {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.dir).ok();
    }
}

fn summary_field<'a>(out: &'a str, key: &str) -> Option<&'a str> {
    let prefixed = format!("tp-{key}=");
    let plain = format!("{key}=");
    out.lines()
        .find(|l| l.starts_with("tp-files="))
        .and_then(|l| {
            l.split_whitespace().find_map(|tok| {
                tok.strip_prefix(&prefixed)
                    .or_else(|| tok.strip_prefix(&plain))
            })
        })
}

#[test]
fn good_row_alone_passes() {
    let case = Case::new("ok", &[]);
    let (code, out, err) = case.run();
    assert_eq!(code, Some(0), "好行应通过；stdout={out} stderr={err}");
    assert!(out.contains("TPBYTES OK"), "{out}");
    assert_eq!(summary_field(&out, "files"), Some("1"), "{out}");
    assert_eq!(summary_field(&out, "positions"), Some("1"), "{out}");
    assert_eq!(summary_field(&out, "bad"), Some("0"), "{out}");
    assert_eq!(summary_field(&out, "bad_lines"), Some("0"), "{out}");
}

#[test]
fn mixed_good_and_bad_json_line_fails() {
    let case = Case::new("badjson", &["{not valid json".to_string()]);
    let (code, out, err) = case.run();
    assert_ne!(
        code,
        Some(0),
        "混合坏 JSON 行必须失败；stdout={out} stderr={err}"
    );
    assert_eq!(summary_field(&out, "bad_lines"), Some("1"), "{out}");
    assert_eq!(summary_field(&out, "files"), Some("1"), "{out}");
    assert!(!out.contains("TPBYTES OK"), "不得误报 OK：{out}");
}

#[test]
fn mixed_good_and_error_record_fails() {
    let case = Case::new(
        "errorrow",
        &[serde_json::json!({
            "tp_path": "ignored.tp",
            "error": "tpLs parse failed"
        })
        .to_string()],
    );
    let (code, out, err) = case.run();
    assert_ne!(
        code,
        Some(0),
        "error 记录必须失败；stdout={out} stderr={err}"
    );
    assert_eq!(summary_field(&out, "bad_lines"), Some("1"), "{out}");
    assert_eq!(summary_field(&out, "files"), Some("1"), "{out}");
    assert!(!out.contains("TPBYTES OK"), "不得误报 OK：{out}");
}

#[test]
fn missing_tp_path_line_counts_as_bad_line() {
    let case = Case::new("nopath", &[r#"{"decompiled_ls":"/PROG X"}"#.to_string()]);
    let (code, out, _err) = case.run();
    assert_ne!(code, Some(0), "缺 tp_path 行必须失败；stdout={out}");
    assert_eq!(summary_field(&out, "bad_lines"), Some("1"), "{out}");
}
