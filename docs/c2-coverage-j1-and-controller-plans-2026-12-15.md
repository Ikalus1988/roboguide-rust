# J1 覆盖口径复核 + 控制器探针计划（2026-12-15）

> 结论：**不采用预过滤/目标分布重算（等价于用被拒解充数）；选 B：补采 random 至过滤后 J1 ≥29 箱**。
> 本轮只做离线复核/计划，未跑控制器新探针；80% 门槛不放宽，c2_report 不改覆盖口径。

## 1. J1 27/36 覆盖不足复核

- `report_with_acceptance` 覆盖检查：`J1 27/36<29`，其它覆盖项（J2 正负、J5 near/far、姿态 P/R/W 四象限）都通过。
- 同一冻结 random 集前后对照（`rgx reach` 同一套关节解/接受面）：
  - **预过滤（旧 accepted 129 可达）**：random 可达 93 点，J1 **30/36 箱**（缺 2,10,17,18,21,31）→ 当时 coverage_ok=true；
  - **接受面过滤后（current accepted 104 可达）**：random 可达 79 点，J1 **27/36 箱**（缺 2,5,9,10,17,18,21,27,31）→ 丢失箱 5,9,27。
- 这三个丢失箱是被新接受面筛掉的解覆盖的（旧 FP 支）；协议 §1.4C 定义 random J 覆盖 = **解算出来的 J 组合分布**，
  当前门禁必须按过滤后可接受解统计；若改用预过滤/目标分布复核，等于把已确认不可接受的支计入覆盖，属于变相放宽 80% → **不选 A**。
- **选 B：补采 random**。冻结文件不能原地改；新建 dataset_id 保留旧 559 点 + 追加新 random。

## 2. 补采 random 离线规模验证（固定 seed，不预过滤、不挑点）

- 固定新 seed **20261216**，沿用原生成参数（anchor 550,0,475；max_reach=1000；random_scale=1.35），
  `rgx reach dataset --counts 300,27,20,12` 生成随机桶 300 点（`analysis_20261215/coverage/seed20261216_r300.json`，
  完整四桶含 template 校验；random 采样不依赖 couplings，生成器仅用 dummy couplings 过 bnd_coupling 家族自检，
  该 dummy 不进数据/报告）。
- 用当前 acceptance 临时 limits 离线跑这 300 random（rgx 侧）：42 可达，J1 24/36 箱；
  与旧 500 random 的接受后 79 可达合并（旧 R001..R500 + 新映射 R501..R800）→ **121 可达、33/36 箱**（缺 10,17,18），≥29 通过。
- 合并后的其它覆盖（离线 rgx 口径）：J2 负19.0%/正81.0%（各≥15%）；J5 near2/far86；
  |P|>80° 9 点、|R|>135° 29 点、W 四象限全命中 ⇒ 覆盖自检预期全过。
- 新冻结集计划：旧 559 点原样 + 新 random 300（新 ID R501..R800） ⇒ 总 859 点
  （random800/grid27/boundary20/extreme12），新 `dataset_id` + 新 `points_sha256`；不覆盖旧文件。

## 3. 控制器探针计划 A：补采 random 300 点 RG any_standard_config（待批；未跑）

- 探针：`scripts/c2_probe_any_config.py`（8 标准单圈构型），batch=20 ⇒ **15 批**（300×8=**2400 次 CHECK_EPOS**）；
  新目录 `D:\roboguide-rust-data\rg-probes\2026-12-15\c2_extra_any\`，新程序前缀 `C2X16B01..15` / `C2X16T01..15`；
  若批准只需跑新 300 点（旧 559 RG 真值同快照沿用）；预计 ~2.5 分钟（按 28 批守卫 275s 线性估），lease 20min。
- 护栏沿用：零运动；开跑前 lease free/ERRACT 空/CURPOS 0；每批 `cnv=0`/行数 160（20点×8）校验/状态仅 0,15017,15018；
  每批 pre/post vars+CURPOS 快照 diff 存盘；RMT/KAREL/review 恢复读回；异常即停不重试；只写新目录，不碰旧数据/`$SOFT_LIM`。
- 批后：新建 859 点 dataset JSON（新 id/hash）；RG 真值合并；报告重新按 859 点跑；预期 J1 33/36 覆盖通过。

## 4. 控制器探针计划 B：E553 config_data 位域 + XYZWPR 映射（E2，待批；未跑）

- 已知：E1 两 E553 JOINT 支 `inr=1,s=0`（R291 对照通过），但 XYZWPR 8 标准构型全 15018；
  现有 Probe A 位域（turns=0）：NDB=0x00000000、NDT=0x10000000、NUB=0x20000000、NUT=0x30000000、
  FDB=0x80000000、FDT=0x90000000、FUB=0xA0000000、FUT=0xB0000000。
- **E2a（1 次静态 RUN，零运动，≤24 配置项）**：
  - 用 `CNV_STR_CONF` 对 8 标准基串（turns=0） + `F U T`/`N U T` 的 turn 变体
    `(1,0,0),(0,1,0),(0,0,1),(1,1,1)` 生成 CONFIG，读回 `config_data`（先写 INTEGER 中间变量，避免 WRITE 字段空值）；
  - 对每个 cfg 调 `CHECK_EPOS(POS(550,0,475,180,0,180,cfg))`（E553 pose）记录 status，寻找 0 命中或确认全拒；
  - 若 `CNV_STR_CONF` 有非 0 状态/FR 异常立即停并回传（不重试）。
- **E2b（仅 E2a 未找到 config 且接口离线确认后，最多第2次 RUN，2 点）**：
  尝试 `JOINT2POS`（线上先离线核对参数/编译；不盲传）对 E553 S1/S2 输出控制器自己的 XYZWPR/wjnt config，
  对照 rgx pose/config，判断是 FK 位姿映射还是 turn/config 编码问题；失败即止。
- 护栏沿用；不改数据/阈值；E553 保持 reachable；不触碰 R151/R288（等小网格公式，禁止硬编码/W1/W2 压）。
