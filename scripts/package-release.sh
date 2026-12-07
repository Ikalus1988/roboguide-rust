#!/usr/bin/env bash
# 跨平台发版打包（POSIX：Linux / macOS / WSL）—— rgx 离线内核。
#
# 与 `scripts/package-release.ps1`（Windows 发版面）**共用同一份门禁判据**：
# 本脚本只做「调 gate.sh → 定位 release 产物 → 打 tar.gz + SHA256 → 能力指纹自检」，
# 不重复实现任何判据（双份判据漂移是本仓踩过多次的老坑）。
#
# 用法：
#   bash scripts/package-release.sh                 # 跑完整门禁（含 release 构建）再打包
#   bash scripts/package-release.sh --skip-gate     # 跳过门禁（本机已构建过、只想打包）
#   bash scripts/package-release.sh --with-gui      # 额外构建并打进 rgx-gui（需 Bevy/ALSA）
#
# 产物（都在 `dist/`，已被 .gitignore 忽略）：
#   rgx                         固定名交付（内部日常用）
#   rgx-v<ver>-<os>-<arch>.tar.gz  rgx + README + LICENSE（可对外分发）
#   SHA256SUMS                  上面两件的哈希（LF 行尾）
#
# 退出码：0 = 可发；非 0 = 不许发（门禁红 / 产物缺失 / 能力指纹缺项）。
#
# ## 与 ps1 的已知差异（故意不同，别当 bug）
# ps1 的产物集合**含 rgx-gui**（Windows 发版面），本脚本**默认不含**：Bevy 构建重，
# 且在无 ALSA/无显示环境下会直接失败。要对齐就显式 `--with-gui`。两边的产物集合
# 不一致是**已知未对齐**，订正需要同时动 Windows 发版面（另开一条）。

set -uo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO" || exit 2

SKIP_GATE=0
WITH_GUI=0
for arg in "$@"; do
    case "$arg" in
        --skip-gate) SKIP_GATE=1 ;;
        --with-gui) WITH_GUI=1 ;;
        -h | --help)
            sed -n '2,28p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'
            exit 0
            ;;
        *)
            echo "package: unknown flag $arg（只支持 --skip-gate / --with-gui）" >&2
            exit 2
            ;;
    esac
done

say() { printf '%s\n' "$*"; }
die() {
    printf 'package: %s\n' "$*" >&2
    exit 1
}

# ---- 1. 门禁（判据只有一份：scripts/gate.sh → gate_core.py）----
if [ "$SKIP_GATE" -eq 0 ]; then
    say "== gate: bash scripts/gate.sh（不传 --skip-release，SKIP≠PASS）"
    bash scripts/gate.sh || die "release gate failed — aborting"
else
    say "== gate: skipped by --skip-gate（本脚本仍会做产物与能力指纹自检）"
fi

command -v cargo >/dev/null 2>&1 || die "no cargo on PATH（本仓 Rust 工具链只在 WSL/Unix）"
command -v tar >/dev/null 2>&1 || die "no tar on PATH"
command -v sha256sum >/dev/null 2>&1 || die "no sha256sum on PATH"

# ---- 2. 版本（单一真源：workspace.package.version）----
ver="$(grep -m1 '^version = "' Cargo.toml | sed -E 's/^version = "([^"]+)".*/\1/')"
[ -n "$ver" ] || die "cannot read workspace version from Cargo.toml"
say "== version: $ver"

# ---- 3. 定位 release 产物：让 cargo 自己报路径，不在脚本里再发明一套决议 ----
# （门禁侧的决议规则在 scripts/gate_core.py::_rgx_release_bin，这里只「问 cargo」。）
locate_bin() {
    cargo build --release -p "$1" ${2:+$2} --message-format=json 2>/dev/null |
        sed -n 's/.*"executable":"\([^"]*\)".*/\1/p' | tail -1
}

say "== build: rgx-cli (release)"
bin="$(locate_bin rgx-cli || true)"
if [ -z "${bin:-}" ] || [ ! -f "$bin" ]; then
    # 兜底：与门禁同一优先级（RGX_RELEASE_BIN > CARGO_TARGET_DIR > 仓内 target）。
    exe="rgx"
    if [ -n "${RGX_RELEASE_BIN:-}" ]; then
        bin="$RGX_RELEASE_BIN"
    elif [ -n "${CARGO_TARGET_DIR:-}" ]; then
        bin="$CARGO_TARGET_DIR/release/$exe"
    else
        bin="$REPO/target/release/$exe"
    fi
