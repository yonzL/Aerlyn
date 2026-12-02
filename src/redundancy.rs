//! 2.4.0 自适应冗余率：把 `NetReport.loss_ppm` 映射成每组的 RS 校验片数。
//!
//! 这是路线图 §8 里 A9 的后半句——「冗余率作为可协商参数由 `NetReport.loss_ppm`
//! 驱动」。码元仍然是 [`crate::fec::FecRs`]，本模块只决定**用几片冗余**：
//!
//! - 期望丢片 `E = G × loss_ppm / 10⁶`，再乘安全系数（默认 200%）向上取整；
//! - 夹在 `[min_parity, max_parity]`（默认 1…4，与 `flags` bit8–15 的取值域一致）；
//! - 再由**开销预算**封顶：`m / G ≤ overhead_ppm`，避免为了低概率丢包把带宽烧掉；
//! - 变更带滞回与保持窗口，避免 `loss_ppm` 抖动时每帧换冗余率。
//!
//! 判据是**恢复率 vs 冗余开销曲线**（`tests/redundancy_experiment.rs`），
//! 不是「看起来更聪明」。

use crate::video_datagram::{FecPolicy, MAX_RS_PARITY_PER_GROUP};

/// 自适应冗余策略；数值是可调起点，不是规范常量。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RedundancyPolicy {
    /// 每组最少校验片数（1 = 与 XOR 同等开销）。
    pub min_parity: u8,
    /// 每组最多校验片数（≤ 4，与 `flags` 高字节一致）。
    pub max_parity: u8,
    /// 安全系数百分比：`E × percent / 100` 再向上取整。
    pub safety_percent: u32,
    /// 冗余开销上限（百万分比）：`m / G` 不得超过它。
    pub overhead_ppm: u32,
    /// 丢包率变化小于它就不改冗余率。
    pub hysteresis_ppm: u32,
    /// 两次变更之间的最小间隔。
    pub hold_ms: u64,
}

impl Default for RedundancyPolicy {
    fn default() -> Self {
        Self {
            min_parity: 1,
            max_parity: 4,
            safety_percent: 200,
            overhead_ppm: 200_000,
            hysteresis_ppm: 2_000,
            hold_ms: 1_000,
        }
    }
}

impl RedundancyPolicy {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.min_parity == 0 || self.min_parity > self.max_parity {
            return Err("RedundancyPolicy.min_parity must be 1..=max_parity");
        }
        if self.max_parity > MAX_RS_PARITY_PER_GROUP {
            return Err("RedundancyPolicy.max_parity exceeds the flags parity-index range");
        }
        if self.overhead_ppm == 0 || self.overhead_ppm > 1_000_000 {
            return Err("RedundancyPolicy.overhead_ppm must be 1..=1_000_000");
        }
        Ok(())
    }
}

/// 给定丢包率与组大小，算出该用几片校验。
///
/// 纯函数：同样的输入永远给同样的输出，便于在实验里比较策略。
pub fn parity_for(policy: &RedundancyPolicy, loss_ppm: u32, group: u8) -> u8 {
    if group < 2 {
        return policy.min_parity;
    }
    let group = u32::from(group);
    // 期望丢片数 × 安全系数，向上取整。
    let expected = u64::from(group) * u64::from(loss_ppm) * u64::from(policy.safety_percent);
    let scaled = expected.div_ceil(100_000_000); // 10⁶ × 100
    let by_loss = scaled.clamp(u64::from(policy.min_parity), u64::from(policy.max_parity)) as u8;
    // 开销预算：m / G ≤ overhead_ppm / 10⁶ → m ≤ G × overhead_ppm / 10⁶。
    let by_budget = (u64::from(group) * u64::from(policy.overhead_ppm) / 1_000_000) as u8;
    by_loss
        .min(by_budget.max(policy.min_parity))
        .clamp(policy.min_parity, policy.max_parity)
}

/// 带滞回与保持窗口的冗余率控制器。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RedundancyController {
    policy: RedundancyPolicy,
    group: u8,
    parity: u8,
    loss_at_change: u32,
    last_change_ms: Option<u64>,
}

