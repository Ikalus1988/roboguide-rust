# K4 第一轮实测：`CR-14iA/L` 的 `ParallelLink` 四杆分支（2026-12-11）

> 目的：回答 `crates/rgx-kin/src/fk.rs` 的 `<ParallelLink>` 四杆分支在**协作臂（CR/CRX 系）**上
> 是否与 ROBOGUIDE 真值一致。此前只有 330L/280 这类工业机验过，CR 系从未有真值。

## 一、靶子怎么来的（本机原来没有 CR 系工位）

Lead 用 GUI 自动化现建了一台：

- 工位 `RGXCRX01HandlingPRO1`（`%USERPROFILE%\OneDrive\Documents\My Workcells\`），
  机器人 **`CR-14iA/L`**，控制器 `V9.40`，应用 `HandlingTool`；
- 建法：ROBOGUIDE 启动页 → `新建工作单元` 向导 9 步；按钮用窗口消息 `BM_CLICK`，
  列表是 owner-draw（`LVM_*` 读不到文字）⇒ 用「按名称排序 + `WM_VSCROLL` 翻页 + Windows OCR」
  定位 `CR-*` 行，再用真实鼠标点选；
- 控制器起来后 `services.txt` 端口：`Web 80`（HTTP KCL）/`FTP 21`/`Console 9101`/`RPC 3002`。

`rgx kin models CR-14iA_L` 自报 `joints=6 parallel_link=yes` —— 正是要验的那条分支。

## 二、方法（可复跑）

1. `rgx emit ls` 生成单条 `J` 移动程序（`.ls`），FTP 投到 `UD1:`；
2. KCL `COPY FILE UD1:x.LS TO MD:x.LS OVERWRITE` 装载（`SHOW PROG` 回 `Lines: N` 即注册）；
3. **`RUN` 是被保护的 KCL 命令**（`krlerr5 Protected KCL command`）⇒ 先 `unprotect()`
   清 `[HTTPKCL]CMDS[]`，跑完 `restore()` 写回原表（本次原表：`MOVE, RECORD, ABORT, CLEAR, CONTNUE, DISMOUNT`）；
4. `SET VAR $RMT_MASTER=1` → `RUN <prog>` → `SHOW CURPOS` 读控制器自算的位姿；
5. 关节角回读：`SHOW VAR $SCR_GRP[1].$MCH_ANG[i]`（**只读镜像**，写它不会动机器人）。

## 三、结果

| 姿态（关节角） | RG 控制器 TCP | `rgx kin fk CR-14iA_L` | 结论 |
|---|---|---|---|
| `0,0,0,0,0,0` | `X=550.000 Y=0.000 Z=475.000 W=180.000 P=-90.000 R=0.000` | 同 | **逐位相同** |
| `0,30,0,0,0,0`（J2 曲柄，走四杆分支） | `X=770.000 Y=0.000 Z=416.051 W=180.000 P=-90.000 R=0.000` | 同 | **逐位相同** |
| `0,0,0,0,0,30`（腕部） | `X=550.000 Y=0.000 Z=475.000 W=90.000 P=-60.000 R=90.000` | 同 | **逐位相同** |

⇒ **`<ParallelLink>` 四杆分支在 CR-14iA/L 上与 ROBOGUIDE 一致**（J2=30° 是专门打这条分支的姿态），
位置与姿态都是逐位相同，不是「在容差内」。

## 四、一处必须记下的坑（差点被误判成缺陷）

第四组姿态 `10,20,30,40,50,60` 出现「位置一致（≤0.001 mm）、姿态 W/R 互换」的现象。
回读关节角才发现：**控制器停在 `10,20,30,-45,60,10`**，不是我们写的 `10,20,30,40,50,60`。

原因在**发射端**：`rgx emit ls` 的 `J` 移动会落成「笛卡尔 + CONFIG」形态，控制器再自行 IK，
选到了同一位置的另一组腕部解 ⇒ 姿态自然不同。**这不是 FK 的 bug，是比对前提错了。**

⇒ 教训：**对拍姿态前必须先回读控制器实际关节角**（`$SCR_GRP[1].$MCH_ANG[i]`），
不能用「我下发的关节角」当已知量。这也顺带暴露一条待办：`emit ls` 的 `J` 移动是否应当
保留关节形态（`/POS` 写 `J1..J6` 而非笛卡尔），需要单独确认。

## 五、还没做的

- `J5=0°` 面上的姿态（四杆 + 腕奇异叠加）；
- 多 CONFIG（`F U T` / `N U T` / `T` 翻转）下的系统性对拍；
- 更广的随机姿态批（≥20 点），以及 CRX 系列（本机 def 库有 `CRX-5iA/10iA/10iA_L/20iA_L/25iA`，
  但目前没有对应工位；要验需再建一台）。

## 六、现场状态

- 工位 `RGXCRX01HandlingPRO1` 仍在跑（虚拟机器人 `frvirtual`），`MD:` 上留了 `CR14K4A/B/C` 三个探针程序，
  `UD1:` 同名 `.LS` 未删；要清理可 `FTP DELE`。
- `[HTTPKCL]CMDS[]` 已按原值写回（脚本 finally 里做，非手工）。
- `M4_R558_TEST` 未加载（前一个 ROBOGUIDE 实例在 GUI 自动化中被合成消息带崩，文件完好）。
