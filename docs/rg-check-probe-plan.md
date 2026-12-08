# C1 体检分项非 GUI 取数可执行探针计划（`M4_R558_TEST` / V9.40179）

> **本文定位**：为关闭 C1（`docs/requirements.md:141`——「同一 `.ls`，rgx 与 RG 的体检结论逐字段一致」）的最后缺口，制定**面向本机现成工位 `M4_R558_TEST`（ROBOGUIDE `V9.40179`、`frvirtual.exe` 在跑）的非 GUI 探针执行手册**。覆盖三个待采体检分项：**可达性（`reach`）**、**本体碰撞（`self_collision`）**、**刀尖/障碍物碰撞（`tool_collision`）**。
>
> **上游真源与现成通道**：
> - 对拍协议与 C1 闭合清单：`docs/rg-diff-protocol.md`（§3 第 3–5 项、§4.1/§4.2、§6 `sections[]`）
> - `roboguide-mcp` 已验证 API（位于 `C:\Users\Eric Jia\roboguide-mcp`）：
>   - `rg_core.find_workcell("M4_R558_TEST")`（`rg_core/__init__.py:794`）
>   - `rg_core.HttpKcl(port=w.services.web)`：`.run(cmd, raise_on_error=...)`（`:1928`）、`.unprotect(w)`（`:2023`）、`.restore(w, saved)`（`:2036`）
>   - `rg_core.FTP(port=w.services.ftp)`：`.download(remote, local)`（`:2173`）、`.upload(local, remote)`（`:2178`）、`.ftp.retrbinary(...)`
>   - `rg_core.KCLConsole`：`.cmd(line, wait=1.2)`（`:1481`；多数工位 9101 为死壳，仅作辅道，`docs/golden-schema.md:56`）
>   - `rg_core.parse_curpos(report)`（`:960`）
>   - `rg_rpc.Rpc(port=w.services.web)`（`rg_rpc.py:72`）：`.read_var(name, prog="*SYSTEM*")`（`:167`）、`.read_reg(index, kind)`（`:138`）、`.read_register(index)`（`:173`）、`.current_angle(axes=6, unit="deg")`（`:180`，V9.40179 原始值为弧度，必须显式传 `unit="deg"`）
>   - `server.py::read_alarms(kind="all", top=20)`（`server.py:2072-2135`）：经 FTP 读 `MD:ERRMOT.LS` 与 `MD:ERRALL.LS`（禁止发 `SHOW ALARM`，那不是合法 KCL 命令）
> - 现成 `M4_R558_TEST` 探针样板：`C:\Users\Eric Jia\roboguide-mcp\private\scratch\r2_probe.py`（`find_workcell` + `HttpKcl` + `FTP` + `Robot_1/logfile.txt` 字节偏移增量）
> - 本仓现成 KAREL 编译样板：`scripts/kin_calib_sample.py`（`_find_ktrans()` `:58-89`、`TEMPLATE` `:199-222`）
>
> **编写纪律**：
> 1. **不虚构 RG 能力**：凡未在本机实测过的接口/变量/内建函数一律标 **`[待实测]`**，并给出可证伪步骤与止损线。
> 2. **诚实封顶**：若某分项经探针证伪无法非 GUI 取得，按 §3 直接落「拿不到」裁决，绝不编造取数路径硬凑 `fully_compared: true`。

---

## 0. 执行前硬护栏（全部探针共用，跑前必核）

在跑 §1 或 §2 任何探针前，先执行以下 30 秒只读预检（Windows PowerShell，把 `$env:PYTHONPATH = "C:\Users\Eric Jia\roboguide-mcp"` 配好）：

```powershell
$env:PYTHONPATH = "C:\Users\Eric Jia\roboguide-mcp"
python -c @"
import io, rg_core as rg
from rg_rpc import Rpc

w = rg.find_workcell('M4_R558_TEST')
print('workcell:', w.name, 'robot_dir:', w.robot_dir)
print('ports: web=', w.services.web, 'ftp=', w.services.ftp)

kcl = rg.HttpKcl(port=w.services.web)
print('kcl_ver:', kcl.run('SHOW VAR $VERSION').strip())

with rg.FTP(port=w.services.ftp) as f:
    buf = io.BytesIO()
    f.ftp.retrbinary('RETR MD:CURPOS.DG', buf.write)
    cur = rg.parse_curpos(buf.getvalue().decode('latin-1', 'replace'))
print('curpos_keys:', list(cur.keys()), 'joints:', cur.get('joints'))

rpc = Rpc(port=w.services.web)
print('rpc_ang_deg:', [round(x, 3) for x in rpc.current_angle(unit='deg')])
print('rpc_model_ver:', rpc.read_var('$VERSION'))
"@
```

**六条运行红线（来自仓内实测踩坑，违反会污染工位或触发假失败）**：

1. **单控制器互斥 + 身份钉死**：多工位共用端口 `3002/9099/9000/3080`，必须以 `services.txt` + `MD:CURPOS.DG` Hostname 双重确认当前在线的是 `M4_R558_TEST`（`docs/golden-schema.md:72-75`）。
2. **ASCII `.LS` 不可 `RUN`（F90③）**：经 `COPY UD1:<prog>.LS TO MD:<prog>.LS` 注册的程序执行 `RUN` 必立即 `ABORTED`（`docs/rg-accept-rules.md:116-117,143-144`）。所有必须在虚拟控制器上执行的探针一律走 **`ktrans.exe` 编译的 KAREL `.PC`**（或工位原有原生 `.TP`）。
3. **SpotTool+ MUAP 约束**：`M4_R558_TEST` 属 SpotTool+ 控制器，裸 TP 运动指令缺焊点应用数据会报 `No application data`；KAREL `MOVE TO` 可绕过 MUAP（`docs/golden-schema.md:62-65,81-84`）。
4. **禁止 HTTP 列 `/MD/` 目录与删核心镜像**：禁对 `http://127.0.0.1:<web>/MD/` 做目录枚举（`rg_core/__init__.py:2043-2050`）；严禁删除 `cmosimg.bin` / `fromimg.bin`（`docs/runbook-bulk-capture.md:123-126`）。
5. **需要 `RUN` 的探针前后必须成对恢复保护位**：HTTP KCL 的 `RUN` 常受 `[HTTPKCL]CMDS[]` 保护，跑前调 `saved = kcl.unprotect(w)`，结束用 `try ... finally: kcl.restore(w, saved)` 恢复（`rg_core/__init__.py:2023-2040`）。
6. **产物目录约定**：所有探针原始输出落 `D:\roboguide-rust-data\rg-probes\2026-12-08\`（不进 git 仓），每次测试前先记 `Robot_1/logfile.txt` 当前字节长度作增量起点（同 `roboguide-mcp/private/scratch/r2_probe.py`）。

---

## 1. 可达性探针组（`sections[key="reach"]`）

先回答三个核心架构问题，再给四条可执行探针（P1-A → P1-B → P1-D → P1-C）：

- **问题 ①：能不能直接读控制器限位参数算限位，免掉 RG？**
  - **结论：只能替代「单轴限位真值表」，不能替代完整可达性判定。**
  - 理由有二：① 控制器 `$MRR_GRP[1].$LOWERLIMS` / `$UPPERLIMS`（及同型 `MRR_GRP_T` 的 `$PARAM_GROUP[1]`，见 `roboguide-mcp/docs/data/sysvar_show_system.csv:398,447`、`docs/handoff-2026-11-30.md:70`）只给 6 轴各自上下限，**不包含 FANUC J2/J3 机械耦合包络**（例如 G13X 实测 40/40 个被拒点全是 `MOTN-017 (G:1, A:2,3)`，`J2+J3 ∈ [-62, +66]`，`docs/handoff-2026-12-01-hp.md:59-62,91-93`）；② 对笛卡尔目标点（`XYZWPR + CONFIG`），几何可达性、构型分支（N/F、U/D、T/B、Turn）与奇异区必须经运动学逆解验证，单轴限位表无法单独回答。
  - **但 P1-A 仍须第一顺位执行**：因为它是消除 D9（`docs/error-bands.md:30`「限位数值未入库」）与 C1 上下文指纹同步的零风险前提。
- **问题 ②：KAREL / TP `MOVE TO` + 读报警是不是唯一可行的非 GUI 路？**
  - **不一定，存在更优候选**：KAREL 标准内置函数 **`CHECK_EPOS(pos, uframe, utool, status)`** 与 **`J_IN_RANGE(jpos)`**（`[待实测]`）可在**不移动机器人**的前提下，直接调用控制器自身的逆解与限位/耦合校验内核返回状态码。若 P1-B 实测通过，可达性检测从「逐点运动 + 避零位移死区 + 清组锁 + 关 IE TP 面板」降维成「毫秒级纯计算调用」，同时一并打通 C2（G2.2 ≥100 点）；仅当 P1-B 证伪或漏报耦合/不可达时，才退回已验证但高成本的 **P1-C（KAREL `MOVE TO` + 报警抓捕）**。
- **问题 ③：RG 内置「Program Check / Teach 校验」有没有非 GUI 入口？**
  - 按架构预判，Program Check 属 ROBOGUIDE PC 侧壳程序功能而非 `frvirtual.exe` 内核。用 **P1-D（≤15 分钟快查）**证伪或确认，避免凭猜测投入开发。

---

### P1-A：控制器限位与上下文参数直读（只读，消除 D9 与上下文缺口）

#### 具体命令序列

```powershell
$env:PYTHONPATH = "C:\Users\Eric Jia\roboguide-mcp"
python -c @"
import json, pathlib, rg_core as rg
from rg_rpc import Rpc