fi
[ -f "$bin" ] || die "missing release binary（cargo 没报可执行文件，也不用兜底路径）: $bin"
say "    bin: $bin"

gui_bin=""
if [ "$WITH_GUI" -eq 1 ]; then
    say "== build: rgx-gui (feature=workbench，显式开启)"
    gui_bin="$(locate_bin rgx-viz ' --features workbench --bin rgx-gui' || true)"
    if [ -z "${gui_bin:-}" ] || [ ! -f "$gui_bin" ]; then
        die "missing rgx-gui after build（--with-gui 显式要求它）"
    fi
    # 判据照抄 package-release.ps1:88-89：无参 ⇒ 用法行 + 退出码 2（不猜窗口行为）。
    gui_out="$("$gui_bin" 2>&1 || true)"
    if ! printf '%s' "$gui_out" | grep -q "usage: rgx-gui"; then
        die "rgx-gui 无参冒烟失败（应打 usage 行）: $gui_out"
    fi
    say "    gui: $gui_bin（无参冒烟 OK）"
fi

# ---- 4. 打包 ----
os="$(uname -s | tr 'A-Z' 'a-z')"
arch="$(uname -m)"
case "$arch" in
    amd64) arch="x86_64" ;;
    arm64) arch="aarch64" ;;
esac
tarball="rgx-v$ver-$os-$arch.tar.gz"

say "== package: dist/$tarball"
rm -rf dist
mkdir -p dist/stage
cp "$bin" dist/rgx
cp "$bin" dist/stage/rgx
if [ -n "$gui_bin" ]; then
    cp "$gui_bin" dist/rgx-gui
    cp "$gui_bin" dist/stage/rgx-gui
fi
cp README.md dist/stage/
cp LICENSE-APACHE dist/stage/
cp LICENSE-MIT dist/stage/
members=(rgx README.md LICENSE-APACHE LICENSE-MIT)
if [ -n "$gui_bin" ]; then
    members+=(rgx-gui)
fi
tar -czf "dist/$tarball" -C dist/stage "${members[@]}"
rm -rf dist/stage

(cd dist && sha256sum rgx "$tarball" >SHA256SUMS)
say "== sha256sum -c"
(cd dist && sha256sum -c SHA256SUMS) || die "SHA256SUMS verify failed"

# ---- 5. 能力指纹：产物真的带这些能力吗（防「下载页=旧窗旧代码」）----
# 缺一项就**不许发**：这不是「顺手检查」，是把交付物与判据绑在一起。
missing=""
have_cmd() { # $1 = 子命令首词，$2 = 期望出现在 usage 里的片段
    local out rc
    out="$("$bin" $1 2>&1)"
    rc=$?
    [ $rc -eq 2 ] && printf '%s' "$out" | grep -q "$2" || printf '%s\n' "$1"
}

say "== fingerprint: 产物能力自检"
printf '%s' "$("$bin" --version)" | grep -q "$ver" || missing="$missing version"
[ -z "$(have_cmd 'emit ls' 'emit ls')" ] || missing="$missing 'emit ls'"
[ -z "$(have_cmd 'validate-chunk' 'validate-chunk')" ] || missing="$missing 'validate-chunk'"
[ -z "$(have_cmd 'check' 'check <program')" ] || missing="$missing 'check'"

tools="$(printf '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}\n{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}\n' |
    "$bin" mcp 2>/dev/null | tail -1)"
for t in emit_ls check_program validate_chunk; do
    printf '%s' "$tools" | grep -q "\"name\":\"$t\"" || missing="$missing mcp:$t"
done

if [ -n "$missing" ]; then
    say "FINGERPRINT FAILED — 产物缺能力:$missing"
    say "  dist/ 已生成，但**不许发**（退出码 1）。"
    exit 1
fi
say "FINGERPRINT OK（version / emit ls / validate-chunk / check / mcp 3 工具）"

say "== done: dist/{rgx$([ -n "$gui_bin" ] && echo ', rgx-gui'), $tarball, SHA256SUMS}"
say "   ⚠ 本脚本产物集合默认不含 rgx-gui（ps1 含）——已知未对齐，见 docs/release-process.md"
