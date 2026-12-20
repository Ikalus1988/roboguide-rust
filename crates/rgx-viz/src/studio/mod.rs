//! 工作台业务层：机器人模型 + 程序回放 + 点位表（**不依赖窗口**）。
//!
//! ## 为什么在这里，而不是在 `bin/rgx-gui.rs` 里
//!
//! `rgx-gui` 在 `--features workbench` 后面（Bevy + egui），而本机 WSL 没有显示器，
//! 且 Bevy 在 Linux 上被 ALSA 挡着编不过 ⇒ 业务逻辑若住在那个 bin 里，这台机器上
//! **一条都验不了**。放在 lib（无 feature 门）里 ⇒
//!
//! - `cargo test --workspace` 直接覆盖它（门禁快层不拉 Bevy，预算不变）；
//! - `rgx-studio-selftest`（无 required-features 的 bin）能在 WSL 上无头跑通全链。
//!
//! ## 数据流（三端同源）
//!
//! ```text
//! 程序(.ls / moves.json) ──rgx kin traj --out──▶ traj.jsonl
//!                                                   │  每行: t_s / s / joints[6] / tcp{x,y,z,w,p,r}
//!                                                   ▼
//!                                     [traj] 解析 + 逐段补关节角
//!                                                   │
//!                   joints ──rgx_kin::fk::forward──▶ 逐节世界帧 ──rgx_geom::rig::place_links──▶ 世界三角面
//!                   tcp    ──(同源校验)────────────▶ 幽灵线点
//! ```
//!
//! **口径**：窗口不自己写 FK，也不自己解析 `.ls`。前者走 `rgx-kin`（与 CLI 同一个 crate，
//! 所以「同源」）；后者走 `rgx` 子进程（章程 §五「工作台不做第二套解析器」）。
//! `traj.jsonl` 的解析只针对 **CLI 的输出格式**，不是第二套文件格式解析器。
//!
//! ## 明确没做的
//!
//! - 窗口内的**实体网格**渲染（Bevy `Mesh3d`）：本版窗口用 **Gizmos 线框**（真三角面边，
//!   不是伪 3D）。理由：`Mesh3d`/`Mesh::new` 的 Bevy 0.20 API 无法在本机编译验证，
//!   而线框用的是 `rgx-gui.rs` 里**已经跑过**的那套 Gizmos 调用。
//! - glTF/GLB：等 `rgx-geom` 的 gltf 分支落地（`import_path` 会自动多吃一种后缀）。
//!
//! ## 可断言的图像证据（[`raster`] + [`camera`]）
//!
//! 本机无显示器 ⇒ 「窗口长什么样」永远无法截图自证。所以另带一套**纯 CPU 软光栅**：
//! 世界三角面 → z-buffer → 480×360 RGBA → **PPM 文件**。它不替窗口渲染（差异见
//! [`raster`] 模块头），只把「能看见」降级成机器可判的数字（非背景像素数、两帧差异）。

pub mod app;
pub mod camera;
pub mod compat;
pub mod edit;
pub mod health;
pub mod ik_live;
pub mod math;
pub mod model;
pub mod ops;
pub mod path_check;
pub mod playback;
pub mod presets;
pub mod project;
pub mod raster;
pub mod scene;
pub mod selftest;
pub mod template;
pub mod traj;

pub use app::Studio;
pub use camera::{Camera, OrbitCam};
pub use compat::LsCompatReport;
pub use edit::{
    PointRow, PointTable, PointTableSnapshot, ProgramNameCheck, SUGGESTED_PROGRAM_NAME,
    validate_program_name,
};
pub use health::{HealthReport, HealthSection, HealthVerdict};
pub use ik_live::{
    CollisionState, LiveIkOptions, LiveIkReport, LiveIkVerdict, LivePreparedModel, ObstacleModel,
    evaluate_live_ik, evaluate_live_ik_with_prepared,
};
pub use math::{M4, V3};
pub use model::{StudioModel, import_mesh, placeholder_links};
pub use ops::{StudioOp, ops_from_json, ops_to_json, validate_ops};
pub use path_check::{
    DEFAULT_PATH_SUBDIVISIONS, PathCheckReport, PathHit, SegmentCheck, SegmentVerdict,
    evaluate_path_segments, evaluate_path_segments_default,
};
pub use playback::Playback;
pub use presets::{QUICK_MODELS, QuickModel, QuickModelEntry, library_dir, scan_library};
pub use project::{
    ProjectObstacle, STUDIO_PROJECT_SCHEMA_VERSION, SYNTHETIC_MODEL_ID, StudioProjectV1,
};
pub use raster::Image;
pub use scene::{Frame, frame_of};
pub use template::{TeachingTemplateId, TemplateCheck, TemplateReport, TemplateVerdict};
pub use traj::Traj;
