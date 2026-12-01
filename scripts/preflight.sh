#!/usr/bin/env bash
# 开工自检（SOP §1 开场五步 + AGENTS.md 的三条记忆约定）—— **可执行，不靠记性**。
#
# ## 为什么要有这个脚本（2026-12-01 自曝）
#
# 那一轮会话里我连续漏了五件事，全是「文档写了、但没人检查」：
#   1. SOP §1.5「认领任务：在挂载 issue 下留一行」—— 14 笔提交，0 次带 issue 号；
#   2. SOP §1.1「读 CLAUDE.md → plan → gates → boundaries」—— 没读，凭记忆干；
#   3. CLAUDE.md「改运动学 → 必跑金标准差分」—— 改了 13 个 rgx-kin 文件，0 次跑；
#   4. AGENTS.md「Daily notes: memory/YYYY-MM-DD.md」—— 当天笔记不存在；
#   5. AGENTS.md「Progress: PROGRESS.md」—— 文件不存在；
#   6. AGENTS.md「misakanet 遇错先查」—— 多次报错，一次没查。
#
# 根因不是「忘了」，是**这些约定没有任何机器检查**：光读一遍文档，
# 人（和 agent）都会在第一个具体问题出现后把它挤到背景里。
# ⇒ 把「开工/收尾要确认的事」变成一个能跑出 PASS/FAIL 的脚本。
#
# 用法：
#   bash scripts/preflight.sh            # 开工前
#   bash scripts/preflight.sh --closing  # 收尾前（多查提交/落卷/handoff 日期）
set -uo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO" || exit 2
CLOSING=0
[ "${1:-}" = "--closing" ] && CLOSING=1

# ⚠ "家目录"的两种算法都会错，所以认 AGENTS.md 的实体位置（2026-12-01 修）：
# - 主仓里跑：AGENTS.md 在 repo 之外的 workspace 根（= $HOME）
# - **worktree 里跑**：`$REPO/..` 是 `.cindy-worktrees/`，**不是家目录**
#   ⇒ 原实现每个 worktree 会话都报「缺今日笔记」，而笔记其实写在仓内。
# 判据取"哪个目录真的有 AGENTS.md"，找不到才退回 $HOME。
HOME_DIR=""
for d in "$HOME" "$(cd "$REPO/.." && pwd)" "$REPO"; do
    if [ -f "$d/AGENTS.md" ]; then
        HOME_DIR="$d"
        break
    fi
done
[ -n "$HOME_DIR" ] || HOME_DIR="$HOME"

# ── git 可用性探针（2026-12-01 修：**WSL × worktree** 下 git 可能整体不可用）
#
# 实测现场：worktree 的 `.git` 文件里写的是 **Windows 绝对路径**
#   `gitdir: C:/Users/.../roboguide-rust/.git/worktrees/<name>`
# WSL 的 git 把它当**相对路径**拼成 `<worktree>/C:/Users/...` ⇒ **每一条 git 命令都
# fatal: not a git repository**。而 ③ 写的是 `git status --porcelain 2>/dev/null | wc -l`
# ⇒ 失败时输出为空 ⇒ 报「✓ 工作区干净」（**假绿**）。③④⑧⑨ 全部靠 git，一起空转。
# 本仓的 Rust 门禁**只能在 WSL**跑，所以这个组合不是边角场景，是常态。
# ⇒ 与前几次横扫同一个套路：**默认分支绝不能是「通过」**。
GIT_OK=0
GIT_ERR="$(git rev-parse --git-dir 2>&1 >/dev/null)" && GIT_OK=1

git_unknown() {
    note "**无法判定** $1：git 连不上本仓库（${GIT_ERR:-unknown}）"
    note "  ⇒ 在 **git-bash** 里跑本条目的检查；或把 worktree 的 .git 改成相对路径"
    note "     gitdir: ../../.git/worktrees/<name> （Win 与 WSL 两边都能解析）"
}

DATE_SH="$(date +%F)"
fail=0
warn=0

ok()   { printf '  \033[32m✓\033[0m %s\n' "$*"; }
bad()  { printf '  \033[31m✗\033[0m %s\n' "$*"; fail=$((fail + 1)); }
note() { printf '  \033[33m!\033[0m %s\n' "$*"; warn=$((warn + 1)); }
sec()  { printf '\n\033[1m%s\033[0m\n' "$*"; }

