//! 2.3.0 内容自适应控制器（engine 层纯算法）。
//!
//! 与 `NetReport` 驱动的路径**严格分工**：
//!
//! - 网络路径看丢包/RTT/队列时延，先说话；
//! - 内容路径看编码器输出的字节、QP 与帧率，只在网络稳定时微调目标；
//! - 仲裁顺序恒为「先网络后内容」（[`arbitrate`]），两条路径不得互相覆盖。
//!
//! 控制器不改线格式：结果通过 `VideoAdjusted{reason: CONTENT}` 下发。

use crate::message::AdjustReason;

/// 内容路径的观测样本；单位与 `HostStats` 对齐（字节、QP、fps）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContentSample {
    /// 本帧编码后的字节数。
    pub encoded_bytes: u64,
    /// 编码器本次的 QP（0–63）。
    pub qp: u8,
    /// 当前帧率。
    pub fps: u16,
    /// 当前目标码率。
    pub target_kbps: u32,
    pub now_ms: u64,
}

/// 控制器输出的目标变更。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContentAdvice {
    pub target_kbps: u32,
    pub reason: AdjustReason,
}

/// 控制参数；缺省值是可调的起点，不是规范常量。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContentPolicy {
    pub floor_kbps: u32,
    pub ceil_kbps: u32,
    /// QP 高于它说明画面质量不够，应该加码率。
    pub qp_high: u8,
    /// QP 低于它说明码率有富余，可以降下来。
    pub qp_low: u8,
    /// 单次调整的最小比例（百分比）。
    pub step_percent: u32,
    /// 两次调整之间的最小间隔。
    pub hold_ms: u64,
}

impl Default for ContentPolicy {
    fn default() -> Self {
        Self {
            floor_kbps: 200,
            ceil_kbps: 20_000,
            qp_high: 34,
            qp_low: 22,
            step_percent: 10,
            hold_ms: 500,
        }
    }
}

/// 内容自适应控制器。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentController {
    policy: ContentPolicy,
    target_kbps: u32,
    last_change_ms: Option<u64>,
}

impl ContentController {
    pub fn new(policy: ContentPolicy, initial_kbps: u32) -> Self {
        Self {
            policy,
            target_kbps: initial_kbps.clamp(policy.floor_kbps, policy.ceil_kbps),
            last_change_ms: None,
        }
    }

    pub fn target_kbps(&self) -> u32 {
        self.target_kbps
    }

    pub fn policy(&self) -> ContentPolicy {
        self.policy
    }

    /// 观察一帧的编码结果；只有需要改变且过了保持窗口时才返回建议。
    pub fn observe(&mut self, sample: ContentSample) -> Option<ContentAdvice> {
        let step =
            (u64::from(self.target_kbps) * u64::from(self.policy.step_percent) / 100).max(1) as u32;
        let direction = if sample.qp > self.policy.qp_high {
            // 质量不够：加码率（受 ceil 限制）。
            1
        } else if sample.qp < self.policy.qp_low {
            // 质量有富余：降码率（受 floor 限制）。
            -1
        } else {
            0
        };
        let _ = sample.fps;
        if direction == 0 {
            return None;
        }
        if let Some(last) = self.last_change_ms {
            if sample.now_ms.saturating_sub(last) < self.policy.hold_ms {
                return None;
            }
        }
        let next = if direction > 0 {
            self.target_kbps.saturating_add(step)
        } else {
            self.target_kbps.saturating_sub(step)
        }
        .clamp(self.policy.floor_kbps, self.policy.ceil_kbps);
        if next == self.target_kbps {
            return None;
        }
        self.target_kbps = next;
        self.last_change_ms = Some(sample.now_ms);
        Some(ContentAdvice {
            target_kbps: next,
            reason: AdjustReason::Content,
        })
    }
}

/// 仲裁：网络路径优先，内容路径只在网络没有建议时生效。
pub fn arbitrate(
    network: Option<ContentAdvice>,
    content: Option<ContentAdvice>,
) -> Option<ContentAdvice> {
    network.or(content)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(qp: u8, now_ms: u64) -> ContentSample {
        ContentSample {
            encoded_bytes: 40_000,
            qp,
            fps: 60,
            target_kbps: 4_000,
            now_ms,
        }
    }

    #[test]
    fn high_qp_raises_the_target_and_low_qp_lowers_it() {
        let mut controller = ContentController::new(ContentPolicy::default(), 4_000);
        let advice = controller.observe(sample(50, 0)).unwrap();
        assert_eq!(advice.reason, AdjustReason::Content);
        assert_eq!(advice.target_kbps, 4_400);
        let advice = controller.observe(sample(10, 600)).unwrap();
        assert!(advice.target_kbps < 4_400);
    }

    #[test]
    fn qp_in_band_holds_the_target() {
        let mut controller = ContentController::new(ContentPolicy::default(), 4_000);
        assert_eq!(controller.observe(sample(28, 0)), None);
        assert_eq!(controller.target_kbps(), 4_000);
    }

    #[test]
    fn changes_are_rate_limited_by_the_hold_window() {
        let mut controller = ContentController::new(ContentPolicy::default(), 4_000);
        assert!(controller.observe(sample(50, 0)).is_some());
        assert_eq!(controller.observe(sample(50, 100)), None);
        assert!(controller.observe(sample(50, 500)).is_some());
    }

    #[test]
    fn target_stays_inside_the_floor_and_ceiling() {
        let policy = ContentPolicy {
            floor_kbps: 1_000,
            ceil_kbps: 4_300,
            ..ContentPolicy::default()
        };
        let mut controller = ContentController::new(policy, 4_300);
        assert_eq!(controller.observe(sample(50, 0)), None, "已在上限");
        let advice = controller.observe(sample(10, 1_000)).unwrap();
        assert!(advice.target_kbps >= 1_000);
    }

    #[test]
    fn network_advice_wins_over_content_advice() {
        let network = ContentAdvice {
            target_kbps: 1_200,
            reason: AdjustReason::Congestion,
        };
        let content = ContentAdvice {
            target_kbps: 5_000,
            reason: AdjustReason::Content,
        };
        assert_eq!(arbitrate(Some(network), Some(content)), Some(network));
        assert_eq!(arbitrate(None, Some(content)), Some(content));
        assert_eq!(arbitrate(None, None), None);
    }
}
