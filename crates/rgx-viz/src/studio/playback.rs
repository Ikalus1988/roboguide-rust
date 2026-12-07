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
    pub fn advance(&mut self, dt_s: f64, duration_s: f64) {
        let dur_ok = duration_s.partial_cmp(&0.0) == Some(std::cmp::Ordering::Greater);
        if !self.playing || !dur_ok || !dt_s.is_finite() || dt_s <= 0.0 {
            return;
        }
        self.t_s += dt_s * self.speed;
        if self.t_s > duration_s {
            if self.looping {
                self.t_s %= duration_s;
            } else {
                self.t_s = duration_s;
                self.playing = false;
            }
        }
    }

    /// 进度 0..1（时间轴滑块用）。
    pub fn progress(&self, duration_s: f64) -> f64 {
        if duration_s <= 0.0 {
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
}