sec "① SOP §1.1 三件套 + 硬规则入口（存在性；读没读只有自己知道，但先确认文件在）"
for f in CLAUDE.md docs/plan.md docs/acceptance-gates.md docs/repo-boundaries.md docs/agent-sop.md; do
    if [ -f "$f" ]; then ok "$f"; else bad "$f 缺失"; fi
done

sec "② SOP §1.2 最新 handoff（必须是**当日或最近**的那一份）"
latest=$(ls -1 docs/handoff-*.md 2>/dev/null | sort | tail -1)
if [ -n "$latest" ]; then
    ok "最新 handoff: $latest"
    # handoff 日期与今天差几天
    hd=$(basename "$latest" .md | sed 's/handoff-//')
    if [ "$hd" = "$DATE_SH" ]; then
        ok "handoff 日期 = 今天（$DATE_SH）"
    else
        note "最新 handoff 是 $hd，今天 $DATE_SH ⇒ 本会话的活要么写进 $latest 的续节，要么新建 docs/handoff-$DATE_SH.md（SOP §7）"
    fi
else
    bad "docs/ 里没有 handoff 文件"
fi

sec "③ SOP §1.3 git 状态（有没有别人未推/未收的活）"
# ⚠ 本脚本常在 WSL 里跑（Rust 工具链只在 WSL），而 WSL 的 git 会把 CRLF/权限
# 判成「134 个修改」—— Windows 侧同一条命令只报 1 个。**用 `-c core.autocrlf=false`
# + 只数真实差异**，否则每次开工都会误报「工作区脏」，久而久之提醒就被无视了
# （这正是 2026-12-01 那次漏检的一个同源毛病：假信号会训练人忽略真信号）。
if [ "$GIT_OK" = "0" ]; then
    # ⚠ **不许**让「git 跑不动」落进「✓ 工作区干净」那个默认分支（2026-12-01 实测假绿）
    git_unknown "工作区是否干净、有没有未推/未收的活"
else
dirty=$(git -c core.autocrlf=false -c core.fileMode=false status --porcelain 2>/dev/null | grep -v '^?? ' | wc -l | tr -d ' ')
if [ "$dirty" = "0" ]; then ok "工作区干净"; else note "工作区有 $dirty 个未提交变更："; git status --short | head -5 | sed 's/^/      /'; fi
up=$(git rev-parse --abbrev-ref --symbolic-full-name '@{u}' 2>/dev/null)
if [ -n "$up" ]; then
    ab=$(git rev-list --left-right --count HEAD..."$up" 2>/dev/null | awk '{print "ahead="$1" behind="$2}')
    ok "跟踪 $up（$ab）"
else
    note "当前分支没有 upstream"
fi
other=$(git branch -a --format='%(refname:short)' | grep -v -E '^\*|^main$|origin/HEAD' | head -5)
[ -n "$other" ] && note "还有别的分支/worktree（确认没有未收的活）：$(echo "$other" | tr '\n' ' ')"
fi

sec "④ SOP §1.5 任务认领（挂载 issue）"
# 查 **trailer**（`Refs: #2`），不是查 subject —— subject 里不写 issue 号是正常的，
# 约定见 docs/commit-convention.md。只查 subject 会把这个检查变成恒假的噪音。
# 用「消息里出现 Refs: #N」判，而不是 `%(trailers:...)`：后者只认**消息末尾**的
# trailer 块，写在正文中间的会返回空（2026-12-01 自己踩过）⇒ 会变成恒假噪音。
if [ "$GIT_OK" = "0" ]; then
    git_unknown "最近提交有没有 Refs trailer"
    recent_with_refs=0
else
    recent_with_refs=$(git log -20 --format='%B' 2>/dev/null | grep -cE '^Refs: *#[0-9]+' || true)
fi
if [ "$GIT_OK" = "0" ]; then
    : # 已在上面报过「无法判定」，这里不再冒充结论
elif [ "${recent_with_refs:-0}" -gt 0 ]; then
    ok "最近 20 笔里有 $recent_with_refs 笔带 Refs trailer"
else
    note "最近 20 笔都**没有 Refs trailer** ⇒ 改 crates/ 的提交要带 \`Refs: #2\`（docs/commit-convention.md）"
fi

