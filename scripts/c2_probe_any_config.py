#!/usr/bin/env python3
"""C2 探针批次生成器：`any_standard_config`（替代 `candidate_set_scan`）。

为什么必须换（2026-12-15 复核，docs/c2-fp-triage-2026-12-15.md）：
- 旧口径的 8 个绝对值 `base,0,256,512,1024,2048,4096,8192` 实测只有前 3 个
  曾返回 0，后 5 个全 0 命中；它不是 8 组标准构型；
- 新口径对每个点依次套 8 组标准非多圈构型
  `{N,F}×{U,D}×{T,B}, turns=(0,0,0)`，任一构型 `status==0` 即可达。

**实现口径**：不在仓库里猜/硬编码 `config_data` 整数（打包编码未在仓内钉死）；
KAREL 侧用控制器自带的 `CNV_STR_CONF('N U T, 0, 0, 0', cfg, st)` + `POS(...)`
生成每个标准构型的 XYZWPR（并落盘 `config_data` 供道/对拍），ktrans 离线编译已过。
旧 `C2CHK.kl` 的 pow2 候选表不再存在于模板中。

跑法::

    python scripts/c2_probe_any_config.py \
      --dataset D:/roboguide-rust-data/c2-reach/datasets/c2_cr14_s20261215.json \
      --out DIR --prefix C2D15B --tp-prefix C2D15T

产物：`DIR/kl/*.kl`、`DIR/tp/*.LS`、`DIR/batches.json`、`DIR/c2_points.json`。
"""
from __future__ import annotations

import argparse
import json
import math
import sys
from pathlib import Path

for _s in (sys.stdout, sys.stderr):
    if hasattr(_s, "reconfigure"):
        _s.reconfigure(encoding="utf-8", errors="replace")

STANDARD_CONFIGS = tuple(
    f"{arm} {elbow} {wrist}, 0, 0, 0"
    for arm in ("N", "F")
    for elbow in ("U", "D")
    for wrist in ("T", "B")
)
# 72 = 8 standard bases x turns=(0, t5, t6), t5/t6 in {-1, 0, 1}.
# Order matches C2ST553's 216-config manifest filtered to turn1=0
# (base outer, then t5, then t6).
TURN_GRID_72_CONFIGS = tuple(
    f"{arm} {elbow} {wrist}, 0, {t5}, {t6}"
    for arm in ("N", "F")
    for elbow in ("U", "D")
    for wrist in ("T", "B")
    for t5 in (-1, 0, 1)
    for t6 in (-1, 0, 1)
)
CONFIG_MODES = {
    "standard_8": {
        "labels": STANDARD_CONFIGS,
        "template": "C2CHK.kl",
        "manifest_mode": "any_standard_config",
    },
    "turn_grid_72": {
        "labels": TURN_GRID_72_CONFIGS,
        "template": "C2CHK_TURN.kl",
        "manifest_mode": "turn_grid_72",
    },
}
TEMPLATE_PATH = Path(__file__).resolve().parent / "rg-probe" / "C2CHK.kl"


def mode_spec(config_mode: str) -> dict:
    """Return {labels, template, manifest_mode} for a supported config mode."""
    try:
        spec = CONFIG_MODES[config_mode]
    except KeyError:
        raise ValueError(
            f"unknown config_mode {config_mode!r}; expected one of {list(CONFIG_MODES)}"
        ) from None
    labels = spec["labels"]
    return {
        "labels": labels,
        "template": Path(__file__).resolve().parent / "rg-probe" / spec["template"],
        "manifest_mode": spec["manifest_mode"],
    }


def load_dataset(path: Path) -> dict:
    doc = json.loads(path.read_text(encoding="utf-8"))
    pts = doc.get("points")
    if not isinstance(pts, list) or not pts:
        raise ValueError("dataset needs non-empty points array")
    seen = set()
    for i, p in enumerate(pts):
        if not isinstance(p, dict) or not isinstance(p.get("id"), str) or not p["id"]:
            raise ValueError(f"point[{i}] needs non-empty id")
        if p["id"] in seen:
            raise ValueError(f"duplicate point id: {p['id']}")
        seen.add(p["id"])
        pose = p.get("pose")
        if not isinstance(pose, dict):
            raise ValueError(f"{p['id']}: pose must be object")
        for k in ("x", "y", "z", "w", "p", "r"):
            v = pose.get(k)
            if isinstance(v, bool) or not isinstance(v, (int, float)) or not math.isfinite(v):
                raise ValueError(f"{p['id']}: pose.{k} must be finite number")
    return doc


def render_karel(points: list[dict], prog: str, config_mode: str = "standard_8") -> str:
    spec = mode_spec(config_mode)
    tmpl = spec["template"].read_text(encoding="utf-8")
    cfg_assign = "\n".join(
        f"  cfgstr[{i}] = '{label}'" for i, label in enumerate(spec["labels"], 1))
    arrays = []
    for key, arr in (("x", "px"), ("y", "py"), ("z", "pz"),
                     ("w", "pw"), ("p", "pp"), ("r", "pr")):
        arrays.append("\n".join(
            "  %s[%d] = %.3f" % (arr, i, float(pt["pose"][key]))
            for i, pt in enumerate(points, 1)))
    out = (tmpl.replace("%%PROG%%", prog)
           .replace("%%N%%", str(len(points)))
           .replace("%%CFG_STR_ASSIGN%%", cfg_assign)
           .replace("%%ARRAYS%%", "\n".join(arrays)))
    if "%%" in out:
        raise ValueError(f"unexpanded template placeholder in {prog}")
    return out