w = rg.find_workcell('M4_R558_TEST')
rpc = Rpc(port=w.services.web)
kcl = rg.HttpKcl(port=w.services.web)

out = {'workcell': w.name, 'version': rpc.read_var('$VERSION')}

# 1) 读 $MRR_GRP[1] 与 $PARAM_GROUP[1] 的单轴上下限（均为 ARRAY[1] OF MRR_GRP_T）
for root in ('$MRR_GRP[1]', '$PARAM_GROUP[1]'):
    for field in ('$LOWERLIMS', '$UPPERLIMS'):
        vals = []
        for ax in range(1, 7):
            var = f'{root}.{field}[{ax}]'
            try:
                vals.append(rpc.read_var(var))
            except Exception as e:
                vals.append(f'ERR:{e}')
        out[f'{root}.{field}'] = vals

# 2) KCL 侧对照抓取（若字段名在 V9.40179 有差异，SHOW VAR 整块可暴露真字段名）
out['kcl_mrr_lower'] = kcl.run('SHOW VAR $MRR_GRP[1].$LOWERLIMS').strip()
out['kcl_mrr_upper'] = kcl.run('SHOW VAR $MRR_GRP[1].$UPPERLIMS').strip()

# 3) 顺带检查可能存放 J2/J3 耦合限位或软限位的候选字段 [待实测]
for cand in (
    '$PARAM_GROUP[1].$LOWERLIMS',
    '$PARAM_GROUP[1].$UPPERLIMS',
    '$MRR_GRP[1].$LINK_CONST',
    '$PARAM_GROUP[1].$A23_LIM_LO',
    '$PARAM_GROUP[1].$A23_LIM_HI',
):
    out[f'probe:{cand}'] = kcl.run(f'SHOW VAR {cand}').strip()[:200]

# 4) 同步抓取活动 UF/UT 编号，供上下文对照
for v in ('$MNUFRAMENUM[1]', '$MNUTOOLNUM[1]'):
    try:
        out[v] = rpc.read_var(v)
    except Exception as e:
        out[v] = f'ERR:{e}'

p = pathlib.Path(r'D:\roboguide-rust-data\rg-probes\2026-12-08\p1a_limits.json')
p.parent.mkdir(parents=True, exist_ok=True)
p.write_text(json.dumps(out, ensure_ascii=False, indent=2), encoding='utf-8')
print('WROTE', p)
print(json.dumps(out, ensure_ascii=False, indent=2))
"@
```

#### 预期产出长什么样

```json
{
  "workcell": "M4_R558_TEST",
  "version": "V9.40179      4/21/2022",
  "$MRR_GRP[1].$LOWERLIMS": [-185.0, -75.0, -133.7, -360.0, -125.0, -360.0],
  "$MRR_GRP[1].$UPPERLIMS": [185.0, 76.0, 30.0, 360.0, 125.0, 360.0],
  "$PARAM_GROUP[1].$LOWERLIMS": [-185.0, -75.0, -133.7, -360.0, -125.0, -360.0],
  "$PARAM_GROUP[1].$UPPERLIMS": [185.0, 76.0, 30.0, 360.0, 125.0, 360.0],
  "$MNUFRAMENUM[1]": 0,
  "$MNUTOOLNUM[1]": 1
}
```
（数值随 `M4_R558_TEST` 实际机型变化；`$A23_LIM_*` 等候选字段大概率报 `Variable not defined`，属预期探测反馈。）

#### 什么算成功

1. `$MRR_GRP[1].$LOWERLIMS[1..6]` 与 `$UPPERLIMS[1..6]`（或 `$PARAM_GROUP[1]` 对应字段）全部读出有限实数，且每轴 `lower < upper`、数值与当前机型物理范围吻合（单位确认是度还是弧度——若数值都在 `[-6.3, 6.3]` 内说明是弧度，须记录换算因子）。
2. 能据此写出符合 `docs/reach.md:50-56` 格式的机型 `limits.json`（`source` 填 `M4_R558_TEST:$MRR_GRP[1]`），供 `rgx check --limits-file` 使用。

#### 什么条件下立即止损

- 若 `VMIP_READVA` 对 `$MRR_GRP[1].$LOWERLIMS[1]` 与 KCL `SHOW VAR $MRR_GRP[1].$LOWERLIMS` 同时报 `Variable not defined` 或 RPC 超时（历史上 9000 端口 RPC 曾超时，见 `docs/error-bands.md:31`）：**立即改走 FTP 下载 `MD:SYSVARS.SV` 或执行一次 `SHOW VAR $MRR_GRP[1]` 查真实子字段名**；若 10 分钟内仍无字段命中，止损记为「R558 限位表须从离线备份 `sysvars_out.txt` 或手册提取」，不阻塞 P1-B。

---

### P1-B：KAREL 静态 `CHECK_EPOS` / `J_IN_RANGE` 探针（零运动，首选方案，`[待实测]`）

> **设计目标**：验证 V9.40179 控制器是否支持在**不移动机械臂**的前提下，用 KAREL 内建函数做静态可达性 + 限位（含 J2/J3 耦合）判定，并把逐点结果写进整数寄存器 `R[101..106]` 供 `rg_rpc.Rpc.read_register()` 零摩擦回读。

#### 具体命令序列

**步骤 1：生成 6 点标尺 KAREL 探针 `D:\roboguide-rust-data\rg-probes\2026-12-08\RGP_CHK1.KL` 并编译**

> **注意**：本探针直接读取控制器实时 `CURPOS(0, 0)` / `CURJPOS(0, 0)` 作为基准点（免去手工猜安全坐标），仅点 6 的 `ra[2]`/`ra[3]` 须按 P1-A 实测单轴限位微调成「单轴在界内但 J2+J3 越耦合界」的值。严格遵守 `scripts/kin_calib_sample.py:223-229` 纪律：**不写 `WRITE`、不写 `DELAY`**，写完寄存器即 `END`。

```powershell
$probeDir = 'D:\roboguide-rust-data\rg-probes\2026-12-08'
New-Item -ItemType Directory -Force -Path $probeDir | Out-Null

# 先按 scripts/kin_calib_sample.py:58-89 顺序定位 ktrans.exe
$ktrans = @(
    $env:RGX_KTRANS,
    'D:\program\fanuc roboguide\WinOLPC\bin\ktrans.exe',
    'D:\program\roboguide\WinOLPC\bin\ktrans.exe',
    'C:\Program Files\FANUC\Roboguide\WinOLPC\bin\ktrans.exe'
) | Where-Object { $_ -and (Test-Path $_) } | Select-Object -First 1
if (-not $ktrans) { throw 'ktrans.exe not found; set RGX_KTRANS' }
Write-Host "Using ktrans: $ktrans"

# 写入极简静态探测程序 RGP_CHK1.KL（自动以当前 CURPOS/CURJPOS 为基准）
@'
PROGRAM RGP_CHK1
%COMMENT = 'C1 probe: static CHECK_EPOS + J_IN_RANGE'
%NOBUSYLAMP
%NOLOCKGROUP
%NOPAUSE = COMMAND + TPENABLE + ERROR
%NOABORT = ERROR + COMMAND
VAR
  cur_p   : XYZWPR
  test_p  : XYZWPR
  jp      : JOINTPOS
  ra      : ARRAY[9] OF REAL
  st      : INTEGER
  r_st    : INTEGER
  in_rng  : BOOLEAN
BEGIN
  -- 基准：取当前可达笛卡尔位姿（不依赖手工猜点）
  cur_p = CURPOS(0, 0)

  -- 点 1：当前位置本身（必可达，预期 status = 0）
  CHECK_EPOS(cur_p, $UFRAME, $UTOOL, st)
  SET_INT_REG(101, st, r_st)

  -- 点 2：当前位置 Z + 10mm 微偏移（大概率可达，预期 status = 0）
  test_p = cur_p
  test_p.z = cur_p.z + 10.0
  CHECK_EPOS(test_p, $UFRAME, $UTOOL, st)
  SET_INT_REG(102, st, r_st)

  -- 点 3：远超最大臂展 X + 5000mm（必几何不可达，预期 status != 0）
  test_p = cur_p
  test_p.x = cur_p.x + 5000.0
  CHECK_EPOS(test_p, $UFRAME, $UTOOL, st)
  SET_INT_REG(103, st, r_st)

  -- 点 4：当前关节点本身 J_IN_RANGE（预期 TRUE -> R[104]=1）
  jp = CURJPOS(0, 0)
  in_rng = J_IN_RANGE(jp)
  IF in_rng THEN
    SET_INT_REG(104, 1, r_st)
  ELSE
    SET_INT_REG(104, 0, r_st)
  ENDIF

  -- 点 5：单轴硬超限 J1 = 999.0 deg（预期 FALSE -> R[105]=0）
  CNV_JPOS_REL(jp, ra, st)
  ra[1] = 999.0
  CNV_REL_JPOS(ra, jp, st)
  in_rng = J_IN_RANGE(jp)
  IF in_rng THEN
    SET_INT_REG(105, 1, r_st)
  ELSE
    SET_INT_REG(105, 0, r_st)
  ENDIF

  -- 点 6：J2/J3 强耦合测试点（按 P1-A 单轴合法、但 J2+J3 越耦合界的角度，如 J2=70, J3=25）
  CNV_JPOS_REL(CURJPOS(0, 0), ra, st)
  ra[2] = 70.0
  ra[3] = 25.0
  CNV_REL_JPOS(ra, jp, st)
  in_rng = J_IN_RANGE(jp)
  IF in_rng THEN
    SET_INT_REG(106, 1, r_st)
  ELSE
    SET_INT_REG(106, 0, r_st)
  ENDIF
