# rgx-fmt 解析面余量清单（2026-11-27 摸底）

> 轴归属：rgx-fmt 解析面 = hp 线（#3 轴板登记）；挂载点 #3。本文只写**余量、口径、复跑命令**。
> 一句话：**G1.1/G1.6 双门已过，余量全是收尾级**——sysvars 碎片 51 diff + 738 missing、
> crosscheck 290 对 deferred（其中 22 对 FK 现已可激活，1075 处卡在 tpLs oracle 占位符，
> 21 处 tpLs 吞 search 尾巴后的选项 / 19 对）。

## 一、oracle 出处配方（摸底顺手解掉的坑）

kconvars oracle 文本 = **FANUC 官方工具 kconvars.exe 转换 `.sv` 的输出**（WinOLPC 工具链，
`ai-robot-backup-checker/bin/kconvars.exe` 有副本，repo-boundaries 表=对拍 oracle 不作依赖）：

```bash
kconvars.exe <file>.sv <file>.kconvars.txt     # 用法：KConvars [/p] infile [outfile]
rgx fmt svcheck <file>.sv <file>.kconvars.txt  # 门禁命令（G1.6）
```

语料真源：`D:\roboguide-rust-data\sv_re_archive_2026-11-20\`（AOA_FE135_R01_260524 全备份
6 种 .sv，数据不入库）；本次 oracle 文本已按上式生成在同目录（`*.kconvars.txt`）。

## 二、.sv 面现状（本次实测，G1.6 口径）

| 文件 | oracle 叶 | match | diff | missing | 判定 |
|---|---|---|---|---|---|
| sysmast | 3983 | 3982 | 0 | 0 | **100%** OK |
| sysservo | 38473 | 38472 | 0 | 0 | **100%** OK |
| sysspot | 3723 | 3722 | 0 | 0 | **100%** OK |
| syspress | 8555 | 8554 | 0 | 0 | **100%** OK |
| dcsioc | 958 | 957 | 0 | 0 | **100%** OK |
| sysvars | 95777 | 93360 | **51** | **738** | 97.5% ≥95% 过门 |

（各文件 absent-records = kconvars 默认值不在二进制里，按「oracle 未存储默认值不判败」
口径不计。）

### sysvars 残余画像

**diff=51（值渲染不一致，按 Group）**：

| Group | diff | 初判 |
|---|---|---|
| $TPGL_OUTPUT | 28 | 渲染口径（大头） |
| $VIA_WORK | 9 | 渲染口径 |
| $POSCHK_GCFG | 6 | 渲染口径 |
| $VCMR_GRP | 2 | 渲染口径 |
| $UI_PANEDATA | 2 | 渲染口径 |
| $TPGL_CONFIG | 2 | 渲染口径 |
| 其他 | 2 | 杂项 |

**missing=738（解析未覆盖叶，按记录）**：$VCMR_GRP 322、$SLCELLIO 190、$SLCELLSU 81、
$SYSTEM_TIME 24、$UI_BBL_NOTE 10、$SGTMPSTAT1 6、$SGTMPRTIME 3，其余 ~200 为
`$GROUP[n].$…` 组结构叶（CNT_ACCEL/CNT_*/MOTYPE/EXT_*/MAX_SPEED/… 逐组铺开）。

## 三、.ls/.tp 面现状（G1.1 口径）

| 门 | 现状 |
|---|---|
| crosscheck（1162 对 vs tpLs） | **mismatch=0**（ok=872 + deferred=290） |
| tpcheck（527 .tp vs tpLs） | 全过 |
| tpbytes（1368 位置字节回环） | bad=0 |

### 290 对 deferred 构成（2026-12-05 W5 逐行 diff 审计；桶计数 ≠ 影响行数，issue-6107）

复跑：`rgx fmt crosscheck D:oboguide-rust-data\ls_pairs_rg_all.jsonl`
=> pairs=1162 ok=1162（deferred=290）mismatch=0。**逐行 diff 合计 1155 行**。

| 类（成因） | 逐行 diff | 影响对 | 性质 | 解法归属 |
|---|---|---|---|---|
| joint/extended 形态 → tpLs 渲染占位符 | **1075** | 249 | **oracle 侧不可比**（tpLs.js 不渲染该形态的值；我方解析不缺） | 边界协商：tpLs.js 归 checker 领地（repo-boundaries「引用不合并」）——要么 checker 升级 oracle 渲染，要么永久标「oracle 不可比」收口 |
| 跨形态 joint-vs-xyz | **22** | 22（1 文件 FRES_PED_TIPCHANG_GUN1） | 当年 FK 未建，改 deferred；**现在 rgx-kin FK/IK 已落地 ⇒ 可激活** | hp 线可做：按程序机型 FK 桥接后对拍（机型归属逐程序核） |
| tpLs 吞 search 尾巴后的选项（`SE RTCP`/`SS[n] RTCP` → `SS[...]`） | **21** | 19 | **oracle 侧不可比**（吞尾缺陷，退化侧对被吞选项无占位 token） | 已归 deferred，逐行记 `native-only: [Rtcp]`（`ls.rs::options_swallow_native_only`）；根治=tpLs 补渲染 |
| tpLs 整条吞 DB 尾巴 | **21** | 5 | **oracle 侧不可比**（退化侧对被吞选项无占位 token；2026-12-02 +5 行签名锚定） | 已归 deferred，逐行记 `native-only: [...]`（`ls.rs::options_swallow_db_tail`） |
| info 级：变速度渲染（`R[n]mm/sec` vs `Percent(n)`） | **16** | 2（MOV_2PNT/MOV_4PNT） | tpLs 已知渲染局限，**info 不判失配**（`crosscheck_fields` 的 `var_speed ⇒ info`） | 口径固化在 ls.rs；不进 deferred 判词但挂在 deferred 对里 |
| **合计** | **1155** | **290 对**（桶可重叠：249+22+19+5+2=297） | mismatch 0 | — |

2026-12-02 前情：+19 行归 deferred（search 尾巴）；RTCP 已 typed（14,056 行真实语料）。

## 四、判断与优先级（轴板用）

1. **两扇门都已过**（G1.1 mismatch=0 / G1.6 sysvars 97.5%≥95%），以下全属收尾，不挡任何判据。
2. **可做**：22 对 FK 激活（小活，FK 已就位；判据=deferred 清零或逐对归因）。
3. **边界协商**（跟 checker/对拍 oracle 升级一起议）：1075 处占位符——**这不是解析面欠账**，
   是 oracle 渲染面的。放行标准二选一：tpLs.js 补渲染，或文档永久标注「oracle 不可比」。
4. **可选**：sysvars 碎片（diff 51 六组渲染口径 + missing 738 组叶）。逐组修，svcheck
   数字归零/逐条归因即收。量最大的 VCMR_GRP(322)+SLCELLIO(190)+SLCELLSU(81) 优先。

## 五、复跑命令

```bash
# oracle 生成（一次）
cd D:\roboguide-rust-data\sv_re_archive_2026-11-20
for f in sysmast sysservo sysspot syspress sysvars dcsioc; do
  kconvars.exe $f.sv $f.kconvars.txt
done

# svcheck 全量（G1.6 门禁一键复跑）
for f in sysmast sysservo sysspot syspress dcsioc sysvars; do
  rgx fmt svcheck $f.sv $f.kconvars.txt
done

# crosscheck（G1.1 门禁，release-gate 亦含）
pwsh scripts/release-gate.ps1 -RequireCorpus   # 9/9 一键
```
