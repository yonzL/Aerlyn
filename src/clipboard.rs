//! 2.2.0 剪贴板会话预算：聚合上限按**未完成条目**累计，而不是单条消息。
//!
//! §9.3 的单条上限是 16 MiB、会话聚合是 64 MiB。聚合值必须跨 `ClipOffer`
//! 累计：四个 16 MiB 条目同时未完成就已经用满预算，第五条必须拒绝（`70`），
//! 而不是等它自己的大小超限才拒绝。

use std::collections::BTreeMap;

use crate::error::{ErrorCode, ErrorInfo};

/// 会话聚合预算：64 MiB（`MAX_CLIP_TOTAL_BYTES`）。
pub const CLIP_SESSION_BUDGET: u64 = 64 << 20;
/// 同时未完成的剪贴板条目上限，避免预算表无界增长。
pub const MAX_CLIP_IN_FLIGHT: usize = 32;

/// 会话级剪贴板预算。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipBudget {
    limit: u64,
    in_flight: BTreeMap<u32, u64>,
}

impl Default for ClipBudget {
    fn default() -> Self {
        Self::new(CLIP_SESSION_BUDGET)
    }
}

fn too_large() -> ErrorInfo {
    ErrorInfo::new(ErrorCode::ClipboardTooLarge)
}

impl ClipBudget {
    pub fn new(limit: u64) -> Self {
        Self {
            limit,
            in_flight: BTreeMap::new(),
        }
    }

    pub fn limit(&self) -> u64 {
        self.limit
    }

    pub fn used(&self) -> u64 {
        self.in_flight.values().copied().sum()
    }

    pub fn len(&self) -> usize {
        self.in_flight.len()
    }

    pub fn is_empty(&self) -> bool {
        self.in_flight.is_empty()
    }

    /// 登记一个未完成条目；超预算或表满返回 `Error{70 ClipboardTooLarge}`。
    ///
    /// 同 `seq` 重复登记按替换处理（幂等重发不重复计费）。
    pub fn open(&mut self, seq: u32, bytes: u64) -> Result<(), ErrorInfo> {
        if !self.in_flight.contains_key(&seq) && self.in_flight.len() >= MAX_CLIP_IN_FLIGHT {
            return Err(too_large());
        }
        let replaced = self.in_flight.get(&seq).copied().unwrap_or(0);
        let total = self.used() - replaced + bytes;
        if total > self.limit {
            return Err(too_large());
        }
        self.in_flight.insert(seq, bytes);
        Ok(())
    }

    /// 条目完成或取消后释放预算。
    pub fn close(&mut self, seq: u32) {
        self.in_flight.remove(&seq);
    }

    /// 宿主的**超时/放弃**清理：释放所有比 `seq` 更旧的未完成条目。
    ///
    /// 这不是「新 `seq` 到来就释放旧条目」——评审 12 指出旧注释与 §9.3 相反。
    /// 新 `ClipOffer` 并不释放旧传输（旧传输可能仍在途），只有 `ClipDone`、
    /// 本方法（宿主超时）或会话结束才能释放。会话状态机不调用它。
    pub fn close_before(&mut self, seq: u32) {
        self.in_flight.retain(|existing, _| *existing >= seq);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn four_sixteen_mib_items_fill_the_budget() {
        let mut budget = ClipBudget::default();
        for seq in 0..4 {
            assert_eq!(budget.open(seq, 16 << 20), Ok(()));
        }
        assert_eq!(budget.used(), CLIP_SESSION_BUDGET);
        let err = budget.open(4, 1).unwrap_err();
        assert_eq!(err.code, ErrorCode::ClipboardTooLarge.code());
        // 释放一条后又能放进去。
        budget.close(0);
        assert_eq!(budget.open(4, 16 << 20), Ok(()));
    }

    #[test]
    fn reopening_the_same_seq_is_idempotent() {
        let mut budget = ClipBudget::default();
        budget.open(7, 1 << 20).unwrap();
        budget.open(7, 1 << 20).unwrap();
        assert_eq!(budget.used(), 1 << 20);
        assert_eq!(budget.len(), 1);
    }

    #[test]
    fn table_is_bounded() {
        let mut budget = ClipBudget::new(u64::MAX);
        for seq in 0..MAX_CLIP_IN_FLIGHT as u32 {
            budget.open(seq, 1).unwrap();
        }
        assert_eq!(
            budget.open(999, 1).unwrap_err().code,
            ErrorCode::ClipboardTooLarge.code()
        );
    }

    #[test]
    fn host_timeout_cleanup_releases_older_entries() {
        let mut budget = ClipBudget::default();
        budget.open(1, 10).unwrap();
        budget.close_before(2);
        assert!(budget.is_empty(), "宿主超时清理时会释放更旧条目");
        budget.open(2, 20).unwrap();
        budget.close_before(2);
        assert_eq!(budget.used(), 20, "新条目本身保留");
    }
}