END RGP_CHK1
'@ | Set-Content -Path "$probeDir\RGP_CHK1.KL" -Encoding ASCII

# 编译（若 ktrans 需要 /ver V9.40-1 或需要 %ENVIRONMENT 头文件，按报错原文记录）
& $ktrans "$probeDir\RGP_CHK1.KL" "$probeDir\RGP_CHK1.PC"
Write-Host "ktrans exit=$LASTEXITCODE"
```

**步骤 2：上传 `RGP_CHK1.PC` → `COPY` → `RUN` → 回读 `R[101..106]` 与报警**

```powershell
$env:PYTHONPATH = "C:\Users\Eric Jia\roboguide-mcp"
python -c @"
import json, pathlib, time, rg_core as rg
from rg_rpc import Rpc

probe_dir = pathlib.Path(r'D:\roboguide-rust-data\rg-probes\2026-12-08')
pc_local = probe_dir / 'RGP_CHK1.PC'
assert pc_local.exists(), f'missing {pc_local}'

w = rg.find_workcell('M4_R558_TEST')
kcl = rg.HttpKcl(port=w.services.web)
rpc = Rpc(port=w.services.web)
log_path = pathlib.Path(w.robot_dir) / 'logfile.txt'
log_off = log_path.stat().st_size if log_path.exists() else 0

# 清零目标寄存器（先备份原值，避免覆盖工位原有数据）
orig = {i: rpc.read_register(i) for i in range(101, 107)}
for i in range(101, 107):
    rpc.write_reg(i, -999, kind='R')

# 投递到 UD1:（若 FTP 21 被阻断，改为 shutil.copy2 到 w.robot_dir/'UD1'/'RGP_CHK1.PC'）
with rg.FTP(port=w.services.ftp) as f:
    f.upload(str(pc_local), 'UD1:RGP_CHK1.PC')

saved = kcl.unprotect(w)
out = {'workcell': w.name, 'program': 'RGP_CHK1'}
try:
    out['before_ang_deg'] = [round(x, 3) for x in rpc.current_angle(unit='deg')]
    out['copy_msg'] = kcl.run('COPY FILE UD1:RGP_CHK1.PC TO MD:RGP_CHK1.PC OVERWRITE').strip()
    out['set_rmt'] = kcl.run('SET VAR $RMT_MASTER = 1').strip()
    out['run_msg'] = kcl.run('RUN RGP_CHK1').strip()
    time.sleep(1.0)
    out['show_task'] = kcl.run('SHOW TASK RGP_CHK1').strip()
    out['after_ang_deg'] = [round(x, 3) for x in rpc.current_angle(unit='deg')]
    out['results'] = {f'R[{i}]': rpc.read_register(i) for i in range(101, 107)}
finally:
    # 恢复原寄存器与 HTTPKCL 保护位
    for i, v in orig.items():
        rpc.write_reg(i, v, kind='R')
    kcl.restore(w, saved)

if log_path.exists():
    out['log_delta'] = log_path.read_bytes()[log_off:].decode('latin-1', 'replace')[-1500:]
out_path = probe_dir / 'p1b_check_epos.json'
out_path.write_text(json.dumps(out, ensure_ascii=False, indent=2), encoding='utf-8')
print('WROTE', out_path)
print('RESULTS:', out['results'])
"@
```

> **提示**：若 `ktrans.exe` 报 `CHECK_EPOS` / `SET_INT_REG` 未声明，加 `%ENVIRONMENT sysdef` / `%ENVIRONMENT regope` / `%ENVIRONMENT pb` 重试（最多调 2 次头声明）。

#### 预期产出长什么样

```text
COPY: Copied UD1:\RGP_CHK1.PC to MD:\RGP_CHK1.PC
RUN:  (空或正常受理，无 PROG-040 / MCTL-001)
RESULTS: {'R[101]': 0, 'R[102]': 0, 'R[103]': 15018, 'R[104]': 1, 'R[105]': 0, 'R[106]': 0}
```
（`R[103]` 为非零 FANUC 错误码，例如 `MOTN-018` / `MOTN-017` 对应的内部整数错误号，可通过 `ERR_DATA` 或 KCL 查表还原；机械臂全程零位移。）

#### 什么算成功

1. `ktrans.exe` 编译通过并产出 `.PC`，控制器接受 `COPY` 且 `RUN RGP_CHK1` 正常结束（不卡 `PAUSED`、机械臂关节角变动 `<0.01°`）。
2. **区分能力过门**：
   - `R[101] == 0`（当前位姿可达）且 `R[103] != 0`（+5000mm 不可达）；
   - `R[104] == 1`（当前关节合法）且 `R[105] == 0`（J1=999° 越界）；
3. **加分验证（进入 C1 正式方案前必核）**：再补测 2 个「单轴在限位内但 J2/J3 耦合越界」的点（用 `P1-C` 或已知 `MOTN-017 (G:1, A:2,3)` 点交叉核验），确认 `CHECK_EPOS` / `J_IN_RANGE` 是否同样检出耦合限位（若检出则完全等价控制器内核；若漏检则明确标注「仅覆盖单轴限位 + 几何 IK，耦合须叠加耦合表或退回 P1-C」）。

#### 什么条件下立即止损

满足以下任一条即**立即止损 P1-B，转入 P1-C**：
1. `ktrans.exe` 连续调整 `%ENVIRONMENT` 2 次后仍拒绝识别 `CHECK_EPOS` / `J_IN_RANGE`（或 `ktrans` 版本缺 KAREL 库定义）；
2. `M4_R558_TEST` 缺少 KAREL 运行选项（`COPY`/`RUN` 报 KAREL 未授权或不支持 `.PC`）；
3. 程序跑完但 `R[101..106]` 仍全为 `-999`（未执行）或 `R[103] == 0`（对 +5000mm 明显不可达点误判可达，说明静默失效）；
4. 调通编译与运行总耗时超过 **40 分钟**。

---

### P1-C：KAREL `MOVE TO` 运动探针 + 报警抓捕（兜底已验证通道）

> **启用条件**：仅当 P1-B 止损失败，或需要用真实运动为 P1-B 的耦合限位/错误码建真值映射表时执行。本通道已在 `scripts/kin_calib_sample.py` 与 `docs/golden-schema.md:81-84` 实测通过（绕过 SpotTool+ MUAP 与 ASCII `.LS` F90③ 不可 `RUN` 陷阱）。

#### 具体命令序列

**步骤 1：构造 6 个独立唯一名 KAREL 运动探针**（防 `COPY OVERWRITE` 幽灵缓存，`scripts/kin_calib_sample.py:254-258`）：
- `RGP_MV01.KL` / `RGP_MV02.KL`：2 个已知安全可达点（含 1 个关节角跳变 ≥20° 的安全点 + 1 个笛卡尔 `XYZWPR` 安全点，避开零位移死区，`docs/handoff-2026-12-01-hp.md:80-83`）；
- `RGP_MV03.KL` / `RGP_MV04.KL`：2 个超限点（1 个单轴超限 + 1 个 J2/J3 耦合超限）；
- `RGP_MV05.KL` / `RGP_MV06.KL`：2 个几何不可达笛卡尔点（当前 `CURPOS` 的 `X + 5000.0`、`Z - 5000.0`）。

笛卡尔运动 `.KL` 骨架（以 `RGP_MV05.KL` 为例，**无 `WRITE`、无 `DELAY`**）：

```karel
PROGRAM RGP_MV05
%COMMENT = 'C1 reach motion probe: unreachable X+5000'
%NOBUSYLAMP
%NOLOCKGROUP
%NOPAUSE = COMMAND + TPENABLE + ERROR
%NOABORT = ERROR + COMMAND
VAR
  p : XYZWPR
BEGIN
  p = CURPOS(0, 0)
  p.x = p.x + 5000.0
  MOVE TO p
END RGP_MV05
```

**步骤 2：编译后逐站执行（每站前强制清理任务、复位报警、置 `$RMT_MASTER=1`，站后同时读回读关节角 + `ERRMOT.LS`/`ERRALL.LS` + `logfile.txt` 增量）**

```powershell
$env:PYTHONPATH = "C:\Users\Eric Jia\roboguide-mcp"
python -c @"
import io, json, pathlib, re, time, rg_core as rg
from rg_rpc import Rpc

probe_dir = pathlib.Path(r'D:\roboguide-rust-data\rg-probes\2026-12-08')
progs = ['RGP_MV01', 'RGP_MV02', 'RGP_MV03', 'RGP_MV04', 'RGP_MV05', 'RGP_MV06']

w = rg.find_workcell('M4_R558_TEST')
kcl = rg.HttpKcl(port=w.services.web)
rpc = Rpc(port=w.services.web)
log_path = pathlib.Path(w.robot_dir) / 'logfile.txt'

