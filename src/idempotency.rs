//! 2.2.0 侧效幂等：同一 `op_id` 在窗口内只执行一次，重放返回首次结果。
//!
//! 适用范围：`FileMkdir` / `FileDelete` / `FileRename` / `SendCad` 的可选 `op_id`。
//!
//! 三种应答：
//!
//! - `Fresh`：首次见到，宿主执行后调 `complete` 登记结果；
//! - `Replay`：窗口内重放，直接回首次结果，**不重复执行**；
//! - `Pending`：首次执行还没登记结果就重放，宿主无法确定是否已生效 →
//!   回 `Error{36 OutcomeUnknown}`，让对端按「可能已生效」处理；
//! - `Full`：表满且没有过期条目可回收 → 回 `Error{5 Busy}`，拒绝执行，
//!   避免在不保证幂等的前提下执行侧效。
//!
//! 表有界：`capacity` 条 + `window_ms` 秒窗口，超出时只回收过期条目，
//! 不驱逐仍然活跃的记录（路线图 §12.3 的「无界增长」风险项）。

use std::collections::BTreeMap;

use crate::message::ControlMessage;

/// 默认 300 s（路线图 §6 的建议窗口）。
pub const DEFAULT_IDEMPOTENCY_WINDOW_MS: u64 = 300_000;
/// 默认 128 条（路线图 §6 的建议上限）。
pub const DEFAULT_IDEMPOTENCY_CAPACITY: usize = 128;

/// 受理结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Admit {
    /// 首次见到：执行后用 `complete` 登记结果。
    Fresh,
    /// 窗口内重放：回首次结果。
    Replay(ControlMessage),
    /// 首次执行未登记结果：回 `OutcomeUnknown`。
    Pending,
    /// 表满且无过期条目：回 `Busy`，不要执行。
    Full,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    at_ms: u64,
    result: Option<ControlMessage>,
}

/// 有界 `op_id` 结果表。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdempotencyTable {
    window_ms: u64,
    capacity: usize,
    entries: BTreeMap<u32, Entry>,
}

impl Default for IdempotencyTable {
    fn default() -> Self {
        Self::new(DEFAULT_IDEMPOTENCY_WINDOW_MS, DEFAULT_IDEMPOTENCY_CAPACITY)
    }
}

impl IdempotencyTable {
    pub fn new(window_ms: u64, capacity: usize) -> Self {
        Self {
            window_ms,
            capacity,
            entries: BTreeMap::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn window_ms(&self) -> u64 {
        self.window_ms
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// 受理一个带 `op_id` 的侧效请求。
    pub fn admit(&mut self, op_id: u32, now_ms: u64) -> Admit {
        self.purge_expired(now_ms);
        match self.entries.get(&op_id) {
            Some(entry) => match &entry.result {
                Some(reply) => Admit::Replay(reply.clone()),
                None => Admit::Pending,
            },
            None => {
                if self.entries.len() >= self.capacity {
                    return Admit::Full;
                }
                self.entries.insert(
                    op_id,
                    Entry {
                        at_ms: now_ms,
                        result: None,
                    },
                );
                Admit::Fresh
            }
        }
    }

    /// 登记首次结果；之后同 `op_id` 的重放都回这条。
    pub fn complete(&mut self, op_id: u32, now_ms: u64, reply: ControlMessage) {
        if self.entries.len() >= self.capacity && !self.entries.contains_key(&op_id) {
            self.purge_expired(now_ms);
        }
        self.entries.insert(
            op_id,
            Entry {
                at_ms: now_ms,
                result: Some(reply),
            },
        );
    }

    /// 过期条目回收：只删窗口外的，保留活跃记录。
    pub fn purge_expired(&mut self, now_ms: u64) {
        let window = self.window_ms;
        self.entries
            .retain(|_, entry| now_ms.saturating_sub(entry.at_ms) < window);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::OkReply;

    fn ok(req_id: u32) -> ControlMessage {
        ControlMessage::Ok(OkReply { req_id })
    }

    #[test]
    fn replay_returns_the_first_result_without_reexecuting() {
        let mut table = IdempotencyTable::default();
        assert_eq!(table.admit(9, 0), Admit::Fresh);
        table.complete(9, 0, ok(9));
        assert_eq!(table.admit(9, 10), Admit::Replay(ok(9)));
        assert_eq!(table.len(), 1);
    }

    #[test]
    fn pending_replay_is_reported_as_unknown() {
        let mut table = IdempotencyTable::default();
        assert_eq!(table.admit(1, 0), Admit::Fresh);
        assert_eq!(table.admit(1, 1), Admit::Pending);
    }

    #[test]
    fn entries_expire_after_the_window() {
        let mut table = IdempotencyTable::new(1_000, 8);
        table.admit(1, 0);
        table.complete(1, 0, ok(1));
        assert_eq!(table.admit(1, 999), Admit::Replay(ok(1)));
        assert_eq!(
            table.admit(1, 1_000),
            Admit::Fresh,
            "窗口外的同 op_id 可重新执行"
        );
    }

    #[test]
    fn full_table_refuses_new_keys_instead_of_evicting() {
        let mut table = IdempotencyTable::new(1_000, 1);
        assert_eq!(table.admit(1, 0), Admit::Fresh);
        table.complete(1, 0, ok(1));
        assert_eq!(table.admit(2, 10), Admit::Full);
        // 活跃记录仍在，且仍能命中重放。
        assert_eq!(table.admit(1, 10), Admit::Replay(ok(1)));
        // 过期后可以接纳新 key。
        assert_eq!(table.admit(2, 2_000), Admit::Fresh);
    }
}
