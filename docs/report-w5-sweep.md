# W5 横扫/质量缺口线 报告（2026-12-05，24h 生产级推进战役）

> 分支 `w5-sweep-24h`（worktree `D:\roboguide-rust-wt-w5`，**未 push**）。
> 交付四件：G3.4 语料横扫有账、deferred 桶审计、同病横扫五类、测试缺口闭合/挂账。
> 口径：**报数带分母**；桶计数 != 影响行数；数据真源 `D:\roboguide-rust-data\` 永不入库。

## 0. 一句话结论

已实例化语料面 **全部解析通过**（修复 1 类格式变体后 0 issue）、G1.1 红线零退化；
deferred=290 已按**逐行 diff** 分成 5 桶（1075/22/21/21/16 行）；
同病五类横扫 27 处 must-fix 已修 13 处真病灶、其余为已声明例外，现 must-fix=0；
新增 8 条回归（2 条 fmt + 6 条横扫器）。
**挂账**：G3.4 门文本的「118 台」清单未实例化（Lead 2026-12-05 裁定：不发明分母，
待 checker 侧 118 台备份目录生成清单后补扫）。

## 1. G3.4 语料横扫表

### 1.1 判据与分母口径

- 门文本（acceptance-gates G3.4）：「118 台语料解析+FK 全通过」。
- **「118 台」清单在仓内与数据目录均未实例化**（门文本 2026-11-17 P0 骨架 `10a095b`
  写入，此后无清单文件）。本次按 Lead 裁定出账 = **已实例化语料面**，118 台清单列挂账缺口。
- 单位说明：「台」= 工位x机器人实例；文件面另计（.ls/.tp/.sv/def）。

### 1.2 Face A - RG 工位语料（门禁语料，RGX_CORPUS_DIR 清单所指）

真源：`D:\ROBOGUIDE_重装前备份_20261014\My Workcells\`（23 台 = 23 工位xRobot_1）。
复跑：`rgx scan "D:/ROBOGUIDE_重装前备份_20261014/My Workcells"`

| 项 | 总数 | 通过 | 失败 | 未覆盖 |
|---|---|---|---|---|
| .ls 文件 | 4122 | 2928 程序全过（+1194 非程序按设计跳过） | **0**（修复前 99） | - |
| .ls 运动语句 | 36114 | 36114 | 0 | - |
| .ls 位置记录 | 34352 | 34352（含 **153 未示教占位**） | 0（修复前 153 块被丢） | - |
| .tp 文件 | 8036 | 8036（字节验证坏 0） | 0 | - |
| .sv 文件 | 1530 | 1530 解析 OK | 0 | - |
| 同名 .ls/.tp 对（G1.1） | 1162 | ok=1162（其中 deferred=290） | mismatch=**0** | - |

**修复的格式变体（规则+横扫+例外三件套）**：

| 项 | 内容 |
|---|---|
| 病灶 | 99 文件 153 个**空体位置块** `P[n]{CR/LF};`（花括号体内无任何字段）被解析器丢弃，scan 报「静默丢失」 |
| 语料证据 | 形态固定：153/153 块花括号体去空白后为空；集中在 Tesla_bl3_hod_020rb01_SSW / bor050r1 的 Touch-fixture / Zero-calib Macro（`L P[1] ... INC` 运行时才示教）——**非发明形态** |
| 规则 | `ls.rs::parse_pos_block`：空体块 = **未示教/占位位置记录**，计入 `positions` 且 xyzwpr/joints/e1=None（与 tpLs 占位同形）；**非空体**又无 GP1/UF/CONFIG 的块仍是坏块（不解析，防护报警口径不变） |
| 回归 | `parses_empty_body_pos_block_as_untaught_placeholder` + `empty_body_pos_blocks_crosscheck_equal`（旧代码 positions.len()=0 会红） |
| 横扫（全量重扫） | 修复前 99 issue -> **修复后 0 issue**；位置计数 34199 -> 34352（+153 逐块吻合）；G1.1 crosscheck 1162 mismatch=0 零退化 |
| 例外 | 1162 对 G1.1 语料中**不含**空体块（逐文件核过 0/1162）；这 99 文件无 .tp 孪生 => 无 oracle 对拍腿 |

### 1.3 Face B - 机型库 FK（def_coverage_gate.sh，判据=零位 FK）

真源：`C:\ProgramData\FANUC\ROBOGUIDE\Robot Library\*-3d.def`（156 件）。

| 类 | 数 | 判定 |
|---|---|---|
| 零位 FK 通过（无机型硬编码） | **117** | PASS（门：>=117 且未归类=0） |
| 按轴数正确拒绝（4/5/7 轴） | 38 | 正确行为（6 轴内核不硬编） |
| 结构缺失（无 UnitLink） | 1 | 导轨/门体类 |
| **未归类失败** | **0** | - |

**与「解析+FK 全通过」的距离**：这是**机型 def 面**的零位 FK；程序面 FK（.ls 位置->TCP）
需逐台机型映射，且 D2（M-900iB `-3d.def` 是 CAD 摆放不是运动学）未解前 330L 的 def 链
FK 不可当真值（error-bands D2）。G3.4 的「FK 全通过」在清单实例化后应定义为：
逐台 `解析通过 且 其机型 FK 出得了数（或归因拒绝）`。

### 1.4 Face C - .sv oracle 面（G1.6 既有账，本轮未重跑）

`D:\roboguide-rust-data\sv_re_archive_2026-11-20\` 6 件 + kconvars oracle：
sysmast/sysservo/sysspot/syspress/dcsioc=100%，sysvars=97.5%>=95% 过门
（详见 docs/fmt-residual.md 二节；复跑 `rgx fmt svcheck`）。

### 1.5 Face D - 产线备份扩展面（抽样，能跑多少跑多少）

| 根 | .ls | .tp | .sv | 同名对 | 结果 |
|---|---|---|---|---|---|
| `D:\Downloads\01_机器人备份\B2_LS_0916`（83 站点目录） | 20034 | 5027 | 1749 | 4945 | **全部通过**（0 issue） |
| `D:\Downloads\01_机器人备份\` 全集 | 77172 | 150238 | 42631 | 未扫 | **未覆盖**（3253 个站点目录；本轮 time-box 未全量） |

### 1.6 未覆盖 / 挂账

| # | 缺口 | 处置 |
|---|---|---|
| 1 | **G3.4「118 台」清单未实例化** | 挂账：清单应从 checker 侧 118 台备份目录生成（不是拍脑袋数）；到货后按本报告口径补扫一行一命 |
| 2 | 产线备份全集未全量扫（约 23 万文件） | 挂账：`rgx scan` 已验证可跑，可夜间批跑 |
| 3 | 程序面 FK（逐台机型映射） | 依赖 D2 + 机型归属表；FK 拒绝必须逐条归因不许静默 |

## 2. deferred 桶审计（G1.1 crosscheck，2026-12-05 复跑）

复跑：`rgx fmt crosscheck D:\roboguide-rust-data\ls_pairs_rg_all.jsonl ...`
=> `pairs=1162 ok=1162 (deferred=290) mismatch=0`（红线零退化）。

**口径分开写**（issue-6107）：**桶计数（对数）!= 影响行数（逐行 diff）**。

| 桶（成因） | 逐行 diff 数 | 影响对数 | 性质 | typed 方案 / 处置 |
|---|---|---|---|---|
| tpLs 占位（joint/extended form） | **1075** | 249 | oracle 不可比（tpLs 不渲染该形态值；我方解析不缺） | 我方已 typed；根治=tpLs 补渲染（checker 领地）或永久标「oracle 不可比」 |
| 跨形态 joint-vs-xyz | **22** | 22（1 文件 FRES_PED_TIPCHANG_GUN1.LS） | FK 前不可比 | **可激活**：rgx-kin FK 已落地 => 按程序机型 FK 桥接后对拍（hp 线活；动对拍口径需再跑 G1.1） |
| tpLs 吞 search 尾巴后选项 | **21** | 19 | oracle 不可比（退化侧无占位 token） | 已 `native-only: [Rtcp]` 逐行记账（ls.rs::options_swallow_native_only） |
| tpLs 整条吞 DB 尾巴 | **21** | 5 | oracle 不可比（同上） | 已 `native-only: [...]` 逐行记账（ls.rs::options_swallow_db_tail） |
| info 级：变速度渲染差（R[n]mm/sec vs Percent(n)） | **16** | 2（MOV_2PNT/MOV_4PNT） | tpLs 已知渲染局限，**info 不判失配** | 口径固化在 ls.rs::crosscheck_fields（var_speed => info） |
| **合计** | **1155** | deferred 对 **290**（桶可重叠：249+22+19+5+2=297） | mismatch 0 | - |

**不能 typed 的**已挂账进 docs/fmt-residual.md 三节 / docs/error-bands.md 可比面纪律；
**可 typed 的**只剩 22 对 FK 激活（跨形态数值比对），属新增比对面而非解析缺口。

## 3. 同病横扫五类（规则 -> 发现点 -> 修复 -> 例外）

扫描器：`scripts/sweep_same_disease.py`（规则的机器可跑形态）+
`scripts/test_sweep_same_disease.py`（防扫描器自身假绿 + 真回归门）。

| 类 | 规则 | 发现点（修复前） | 修复 | 例外 |
|---|---|---|---|---|
| (i) GBK 崩溃面 | subprocess text=True 必配 encoding+errors=replace；open(w) 必配 encoding；控制台不裸打特殊符号 | **11 处** text=True 无 encoding（fix_frvirt_paths/g13x_storm_guard/g23_com_run/g23_dense_probe/g23_rg_capture x2/g23_shots x2/g23_state_capture/kin_calib_sample/rg_desktop） | 11 处全补 encoding=utf-8, errors=replace（issue-5445 同病：GBK 解 UTF-8 -> reader 崩 -> stdout 被吞 -> 假阴性） | - |
| (ii) CRLF 污染 | .gitattributes：仓内一律 LF（* text=auto eol=lf） | **1 处**：docs/handoff-2026-11-25.md（297 行 CRLF） | 转 LF | *.ps1 x4（eol=crlf 显式声明） |
| (iii) 锚点替换自伤 | 回写类 str.replace 必须 count=1 或先断言命中唯一；needle >=2 行上下文 | **0**（历史 5 次是会话级 Edit 自伤，非仓内代码） | - | 规则固化在扫描器 rule_anchor；仓内现状 0 |
| (iv) 静默 ok / 假绿 | 禁 \|\| true 吞退出码、except: pass、无判据的 SilentlyContinue | **0**（preflight.sh 内 2>/dev/null / \|\| true 均带注释声明口径，不算病灶） | - | preflight 假绿防护已有专门测试（test_preflight_false_green.py） |
| (v) 机器路径写死 | 不写死用户目录；env 覆盖 > 扫已知位（rg_lease/kin_calib_sample 既定口径） | **3 文件 4 处**：t01_channel_dynamic.py x2（Eric Jia roboguide-mcp 直插 sys.path）、calib_channel.py DEFAULT_SERVER（Eric Jia 路径当默认） | 新增 calib_channel.mcp_repo_dir()/default_mcp_server()（RGX_MCP_REPO/RGX_MCP_SERVER > 扫 D:\roboguide-mcp x2 > C:\Users\*\roboguide-mcp）；t01 两处改调发现函数 | rg_lease 候选表 x3 + calib 发现表 x2 = **允许形态**（env 在窗内） |

横扫终态：`python scripts/sweep_same_disease.py` => **must-fix=0**（5 类全净）。

## 4. 新增测试清单（拦什么）

| 测试 | 位置 | 拦什么 |
|---|---|---|
| parses_empty_body_pos_block_as_untaught_placeholder | crates/rgx-fmt/src/ls.rs | 空体位置块被静默丢弃（seen!=parsed 假缺口）；同时钉死「非空体无字段=坏块仍不解析」不许放水 |
| empty_body_pos_blocks_crosscheck_equal | 同上 | 占位对占位被误判 mismatch（deferred/mismatch 口径漂移） |
| test_gbk_rule_catches_text_without_encoding | scripts/test_sweep_same_disease.py | 扫描器 GBK 规则失效（假绿） |
| test_gbk_rule_accepts_encoding_pair | 同上 | 规则误伤带 encoding 的调用 |
| test_crlf_rule_catches_crlf | 同上 | 扫描器 CRLF 规则失效 |
| test_paths_rule_catches_bare_machine_path | 同上 | 机器路径无 env 覆盖溜回来 |
| test_paths_rule_allows_env_override_form | 同上 | 规则误伤合法发现形态 |
| test_repo_has_zero_must_fix | 同上 | **真回归门**：谁把 GBK/CRLF/机器路径写回仓库，这条红 |

（合计 8 条；不追覆盖率数字，每条对应一个今天就能拦住的真回归。）

## 5. 红线自检（改了什么就跑什么）

| 红线 | 输出 |
|---|---|
| 改 rgx-fmt => G1.1 对拍 | rgx fmt crosscheck ls_pairs_rg_all.jsonl => **pairs=1162 ok=1162 (deferred=290) mismatch=0**（修复前后各跑一遍，零退化） |
| cargo fmt --check | OK |
| cargo clippy --workspace -- -D warnings | OK |
| cargo test --workspace | **388 passed / 0 failed**（含新增 2 条 fmt 测试；3 ignored 为既有） |
| rgx golden selfcheck | **未跑**（未动 rgx-kin；改动面=rgx-fmt/ls.rs + scripts/） |
| 数据政策 | 语料/备份/金标准未入库；commit 只含代码+文档；合成测试字符串自造 |
| 不发明形态 | 空体位置块 153/153 同形态（真语料复现）才 typed；「118 台」分母不发明（挂账） |
| 禁 push | 全部 commit 在 w5-sweep-24h，未 push |

## 6. commit 列表

见分支 w5-sweep-24h 的 `git log --oneline`（收工实况）。

## 7. 残余风险 / 给 Lead 的移交

1. **G3.4 完成判据未闭合**是分母问题不是解析问题：解析面已全过；清单一到即可逐台对账。
2. calib_channel.py 有跨线前科（12-01 两线各改一次）——本次只加了 mcp_repo_dir()
   发现函数 + DEFAULT_SERVER 语义（值从常量改为运行时发现），已登记 plan 六节跨线登记区。
3. Face D 全集（23 万文件）建议排夜间批跑；rgx scan 单进程即可。
4. 22 对跨形态 FK 激活（FRES_PED_TIPCHANG_GUN1）建议派 hp 线（机型归属逐程序核）。
5. python-debt-budget.json 预算已随本次 Python 净增同提交更新（+271 行，理由/偿还条件在案）。
