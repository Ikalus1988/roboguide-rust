# M-900iB 开源网格示例（看机器人全貌用）

> **用途**：rgx-gui 默认只渲染**程序生成的占位棱柱**（非厂商 CAD）。想看到机器人真身
> 线框，可用本目录的**开源分节网格**替换占位几何。这是「可视化示例」，不是门禁依赖。

## 来源与许可

| 项 | 说明 |
|---|---|
| 网格来源 | [ros-industrial/fanuc](https://github.com/ros-industrial/fanuc)（`fanuc_m900ib_support/meshes/m900ib700/visual/`） |
| 许可 | **BSD License**（Copyright TU Delft Robotics Institute，宽松开源，可再分发） |
| 转换 | `scripts/make_rig_from_stl.py`（米→毫米，见下） |
| 边界 | **不是** FANUC 私有 `.csb`（厂商版权资产，不入库）；**不是**产线数据/金标准 |

## 为什么需要它

- rgx 的 `.def` 只含**运动学**（关节轴/连杆长度），无视觉外形 ⇒ 默认占位线框。
- 厂商 CAD（`.csb`）是 FANUC 私有格式+版权，rgx 不读不入库。
- 要看全貌，只能**按节导入 STL/OBJ** 替换占位（`import_link_mesh` /「连杆网格→导入到该节」）。

## 单位换算（关键，issue #89）

ROS-Industrial 的 STL 是**米**（URDF 惯例），rgx 的 def 运动学用**毫米**。
直接导入 ⇒ 网格 1000 倍错位（渲染成小点/看不见）。本目录的 `m900ib_rig_mm.json`
已按 **×1000 转毫米**，可直接载入。

## 用法

1. 转换（若换了别的 STL）：
   ```bash
   python scripts/make_rig_from_stl.py \
       --meshes-dir examples/m900ib/meshes \
       --out examples/m900ib/m900ib_rig_mm.json \
       --scale 1000
   ```
2. 载入：rgx-gui「载入 rig.json（多节 triangle_soup）」→ 选 `m900ib_rig_mm.json`
3. 3D 视图即显示真机器人线框（机械臂+腕+底座），占位棱柱被替换。

## 文件

| 文件 | 说明 |
|---|---|
| `meshes/*.stl` | M-900iB/700 分节视觉网格（base_link、link_1~6、balancer 等，米） |
| `m900ib_rig_mm.json` | 合成后的多节 rig（毫米，link_index 0..6，2554 三角） |
| `scripts/make_rig_from_stl.py` | STL→rig.json 转换脚本（含单位换算） |

## 数据政策说明

本目录是**开源机器人网格**（BSD，非产线数据/非厂商 .def/非金标准），按「示例资产」
入库，非门禁依赖。若仓内数据政策要扩展「开源机器人模型」类别，请一并评审。