def render_tp(tp: str, karel: str) -> str:
    # Same shape as the 12-08 delivered TP template (TCD / CONTROL_CODE kept).
    tmpl = (
        "/PROG  {tp}\n/ATTR\nOWNER\t\t= MNEDITOR;\n"
        "COMMENT\t\t= \"{tp}\";\nPROG_SIZE\t= 0;\n"
        "CREATE\t\t= DATE 26-12-15  TIME 00:00:00;\n"
        "MODIFIED\t= DATE 26-12-15  TIME 00:00:00;\nFILE_NAME\t= ;\n"
        "VERSION\t\t= 0;\nLINE_COUNT\t= 1;\nMEMORY_SIZE\t= 0;\n"
        "PROTECT\t\t= READ_WRITE;\n"
        "TCD:  STACK_SIZE\t= 0,\n      TASK_PRIORITY\t= 50,\n"
        "      TIME_SLICE\t= 0,\n      BUSY_LAMP_OFF\t= 0,\n"
        "      ABORT_REQUEST\t= 0,\n      PAUSE_REQUEST\t= 0;\n"
        "DEFAULT_GROUP\t= 1,*,*,*,*;\n"
        "CONTROL_CODE\t= 00000000 00000000;\n"
        "/MN\n   1:  CALL {karel}   ;\n/END\n"
    )
    return tmpl.format(tp=tp, karel=karel)


def write_batches(dataset: dict, out_dir: Path, batch_size: int,
                  prefix: str, tp_prefix: str,
                  config_mode: str = "standard_8") -> list[dict]:
    if batch_size <= 0:
        raise ValueError("batch size must be positive")
    spec = mode_spec(config_mode)
    labels = spec["labels"]
    mode = spec["manifest_mode"]
    pts = dataset["points"]
    (out_dir / "kl").mkdir(parents=True, exist_ok=True)
    (out_dir / "tp").mkdir(parents=True, exist_ok=True)
    batches = []
    for b in range(0, len(pts), batch_size):
        no = b // batch_size + 1
        chunk = pts[b:b + batch_size]
        karel, tp = f"{prefix}{no:02d}", f"{tp_prefix}{no:02d}"
        (out_dir / "kl" / f"{karel}.kl").write_text(
            render_karel(chunk, karel, config_mode), encoding="ascii", newline="\n")
        (out_dir / "tp" / f"{tp}.LS").write_bytes(
            render_tp(tp, karel).replace("\n", "\r\n").encode("ascii"))
        batches.append({"no": no, "karel": karel, "tp": tp,
                        "first_idx": b + 1, "last_idx": b + len(chunk),
                        "point_ids": [p["id"] for p in chunk],
                        "check_epos_count": len(chunk) * len(labels)})
    manifest = {
        "mode": mode,
        "config_mode": config_mode,
        "batch_size": batch_size,
        "config_count": len(labels),
        "check_epos_per_point": len(labels),
        "total_points": len(pts),
        "config_labels": list(labels),
        "dataset_id": dataset.get("dataset_id"),
        "points_sha256": dataset.get("points_sha256"),
        "batches": batches,
    }
    (out_dir / "batches.json").write_text(
        json.dumps(manifest, ensure_ascii=False, indent=1), encoding="utf-8")
    pdoc = {
        "dataset_id": dataset.get("dataset_id"),
        "points_sha256": dataset.get("points_sha256"),
        "robot_model": dataset.get("robot_model"),
        "rg_config_mode": mode,
        "rg_config_labels": list(labels),
        "rg_config_count": len(labels),
        "points": [{"id": p["id"], "bucket": p.get("bucket"), "pose": p["pose"]} for p in pts],
    }
    (out_dir / "c2_points.json").write_text(
        json.dumps(pdoc, ensure_ascii=False, indent=1), encoding="utf-8")
    return batches


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description="C2 any_standard_config 探针批次生成器")
    ap.add_argument("--dataset", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--batch", type=int, default=20)
    ap.add_argument("--prefix", default="C2D15B")
    ap.add_argument("--tp-prefix", default="C2D15T")
    ap.add_argument("--config-mode", choices=list(CONFIG_MODES),
                    default="standard_8",
                    help="standard_8 (8 configs, C2CHK.kl) or "
                         "turn_grid_72 (8 bases x turns=(0,t5,t6), C2CHK_TURN.kl)")
    a = ap.parse_args(argv)
    try:
        dataset = load_dataset(Path(a.dataset))
        batches = write_batches(dataset, Path(a.out), a.batch, a.prefix,
                                a.tp_prefix, a.config_mode)
    except (OSError, ValueError, json.JSONDecodeError) as e:
        print(f"INVALID: {e}", file=sys.stderr)
        return 2
    mode = mode_spec(a.config_mode)["manifest_mode"]
    print(f"mode={mode} config_count={len(mode_spec(a.config_mode)['labels'])} "
          f"points={len(dataset['points'])} batches={len(batches)} -> {a.out}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
