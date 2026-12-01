#!/usr/bin/env bash
# G3.1② 的**独立留出**判据：约定只在 train 上拟合，一致率只在 test 上算。
#
# ## 为什么需要这个脚本（2026-12-01）
#
# G3.1② 的判据行只要求「一致率 ≥95%」，**没有**写「必须独立点」——但那是留了个洞：
# 用同一批点拟合约定、再用同一批点算一致率，那个 100% 说明不了泛化
# （约定有五条规则 × 若干阈值，自由度足够把训练集背下来）。
# G3.1① 已经明确要求「**独立点**，不得用拟合点自证」，② 没理由在同一个漏洞上过关。
#
# ⇒ 本脚本做**分层留出**：每个字母的少数类先均匀撒进 test（少数类少，随机留会把
# 反类全留走 ⇒ 训练集再也拟合不出规则 ⇒ 留出验证变成自欺欺人），再按比例留多数类。
# 然后用 `rgx kin cfit` 只在 train 上拟合，用 `rgx kin selrate` 只在 test 上算一致率。
#
# ## 判据
#
# - **等价类口径 ≥95%**（门禁口径，owner 2026-11-28 拍板）；
# - 严格口径与机器歧义上限**一并报出**（不许只报好看的那个）；
# - **留出集里每个字母的两类都必须有样本**，否则该字母的结论不成立
#   （只有一类 ⇒ 任何规则都对得上 ⇒ 白送过关）。
#
# 用法：
#   bash scripts/g31_2_holdout.sh                        # 默认用 280L 全量集切分
#   SAMPLES=... FRAC=0.3 bash scripts/g31_2_holdout.sh
#   RGX_BIN=/path/to/rgx bash scripts/g31_2_holdout.sh
set -uo pipefail

RGX="${RGX_BIN:-./target/release/rgx}"
SAMPLES="${SAMPLES:-/mnt/d/roboguide-rust-data/kin_calib/bulk280l_all_clean.jsonl}"
EQUIV="${EQUIV:-/mnt/d/roboguide-rust-data/kin_calib/model_m900ib280l.json}"
FRAC="${FRAC:-0.3}"
WORK="${WORK:-/tmp/g31_2_holdout}"

if [ ! -x "$RGX" ]; then
    echo "rgx 不可执行：$RGX（用 RGX_BIN 指定）" >&2
    exit 2
fi
if [ ! -f "$SAMPLES" ]; then
    echo "样本不存在：$SAMPLES（用 SAMPLES 指定）" >&2
    exit 2
fi
mkdir -p "$WORK"

# ① 分层切分（口径与 `rgx-kin::config_fit::split_holdout` 一致）
python3 - "$SAMPLES" "$FRAC" "$WORK" <<'PY'
import json, sys, collections

samples, frac, work = sys.argv[1], float(sys.argv[2]), sys.argv[3]
rows = [json.loads(l) for l in open(samples, encoding='utf-8') if l.strip()]

def letters(cfg):
    a = cfg.split(',')[0].split()
    return (a[0] == 'F', a[1] == 'U', a[2] == 'T')

hold = set()
for idx in range(3):
    pos = [i for i, r in enumerate(rows) if letters(r['cfg'])[idx]]
    neg = [i for i, r in enumerate(rows) if not letters(r['cfg'])[idx]]
    minority = pos if len(pos) <= len(neg) else neg
    if not minority:
        continue
    k = max(1, round(len(minority) * frac))
    step = max(1, len(minority) // k)
    for j in range(k):
        hold.add(minority[min(j * step, len(minority) - 1)])
rest = [i for i in range(len(rows)) if i not in hold]
k = max(0, round(len(rest) * frac))
if k:
    step = max(1, len(rest) // k)
    for j in range(k):
        hold.add(rest[min(j * step, len(rest) - 1)])

train = [rows[i] for i in range(len(rows)) if i not in hold]
test = [rows[i] for i in sorted(hold)]
for name, part in (("train", train), ("test", test)):
    with open(f"{work}/{name}.jsonl", "w", encoding='utf-8') as fh:
        for r in part:
            fh.write(json.dumps(r, ensure_ascii=False) + "\n")

def dist(rs):
    c = collections.Counter(letters(r['cfg']) for r in rs)
    return "  ".join(f"{'F' if k[0] else 'N'}{'U' if k[1] else 'D'}{'T' if k[2] else 'B'}×{v}"
                     for k, v in sorted(c.items()))

print(f"切分：train {len(train)} / test {len(test)}（frac={frac}）")
print(f"  train 字母分布：{dist(train)}")
print(f"  test  字母分布：{dist(test)}")

# ② 留出集里每个字母都必须两类齐全，否则该字母的结论不成立
bad = []
for idx, name in enumerate(("front(F/N)", "up(U/D)", "top(T/B)")):
    if not any(letters(r['cfg'])[idx] for r in test):
        bad.append(f"{name} 在 test 里只有负类")
    if not any(not letters(r['cfg'])[idx] for r in test):
        bad.append(f"{name} 在 test 里只有正类")
if bad:
    print()
    for b in bad:
        print(f"⚠ {b} ⇒ 该字母的留出结论**不成立**（不是通过，是没验）")
PY

echo
echo "===== ① 只用 train 拟合约定（test 完全不参与）"
"$RGX" kin cfit --in "$WORK/train.jsonl" --equiv "$EQUIV" \
    --out "$WORK/conv_train.json" --allow-partial --holdout 0 2>&1 \
    | sed -n '/逐字母拟合/,/^$/p'

echo
echo "===== ② 该约定在 test（未参与拟合）上的表现"
"$RGX" kin selrate --samples "$WORK/test.jsonl" --equiv "$EQUIV" \
    --convention "$WORK/conv_train.json" --require-arrived --json > "$WORK/eval.json" 2>&1

python3 - "$WORK/eval.json" <<'PY'
import json, sys
d = json.load(open(sys.argv[1]))
n = d["samples"]
# ⚠ 显式挡 n==0（2026-12-01 横扫）：原来只靠下面 `equiv / n` 除零崩掉才失败，
# 那是**偶然**保护 —— 若有人把 f-string 挪到 ok 计算之后，n==0 时会算出
# `0 >= 0 and d["pass"]` ⇒ 可能 PASS。空集上的"100%"是纯粹的假绿。
if n == 0:
    print("FAIL：独立留出集为空（n=0）⇒ 一致率无从计算；空集上不许判 PASS")
    sys.exit(1)
equiv = d["matched_equiv"]
strict = d["matched"]
print(f"test 样本数 = {n}")
print(f"  等价类（**门禁口径**）{equiv}/{n} = {equiv / n * 100:.1f}%   pass={d['pass']}")
print(f"  严格口径              {strict}/{n} = {strict / n * 100:.1f}%")
print(f"  机器歧义行            {d['ambiguous_rows']}")
print(f"  约定                  {d['convention']}")
ok = equiv >= n * 0.95 and d["pass"]
print()
print(("PASS" if ok else "FAIL") + f"：独立留出上等价类 {equiv / n * 100:.1f}%（门 ≥95%）")
sys.exit(0 if ok else 1)
PY
