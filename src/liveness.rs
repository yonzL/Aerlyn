//! 2.5.0 活性检测：Ping/Pong nonce 回显、连续未应答判定与入站限流。
//!
//! 半开连接（对端消失但 socket 未报错）只能靠主动探活发现：每次 `Ping` 带一个
//! 单调 `nonce`，`Pong` 必须原样回显；连续 `max_missed` 次未回显即判定失活。
//! 入站 `Ping` 本身也要限速，超限用 `Bye{8}` 结束而不是继续被喂。

use std::collections::{BTreeMap, VecDeque};

/// 默认探活窗口：超过它未收到 `Pong` 就认为该次探测丢失。
pub const DEFAULT_LIVENESS_WINDOW_MS: u64 = 15_000;
/// 默认连续未应答上限。
pub const DEFAULT_MAX_MISSED: u32 = 3;
/// 入站 `Ping` 的默认速率上限（每秒）。
pub const DEFAULT_MAX_INBOUND_PINGS_PER_SEC: u32 = 20;

/// 一次探测。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Probe {
    pub seq: u32,
    pub nonce: u64,
    pub sent_ms: u64,
}

/// 活性检测器：宿主每发一次 `Ping` 调 `on_ping_sent`，收到 `Pong` 调 `on_pong`。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LivenessMonitor {
    window_ms: u64,
    max_missed: u32,
    outstanding: BTreeMap<u32, Probe>,
    missed: u32,
    last_pong_ms: Option<u64>,
}

impl Default for LivenessMonitor {
    fn default() -> Self {
        Self::new(DEFAULT_LIVENESS_WINDOW_MS, DEFAULT_MAX_MISSED)
    }
}

impl LivenessMonitor {
    pub fn new(window_ms: u64, max_missed: u32) -> Self {
        Self {
            window_ms,
            max_missed: max_missed.max(1),
            outstanding: BTreeMap::new(),
            missed: 0,
            last_pong_ms: None,
        }
    }

    pub fn window_ms(&self) -> u64 {
        self.window_ms
    }

    pub fn max_missed(&self) -> u32 {
        self.max_missed
    }

    /// 连续未应答次数。
    pub fn missed(&self) -> u32 {
        self.missed
    }

    pub fn outstanding(&self) -> usize {
        self.outstanding.len()
    }

    pub fn last_pong_ms(&self) -> Option<u64> {
        self.last_pong_ms
    }

    /// 记录一次已发出的探测。
    pub fn on_ping_sent(&mut self, seq: u32, nonce: u64, now_ms: u64) {
        self.outstanding.insert(
            seq,
            Probe {
                seq,
                nonce,
                sent_ms: now_ms,
            },
        );
        // 只保留最近 64 条待应答，避免对端不回应时无界增长。
        while self.outstanding.len() > 64 {
            if let Some(oldest) = self.outstanding.keys().next().copied() {
                self.outstanding.remove(&oldest);
            } else {
                break;
            }
        }
    }

    /// 处理一条 `Pong`：`nonce` 必须与该 `seq` 的探测一致。
    ///
    /// 返回 `true` 表示这是一次有效回显（已计入活跃），`false` 表示 nonce 不符。
    pub fn on_pong(&mut self, seq: u32, nonce: u64, now_ms: u64) -> bool {
        match self.outstanding.remove(&seq) {
            Some(probe) if probe.nonce == nonce => {
                self.missed = 0;
                self.last_pong_ms = Some(now_ms);
                true
            }
            Some(probe) => {
                // nonce 不符：把探测放回去，按未应答处理。
                self.outstanding.insert(seq, probe);
                false
            }
            None => false,
        }
    }

    /// 结算超时探测：超过窗口仍未回显的记为丢失。
    pub fn poll(&mut self, now_ms: u64) {
        let window = self.window_ms;
        let expired: Vec<u32> = self
            .outstanding
            .iter()
            .filter(|(_, probe)| now_ms.saturating_sub(probe.sent_ms) >= window)
            .map(|(seq, _)| *seq)
            .collect();
        for seq in expired {
            self.outstanding.remove(&seq);
            self.missed = self.missed.saturating_add(1);
        }
    }