def grab_alarms():
    rows = []
    with rg.FTP(port=w.services.ftp) as f:
        for remote in ('MD:ERRMOT.LS', 'MD:ERRALL.LS'):
            buf = io.BytesIO()
            f.ftp.retrbinary(f'RETR {remote}', buf.write)
            txt = buf.getvalue().decode('latin-1', 'replace')
            lines = [ln for ln in txt.splitlines() if re.search(r'MOTN-|INTP-|MCTL-|PROG-|SYST-', ln)]
            rows.append((remote, lines[-8:]))
    return rows

saved = kcl.unprotect(w)
records = []
try:
    for prog in progs:
        pc = probe_dir / f'{prog}.PC'
        if not pc.exists():
            continue
        # 站前清理：杀上一站挂尸 + RESET 放运动组（docs/handoff-2026-12-01-hp.md:80-86）
        kcl.run('ABORT ALL')
        kcl.run('RESET')
        kcl.run('SET VAR $RMT_MASTER = 1')

        before_ang = [round(x, 3) for x in rpc.current_angle(unit='deg')]
        log_off = log_path.stat().st_size if log_path.exists() else 0

        with rg.FTP(port=w.services.ftp) as f:
            f.upload(str(pc), f'UD1:{prog}.PC')
        copy_msg = kcl.run(f'COPY FILE UD1:{prog}.PC TO MD:{prog}.PC OVERWRITE').strip()
        run_msg = kcl.run(f'RUN {prog}').strip()
        time.sleep(2.5)
        after_ang = [round(x, 3) for x in rpc.current_angle(unit='deg')]

        # 站后强制按注册名 ABORT + RESET（每个 KAREL 程序跑完停在 PAUSED@MOVE 是常态）
        kcl.run(f'ABORT {prog}')
        kcl.run('RESET')

        log_delta = log_path.read_bytes()[log_off:].decode('latin-1', 'replace') if log_path.exists() else ''
        motn_lines = [ln for ln in log_delta.splitlines() if re.search(r'MOTN-|INTP-|MCTL-|PROG-|SYST-', ln)]
        records.append({
            'prog': prog,
            'copy_msg': copy_msg,
            'run_msg': run_msg,
            'before_ang_deg': before_ang,
            'after_ang_deg': after_ang,
            'moved_max_deg': round(max(abs(a - b) for a, b in zip(after_ang, before_ang)), 3),
            'log_alarms': motn_lines[-10:],
            'err_reports': grab_alarms(),
        })
finally:
    kcl.restore(w, saved)

out = probe_dir / 'p1c_motion_probe.json'
out.write_text(json.dumps(records, ensure_ascii=False, indent=2), encoding='utf-8')
print('WROTE', out)
for r in records:
    print(r['prog'], 'moved=', r['moved_max_deg'], 'alarms=', r['log_alarms'][-2:])
"@
```

#### 预期产出长什么样

```text
RGP_MV01 moved= 25.002 alarms= []
RGP_MV02 moved= 15.118 alarms= []
RGP_MV03 moved= 0.0    alarms= ['MOTN-017 Limit error (G:1, A:1)']
RGP_MV04 moved= 0.0    alarms= ['MOTN-017 Limit error (G:1, A:2,3)']
RGP_MV05 moved= 0.0    alarms= ['MOTN-018 Position not reachable (G:1)']
RGP_MV06 moved= 0.0    alarms= ['MOTN-018 Position not reachable (G:1)']
```

#### 什么算成功

1. 2 个可达点实际移动且无 `MOTN-*` 报警（回读角误差与指令差 `≤0.05°`）；
2. 2 个超限点均未移动且在 `ERRMOT.LS` / `ERRALL.LS` 或 `logfile.txt` 中稳定捕获 **`MOTN-017`**（可映射到 `rgx reach` 的 `LIMIT`）；
3. 2 个不可达点均未移动且稳定捕获 **`MOTN-018`**（或其他明确不可达码，记录原文映射至 `rgx reach` 的 `FAIL`），且无 `INTP-313` / `PROG-040` 组锁传染。

#### 什么条件下立即止损

1. **前置环境拦路**：出现 `MCTL-001 TP is enabled` 时，先关闭内嵌 IE 示教器面板或通过 UIA Invoke `tbnPendant` 关掉 TP（`docs/runbook-bulk-capture.md:119-122`、`docs/handoff-2026-12-01-hp.md:87-90`）并重试 1 次；若 2 次后仍全站 `MCTL-001` / `SYST-302`，**立即止损**（标记环境未就绪，不继续空耗）。
2. **报警无法区分 `LIMIT` 与 `FAIL`**：若超限点与不可达点返回完全相同的泛化错误（如只报 `INTP-313` 无任何 `MOTN-*`），记录真实报警码并止损在「二态可达/不可达（粗粒度）」，不强拆 `LIMIT` vs `FAIL`。
3. 总耗时超过 **60 分钟**（含编译与清故障）即止损。

---

### P1-D：RG 内置「Program Check / Teach 校验」非 GUI 入口侦察（快查，`[待实测]`）

#### 具体命令序列

**步骤 1：KCL 命令表枚举（只读，1 分钟）**

```powershell
$env:PYTHONPATH = "C:\Users\Eric Jia\roboguide-mcp"
python -c @"
import rg_core as rg
w = rg.find_workcell('M4_R558_TEST')
kcl = rg.HttpKcl(port=w.services.web)
for cmd in ('HELP', 'HELP CHECK', 'HELP TEACH', 'HELP PROG', 'HELP SIM'):
    print('===', cmd, '===')
    print(kcl.run(cmd)[:1200])
"@
```

**步骤 2：工位目录落盘差分（在 RG GUI 手工跑 1 次 Program Check / Teach 校验的前后快照比对，5 分钟）**

```powershell
$wcRoot = Split-Path (python -c "import sys; sys.path.insert(0, r'C:\Users\Eric Jia\roboguide-mcp'); import rg_core as rg; print(rg.find_workcell('M4_R558_TEST').robot_dir)") -Parent
$snapDir = 'D:\roboguide-rust-data\rg-probes\2026-12-08'
New-Item -ItemType Directory -Force -Path $snapDir | Out-Null

# 1) 跑前快照（记录全工位相对路径 + 字节数 + 最后写入 UTC 时间）
Get-ChildItem -Path $wcRoot -Recurse -File -ErrorAction SilentlyContinue |
    Select-Object FullName, Length, LastWriteTimeUtc |
    Export-Csv "$snapDir\p1d_before.csv" -NoTypeInformation -Encoding UTF8
Write-Host "Snapshot BEFORE saved. Now trigger ONE manual Program Check / Teach check in ROBOGUIDE GUI, then run step 2."
```

（在 ROBOGUIDE GUI 对一个已知含不可达点的程序点一次 Program Check / Reach Check 后，立刻运行：）

```powershell
# 2) 跑后快照与增量差分
Get-ChildItem -Path $wcRoot -Recurse -File -ErrorAction SilentlyContinue |
    Select-Object FullName, Length, LastWriteTimeUtc |
    Export-Csv "$snapDir\p1d_after.csv" -NoTypeInformation -Encoding UTF8

$b = @{}; Import-Csv "$snapDir\p1d_before.csv" | ForEach-Object { $b[$_.FullName] = "$($_.Length)|$($_.LastWriteTimeUtc)" }
Import-Csv "$snapDir\p1d_after.csv" | Where-Object {
    $k = "$($_.Length)|$($_.LastWriteTimeUtc)"
    (-not $b.ContainsKey($_.FullName)) -or ($b[$_.FullName] -ne $k)
} | Format-Table -AutoSize
```

#### 预期产出长什么样

- **大概率产出（阴性）**：KCL `HELP` 仅含常规控制器命令（`COPY`/`SHOW`/`SET`/`RUN`/`ABORT`/`RESET` 等），无 `CHECK`/`REACH`；目录差分仅见 `logfile.txt` 或 `.frw`/缓存文件时间戳微动，无包含逐点 `P[n]` 校验结果的文本/XML/CSV 文件。
- **小概率产出（阳性）**：差分列表中出现新生成的 `.txt`/`.csv`/`.xml`/`.html` 报告文件，或 `logfile.txt` 增量含明确逐点 reach 结论。

#### 什么算成功

- 发现可通过 KCL 触发的校验动词，**或**确认存在确定路径的纯文本/结构化报告文件（含程序名 + 逐点通过/失败状态），且二次重复运行会稳定刷新。

#### 什么条件下立即止损

- KCL `HELP` 无校验相关动词 **且** 手工触发一次 Program Check 后工位全目录差分无任何结构化校验报告落盘：在 **15 分钟内立即止损**，定案「RG 内置 Program Check 无非 GUI 入口」，可达性统一走 P1-B（首选）或 P1-C（兜底）。

---

## 2. 碰撞检测探针组（`self_collision` + `tool_collision`）

### 先亮明架构前提（防盲目摸索）

1. **进程隔离现实**：虚拟机器人控制器 `frvirtual.exe` **不持有 3D CAD 网格**——连杆 `.csb` 网格与工位障碍物模型全部运行在 PC 侧 ROBOGUIDE 壳程序的 3D 引擎（CHUIWorld）里。控制器内部能查到的只有运动学/伺服报警（如 Collision Guard 力矩保护）或 DCS 安全区域，均**不是** 3D CAD 网格碰撞检测。
2. **既有盘点证据**：`C:\Users\Eric Jia\roboguide-mcp\docs\coverage-gaps.md:127-135,162,168` 已明确将 `SimPRO-3d-CHUIworld.chm`（含 `about_collision_detection_in_3d_chuiworld` 10 个单元）与 `SimPRO-Obstacles.chm`（3 个单元）全部划入 `no_3d_tool`（78 个无非 GUI 能力单元），确认当前 `roboguide-mcp` **零非 GUI 碰撞工具**。
3. **因此 §2 的目标不是「假定一定拿得到」，而是用三条独立路径（P2-B / P2-A / P2-C）在 1 小时内彻底查清 ROBOGUIDE PC 侧是否留有任何非 GUI 导出面**：
   - **P2-B**：COM / TypeLib 接口有没有暴露 3D/Collision 对象？
   - **P2-A**：启用 Collision Detection 撞一次，工位目录 / `logfile.txt` / `%TEMP%` 有没有落盘碰撞日志（哪两节 + 时刻）？
   - **P2-C**：若上面都无结构化输出，RG 的「碰撞时暂停/报警」设置能不能在控制器侧留下可轮询的二值停机信号？

---

### P2-B：PC 侧 ROBOGUIDE COM / TypeLib 只读反射侦察（零风险，先跑）

> **目的**：与控制器侧 `FRRobot.FRCRobot` COM 区分，检查本机 ROBOGUIDE 安装目录与注册表中是否存在 PC 侧宿主（Workcell / 3D / Collision）COM 类型库或可脚本化接口（`[待实测]`）。

#### 具体命令序列

```powershell
$probeDir = 'D:\roboguide-rust-data\rg-probes\2026-12-08'
New-Item -ItemType Directory -Force -Path $probeDir | Out-Null

