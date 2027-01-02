#!/usr/bin/env bash
# Issue #51（R558LAB 几何真源，data-gate）验收准备脚本。
#
# 用途：数据 owner 把 R558LAB 子工位几何真源/参考帧表放进一个 bundle 目录后，
# 先做完整性+格式校验，再把既有 G2.4 门（scripts/g24_scene_gate.sh：rgx scene frames
# → 布局/控制器合并 → rgx g24 interop + Python 独立实现对拍）跑一遍。
#
# bundle 目录约定（详见 docs/issue51-r558lab-geometry-data-request.md）：
#   scene.gltf | scene.glb          必需：我方按几何真源复建的 glTF（UF: 帧节点、mm、FANUC 世界系）
#   layout_frames.json             必需二选一：RG 布局层帧表（schema rgx/g24-frames/v0.1）
#   layout.frw                     必需二选一：R558LAB .frw（须含非空 UserFrame；由 g24_scene_gate 抽取）
#   controller_mnuframe.json       可选：控制器 $MNUFRAME 回读（{"1":{X,Y,Z,W,P,R}}）；
#                                  与 layout_frames.json 同用时先 rgx g24 merge 再判定
#
# 用法：
#   RGX_R558LAB_DATA_DIR=<dir> bash scripts/r558lab_data_gate.sh
#   bash scripts/r558lab_data_gate.sh --bundle-dir <dir> [--rgx <rgx-bin>]
#
# 退出码（不假绿）：
#   0 = 数据齐全且既有门 PASS（可据此做 G2.4 收口记录）
#   3 = SKIP：bundle 未设置/不存在/为空（缺数据，绝不报 PASS）
#   1 = FAIL：bundle 不完整/格式坏/合并失败/门 FAIL 或 INCOMPLETE
#   2 = 用法/环境错误
set -uo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO"

bundle_dir="${RGX_R558LAB_DATA_DIR:-}"
rgx_bin="${RGX_BIN:-}"

while [ $# -gt 0 ]; do
  case "$1" in
    --bundle-dir)
      [ $# -ge 2 ] || { echo "FAIL (#51 data-gate): --bundle-dir needs a value" >&2; exit 2; }
      bundle_dir="$2"; shift 2 ;;
    --rgx)
      [ $# -ge 2 ] || { echo "FAIL (#51 data-gate): --rgx needs a value" >&2; exit 2; }
      rgx_bin="$2"; shift 2 ;;
    -h|--help)
      sed -n '2,32p' "$0"; exit 0 ;;
    *)
      echo "FAIL (#51 data-gate): unknown argument $1" >&2; exit 2 ;;
  esac
done

if [ -z "$bundle_dir" ] || [ ! -d "$bundle_dir" ] || [ -z "$(ls -A "$bundle_dir" 2>/dev/null)" ]; then
  echo "SKIP (#51 data-gate): R558LAB 几何真源 bundle 未提供/不存在/为空（设置 RGX_R558LAB_DATA_DIR 或 --bundle-dir；需 owner 数据，不假绿）"
  exit 3
fi

scene=""
if [ -f "$bundle_dir/scene.gltf" ]; then
  scene="$bundle_dir/scene.gltf"
elif [ -f "$bundle_dir/scene.glb" ]; then
  scene="$bundle_dir/scene.glb"
else
  echo "FAIL (#51 data-gate): bundle 缺 scene.gltf/scene.glb（形状见 docs/issue51-r558lab-geometry-data-request.md）" >&2
  exit 1
fi

layout_json=""
layout_frw=""
if [ -f "$bundle_dir/layout_frames.json" ]; then
  layout_json="$bundle_dir/layout_frames.json"
elif [ -f "$bundle_dir/layout.frw" ]; then
  layout_frw="$bundle_dir/layout.frw"
else
  echo "FAIL (#51 data-gate): bundle 缺 layout_frames.json 或 layout.frw（R558LAB 布局帧表真源）" >&2
  exit 1
fi

controller=""
if [ -f "$bundle_dir/controller_mnuframe.json" ]; then
  controller="$bundle_dir/controller_mnuframe.json"
fi

if [ -n "$rgx_bin" ]; then
  RGX=("$rgx_bin")
elif command -v cargo >/dev/null 2>&1; then
  RGX=(cargo run --quiet -p rgx-cli --)
else
  echo "FAIL (#51 data-gate): 找不到 rgx（传 --rgx / 设 RGX_BIN，或提供 cargo）" >&2
  exit 1
fi

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

gate_args=()
if [ -n "$layout_frw" ]; then
  gate_args=(--scene "$scene" --frw "$layout_frw")
  if [ -n "$controller" ]; then
    gate_args+=(--controller "$controller")
  fi
  reference="$layout_frw"
else
  reference="$layout_json"
  if [ -n "$controller" ]; then
    merged="$work/rg_merged.json"
    if ! "${RGX[@]}" g24 merge --layout "$layout_json" --controller "$controller" --out "$merged"; then
      echo "FAIL (#51 data-gate): 布局层与控制器层合并失败（先比后补拒绝冲突）" >&2
      exit 1
    fi
    gate_args=(--scene "$scene" --rg "$merged")
    reference="merge($layout_json + controller_mnuframe.json)"
  else
    gate_args=(--scene "$scene" --rg "$layout_json")
  fi
fi

if [ -n "$rgx_bin" ]; then
  RGX_BIN="$rgx_bin" bash scripts/g24_scene_gate.sh "${gate_args[@]}"
  gate_rc=$?
else
  bash scripts/g24_scene_gate.sh "${gate_args[@]}"
  gate_rc=$?
fi

if [ "$gate_rc" != "0" ]; then
  echo "FAIL (#51 data-gate): 既有 G2.4 门未通过（g24_scene_gate rc=$gate_rc；1=FAIL/INCOMPLETE/环境，绝不作为 PASS）" >&2
  exit 1
fi

echo "PASS (#51 data-gate): R558LAB 子工位互导门过（scene=$scene reference=$reference${controller:+ controller=$controller}）"
exit 0