    /// 是否已判定失活（连续未应答达到上限）。
    pub fn is_dead(&mut self, now_ms: u64) -> bool {
        self.poll(now_ms);
        self.missed >= self.max_missed
    }
}

/// 入站 `Ping` 的滑动窗口限流。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InboundPingLimiter {
    max_per_sec: u32,
    window: VecDeque<u64>,
}

impl Default for InboundPingLimiter {
    fn default() -> Self {
        Self::new(DEFAULT_MAX_INBOUND_PINGS_PER_SEC)
    }
}

impl InboundPingLimiter {
    pub fn new(max_per_sec: u32) -> Self {
        Self {
            max_per_sec: max_per_sec.max(1),
            window: VecDeque::new(),
        }
    }

    pub fn max_per_sec(&self) -> u32 {
        self.max_per_sec
    }

    /// 记一次入站 `Ping`；超过速率上限返回 `true`（调用方应回 `Bye{8}`）。
    pub fn observe(&mut self, now_ms: u64) -> bool {
        while let Some(oldest) = self.window.front() {
            if now_ms.saturating_sub(*oldest) >= 1_000 {
                self.window.pop_front();
            } else {
                break;
            }
        }
        self.window.push_back(now_ms);
        self.window.len() as u32 > self.max_per_sec
    }

    pub fn len(&self) -> usize {
        self.window.len()
    }

    pub fn is_empty(&self) -> bool {
        self.window.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pong_must_echo_the_nonce() {
        let mut monitor = LivenessMonitor::default();
        monitor.on_ping_sent(1, 0xAA, 0);
        assert!(!monitor.on_pong(1, 0xBB, 10), "nonce 不符不算回显");
        assert_eq!(monitor.outstanding(), 1);
        assert!(monitor.on_pong(1, 0xAA, 20));
        assert_eq!(monitor.outstanding(), 0);
        assert_eq!(monitor.missed(), 0);
        assert_eq!(monitor.last_pong_ms(), Some(20));
    }

    #[test]
    fn half_open_connection_is_detected_within_the_window() {
        let mut monitor = LivenessMonitor::new(1_000, 3);
        for (seq, nonce) in [(1u32, 1u64), (2, 2), (3, 3)] {
            monitor.on_ping_sent(seq, nonce, 0);
        }
        assert!(!monitor.is_dead(999));
        assert!(monitor.is_dead(1_000), "三次探测在窗口内全部未回显即失活");
        assert_eq!(monitor.missed(), 3);
    }

    #[test]
    fn a_late_pong_resets_the_counter() {
        let mut monitor = LivenessMonitor::new(1_000, 2);
        monitor.on_ping_sent(1, 1, 0);
        monitor.on_ping_sent(2, 2, 0);
        assert!(monitor.is_dead(1_000));
        // 失活判定后的迟到回显不再计数，但仍能重置。
        monitor.on_ping_sent(3, 3, 1_000);
        assert!(monitor.on_pong(3, 3, 1_100));
        assert_eq!(monitor.missed(), 0);
        assert!(!monitor.is_dead(1_200));
    }

    #[test]
    fn outstanding_probes_are_bounded() {
        let mut monitor = LivenessMonitor::new(60_000, 3);
        for seq in 0..200 {
            monitor.on_ping_sent(seq, u64::from(seq), 0);
        }
        assert!(monitor.outstanding() <= 64);
    }

    #[test]
    fn inbound_ping_rate_is_limited_per_second() {
        let mut limiter = InboundPingLimiter::new(2);
        assert!(!limiter.observe(0));
        assert!(!limiter.observe(10));
        assert!(limiter.observe(20), "同一秒第三个 Ping 超限");
        // 窗口滑动到只剩最近一秒的计数后重新允许。
        assert!(!limiter.observe(1_100));
    }
}
