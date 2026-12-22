//! `path_check` 的零段空真修复与 `subdivisions` 上界/溢出守卫契约测试。

use rgx_kin::fk;
use rgx_kin::model::{RobotModel, parse_robot_def};
use rgx_viz::studio::path_check::{MAX_PATH_SUBDIVISIONS, SegmentVerdict, evaluate_path_segments};
use rgx_viz::studio::{ObstacleModel, PointRow};

fn synth_model() -> RobotModel {
    let p =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/synth6-3d.def");
    let text = std::fs::read_to_string(&p).expect("读 synth def");
    parse_robot_def(&text).expect("解析 synth def")
}

fn row(model: &RobotModel, index: usize, name: &str, joints: [f64; 6]) -> PointRow {
    let pose = fk::forward(model, &joints).expect("fk").tcp_pose();
    PointRow {
        name: name.to_string(),
        move_index: index,
        t_s: index as f64,
        joints,
        tcp: [pose.x, pose.y, pose.z],
        tcp_wpr: [pose.w, pose.p, pose.r],
        comment: String::new(),
    }
}

fn far_obstacle() -> ObstacleModel {
    ObstacleModel::box_at([2500.0, 2500.0, 1500.0], 25.0).expect("far box")
}

#[test]
fn ac1_zero_segments_with_obstacles_is_ok_but_not_clear() {
    let model = synth_model();
    let obstacles = [far_obstacle()];
    let rows = [row(&model, 0, "START", [0.0; 6])];

    for input in [&rows[..0], &rows[..1]] {
        for obs in [&obstacles[..0], &obstacles[..]] {
            let report = evaluate_path_segments(&model, input, obs, 8).expect("零段必须保持 Ok");
            assert!(report.segments.is_empty(), "零段不得虚构段");
            assert_eq!(report.total_samples, 0);
            assert_eq!(report.clear_count, 0);
            assert_eq!(report.hit_count, 0);
            assert_eq!(report.missing_model_count, 0);
            assert_eq!(report.error_count, 0);
            assert!(
                !report.collision_checked,
                "零段不得宣称 collision_checked=true"
            );
            assert!(!report.all_clear, "零段不得空真 all_clear");
            assert!(!report.has_failure(), "零段不是 FAIL");
            assert!(report.first_hit.is_none());
            assert!(report.first_error.is_none());
            assert!(report.hit_segment_indices.is_empty());
        }
    }
}