impl RedundancyController {
    /// 以 `loss_ppm` 作为初始观测值建立控制器。
    pub fn new(policy: RedundancyPolicy, group: u8, loss_ppm: u32) -> Result<Self, &'static str> {
        policy.validate()?;
        Ok(Self {
            parity: parity_for(&policy, loss_ppm, group),
            policy,
            group,
            loss_at_change: loss_ppm,
            last_change_ms: None,
        })
    }

    pub fn policy(&self) -> RedundancyPolicy {
        self.policy
    }

    pub fn group(&self) -> u8 {
        self.group
    }

    pub fn parity(&self) -> u8 {
        self.parity
    }

    /// 观察一次 `NetReport.loss_ppm`；需要变更且过了保持窗口时返回新的校验片数。
    pub fn observe(&mut self, loss_ppm: u32, now_ms: u64) -> Option<u8> {
        let target = parity_for(&self.policy, loss_ppm, self.group);
        if target == self.parity {
            return None;
        }
        // 滞回：变化不足一个带宽就不动。
        let delta = loss_ppm.abs_diff(self.loss_at_change);
        if delta <= self.policy.hysteresis_ppm {
            return None;
        }
        if let Some(last) = self.last_change_ms {
            if now_ms.saturating_sub(last) < self.policy.hold_ms {
                return None;
            }
        }
        self.parity = target;
        self.loss_at_change = loss_ppm;
        self.last_change_ms = Some(now_ms);
        Some(target)
    }

    /// 生成可直接交给 [`crate::video_datagram::fragment_video_fec_policy`] 的策略。
    pub fn fec_policy(&self, rs: bool, protect_tail: bool) -> FecPolicy {
        FecPolicy {
            group: self.group,
            parity: self.parity,
            rs,
            protect_tail,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parity_grows_with_loss_and_never_exceeds_the_cap() {
        let policy = RedundancyPolicy::default();
        let mut previous = 0;
        for loss in [0u32, 5_000, 10_000, 20_000, 50_000, 100_000, 200_000] {
            let parity = parity_for(&policy, loss, 32);
            assert!(
                parity >= previous,
                "loss={loss} 时冗余率回退了：{previous} → {parity}"
            );
            assert!(parity >= policy.min_parity && parity <= policy.max_parity);
            previous = parity;
        }
        assert_eq!(parity_for(&policy, 100_000, 32), policy.max_parity);
    }

    #[test]
    fn overhead_budget_caps_small_groups() {
        let policy = RedundancyPolicy {
            overhead_ppm: 100_000, // 10%
            ..RedundancyPolicy::default()
        };
        // G = 8 → 10% 只允许 0 片，钳到 min_parity。
        assert_eq!(parity_for(&policy, 500_000, 8), policy.min_parity);
        // G = 64 → 10% 允许 6 片，但 max_parity = 4。
        assert_eq!(parity_for(&policy, 500_000, 64), 4);
    }

    #[test]
    fn hysteresis_and_hold_keep_the_rate_stable() {
        let policy = RedundancyPolicy::default();
        let mut controller = RedundancyController::new(policy, 32, 0).unwrap();
        assert_eq!(controller.parity(), 1);
        // 0 → 2% 在滞回带内（2000 ppm）外？2% = 20 000 ppm > 2 000，应变更。
        assert_eq!(controller.observe(20_000, 0), Some(2));
        // 紧跟一次小抖动：保持窗口内不改。
        assert_eq!(controller.observe(1_000, 100), None);
        assert_eq!(controller.parity(), 2);
        // 保持窗口过后，丢包降到 0，回到 1 片。
        assert_eq!(controller.observe(0, 1_000), Some(1));
    }

    #[test]
    fn tiny_deltas_inside_the_hysteresis_band_are_ignored() {
        let policy = RedundancyPolicy {
            hysteresis_ppm: 30_000,
            ..RedundancyPolicy::default()
        };
        let mut controller = RedundancyController::new(policy, 32, 20_000).unwrap();
        let before = controller.parity();
        assert_eq!(controller.observe(40_000, 10_000), None);
        assert_eq!(controller.parity(), before);
    }

    #[test]
    fn invalid_policies_are_rejected() {
        assert!(RedundancyPolicy {
            min_parity: 0,
            ..RedundancyPolicy::default()
        }
        .validate()
        .is_err());
        assert!(RedundancyPolicy {
            max_parity: 5,
            ..RedundancyPolicy::default()
        }
        .validate()
        .is_err());
        assert!(RedundancyPolicy {
            overhead_ppm: 0,
            ..RedundancyPolicy::default()
        }
        .validate()
        .is_err());
    }

    #[test]
    fn controller_feeds_a_valid_fec_policy() {
        let mut controller =
            RedundancyController::new(RedundancyPolicy::default(), 16, 100_000).unwrap();
        controller.observe(100_000, 0);
        let policy = controller.fec_policy(true, true);
        policy.validate().unwrap();
        assert_eq!(policy.parity, controller.parity());
        assert!(policy.rs);
    }
}