# 1) 注册表只读枚举所有 FANUC / ROBOGUIDE / SimPRO / Collision 相关 ProgID 与 TypeLib
$progIds = Get-ChildItem HKLM:\SOFTWARE\Classes -ErrorAction SilentlyContinue |
    Where-Object { $_.PSChildName -match 'FANUC|Roboguide|SimPRO|FRRobot|CHUI|Collision|Workcell|Cell' } |
    Select-Object -ExpandProperty PSChildName

$tlbHits = Get-ChildItem HKLM:\SOFTWARE\Classes\TypeLib -Recurse -ErrorAction SilentlyContinue |
    ForEach-Object {
        $v = (Get-ItemProperty $_.PSPath -ErrorAction SilentlyContinue).'(default)'
        if ($v -and ($v -match 'FANUC|Roboguide|SimPRO|FRRobot|Collision|Workcell|Cell')) {
            [PSCustomObject]@{ Key = $_.Name; Value = $v }
        }
    }

# 2) 扫描 ROBOGUIDE 安装目录下的 .tlb / .olb / 可反射 .dll（只读，不加载运行）
$rgRoots = @('D:\program\fanuc roboguide', 'D:\program\roboguide', 'C:\Program Files (x86)\FANUC', 'C:\Program Files\FANUC') |
    Where-Object { Test-Path $_ }
$tlbFiles = foreach ($r in $rgRoots) {
    Get-ChildItem -Path $r -Recurse -Include *.tlb,*.olb,*Collision*.dll,*Interfer*.dll,*Workcell*.dll -ErrorAction SilentlyContinue |
        Select-Object FullName, Length
}

@{
    progIds  = @($progIds)
    typeLibs = @($tlbHits)
    files    = @($tlbFiles)
} | ConvertTo-Json -Depth 4 | Set-Content "$probeDir\p2b_com_scan.json" -Encoding UTF8

Get-Content "$probeDir\p2b_com_scan.json" | Select-Object -First 80
```

若 `p2b_com_scan.json` 中出现非 `FRRobot` 的 ROBOGUIDE 宿主 TypeLib（`.tlb`/`.olb`），追加一步 Python 只读类型库元数据转储（不实例化进程、不弹窗）：

```powershell
python -c @"
import pathlib, win32com.client.gencache as gc, pythoncom

# 把上一步找到的候选 .tlb 路径填入列表
cands = [
    # r'D:\program\fanuc roboguide\...\xxx.tlb',
]
for p in cands:
    tlb = pythoncom.LoadTypeLib(p)
    print('=== TLB:', p, 'count=', tlb.GetTypeInfoCount())
    for i in range(tlb.GetTypeInfoCount()):
        ti = tlb.GetTypeInfo(i)
        name = ti.GetDocumentation(-1)[0]
        if any(k in name.lower() for k in ('coll', 'interfer', 'check', 'reach', 'obst', 'cell', 'sim')):
            attr = ti.GetTypeAttr()
            methods = [ti.GetNames(ti.GetFuncDesc(m)[0])[0] for m in range(attr[6])]
            print('  TYPE:', name, 'METHODS:', methods[:20])
"@
```

#### 预期产出长什么样

- **大概率产出（阴性）**：只扫到 `FRRobot.*` / `FRRobotNeighborhood.*`（虚拟控制器通信 COM，不含 3D 碰撞引擎），无 ROBOGUIDE 宿主 `Collision` / `Interference` TypeLib。
- **小概率产出（阳性）**：扫到含 `Collision` / `Interference` 类及只读方法（如 `GetCollisions` / `CollisionPairs` / `ExportLog`）的 `.tlb`。

#### 什么算成功

- 找到可由 Python `win32com` 无弹窗查询的 COM 接口，且枚举出具体碰撞检测对象及至少一个可读结果方法（含碰撞状态与碰撞体名称）。

#### 什么条件下立即止损

- 注册表与安装目录扫描完成（**≤15 分钟**），仅存在控制器侧 `FRRobot*` COM 或仅有内部无导出 TypeLib 的原生 DLL：立即止损 P2-B，定案「无 PC 侧 COM 碰撞接口」，转入 P2-A。

---

### P2-A：工位磁盘全树与 `logfile.txt` 碰撞落盘监听探针（`[待实测]`）

> **目的**：验证 ROBOGUIDE 3D Collision Detection 触发碰撞时，是否向工位目录、`Robot_1/logfile.txt`、或用户临时/数据目录写入任何可解析文件（回答「碰撞检测会不会写到磁盘，写在哪，有没有两节连杆名与时刻」）。

#### 具体命令序列

**前置手工配置（仅此 1 次，2 分钟）**：在 ROBOGUIDE GUI 打开 `M4_R558_TEST` 的 Collision Detection 面板，勾选启用碰撞检测（添加 1 对明确会撞的「工具/法兰 ↔ 测试障碍物」或「连杆 ↔ 连杆」检测对；若界面有 Log / Report / Output to file 选项则同时勾选，并记录界面选项截图或文字）。

**步骤 1：碰撞前拍快照 + 记 `logfile.txt` 偏移**

```powershell
$probeDir = 'D:\roboguide-rust-data\rg-probes\2026-12-08'
New-Item -ItemType Directory -Force -Path $probeDir | Out-Null

$robotDir = python -c "import sys; sys.path.insert(0, r'C:\Users\Eric Jia\roboguide-mcp'); import rg_core as rg; print(rg.find_workcell('M4_R558_TEST').robot_dir)"
$wcRoot   = Split-Path $robotDir -Parent
$logPath  = Join-Path $robotDir 'logfile.txt'
$logOff   = if (Test-Path $logPath) { (Get-Item $logPath).Length } else { 0 }
$t0       = (Get-Date).ToUniversalTime()

Get-ChildItem -Path $wcRoot -Recurse -File -ErrorAction SilentlyContinue |
    Select-Object FullName, Length, LastWriteTimeUtc |
    Export-Csv "$probeDir\p2a_before.csv" -NoTypeInformation -Encoding UTF8

@{ wcRoot = $wcRoot; logPath = $logPath; logOff = $logOff; t0_utc = $t0.ToString('o') } |
    ConvertTo-Json | Set-Content "$probeDir\p2a_meta.json" -Encoding UTF8
Write-Host "BEFORE snapshot ready (logOff=$logOff). Now run ONE known colliding motion in ROBOGUIDE (ensure GUI shows collision highlight), then run Step 2."
```

**步骤 2：触发一次确定碰撞（确认 RG 3D 视口中确实标红碰撞）后，立即做全树 + `logfile.txt` + `%TEMP%`/`%APPDATA%` 差分**

```powershell
$probeDir = 'D:\roboguide-rust-data\rg-probes\2026-12-08'
$meta = Get-Content "$probeDir\p2a_meta.json" -Raw | ConvertFrom-Json
$t0 = [DateTime]::Parse($meta.t0_utc).ToUniversalTime()

# 1) 工位全树变更文件
Get-ChildItem -Path $meta.wcRoot -Recurse -File -ErrorAction SilentlyContinue |
    Select-Object FullName, Length, LastWriteTimeUtc |
    Export-Csv "$probeDir\p2a_after.csv" -NoTypeInformation -Encoding UTF8

$b = @{}; Import-Csv "$probeDir\p2a_before.csv" | ForEach-Object { $b[$_.FullName] = "$($_.Length)|$($_.LastWriteTimeUtc)" }
$changed = Import-Csv "$probeDir\p2a_after.csv" | Where-Object {
    $k = "$($_.Length)|$($_.LastWriteTimeUtc)"
    (-not $b.ContainsKey($_.FullName)) -or ($b[$_.FullName] -ne $k)
}
Write-Host "=== WORKCELL CHANGED FILES ==="
$changed | Format-Table -AutoSize