#[test]
fn ac2_positive_controls_keep_existing_semantics() {
    let model = synth_model();
    let rows = vec![
        row(&model, 0, "START", [0.0; 6]),
        row(&model, 1, "P1", [20.0, 10.0, -10.0, 0.0, 20.0, 0.0]),
        row(&model, 2, "P2", [35.0, 15.0, -20.0, 0.0, 30.0, 0.0]),
    ];

    // 远离障碍：全 Clear。
    let clear = evaluate_path_segments(&model, &rows, &[far_obstacle()], 8).expect("clear");
    assert!(clear.collision_checked);
    assert!(clear.all_clear);
    assert!(!clear.has_failure());
    assert_eq!(clear.segments.len(), 2);
    assert_eq!(clear.clear_count, 2);
    assert_eq!(clear.hit_count, 0);
    assert_eq!(clear.error_count, 0);
    assert_eq!(clear.missing_model_count, 0);
    assert_eq!(clear.total_samples, 18);
    for seg in &clear.segments {
        assert_eq!(seg.verdict, SegmentVerdict::Clear);
        assert_eq!(seg.samples_total, 9);
        assert_eq!(seg.samples_checked, 9);
    }

    // 缺障碍模型：每段 MissingModel，INCOMPLETE 不是 FAIL。
    let missing = evaluate_path_segments(&model, &rows, &[], 8).expect("missing");
    assert!(!missing.collision_checked);
    assert!(!missing.all_clear, "缺障碍模型绝不冒充 Clear");
    assert!(!missing.has_failure());
    assert_eq!(missing.missing_model_count, 2);
    assert_eq!(missing.clear_count, 0);
    assert_eq!(missing.total_samples, 0);
    for seg in &missing.segments {
        assert_eq!(seg.verdict, SegmentVerdict::MissingModel);
        assert_eq!(seg.samples_checked, 0);
        assert_eq!(seg.samples_total, 9);
    }

    // 命中路径：障碍压在首段中点，首段报 Hit 并记录首次详情，次段保持 Clear。
    let mut mid = [0.0; 6];
    for (out, (a, b)) in mid
        .iter_mut()
        .zip(rows[0].joints.iter().zip(rows[1].joints.iter()))
    {
        *out = (a + b) * 0.5;
    }
    let mid_tcp = fk::forward(&model, &mid).expect("fk mid").tcp_pose();
    let blocker = ObstacleModel::box_at([mid_tcp.x, mid_tcp.y, mid_tcp.z], 30.0).expect("hit box");
    let hit = evaluate_path_segments(&model, &rows, &[blocker], 8).expect("hit report");
    assert!(hit.collision_checked);
    assert!(!hit.all_clear);
    assert!(hit.has_failure());
    assert_eq!(hit.hit_count, 1);
    assert_eq!(hit.hit_segment_indices, vec![0]);
    assert_eq!(hit.segments[0].verdict, SegmentVerdict::Hit);
    assert_eq!(hit.segments[1].verdict, SegmentVerdict::Clear);
    assert!(hit.segments[0].samples_checked <= 9);
    let first_hit = hit.first_hit.as_ref().expect("first hit details");
    assert_eq!(first_hit.segment_index, 0);
    assert_eq!(first_hit.samples_total, 9);
    assert!(hit.first_failure_reason().is_some());
}

#[test]
fn ac3_subdivisions_bounds_and_overflow_guard() {
    let model = synth_model();
    let rows = vec![
        row(&model, 0, "START", [0.0; 6]),
        row(&model, 1, "P1", [20.0, 10.0, -10.0, 0.0, 20.0, 0.0]),
        row(&model, 2, "P2", [35.0, 15.0, -20.0, 0.0, 30.0, 0.0]),
    ];
    let obstacles = vec![far_obstacle()];

    let bad_values = [
        0usize,
        MAX_PATH_SUBDIVISIONS + 1,
        usize::MAX - 1,
        usize::MAX,
    ];
    for bad in bad_values {
        for input in [&rows[..0], &rows[..2]] {
            let err = evaluate_path_segments(&model, input, &obstacles, bad)
                .err()
                .unwrap_or_else(|| panic!("subdivisions={bad} 必须返回 Err"));
            assert!(
                err.contains("允许范围") && err.contains(&MAX_PATH_SUBDIVISIONS.to_string()),
                "错误需带允许范围：{err}"
            );
            assert!(
                err.contains(&bad.to_string()),
                "错误需回显当前值 {bad}：{err}"
            );
        }
    }

    for good in [1usize, 8, 32, MAX_PATH_SUBDIVISIONS] {
        let report = evaluate_path_segments(&model, &rows[..2], &obstacles, good)
            .unwrap_or_else(|e| panic!("subdivisions={good} 应合法：{e}"));
        let expected = good + 1;
        assert_eq!(report.segments[0].samples_total, expected);
        assert_eq!(report.segments[0].samples_checked, expected);
        assert_eq!(report.total_samples, expected);
        assert!(report.all_clear);
    }

    // 多行累加正确（3 行 = 2 段）。
    let multi = evaluate_path_segments(&model, &rows, &obstacles, 8).expect("multi row");
    assert_eq!(multi.segments.len(), 2);
    assert_eq!(multi.total_samples, 18);
    assert_eq!(multi.segments[0].samples_total, 9);
    assert_eq!(multi.segments[1].samples_total, 9);
}
