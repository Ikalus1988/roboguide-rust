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
#   bash scripts/package-release.sh --with-compiler <path>   # 随包带编译组件（如 ktrans.exe）
#
# 产物（都在 `dist/`，已被 .gitignore 忽略）：
#   rgx                         固定名交付（内部日常用）
#   rgx-v<ver>-<os>-<arch>.tar.gz  rgx + README + LICENSE（可对外分发）
#   SHA256SUMS                  上面两件的哈希（LF 行尾）
#
# ## 随包组件（--with-compiler）
# 用户 2026-12-08 定：「**发版能带依赖**」「**不需要 RG 本身，组件即可**」
# ⇒ 允许把**组件**（如 WinOLPC 的 `ktrans.exe`，把 `.KL` 编成控制器可跑的程序）打进包里，
#   让**没装 ROBOGUIDE 的机器**也能离线编 `.pc`。
# ⇒ 带进来时必写 `BUNDLED.txt`：来源路径、字节数、sha256、以及一句许可提醒
#   （组件是厂商专有二进制，**再分发前请确认你的许可范围**）——这是提醒，不是拦路。
# ⇒ **组件不在本仓、不入 git**（只随构建产物分发）；组件缺失 ⇒ 直接失败，不许悄悄少带。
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
COMPILER=""
# ⚠ 用 `while` 而不是 `for "$@"`：`--with-compiler <path>` 需要吃掉下一个参数，
# 而 `for` 的参数列表在循环开始时就已展开，`shift` 对它无效（会把它当未知 flag）。
while [ $# -gt 0 ]; do
    arg="$1"
    shift
    case "$arg" in
        --skip-gate) SKIP_GATE=1 ;;
        --with-gui) WITH_GUI=1 ;;
        --with-compiler)
            COMPILER="${1:-}"
            [ $# -gt 0 ] && shift
            [ -n "$COMPILER" ] || {
                echo "package: --with-compiler 需要一个路径（组件文件或含它的目录）" >&2
                exit 2
            }
            ;;
        -h | --help)
            sed -n '2,36p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'
            exit 0
            ;;
        *)
            echo "package: unknown flag $arg（只支持 --skip-gate / --with-gui / --with-compiler <path>）" >&2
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

# ---- 3b. 随包组件（用户 2026-12-08：「发版能带依赖」「不需要 RG 本身，组件即可」）----
comp_name=""
comp_sha=""
if [ -n "$COMPILER" ]; then
    src="$COMPILER"
    if [ -d "$src" ]; then
        # 目录：只取常见的编译器组件名（ktrans 优先），找不到就报错，不猜
        found=""
        for cand in ktrans.exe ktrans; do
            [ -f "$src/$cand" ] && found="$src/$cand" && break
        done
        [ -n "$found" ] || die "--with-compiler 目录里没有 ktrans(.exe)：$src"
        src="$found"
    fi
    [ -f "$src" ] || die "--with-compiler 指定的组件不存在：$src"
    comp_name="$(basename "$src")"
    comp_size="$(wc -c <"$src" | tr -d ' ')"
    comp_sha="$(sha256sum "$src" | cut -d' ' -f1)"
    say "== component: $comp_name（$comp_size B，sha256 ${comp_sha:0:16}…）"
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
if [ -n "$comp_name" ]; then
    mkdir -p dist/stage/tools
    cp "$COMPILER" "dist/stage/tools/$comp_name"
    members+=(tools BUNDLED.txt)
    {
        printf '本包随带的外部组件（来源：本机构建机上的 %s）\n' "$COMPILER"
        printf '  %s  %s bytes  sha256=%s\n' "$comp_name" "$comp_size" "$comp_sha"
        printf '\n用途：把 .KL 编成控制器可加载的程序（.pc），使没装 ROBOGUIDE 的机器也能离线编译。\n'
        printf '许可提醒：这是厂商专有二进制，随包再分发前请确认你的许可范围。\n'
    } >dist/stage/BUNDLED.txt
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