# 2) logfile.txt 增量原文
if (Test-Path $meta.logPath) {
    $bytes = [System.IO.File]::ReadAllBytes($meta.logPath)
    if ($bytes.Length -gt $meta.logOff) {
        $delta = [System.Text.Encoding]::GetEncoding('iso-8859-1').GetString($bytes, $meta.logOff, $bytes.Length - $meta.logOff)
        $delta | Set-Content "$probeDir\p2a_logfile_delta.txt" -Encoding UTF8
        Write-Host "=== LOGFILE DELTA (matching coll/interfer/obst/alarm) ==="
        $delta -split "`n" | Where-Object { $_ -match 'coll|interfer|obst|crash|pause|stop|MOTN|SRVO' } | Select-Object -Last 30
    } else {
        Write-Host "=== LOGFILE DELTA: 0 bytes ==="
    }
}

# 3) 扫 %TEMP% 与 %LOCALAPPDATA% / %APPDATA% 下 FANUC 相关目录中在 t0 后被写入的文件
foreach ($dir in @($env:TEMP, "$env:APPDATA\FANUC", "$env:LOCALAPPDATA\FANUC")) {
    if (-not (Test-Path $dir)) { continue }
    $hits = Get-ChildItem -Path $dir -Recurse -File -ErrorAction SilentlyContinue |
        Where-Object { $_.LastWriteTimeUtc -ge $t0 } |
        Select-Object FullName, Length, LastWriteTimeUtc
    if ($hits) {
        Write-Host "=== EXTRA DIR HITS ($dir) ==="
        $hits | Format-Table -AutoSize
    }
}
```

#### 预期产出长什么样

- **阳性情形**：在 `$changed` 或 `%TEMP%`/`FANUC` 目录中发现包含碰撞时间戳、碰撞对象名（如 `Link3` / `Eoat` / `Obstacle1`）的 `.txt`/`.csv`/`.log`/`.xml` 文件，或 `p2a_logfile_delta.txt` 出现明确碰撞事件行。
- **阴性情形（高概率）**：`$changed` 仅见 `.frw` 工程保存文件（未显式保存时甚至为空）或控制器常态 `logfile.txt`（无任何碰撞词条），碰撞信息仅停留在 ROBOGUIDE 内存与 3D 渲染高亮/GUI 表格中，不自动落盘。

#### 什么算成功

1. 在不点击 GUI「Save / Export」的前提下，发生碰撞即自动向确定磁盘路径写入可解析文本/结构化日志；
2. 日志中同时含 **至少**：① 碰撞发生标识、② 发生时间或程序行号、③ 两个碰撞对象名称（可区分自碰撞 vs 工具/障碍物碰撞）；
3. 重跑一次不碰撞动作，确认日志无误报（区分真碰撞与历史残留）。

#### 什么条件下立即止损

- 已亲眼在 RG 3D 视口确认触发了碰撞高亮，但工位目录、`logfile.txt`、以及 `%TEMP%`/`%APPDATA%\FANUC`/`%LOCALAPPDATA%\FANUC` 均无任何自动落盘碰撞记录（**总耗时 ≤30 分钟**）：**立即止损 P2-A**，定案「ROBOGUIDE 碰撞检测不自动落盘」。
- 若仅在 GUI 手工点 Export 才出文件，同样判定为「**非无头 / 需 GUI 操作**」，按 P2-A 止损记录（不冒充非 GUI 通道）。

---

### P2-C：控制器停机 / 报警 / IO 副作用探针（仅在 P2-A/B 均止损时可选探，`[待实测]`）

> **目的**：检验能否借 ROBOGUIDE Collision Detection 的「碰撞时暂停/触发报警（Pause / Alarm on collision）」或仿真 IO 联动，在 `frvirtual.exe` 侧间接捕捉到一个**二值碰撞信号**（停机时刻 + 所在位姿）。
>
> **先讲局限**：即便 P2-C 跑通，控制器侧也**拿不到「哪两节连杆撞了」**，更无法一次运行同时区分 `self_collision` 与 `tool_collision`——只能靠「单独启用自碰撞对跑一遍、再单独启用工具↔障碍物对跑一遍」换取段级 `PASS`/`FAIL`。

#### 具体命令序列

**前置手工配置（1 分钟）**：在 RG Collision Detection 设置页确认是否存在「Pause on collision / Stop on collision / Trigger alarm / Set DO/DI」类选项；若存在，勾选它并记下选项原文（若根本无此类联动选项，直接跳到止损）。

**执行探针（运动前建基线 → 触发必撞程序 → 轮询控制器状态/报警/位姿）**：

```powershell
$env:PYTHONPATH = "C:\Users\Eric Jia\roboguide-mcp"
python -c @"
import io, json, pathlib, time, rg_core as rg
from rg_rpc import Rpc

w = rg.find_workcell('M4_R558_TEST')
kcl = rg.HttpKcl(port=w.services.web)
rpc = Rpc(port=w.services.web)
log_path = pathlib.Path(w.robot_dir) / 'logfile.txt'
log_off = log_path.stat().st_size if log_path.exists() else 0

# 先采集碰撞前报警尾部
def tail_err(remote):
    buf = io.BytesIO()
    with rg.FTP(port=w.services.ftp) as f:
        f.ftp.retrbinary(f'RETR {remote}', buf.write)
    return buf.getvalue().decode('latin-1', 'replace').splitlines()[-12:]

before_mot = tail_err('MD:ERRMOT.LS')
before_all = tail_err('MD:ERRALL.LS')

# 触发已知必撞 KAREL 程序（例：RGP_COL1，或 GUI Test-Run，按实测程序名替换）
saved = kcl.unprotect(w)
timeline = []
try:
    kcl.run('ABORT ALL')
    kcl.run('RESET')
    kcl.run('SET VAR $RMT_MASTER = 1')
    kcl.run('RUN RGP_COL1')
    for step in range(15):
        time.sleep(0.4)
        ang = [round(x, 2) for x in rpc.current_angle(unit='deg')]
        task = kcl.run('SHOW TASK RGP_COL1').strip().splitlines()[:3]
        timeline.append({'t_s': round((step + 1) * 0.4, 2), 'ang_deg': ang, 'task': task})
finally:
    kcl.run('ABORT RGP_COL1')
    kcl.run('RESET')
    kcl.restore(w, saved)

after_mot = tail_err('MD:ERRMOT.LS')
after_all = tail_err('MD:ERRALL.LS')
log_delta = log_path.read_bytes()[log_off:].decode('latin-1', 'replace') if log_path.exists() else ''