sec "⑤ 记忆约定（三条都要有实体文件）"
# ⚠ 路径口径（2026-12-01 修）：原实现用 `$REPO/..` 当"家目录"，
# **在 worktree 里会算成 `.cindy-worktrees/`** ⇒ 每个 worktree 会话都报
# 「缺今日笔记」，而那本笔记就写在仓内。假失败与假通过一样危险
# （handoff 十六/§十二 都踩过这个道理），所以这条必须两个位置都认：
#   ① 仓内 `memory/`（rgx 的 CLAUDE.md 口径：笔记随仓走，worktree 也有）
#   ② 工作区根 `memory/`（AGENTS.md 口径：家目录 = 仓库之外的 workspace）
# 任一存在即算有；两处都缺才提醒 -- 并在提醒里写明**查过哪两个位置**。
found_note=""
for d in "$REPO" "$HOME_DIR"; do
    if [ -f "$d/memory/$DATE_SH.md" ]; then
        found_note="$d/memory/$DATE_SH.md"
        break
    fi
done
if [ -n "$found_note" ]; then
    ok "今日笔记 ${found_note#"$REPO"/}"
else
    note "缺今日笔记 memory/$DATE_SH.md（查过：$REPO/memory/ 与 $HOME_DIR/memory/）"
fi
if [ -f "$REPO/PROGRESS.md" ]; then
    ok "PROGRESS.md"
else
    note "缺 PROGRESS.md（AGENTS.md: 由 skill progress-memory 维护，会话启动 status / 收尾 checkpoint）"
fi
# lessons 同理：仓内优先，其次工作区
lessons_dir=""
for d in "$REPO" "$HOME_DIR"; do
    if [ -d "$d/memory/lessons" ]; then
        lessons_dir="$d/memory/lessons"
        break
    fi
