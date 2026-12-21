//! 时间轴（播放 / 暂停 / 倍速 / 循环）。
//!
//! 单独一层是因为「时间推进」跟窗口无关：`rgx-studio-selftest` 走的是同一条 `advance`，
//! 所以无头冒烟能证明「按程序走时间 → 关节角在变」本身成立。

/// 播放器状态（秒为单位；`rgx-gui` 的旧 `Play` 是毫秒，两者互不影响）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Playback {
    /// 当前时间（秒）。
    pub t_s: f64,
    pub playing: bool,
    /// 倍速（0.1 = 十分之一速）。
    pub speed: f64,
    /// 走到末尾是否回到 0 继续播。
    pub looping: bool,
}

impl Default for Playback {
    fn default() -> Self {
        Playback {
            t_s: 0.0,
            playing: false,
            speed: 1.0,
            looping: true,
        }
    }
}

impl Playback {
    /// 推进 `dt` 秒；`duration_s <= 0`（没载入程序）时什么也不做。
    ///
    /// 对抗性输入约定：`t_s` 若已被外部写成非有限值，先归零并拒绝本次推进
    /// （保守不扩散，后续调用可从 0 恢复）；`speed` 非有限或 `<= 0` 时拒绝推进，
    /// 避免倒流/停滞或把 `t_s` 算成 NaN/Inf。
    pub fn advance(&mut self, dt_s: f64, duration_s: f64) {
        if !self.t_s.is_finite() {
            self.t_s = 0.0;
            return;
        }
        let dur_ok = duration_s.partial_cmp(&0.0) == Some(std::cmp::Ordering::Greater);
        if !self.playing
            || !dur_ok
            || !dt_s.is_finite()
            || dt_s <= 0.0
            || !self.speed.is_finite()
            || self.speed <= 0.0
        {
            return;
        }
        self.t_s += dt_s * self.speed;
        if !self.t_s.is_finite() {
            // 极端有限值相乘溢出成 Inf 时，也不让它进入 `%` 变成 NaN。
            if self.looping {
                self.t_s = 0.0;
            } else {
                self.t_s = duration_s;
                self.playing = false;
            }
            return;
        }
        if self.t_s > duration_s {
            if self.looping {
                self.t_s %= duration_s;
            } else {
                self.t_s = duration_s;
                self.playing = false;
            }
        }
    }

    /// 进度 0..1（时间轴滑块用）；任何非有限/非正时间基准或坏 `t_s` 一律返回 0。
    pub fn progress(&self, duration_s: f64) -> f64 {
        if !duration_s.is_finite() || duration_s <= 0.0 || !self.t_s.is_finite() {
            0.0
        } else {
            (self.t_s / duration_s).clamp(0.0, 1.0)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paused_does_nothing() {
        let mut p = Playback::default();
        p.advance(0.5, 10.0);
        assert_eq!(p.t_s, 0.0);
    }

    #[test]
    fn advances_loops_and_stops() {
        let mut p = Playback {
            playing: true,
            ..Playback::default()
        };
        p.advance(1.0, 4.0);
        assert!((p.t_s - 1.0).abs() < 1e-9);
        p.t_s = 3.5;
        p.advance(1.0, 4.0);
        assert!(
            (p.t_s - 0.5).abs() < 1e-9,
            "循环应回到 0.5s，实得 {}",
            p.t_s
        );

        let mut q = Playback {
            playing: true,
            looping: false,
            speed: 0.5,
            ..Playback::default()
        };
        q.advance(100.0, 4.0);
        assert_eq!(q.t_s, 4.0);
        assert!(!q.playing, "不循环时走到头要自己停");
        assert!((q.progress(4.0) - 1.0).abs() < 1e-9);
    }

    #[test]
    fn rejects_non_finite_or_non_positive_speed() {
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 0.0, -0.0, -1.0] {
            for looping in [true, false] {
                let mut p = Playback {
                    t_s: 1.0,
                    playing: true,
                    speed: bad,
                    looping,
                };
                p.advance(1.0, 4.0);
                assert_eq!(p.t_s, 1.0, "speed={bad:?} 不得推进/污染 t_s");
                assert!(p.playing, "被拒绝的推进不应改变 playing");
                assert!((p.progress(4.0) - 0.25).abs() < 1e-12);

                let mut fresh = Playback {
                    playing: true,
                    speed: bad,
                    looping,
                    ..Playback::default()
                };
                fresh.advance(1.0, 4.0);
                assert_eq!(fresh.t_s, 0.0, "speed={bad:?} 不得从 0 推进");
                assert!(fresh.t_s.is_finite());
            }
        }
    }

    #[test]
    fn sanitizes_bad_t_s_without_spreading() {
        for bad_t in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let mut p = Playback {
                t_s: bad_t,
                playing: true,
                speed: 1.0,
                looping: true,
            };
            assert_eq!(p.progress(4.0), 0.0);
            assert!(!p.progress(4.0).is_nan());
            p.advance(1.0, 4.0);
            assert_eq!(p.t_s, 0.0, "坏 t_s={bad_t:?} 应归零且本次不推进");
            assert!(p.t_s.is_finite());
            assert_eq!(p.progress(4.0), 0.0);
            // 归零后可从 0 正常恢复推进。
            p.advance(1.0, 4.0);
            assert_eq!(p.t_s, 1.0);
            assert!((p.progress(4.0) - 0.25).abs() < 1e-12);
        }
    }

