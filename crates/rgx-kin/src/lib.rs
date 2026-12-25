//! rgx-kin — 运动学内核（B3 / M2a，P3 渐进替换）。
//!
//! P3 交付物：主力机型 DH 参数库、FK/IK、关节/直线/圆弧插补、FINE/CNT 混合估算模型、
//! 节拍估算器（输出必须带误差带，不与 ROBOGUIDE 争权威）。门 3 判据见
//! `docs/acceptance-gates.md`（G3.1–G3.5），挂载点 issue #2（FK 先行切片 S1–S5）。
//!
//! ## 结构
//!
//! - [`pose`] 位姿口径（FANUC `XYZWPR`，`R = Rz(R)·Ry(P)·Rx(W)`，`W` 绕 X、`R` 绕 Z）↔ 4×4 齐次阵；
//! - [`model`] ROBOGUIDE 机器人定义（`*-3d.def`）→ 连杆链。真源在 ROBOGUIDE 安装
//!   目录（`RGX_ROBOT_LIB` 可覆盖），属厂商数据 ⇒ **不入库**（数据政策）；
//! - [`fk`] 链式正运动学。合成顺序与轴口径尚未经 ROBOGUIDE 采样校准，
//!   未校准处一律报错或点名（`Chain::unmodeled`），不静默近似；
//! - [`equiv`] **等效模型**：用标定采样反解出来的一台机器（厂商 def 不可信时的
//!   第二条路，见 `docs/kin-model.md` §3.5–§3.6）；
//! - [`equiv_fit`] 从 S4 采样**反解**那台等效模型（复用 `equiv` 的前向链算残差）；
//! - [`traj`] 轨迹层：关节 / 直线 / 圆弧插补与采样（`CNT` 转角混合未建模，默认报错）；
//! - [`ik`] 逆解（数值阻尼最小二乘 + 确定性多种子）：返回全部收敛解，不可达显式报错，
//!   构型（N/F·U/D·T/B）暂不映射（需与 ROBOGUIDE 对拍）。
//! - [`reach`] 可达性（G2.2 我方侧）：点位 → 可达/不可达 + 解；与 RG 的一致率待数据。
//! - [`limits`] 机型关节限位表（机制在仓库，**数据在手册**，不内置猜的数值）。
//! - [`config`] FANUC 构型串（`N U T, 0, 0, 0`）：解析/比较是确定的，**推导**走显式约定参数。
//! - [`config_fit`] 从 `(关节角, 构型串)` 监督信号**拟合**那套约定（`calibrated` 要证据）。
//! - [`posegen`] **独立对拍姿态生成器**：排除拟合集、覆盖关节空间、按实测采样域过滤。
//! - [`mimic`] **Mimic 式示教扩增**：用户/工具帧刚体变换族 → FK/IK 变体 → 限位/耦合/
//!   接受面/自碰过滤（结构化拒绝原因）→ kin_calib JSONL + 覆盖分布直方图对照（issue #8）。
//!
//! ## 已知口径缺口（S4 待办）
//!
//! - `PxyzRxyzIndex` **不是旋转轴**（旋转恒绕局部 Z）；它是「零位摆放用哪些字段」，
//!   `1/2/4` 都能算（2026-12-01 撤掉过度保守的拒绝，泛化门 +3 机型）；
//! - 平行连杆（M-10iA 系列 J3↔J2 耦合）按未建模处理并在 [`fk::Chain::unmodeled`] 里点名；
//! - 金标准里 `robot_model` 是采集 CLI 标签（非真机名），模型文件名对照见
//!   `docs/g23-sampling.md` 一类协议文档。

pub mod blend;
pub mod config;
pub mod config_fit;
pub mod envelope;
pub mod equiv;
pub mod equiv_fit;
pub mod fk;
pub mod ik;
pub mod limits;
pub mod mimic;
pub mod model;
pub mod pose;
pub mod posegen;
pub mod reach;
pub mod traj;

/// 把角度归一化到 `(-180, 180]` 度区间。
///
/// 关节角对拍与插补共用的口径：`-180` 归一到 `180`。
pub fn normalize_deg(angle_deg: f64) -> f64 {
    let mut a = angle_deg % 360.0;
    if a > 180.0 {
        a -= 360.0;
    } else if a <= -180.0 {
        a += 360.0;
    }
    a
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_into_half_open_range() {
        assert_eq!(normalize_deg(0.0), 0.0);
        assert_eq!(normalize_deg(180.0), 180.0);
        assert_eq!(normalize_deg(-180.0), 180.0);
        assert_eq!(normalize_deg(181.0), -179.0);
        assert_eq!(normalize_deg(-181.0), 179.0);
        assert_eq!(normalize_deg(360.0), 0.0);
    }
}
