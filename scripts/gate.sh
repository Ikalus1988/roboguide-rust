#!/usr/bin/env bash
# macOS / Linux / WSL 的发版门禁入口（POSIX）。
#
# 与 `pwsh scripts/release-gate.ps1` 调同一份 `scripts/gate_core.py`，
# 避免双份脚本逻辑漂移。判据、SKIP 口径（SKIP ≠ PASS）与 Windows 侧完全一致。
#
# 用法：
#   bash scripts/gate.sh                  # 6 固定 + 5 语料 = 11 门（无语料则 SKIP）
#   bash scripts/gate.sh --require-corpus # SKIP 判 FAIL（发版/签收机）
#   bash scripts/gate.sh --skip-release   # 跳过 cargo build --release（调试用）
#
# 退出码：0 = 全绿（或 SKIP 且未 --require-corpus）；1 = 有 FAIL。
set -uo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO" || exit 2

# 优先 python3；没有再试 python（老 WSL/精简镜像）。
PY=""
for c in python3 python; do
    if command -v "$c" >/dev/null 2>&1; then
        PY="$c"
        break
    fi
done
if [ -z "$PY" ]; then
    echo "FATAL: no python3/python on PATH — cannot run gate_core.py" >&2
    exit 1
fi

# 工具链随仓走：rust-toolchain.toml 钉住 channel。没有 cargo 时让 gate_core
# 如实 FAIL，不在这里假绿。
exec "$PY" scripts/gate_core.py "$@"