    #[test]
    fn keeps_existing_dt_and_duration_boundaries() {
        for bad_dt in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 0.0, -1.0] {
            let mut p = Playback {
                t_s: 1.0,
                playing: true,
                speed: 1.0,
                looping: true,
            };
            p.advance(bad_dt, 4.0);
            assert_eq!(p.t_s, 1.0, "dt={bad_dt:?} 不得推进");
        }
        for bad_dur in [f64::NAN, f64::NEG_INFINITY, 0.0, -1.0] {
            let mut p = Playback {
                t_s: 1.0,
                playing: true,
                speed: 1.0,
                looping: true,
            };
            p.advance(1.0, bad_dur);
            assert_eq!(p.t_s, 1.0, "duration={bad_dur:?} 不得推进");
        }
        // 既有 advance 的 duration 边界是 >0（+Inf 通过），不改动该语义；
        // progress 才要求 duration 有限。
        let mut inf_dur = Playback {
            t_s: 1.0,
            playing: true,
            speed: 1.0,
            looping: true,
        };
        inf_dur.advance(1.0, f64::INFINITY);
        assert_eq!(inf_dur.t_s, 2.0);
        assert!(inf_dur.t_s.is_finite());
        // 精确落到 duration 不触发 > 分支（保持既有逐位语义）。
        let mut at_end = Playback {
            t_s: 3.0,
            playing: true,
            speed: 1.0,
            looping: false,
        };
        at_end.advance(1.0, 4.0);
        assert_eq!(at_end.t_s, 4.0);
        assert!(at_end.playing);
    }

    #[test]
    fn positive_speed_controls_are_exact() {
        for (speed, expected) in [(0.5, 0.5), (2.0, 2.0), (3.0, 3.0)] {
            let mut p = Playback {
                playing: true,
                speed,
                looping: true,
                ..Playback::default()
            };
            p.advance(1.0, 100.0);
            assert_eq!(p.t_s, expected, "speed={speed} 正控精确结果");
        }
        // 循环与非循环既有正常语义保持。
        let mut looped = Playback {
            t_s: 3.5,
            playing: true,
            speed: 1.0,
            looping: true,
        };
        looped.advance(1.0, 4.0);
        assert_eq!(looped.t_s, 0.5);
        assert!(looped.playing);

        let mut stopped = Playback {
            playing: true,
            speed: 0.5,
            looping: false,
            ..Playback::default()
        };
        stopped.advance(100.0, 4.0);
        assert_eq!(stopped.t_s, 4.0);
        assert!(!stopped.playing);
        assert_eq!(stopped.progress(4.0), 1.0);
    }

    #[test]
    fn progress_rejects_non_finite_inputs_and_clamps() {
        let p = Playback {
            t_s: 2.0,
            ..Playback::default()
        };
        for bad_dur in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 0.0, -1.0] {
            assert_eq!(p.progress(bad_dur), 0.0, "duration={bad_dur:?}");
        }
        assert_eq!(p.progress(8.0), 0.25);
        assert_eq!(p.progress(2.0), 1.0);
        assert_eq!(p.progress(1.0), 1.0);

        let neg = Playback {
            t_s: -1.0,
            ..Playback::default()
        };
        assert_eq!(neg.progress(4.0), 0.0);
        for bad_t in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let bad = Playback {
                t_s: bad_t,
                ..Playback::default()
            };
            for dur in [4.0, f64::NAN, f64::INFINITY] {
                let got = bad.progress(dur);
                assert_eq!(got, 0.0, "t_s={bad_t:?} duration={dur:?}");
            }
        }
    }

    #[test]
    fn overflowing_advance_does_not_produce_nan() {
        let mut p = Playback {
            t_s: 0.0,
            playing: true,
            speed: 2.0,
            looping: true,
        };
        p.advance(f64::MAX, 4.0);
        assert!(p.t_s.is_finite());
        assert_eq!(p.t_s, 0.0);
        assert!(p.playing);

        let mut q = Playback {
            t_s: 0.0,
            playing: true,
            speed: 2.0,
            looping: false,
        };
        q.advance(f64::MAX, 4.0);
        assert_eq!(q.t_s, 4.0);
        assert!(!q.playing);
        assert_eq!(q.progress(4.0), 1.0);
    }
}