done
if [ -n "$lessons_dir" ]; then
    n=$(ls -1 "$lessons_dir"/*.md 2>/dev/null | wc -l | tr -d ' ')
    ok "memory/lessons/（$n 个 lesson）"
else
    note "缺 memory/lessons/（查过：$REPO/memory/ 与 $HOME_DIR/memory/）"
fi

sec "⑥ 仓内 COM 调用点（ADR-001/ADR-005 减债指标；只降不升）"
# ⚠ 2026-12-01 横扫修：原来用 `grep -rc ... | grep -v ':0' | wc -l`，那数的是
# **含 Dispatch 的文件数**，不是调用点数 ⇒ **同一个文件里再加一处完全不涨**
# （实测：rgx_com.py 里加第二处，真实 2、算法仍报 1）⇒ 减债指标可以被无声突破。
# ⇒ 改成数**出现次数**（`grep -o ... | wc -l`），这才是 ADR-005 说的「COM 入口数」。
# 另：一个 .py 都没有时说明这条根本没被检查，不许报「= 0」冒充通过。
py_n=$(ls scripts/*.py 2>/dev/null | wc -l | tr -d ' ')
if [ "$py_n" -eq 0 ]; then
    note "**无法判定** COM 入口数（scripts/ 下没有 .py）"
else
    com=$(grep -o 'Dispatch("FRRobot' scripts/*.py 2>/dev/null | wc -l | tr -d ' ')
    if [ "$com" -le 1 ]; then
        ok "COM 调用点 = $com 处（基线 1；口径=grep -o 计次，不是数文件）"
    else
        bad "COM 调用点 = $com 处 > 1（ADR-005 要求只降不升）"
    fi
fi

sec "⑦ Python 占比（ADR-005：只降不升）"
py=$(find scripts -name '*.py' -exec cat {} + 2>/dev/null | wc -l | tr -d ' ')
rs=$(find crates -name '*.rs' -exec cat {} + 2>/dev/null | wc -l | tr -d ' ')
if [ "$rs" -gt 0 ]; then
    printf '  python=%s rust=%s → 占比 %.1f%%（基线 22.1%%）\n' "$py" "$rs" "$(awk -v a="$py" -v b="$rs" 'BEGIN{print a*100/(a+b)}')"
fi

if [ "$CLOSING" = "1" ]; then
    sec "⑧ 收尾：本轮改过什么、该跑哪道门（CLAUDE.md 门禁底线）"
    # 基准怎么定（2026-12-01 两次修正，每次都是踩到「假绿」）：
    #
    # ① 不要用 `origin/main...HEAD` 当默认：**未提交**时恒为空 ⇒ 假绿。
    # ② `merge-base HEAD origin/main` 也不够：**已经 push 之后**它 == HEAD
    #    ⇒ diff 恒为空 ⇒ 无条件报「本轮没改 crates/」。本轮实测：用 merge-base
    #    看到 0 个 crates 文件，用会话起点看到 3 个 —— 那 3 个正是改了 rgx-fmt /
    #    rgx-cli 的两笔（`d1d33ef` / `c410015`），本该触发两道门。
    # ③ ⇒ 引入**收尾检查点**：每次 `--closing` 成功跑完把当时 HEAD 记下来，
    #    下次就从它开始算 ⇒ 「本轮」= 上一检查点之后。检查点放在 git dir 里
    #    （per-worktree、不入库）。
    # ④ 三条都拿不到（首次运行且 merge-base 退化）⇒ **明确说"无法判定"**，
    #    不许报一句自信的「没改 crates/」—— 假绿比报错更有害。
    # ⚠ git 不可用时 `$(git rev-parse --git-dir 2>/dev/null)` 是空串 ⇒ state_file 会变成
    # `/rgx-preflight-base`（**根目录**）。这不只是「读不到」，写入还会试图在 / 下建文件。
    # ⇒ 现在整条 ⑧ 在 GIT_OK=0 时走「无法判定」，不碰 state_file。
    state_file=""
    [ "$GIT_OK" = "1" ] && state_file="$(git rev-parse --git-dir 2>/dev/null)/rgx-preflight-base"
    base=""
    base_src=""
    if [ "$GIT_OK" = "0" ]; then
        base_src="(git 不可用 ⇒ 下面的门禁判断已跳过)"
    elif [ -n "${BASE:-}" ]; then
        base="$BASE"; base_src="BASE 环境变量"
    elif [ -f "$state_file" ]; then
        base="$(cat "$state_file" 2>/dev/null)"; base_src="上次收尾检查点"
    else
        mb="$(git merge-base HEAD origin/main 2>/dev/null || true)"
        if [ -n "$mb" ] && [ "$mb" != "$(git rev-parse HEAD)" ]; then
            base="$mb"; base_src="与 origin/main 的合并基"
        fi
    fi
    base_valid=1
    if [ "$GIT_OK" = "0" ]; then
        base_valid=0
        git_unknown "本轮改了哪些文件（⇒ 两道门是否该跑）"
    elif [ -z "$base" ]; then
        base_valid=0
        note "**无法判定**本轮改了哪些文件（HEAD 已在远端且无收尾检查点）⇒ 请用 \`BASE=<ref> bash scripts/preflight.sh --closing\` 指定本轮起点；**不要**据此认为「没改 crates/」"
        # ↑ 反引号必须转义：双引号里的 `…` 是**命令替换**，会去执行 ``BASE=<ref>`` 并报
        #   `ref: No such file or directory`，同时把提示文案吃掉一半（2026-12-01 实测踩到 ——
        #   这条分支平时不走到，首次走到才发现）。
        base="$(git rev-parse HEAD)"; base_src="(无有效基准 ⇒ 下面的门禁判断已跳过)"
    fi
    [ -n "$base" ] && echo "  基准：$base_src（${base:0:8}）"
    changed=$( { git diff --name-only "$base"...HEAD 2>/dev/null || true;                  git diff --name-only HEAD 2>/dev/null || true;                  git diff --cached --name-only 2>/dev/null || true; } | sort -u )
    if echo "$changed" | grep -q '^crates/rgx-fmt/'; then
        note "改了 rgx-fmt ⇒ **必跑 tpLs.js 对拍**（G1.1 零丢失口径）"
    fi
    if echo "$changed" | grep -q '^crates/rgx-kin/'; then
        note "改了 rgx-kin ⇒ **必跑金标准差分**（rgx golden selfcheck）+ 真数据 FK 复验"
    fi
    if echo "$changed" | grep -q '^crates/rgx-geom/'; then
        note "改了 rgx-geom ⇒ **必跑 G2.1 的 20/20**（自研窄相仍然是判据真源）"
    fi
    if ! echo "$changed" | grep -qE '^crates/'; then
        # ⚠ 只有在**基准有效且确实有信息量**时才敢说这句话。
        # 「基准 == HEAD 且工作区干净」与「真的一行没改」在数据上不可区分
        # （收尾检查点刚推进过就会这样）⇒ 这时只说"没有可判定内容"，别说"没改"。
        if [ "$base_valid" = "1" ] && [ -n "$changed" ]; then
            ok "本轮没改 crates/ ⇒ 不触发运动学/格式门"
        elif [ "$base_valid" = "1" ]; then
            note "基准（${base:0:8}）与 HEAD 重合且工作区干净 ⇒ 区分不出「本轮没改」还是「检查点已推进过」，**不作判断**（要看全貌请 BASE=<本轮起点>）"
        fi
    fi

    sec "⑨ 收尾：改 crates/ 的提交有没有带 Refs 挂载 issue（docs/commit-convention.md）"
    if [ "$GIT_OK" = "0" ]; then
        note "**无法判定** 这些提交有没有带 Refs：要先知道本轮改了哪些文件（见 ⑧）"
    elif echo "$changed" | grep -qE '^crates/'; then
        # ⚠ 2026-12-01 横扫修第三处假绿：原来 base_hint 写死 `eccb79e`，且
        # `git log "$base_hint"..HEAD 2>/dev/null` **ref 不存在时会静默空输出**
        # ⇒ `missing` 为空 ⇒ 报一句自信的「都带了 Refs」。实测：把 BASE_HINT 设成
        # 不存在的 hash，它照样说"都带了"（假绿）。
        # ⇒ 必须①先证明 ref 存在（rev-parse --verify）②ref 连不上 git log 也算失败。
        base_hint="${BASE_HINT:-eccb79e}"
        if ! git rev-parse --verify --quiet "${base_hint}^{commit}" >/dev/null 2>&1; then
            note "**无法判定** Refs（基准 ref \`$base_hint\` 在本仓不存在）⇒ 用 \`BASE_HINT=<存在的 ref>\` 重跑；**不要**据此认为「都带了 Refs」"
        else
            # 先确认这条 git log 真的跑得动（别把「命令失败」当成「没有遗漏」）
            if ! list=$(git log --format='%H' "$base_hint"..HEAD -- crates/ 2>&1); then
                note "**无法判定** Refs（\`git log $base_hint..HEAD -- crates/\` 执行失败）：$(printf '%s' "$list" | head -2)"
            else
                missing=$(printf '%s
' "$list" | while read -r c; do
                    [ -n "$c" ] || continue
                    if ! git log -1 --format='%B' "$c" | grep -qE '^Refs: *#[0-9]+'; then
                        git log -1 --format='      %h %s' "$c"
                    fi
                done)
                if [ -n "$missing" ]; then
                    note "以下提交改了 crates/ 但**没带 Refs 挂载 issue**（docs/commit-convention.md）："
                    echo "$missing" | head -8
                else
                    ok "改 crates/ 的提交都带了 Refs（$base_hint..HEAD）"
                fi
            fi
        fi
    elif [ "$base_valid" = "1" ] && [ -n "$changed" ]; then
        ok "本轮没改 crates/ ⇒ 不要求 Refs"
    fi
    # ⚠ 基准退化时这一条也保持沉默（与 ⑧ 同源：假绿比报错更有害）

    sec "⑩ 收尾：handoff 是否按当日日期落卷"
    if [ -f "docs/handoff-$DATE_SH.md" ]; then
        ok "docs/handoff-$DATE_SH.md 存在"
    else
        note "缺 docs/handoff-$DATE_SH.md（SOP §7：文件按**当日**日期；跨零点要拆）"
    fi

    # 推进检查点（见 ⑧ 的说明）：只有**没有硬缺失**时才推进，
    # 否则带着问题往前挪会让下一轮看不到这批改动。
    if [ "$GIT_OK" = "0" ]; then
        note "git 不可用 ⇒ 不记录收尾检查点"
    elif [ "$fail" -eq 0 ]; then
        git rev-parse HEAD > "$state_file" 2>/dev/null             && ok "已记录收尾检查点（下一轮的「本轮」从这里算）"
    else
        note "有硬缺失 ⇒ **不推进**检查点（下一轮仍能看到本批改动）"
    fi
fi

sec "结果"
if [ "$fail" -gt 0 ]; then
    printf '  \033[31mFAIL\033[0m：%d 条硬缺失、%d 条提醒\n' "$fail" "$warn"
    exit 1
fi
if [ "$warn" -gt 0 ]; then
    printf '  \033[33mPASS（带 %d 条提醒）\033[0m：没有硬缺失，但提醒项要看一眼再开工/收尾\n' "$warn"
else
    printf '  \033[32mPASS\033[0m：开工/收尾清单全过\n'
fi