out = {
    'timeline': timeline,
    'new_errmot': [x for x in after_mot if x not in before_mot],
    'new_errall': [x for x in after_all if x not in before_all],
    'log_delta_tail': log_delta.splitlines()[-30:],
}
p = pathlib.Path(r'D:\roboguide-rust-data\rg-probes\2026-12-08\p2c_side_effect.json')
p.write_text(json.dumps(out, ensure_ascii=False, indent=2), encoding='utf-8')
print('WROTE', p)
print('new_errmot:', out['new_errmot'])
print('new_errall:', out['new_errall'])
"@
```

#### 预期产出长什么样

- **阳性情形**：`timeline` 中任务在未到终点前突变为 `PAUSED` / `ABORTED`（且停驻关节角落在碰撞区），同时 `new_errall` 或 `log_delta_tail` 出现稳定的特定停机/碰撞/外部 HOLD 报警行；而对照跑一条无碰撞轨迹则顺利跑完、无该报警。
- **阴性情形**：ROBOGUIDE 仅在 3D 视口标红，虚拟控制器毫无察觉（程序照常跑完终点、`new_errmot`/`new_errall` 均为空）；或仅在点击 GUI「Test-Run」时才生效，经 KCL `RUN` 触发时不触发碰撞检测。

#### 什么算成功

1. 通过纯非 GUI 的 KCL `RUN` 触发运动时，碰撞检测仍生效并稳定打断控制器（不是只在 GUI Test-Run 才生效）；
2. 至少 2 组对照（1 必撞 + 1 安全）能 100% 区分停机/报警信号，且停机时刻的 `CURPOS` / `current_angle(unit="deg")` 落在碰撞几何区间内。

#### 什么条件下立即止损

满足以下任一条即**立即止损 P2-C**：
1. RG Collision Detection 面板没有暂停/报警/IO 联动设置；
2. 碰撞检测仅在 GUI「Test-Run」播放时工作，经 KCL `RUN` 运动完全不触发；
3. 碰撞后控制器侧无任何可复现的报警、任务状态突变或 IO 变化；
4. 总耗时超过 **30 分钟**。

---

## 3. 诚实判定与 C1 闭合上限裁决树

探针跑完后，**严格按实测结果落裁决**，严禁为了「C1 看起来完整」编造未验证通道或私自把 `fully_compared` 改成 `true`。

| 实测结果组合 | 诚实结论（写进 `docs/rg-diff-protocol.md` 与 `docs/requirements.md` v13） | 对 `rgx diff-rg` 与 `fully_compared` 的落盘处理 |
|---|---|---|
| **情形 A（高概率落点）**：<br>P1-B 或 P1-C **通**；<br>P2-A / P2-B / P2-C **全止损** | **「可达性（`reach`）可非 GUI 自动提取；本体碰撞（`self_collision`）与刀尖碰撞（`tool_collision`）在 ROBOGUIDE 中无非 GUI 提取路径，拿不到。」**<br>C1 自动化对拍上限诚实定界为：**装载器层面（R8/R9，99/99 已闭合）+ 上下文指纹（`context`）+ 可达性/限位分项（`check.reach`）**。 | 1. 扩展 `rg-report.json` 新增 `check.reach`，`diff_rg.rs` 将 `reach` 从 `gaps` 升格进 `fields` 比对；<br>2. **若保持现行 C1 定义不变**：`self_collision` / `tool_collision` 继续留在 `gaps`，`fully_compared` 诚实保持 `false`（退出码 `3`）；<br>3. **若 owner 拍板修订 C1 口径（v13）**：把 C1 自动对拍边界显式收窄为「装载器 + 上下文 + 可达性」，碰撞两项转由 G2.1 合成基准 + 合法导出连杆/障碍物网格 + 人工 RG 视口抽样留证闭合，不伪装成自动 `diff-rg` 通过。 |
| **情形 B（最保守落点）**：<br>P1-B / P1-C / P1-D **全止损**；<br>P2-A / P2-B / P2-C **全止损** | **「体检三项均无法从 ROBOGUIDE 非 GUI 取得，C1 只能到装载器层面（99/99 矩阵已闭合）。」** | 冻结 `diff-rg` 现状（`fully_compared: false`、退出码 `3` 留在装载器层），停止继续在非 GUI 取数上投入；明确向用户披露边界，待后续若决定引入 GUI 自动化采集或改用真机/其他基准再重启。 |
| **情形 C（折中落点）**：<br>P1-B 或 P1-C **通**；<br>P2-A/B 止损，仅 **P2-C 通**（二值停机信号） | **「可达性可逐点非 GUI 提取；碰撞仅能通过单对隔离测试拿段级二值 `PASS`/`FAIL`（无碰撞连杆对明细）。」** | `rg-report.json` 的 `check.self_collision` / `check.tool_collision` 只填 `status`（`hits: null` + `method: "controller_pause_side_effect"`），`diff_rg.rs` 仅比段级 `status` 且注明「不含连杆对级对拍」；同时评估单对隔离运行是否值得进常态回归。 |
| **情形 D（理想全通）**：<br>P1-B 或 P1-C **通**；<br>P2-A 或 P2-B **通**（拿到结构化碰撞对象 + 时刻） | **「体检三项全部具备非 GUI 取数通道，C1 具备完整自动化闭合条件。」** | 冻结 `rg-report.json` 的 `check.{reach, self_collision, tool_collision}` schema（直接对接 `docs/rg-diff-protocol.md` §3 第 3–5 项与 §6.2 映射表），由 `rg-ds-dev` 将三段全部升格进 `diff_rg.rs` `fields`，直到正向样本 `gaps == []`、`fully_compared == true`、退出码 `0`。 |

> **若进入情形 A/C/D 的 `rg-report.json` 扩展契约草案**（与 `docs/rg-diff-protocol.md` §6.2 第 4 条严格对齐，所有字段缺席仍按 `None` 处理、保持向后兼容）：
> ```jsonc
> "check": {
>   "reach": {
>     "method": "karel_check_epos",       // 或 "karel_move_probe"
>     "status": "PASS",                   // "PASS" | "FAIL"
>     "points": 6, "ok": 6, "limit": 0, "fail": 0,
>     "point_results": [
>       { "name": "P[1]", "verdict": "OK", "code": 0, "alarm": null }
>     ]
>   },
>   "self_collision": {                   // 仅 P2-A/B/C 实测通过后才写；拿不到直接省略此键
>     "method": "rg_disk_log",            // 或 "rg_com" | "controller_pause_side_effect"
>     "status": "PASS",
>     "hits": []
>   },
>   "tool_collision": {                   // 同上；拿不到直接省略此键
>     "method": "rg_disk_log",
>     "status": "PASS",
>     "violation_count": 0,
>     "hits": []
>   }
> }
> ```

---

## 4. 执行优先级排序、耗时预估与风险表

按 **「零风险只读先清底 → 最高信息增益优先 → 低成本快证伪 → 高风险运动最后兜底」** 排序。总预算控制在 **1.5–2.5 小时**内即可给出明确去留裁决（多数路径在止损点即可提前结束）。

| 执行顺位 | 探针 | 解决什么问题 | 预估耗时 | 风险等级 | 主要风险与缓解措施 | 跑完后的分支决策 |
|---|---|---|---|---|---|---|
| **1** | **P1-A**<br>控制器限位参数直读 | 拿 `M4_R558_TEST` 单轴限位真值（`$MRR_GRP[1]`/`$PARAM_GROUP[1]`）与活动帧号 | **5–10 min** | **极低（纯只读）** | 无运动、无写入；注意识别数值单位（度 vs 弧度） | 无论是否找到耦合字段，产出 `limits.json` 后直进第 2 步 |
| **2** | **P1-B**<br>KAREL `CHECK_EPOS` / `J_IN_RANGE` | 检验可达性+限位能否**零运动、毫秒级**提取 | **20–40 min** | **低（零运动）** | `ktrans` 头文件/选项差异；用独立 `r_st` 变量、备份恢复 `R[101..106]` 与 `unprotect`/`restore` | **通** ⇒ 直接解锁 C1 可达性 + C2，跳过第 7 步（仅补测 2 个耦合点验证）；<br>**止损** ⇒ 记入队列末尾第 7 步用 P1-C 兜底 |
| **3** | **P1-D**<br>RG Program Check 非 GUI 入口侦察 | 快速证伪 RG 内置校验有无 KCL / 自动落盘报告 | **10–15 min** | **极低（只读差分）** | 几乎无风险；严格守 15 分钟止损线，不深挖 | **阴性（预期）** ⇒ 彻底关闭该支线；<br>**阳性** ⇒ 记录落盘路径，与 P1-B 择优 |
| **4** | **P2-B**<br>ROBOGUIDE COM / TypeLib 只读反射 | 查 PC 侧有无非 `FRRobot` 的 3D/Collision COM 接口 | **10–15 min** | **极低（不碰工位）** | 纯注册表与文件元数据扫描，不加载未知 DLL | **阳性** ⇒ 优先验证该 COM 取数；<br>**阴性（预期）** ⇒ 直进第 5 步 P2-A |
| **5** | **P2-A**<br>工位磁盘与 `logfile.txt` 落盘监听 | 查 Collision Detection 触发碰撞时是否自动写盘 | **20–30 min** | **低（1 次手工触发）** | 需手工在 GUI 设 1 对必撞检测对并确认 3D 标红；测完关闭临时障碍物/检测对保持工位整洁 | **阳性** ⇒ 解锁 `self_collision` + `tool_collision`；<br>**阴性（高概率）** ⇒ 按需决定是否跑第 6 步，或直接裁定碰撞非 GUI 不可得 |
| **6** | **P2-C**（可选）<br>碰撞停机/报警副作用探针 | 仅当接受「无连杆名、单对隔离二值信号」时再测 | **20–30 min** | **中（涉及运动与恢复）** | 需清 `ABORT`/`RESET`、关 IE TP 面板；若面板本身无 Pause/Alarm 选项，1 分钟内直接止损 | **阴性** ⇒ 彻底落 §3 情形 A/B「碰撞非 GUI 拿不到」；<br>**阳性** ⇒ 落情形 C，交 Lead 评估性价比 |
| **7** | **P1-C**（仅兜底）<br>KAREL `MOVE TO` + 报警抓捕 | 仅在 P1-B 失败（或需核验耦合报警码）时启用 | **30–60 min** | **中高（真实虚拟运动）** | 已知四坑：`MCTL-001`（关 IE TP/`tbnPendant`）、零位移死区（强制跳变）、`PAUSED@MOVE` 组锁（每站 `ABORT <注册名>` + `RESET`）、`COPY OVERWRITE` 幽灵缓存（唯一程序名） | **通** ⇒ 落情形 A/C/D 的可达性分项；<br>**止损** ⇒ 落情形 B「C1 止于装载器层面」 |

---

## 5. 执行交付物清单（供回填 `docs/rg-diff-protocol.md`）

无论哪条探针通过或止损，建议把以下 4 件落入 `D:\roboguide-rust-data\rg-probes\2026-12-08\` 并回报一份 10 行摘要即可拍板 C1 终局：

1. `p1a_limits.json`（控制器 `$MRR_GRP[1]`/`$PARAM_GROUP[1]` 限位实测原值）；
2. `p1b_check_epos.json` 或 `p1c_motion_probe.json`（6 点标尺实测结果与错误码/报警原文，含止损原因若失败）；
3. `p2b_com_scan.json` + `p2a_after.csv` / `p2a_logfile_delta.txt`（碰撞 COM 扫描与磁盘差分证据，含 GUI 设置截图/原文）；
4. **最终裁决一行**：明确归入 §3 的 **情形 A / B / C / D**，作为更新 `docs/rg-diff-protocol.md` §3 与 `docs/requirements.md` v13 的唯一依据。

---

## 附：P1-B 实测进展（2026-12-08，Lead 亲跑）

工具链：`ktrans.exe` 在 `D:\program\fanuc roboguide\WinOLPC\bin\ktrans.exe`（V9.40-1，默认版本），
`KTRANS <file.kl>` 可直接编译出 p-code（实录：`*** Translation successful, 180 bytes of p-code generated ***`）。
每次编译都有明确行号与错误类型，试错成本约 1–2 秒。

**已确认可用的内置过程/函数**（逐条由编译器实校，不是从文档抄的）：

| KAREL 写法 | 结论 |
|---|---|
| `jp : JOINTPOS` | 类型存在（`JOINT_POSITION` 不是合法类型名——首轮踩过） |
| `jp = CURJPOS(0, 0, 1)` | ✅ 编译通过：`CURJPOS(axs_lim_mask, ovr_trv_mask, group_no)` **返回 JOINTPOS** |
| `CNV_REL_JPOS(arr, jp, status)` | ✅ 编译通过：**过程**，`arr : ARRAY[6] OF REAL` → `jp`，`status` 出参 |
| `ib = J_IN_RANGE(jp, 1)` | ✅ 编译通过：**返回 BOOLEAN**，`(jpos, group_no)` ⇒ 可直接用控制器自己的限位判定交叉校验 P1-A 的限位表 |
| `CHECK_EPOS(ep, uframe, utool, ?, group_no)` | ⚠ **存在**（编译器确认它是过程，不是函数），但 5 个参数里还有 1 个类型未对上（`ep : XYZWPR` 的首参通过，第 4 参报 `argument data type does not match`） |

**结论（诚实版）**：
- 「零运动 + 控制器自己判」这条路**是真的**，不是幻想——`J_IN_RANGE` 已经能直接用来验证限位表；
- **`CHECK_EPOS` 是拿到 RG 侧笛卡尔可达性判定的正确入口**，现在只差一个参数类型签名；
  下一步要么查 FANUC KAREL 手册（`CHECK_EPOS` 的参数表），要么继续二分试错（编译器报错已经收敛到 1 个参数）。
- 当前**尚未**产出「RG 侧可达性判定」数据，C1 不能据此宣称任何东西。

### P1-B 追加（2026-12-08 晚）：`CHECK_EPOS` 签名已破，KAREL 执行未通

**签名（编译器实校，377 字节 p-code 通过）**：

```
CHECK_EPOS(jpos   : JOINTPOS   := CURJPOS(0,0,1),
           uframep: XYZWPR     -- 不是帧号！是帧的变换本身
           utoolp : XYZWPR,
           status : INTEGER,   -- 出参
           group  : INTEGER)
