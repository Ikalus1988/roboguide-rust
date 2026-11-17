//! rgx-kin — 运动学内核（B3 / M2a，P3 渐进替换）。
//!
//! P3 交付物：主力机型 DH 参数库、FK/IK（rs-opw + k）、关节/直线/圆弧插补、
//! FINE/CNT 混合估算模型、节拍估算器（输出必须带误差带，不与 ROBOGUIDE 争权威）。
//! 门 3 判据见 docs/acceptance-gates.md（G3.1–G3.5）。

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