```

关键点：`UFRAME`/`UTOOL` 形参的类型是 **`XYZWPR`**（把帧的变换直接传进去），
不是 `INTEGER` 帧号——这一条是靠「逐个类型试编译」试出来的（`INTEGER`/`REAL`/`BOOLEAN`/
`ARRAY[1] OF INTEGER` 全报 `argument data type does not match`，只有 `XYZWPR` 通过，
`XYZWPREXT` 也能编过）。同批确认的还有：

| 写法 | 结论 |
|---|---|
| `jp = CURJPOS(0,0,1)` | 返回 `JOINTPOS` |
| `CNV_REL_JPOS(arr, jp, status)` | 过程（`ARRAY[6] OF REAL` → JOINTPOS） |
| `ib = J_IN_RANGE(jp, 1)` | 返回 `BOOLEAN` |
| `uf : XYZWPR` + `uf.x/.y/.z/.w/.p/.r` | 帧变换字段可用 |

**执行侧现状（未通）**：`.PC` 用 FTP `STOR MD:RGPCHK.PC` 上传成功，
`SHOW PROG RGPCHK` 认出 `Program name: RGPCHK PC`（379 bytes）；
但 KCL `RUN RGPCHK` 返回空、`SHOW TASK` 说 `Task is not found`、
`MD:\RGPCHK.TXT` 也没有生成（`RETR` 550）、`logfile.txt` 无新行。
⇒ **KAREL 程序还没在虚拟控制器上真正跑起来**；候选原因：KAREL 需 TP 侧 `CALL`、
需 `$KAREL_ENB` 之类的使能、或 `RUN` 对 `PC` 程序不适用。下一轮用这 3 个方向二分。

### P1-B 结论（2026-12-08 深夜）：**RG 侧可达性判定已经拿到**

KAREL 执行链全部打通，`CHECK_EPOS` 就是 RG 侧的笛卡尔可达性裁判。以下是可复跑的完整配方。

#### 1. 执行链（四步，全部实测通过）

| 步 | 动作 | 关键点 |
|---|---|---|
| ① 编译 | `ktrans.exe <src.kl>`（`D:\program\fanuc roboguide\WinOLPC\bin`） | 输出 `.pc` **落在 ktrans 的当前目录**，不是源文件目录 |
| ② 上传 | FTP `STOR MD:RGPCHK4.PC` | `.PC` 传进去后被认出 `Program name: RGPCHK4 PC` |
| ③ 使能 | KCL `SET VAR $KAREL_ENB=1`（原值 0）+ `SET VAR $RMT_MASTER=1`（原值 2） | **`$KAREL_ENB=0` 时 `RUN` 静默无效**——这是之前「跑不起来」的真正原因 |
| ④ 触发 | TP 程序（ASCII `.LS`）里 `CALL RGPCHK4`，再 KCL `RUN <TP 程序>` | 直接 `RUN <PC 程序>` 无效；**必须由 TP `CALL`** |
| ⑤ 取数 | KAREL `OPEN FILE f ('AP','FR:RGPCHK4.TXT')` + `WRITE`，FTP `RETR FR:RGPCHK4.TXT` | `'w'` 不是合法模式；用 `'AP'`（追加）或 `'RO'`/`'RW'`；写 `FR:` 而不是 `MD:` |

KAREL 源的完整写法见 [`scripts/rg-probe/RGPCHK4.kl`](../scripts/rg-probe/RGPCHK4.kl)。

#### 2. `CHECK_EPOS` 的签名与语义（编译器 + 运行双实校）

```
CHECK_EPOS(pose   : XYZWPR | JOINTPOS,   -- 笛卡尔或关节点位都收
           uframe : XYZWPR,              -- ⚠ 帧的**变换**，不是帧号
           utool  : XYZWPR,
           status : INTEGER,             -- 出参
           group  : INTEGER)
```

`status` 实测取值：

| 场景 | status |
|---|---|
| 当前 TCP 位姿（`CURPOS(0,1)`）原样送回 | **0** |
| 当前位姿 +50 mm（x） | **0** |
| 当前位姿 +300 mm（x） | **0** |
| 当前位姿 +1500 mm（z） | **15018** |
| 当前位姿 +1800 mm（y） | **15017** |
| 当前位姿 R+180° | **15017** |

⇒ **`0` = 通过；`15017` / `15018` = 两类不同的拒因**（`15017` 出现在「偏得远」与「姿态翻 180°」，
`15018` 出现在「竖直方向拉太远」）。两类码对应的中文名还要查控制器错误字典再落锤，
但**「可不可达」这个二值结论已经可机器取得**。

#### 3. 这条对 C1/C2 的意义（诚实版）

- **C2（可达性对拍）不再是空的**：rgx 侧 `rgx reach` 给结论，RG 侧用这条 KAREL 探针给结论，
  两边可以逐点比对——**不需要 GUI、不需要运动、不需要 ROBOGUIDE 的 Program Check**。
- **仍然缺的是碰撞**（本体/刀尖）：`frvirtual.exe` 没有 3D 网格，碰撞在 PC 侧 CHUIWorld，
  本轮没有找到非 GUI 取数路径（见 §2）。⇒ C1 的「体检分项」目前能拿到的是**可达性那一项**，
  碰撞两项仍待解。
- **环境副作用已复原**：探测后 `$KAREL_ENB` 置回 `0`、`$RMT_MASTER` 置回 `2`（两者原值），
  `MD:` 侧留下的 `RGPCHK*.PC` / `RGPTP0*.LS` 是探针产物，不影响装载器判定。

#### 4. 手册原文（RAG 知识库命中，非推断）

来源：**KAREL Reference Manual Ver.6.31（MARAIKLRF06031E REV A）§A.3.7，第 A-50 页**

```
CHECK_EPOS Built-In Procedure
Purpose: Checks that the specified position is valid and that no motion errors
         will be generated when moving to this position.
Syntax : CHECK_EPOS (eposn, uframe, utool, status <, group_no>)
[in]  eposn   : XYZWPREXT
[in]  uframe  : POSITION
[in]  utool   : POSITION
[out] status  : INTEGER
[in]  group_no: INTEGER
%ENVIRONMENT Group :PBCORE
Details: ... status explains the status of the check.
         If the position is reachable, the status will be 0.
```

⇒ **`status == 0` = 可达（且移动到该位置不会产生运动错误）**，非零 = 不可达/会报错。手册原文就是这么写的。

> 实现注记：手册写 `uframe/utool : POSITION`，但 `POSITION` 在 KAREL 里的字段是
> `.normal/.orient/.approach/.location/.config_data`（不是 `x/y/z/w/p/r`），
> 直接用 `XYZWPR` 声明帧变换才能赋 `x/y/z/w/p/r` 并编译通过（已实测）。
> `eposn` 用 `XYZWPR` 或 `XYZWPREXT` 都能编过。

#### 5. 环境开关的现状（**注意：与之前不同**）

- `$KAREL_ENB` **已置为 `1` 并保留**（原值 0）——这是后续 C2 逐点对拍的工作前提，
  每次探针都要它开着；若要把工位交还给别人，记得置回 0。
- `$RMT_MASTER` 探针期间为 `1`（原值 2），跑完已置回 `2`。
- 实测非零状态码：`15017`（+1800 mm y / R+180°）、`15018`（+1500 mm z）；
  两者都属于「不可达/会报错」，具体码名待查控制器错误码表（**不影响二值结论**）。
