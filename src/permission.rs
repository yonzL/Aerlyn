//! 2.1.0 会话权限：角色、权限集、审计、执行点复核与限流身份。
//!
//! 协议层只定义**判定**与**审计**：谁在什么 revision 下被允许做什么。
//! 真正执行（拒绝消息、丢弃输入、终止任务）在宿主，但宿主必须调用这里的判定，
//! 不允许只看 UI 按钮状态。
//!
//! 三条不变量：
//!
//! 1. 权限变更带单调 `revision`，只接受严格更大的 revision；
//! 2. 已入队的侧效动作在下发前按当前 revision **重新判定**，过期回 `Error{3}`；
//! 3. 限流冷却只能由时间解除，新的失败请求不得延长冷却。

use std::collections::BTreeMap;
use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

use crate::error::{ErrorCode, ErrorInfo};

/// `PermissionSet` 的位定义。位号是 wire 契约，只增不复用。
/// 权限位定义（与 `data::cursor_semantic` 同风格：常量放在子模块里）。
pub mod bits {
    /// 注入键鼠/触摸/文本。
    pub const INPUT: u16 = 1 << 0;
    /// 读取对端剪贴板。
    pub const CLIPBOARD_READ: u16 = 1 << 1;
    /// 写入对端剪贴板。
    pub const CLIPBOARD_WRITE: u16 = 1 << 2;
    /// 读文件（`FileGet` / `FileList`）。
    pub const FILE_READ: u16 = 1 << 3;
    /// 写文件（`FileOffer` / `FileMkdir` / `FileDelete` / `FileRename`）。
    pub const FILE_WRITE: u16 = 1 << 4;
    /// 打开音频流。
    pub const AUDIO: u16 = 1 << 5;

    /// 全部六项。
    pub const ALL: u16 = INPUT | CLIPBOARD_READ | CLIPBOARD_WRITE | FILE_READ | FILE_WRITE | AUDIO;
}

/// 权限位集合。线上是 `u16`；未知位必须保留，不得因为出现新位而拒绝会话。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PermissionSet(u16);

impl PermissionSet {
    pub const NONE: Self = Self(0);
    pub const ALL: Self = Self(bits::ALL);

    pub const fn from_bits(bits: u16) -> Self {
        Self(bits)
    }

    pub const fn bits(self) -> u16 {
        self.0
    }

    pub const fn contains(self, bit: u16) -> bool {
        self.0 & bit == bit
    }

    pub const fn with(self, bit: u16) -> Self {
        Self(self.0 | bit)
    }

    pub const fn without(self, bit: u16) -> Self {
        Self(self.0 & !bit)
    }

    /// 本端已知位之外的位（用于「未知位原样保留」的校验与观测）。
    pub const fn unknown_bits(self) -> u16 {
        self.0 & !bits::ALL
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
}

/// 会话角色。`Owner` 唯一，`Controller` 可控制，`Viewer` 只看。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum SessionRole {
    Owner,
    Controller,
    Viewer,
}

/// `SessionRole` 的线上值；只增不改。
pub mod session_role {
    pub const OWNER: u8 = 0;
    pub const CONTROLLER: u8 = 1;
    pub const VIEWER: u8 = 2;
}

impl SessionRole {
    pub const fn id(self) -> u8 {
        match self {
            Self::Owner => session_role::OWNER,
            Self::Controller => session_role::CONTROLLER,
            Self::Viewer => session_role::VIEWER,
        }
    }

    pub fn from_id(id: u8) -> Option<Self> {
        match id {
            session_role::OWNER => Some(Self::Owner),
            session_role::CONTROLLER => Some(Self::Controller),
            session_role::VIEWER => Some(Self::Viewer),
            _ => None,
        }
    }

    /// 角色默认权限：Viewer 没有输入、剪贴板写与文件写（路线图 §5）。
    pub const fn default_permissions(self) -> PermissionSet {
        match self {
            Self::Owner | Self::Controller => PermissionSet::ALL,
            Self::Viewer => {
                PermissionSet::from_bits(bits::CLIPBOARD_READ | bits::FILE_READ | bits::AUDIO)
            }
        }
    }

    pub const fn can_control(self) -> bool {
        matches!(self, Self::Owner | Self::Controller)
    }
}

/// 权限状态的变更被拒绝的原因。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermissionError {
    /// 未知角色 id。
    UnknownRole(u8),
    /// revision 不严格递增。
    StaleRevision { current: u64, incoming: u64 },
    /// `before` 与本端当前集合不一致（对端与本地视图已漂移）。
    Drift {
        expected: PermissionSet,
        got: PermissionSet,
    },
}

impl std::fmt::Display for PermissionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for PermissionError {}

/// Host 权威的权限视图。客户端只在收到快照后才允许注入。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PermissionState {
    role: SessionRole,
    set: PermissionSet,
    revision: u64,
    actor: u64,
    snapshot_seen: bool,
}

impl PermissionState {
    /// 本端作为 host 的初始视图：Owner + 全量，`revision = 1`。
    pub fn owner() -> Self {
        Self {
            role: SessionRole::Owner,
            set: SessionRole::Owner.default_permissions(),
            revision: 1,
            actor: 0,
            snapshot_seen: true,
        }
    }

    /// 本端作为 client 的初始视图：权限未知，`snapshot_seen = false`，
    /// 因此在收到 `PermissionChanged` 之前不允许注入输入。
    pub fn unknown() -> Self {
        Self {
            role: SessionRole::Viewer,
            set: PermissionSet::NONE,
            revision: 0,
            actor: 0,
            snapshot_seen: false,
        }
    }

    pub fn role(&self) -> SessionRole {
        self.role
    }

    pub fn set(&self) -> PermissionSet {
        self.set
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn actor(&self) -> u64 {
        self.actor
    }

    pub fn snapshot_seen(&self) -> bool {
        self.snapshot_seen
    }

    pub fn allows(&self, bit: u16) -> bool {
        self.snapshot_seen && self.set.contains(bit)
    }

    /// 应用一条 `PermissionChanged`；只接受严格更大的 revision。
    ///
    /// `before` 必须等于本端当前集合：不相等说明两端视图已经漂移，此时应用新值
    /// 会掩盖丢包而不是修好它，因此拒绝并让调用方重新索取快照。
    pub fn apply(
        &mut self,
        revision: u64,
        actor: u64,
        role: u8,
        before: u16,
        after: u16,
    ) -> Result<(), PermissionError> {
        let role = SessionRole::from_id(role).ok_or(PermissionError::UnknownRole(role))?;
        // 快照未到时允许「同一 revision」重发：恢复场景下主机只会重发它当前的
        // revision，要求严格递增会让快照永远装不上（评审 4 的路径 A）。
        let stale = if self.snapshot_seen {
            revision <= self.revision
        } else {
            revision < self.revision
        };
        if stale {
            return Err(PermissionError::StaleRevision {
                current: self.revision,
                incoming: revision,
            });
        }
        let before = PermissionSet::from_bits(before);
        if self.snapshot_seen && before != self.set {
            return Err(PermissionError::Drift {
                expected: self.set,
                got: before,
            });
        }
        self.role = role;
        self.set = PermissionSet::from_bits(after);
        self.revision = revision;
        self.actor = actor;
        self.snapshot_seen = true;
        Ok(())
    }

    /// 恢复会话后，宿主必须重发权限快照；重发前的状态复位为「未知」。
    ///
    /// 只清 `snapshot_seen`、保留 `revision`：这样 `resume_snapshot_ok` 的
    /// 「不旧于本地」仍然有牙，同 revision 的快照也能装上。
    pub fn reset_for_resume(&mut self) {
        self.snapshot_seen = false;
    }

    /// 新会话开始（恢复失败回退完整握手、或宿主重连）：全部复位。
    ///
    /// 新会话的 revision 从 1 重新开始，本地若停在上一会话的更大值，会把所有合法
    /// 快照判成 stale 并永久锁死注入且不报错（评审 B2）。
    pub fn reset_for_new_session(&mut self) {
        *self = Self::unknown();
    }

    /// 恢复时对端带来的权限 revision 是否可信：必须是主机当前（或更新）的 revision。
    ///
    /// 这里**不**要求本地已持有快照：恢复刚刚开始时本地已复位为「快照未知」，
    /// 用 `snapshot_seen` 当判据会导致恢复永远失败。
    pub fn resume_snapshot_ok(&self, permission_revision: u64) -> bool {
        permission_revision != 0 && permission_revision >= self.revision
    }
}

/// 权限与控制在 session 内的审计事件；上限 `MAX_AUDIT_EVENTS`，超出丢最旧。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuditEvent {
    PermissionChanged {
        revision: u64,
        actor: u64,
        role: SessionRole,
        before: PermissionSet,
        after: PermissionSet,
    },
    ControlOwnerChanged {
        from: Option<u64>,
        to: u64,
    },
    Denied {
        message: String,
        permission: u16,
        revision: u64,
    },
}

pub const MAX_AUDIT_EVENTS: usize = 64;

/// 有界审计日志：控制权转移与权限变更都必须留痕。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AuditLog {
    events: VecDeque<AuditEvent>,
}

impl AuditLog {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, event: AuditEvent) {
        if self.events.len() == MAX_AUDIT_EVENTS {
            self.events.pop_front();
        }
        self.events.push_back(event);
    }

    pub fn len(&self) -> usize {
        self.events.len()
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &AuditEvent> {
        self.events.iter()
    }

    pub fn take(&mut self) -> Vec<AuditEvent> {
        self.events.drain(..).collect()
    }
}

/// 已入队但尚未执行的侧效动作。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingAction {
    /// `FileMkdir`/`FileDelete`/`FileRename`/`SendCad` 的幂等键（2.2 起可选）。
    pub op_id: Option<u32>,
    /// 执行该动作需要的权限位。
    pub permission: u16,
    /// 入队时的权限 revision。
    pub queued_revision: u64,
    pub label: String,
}

/// 复核后被拒绝的动作：宿主必须回 `Error{code = 3}`，不得静默丢弃。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RejectedAction {
    pub action: PendingAction,
    pub info: ErrorInfo,
}

/// 侧效动作队列：执行前按当前 revision 复核（路线图 §5 的「执行点复核」）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionQueue {
    capacity: usize,
    items: VecDeque<PendingAction>,
}

impl ActionQueue {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity,
            items: VecDeque::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// 入队；满时返回被拒绝的动作，由宿主回 `Error{5 Busy}`。
    pub fn enqueue(&mut self, action: PendingAction) -> Result<(), PendingAction> {
        if self.items.len() >= self.capacity {
            return Err(action);
        }
        self.items.push_back(action);
        Ok(())
    }

    /// 按当前权限重新判定：允许的留下，过期的挪进返回值（附 `Error{3}` 载荷）。
    pub fn reauthorize(&mut self, state: &PermissionState) -> Vec<RejectedAction> {
        let mut kept = VecDeque::with_capacity(self.items.len());
        let mut rejected = Vec::new();
        for action in self.items.drain(..) {
            if state.allows(action.permission) {
                kept.push_back(action);
            } else {
                rejected.push(RejectedAction {
                    info: denied_info(),
                    action,
                });
            }
        }
        self.items = kept;
        rejected
    }

    pub fn drain(&mut self) -> Vec<PendingAction> {
        self.items.drain(..).collect()
    }
}

/// 会话内 `Unauthorized` 的标准载荷：`NeedsUser`，不需要补能力位，不设重试间隔。
pub fn denied_info() -> ErrorInfo {
    ErrorInfo::new(ErrorCode::Unauthorized)
}

/// 限流策略。默认值只作为缺省，宿主可按产品配置覆盖。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RateLimitPolicy {
    /// 连续失败达到该次数进入冷却。
    pub max_failures: u32,
    /// 冷却时长；期间不做认证尝试。
    pub cooldown_ms: u64,
    /// 表容量上限：满时拒绝新 key，而不是驱逐活跃记录。
    pub capacity: usize,
}

impl Default for RateLimitPolicy {
    fn default() -> Self {
        Self {
            max_failures: 5,
            cooldown_ms: 30_000,
            capacity: 256,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Attempt {
    failures: u32,
    blocked_until_ms: u64,
}

/// 按「凭证/来源」计数的认证限流表。
///
/// 冷却只能由时间解除：冷却期内新的失败请求返回同一个 `retry_after_ms`，
/// 不延长 `blocked_until_ms`（路线图 §5 的「冷却不得由新的失败请求延长」）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RateLimiter {
    policy: RateLimitPolicy,
    attempts: BTreeMap<String, Attempt>,
}

impl Default for RateLimiter {
    fn default() -> Self {
        Self::new(RateLimitPolicy::default())
    }
}

impl RateLimiter {
    pub fn new(policy: RateLimitPolicy) -> Self {
        Self {
            policy,
            attempts: BTreeMap::new(),
        }
    }

    pub fn policy(&self) -> RateLimitPolicy {
        self.policy
    }

    pub fn len(&self) -> usize {
        self.attempts.len()
    }

    pub fn is_empty(&self) -> bool {
        self.attempts.is_empty()
    }

    /// 尝试前检查：冷却中返回 `TooManyAttempts`（带剩余 `retry_after_ms`）；
    /// 表满且 key 未知时同样拒绝，避免无限增长。
    pub fn check(&mut self, key: &str, now_ms: u64) -> Result<(), ErrorInfo> {
        self.purge_expired(now_ms);
        match self.attempts.get(key) {
            Some(attempt) if attempt.blocked_until_ms > now_ms => {
                Err(too_many_attempts(attempt.blocked_until_ms - now_ms))
            }
            Some(_) => Ok(()),
            None if self.attempts.len() >= self.policy.capacity => {
                Err(too_many_attempts(self.policy.cooldown_ms))
            }
            None => Ok(()),
        }
    }

    /// 记录一次失败。达到阈值即进入冷却；冷却期内调用不会延长冷却。
    /// 冷却结束后重新从零计数，否则一次失败就会再次封停。
    pub fn record_failure(&mut self, key: &str, now_ms: u64) -> Result<(), ErrorInfo> {
        if let Some(attempt) = self.attempts.get(key) {
            if attempt.blocked_until_ms > now_ms {
                // 冷却期内：原样返回剩余时间，不延长。
                return Err(too_many_attempts(attempt.blocked_until_ms - now_ms));
            }
        }
        if !self.attempts.contains_key(key) && self.attempts.len() >= self.policy.capacity {
            return Err(too_many_attempts(self.policy.cooldown_ms));
        }
        let cooldown_ms = self.policy.cooldown_ms;
        let max_failures = self.policy.max_failures;
        let entry = self.attempts.entry(key.to_owned()).or_insert(Attempt {
            failures: 0,
            blocked_until_ms: 0,
        });
        if entry.blocked_until_ms != 0 {
            // 冷却已过期（上方已排除仍在冷却的情形）：计数归零后重新计。
            entry.blocked_until_ms = 0;
            entry.failures = 0;
        }
        entry.failures += 1;
        if entry.failures >= max_failures {
            entry.blocked_until_ms = now_ms.saturating_add(cooldown_ms);
            return Err(too_many_attempts(cooldown_ms));
        }
        Ok(())
    }

    /// 成功即清零该 key 的失败计数与冷却。
    pub fn record_success(&mut self, key: &str) {
        self.attempts.remove(key);
    }

    /// 清掉冷却已过期且没有失败计数意义的条目。
    pub fn purge_expired(&mut self, now_ms: u64) {
        for attempt in self.attempts.values_mut() {
            if attempt.blocked_until_ms != 0 && attempt.blocked_until_ms <= now_ms {
                attempt.blocked_until_ms = 0;
                attempt.failures = 0;
            }
        }
        self.attempts.retain(|_, attempt| attempt.failures > 0);
    }
}

fn too_many_attempts(retry_after_ms: u64) -> ErrorInfo {
    let clamped = retry_after_ms.min(u64::from(u32::MAX)) as u32;
    ErrorInfo::with_retry_after(ErrorCode::TooManyAttempts, clamped)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn role_defaults_follow_the_roadmap() {
        assert_eq!(SessionRole::Owner.default_permissions(), PermissionSet::ALL);
        assert_eq!(
            SessionRole::Controller.default_permissions(),
            PermissionSet::ALL
        );
        let viewer = SessionRole::Viewer.default_permissions();
        assert!(!viewer.contains(bits::INPUT));
        assert!(!viewer.contains(bits::CLIPBOARD_WRITE));
        assert!(!viewer.contains(bits::FILE_WRITE));
        assert!(viewer.contains(bits::FILE_READ));
        assert!(!SessionRole::Viewer.can_control());
        assert_eq!(SessionRole::from_id(9), None);
    }

    #[test]
    fn unknown_bits_survive_and_are_reported() {
        let set = PermissionSet::from_bits(bits::INPUT | (1 << 12));
        assert!(set.contains(bits::INPUT));
        assert_eq!(set.unknown_bits(), 1 << 12);
        assert_eq!(PermissionSet::from_bits(set.bits()).bits(), set.bits());
    }

    #[test]
    fn permission_change_requires_a_strictly_newer_revision() {
        let mut state = PermissionState::unknown();
        assert!(!state.allows(bits::INPUT));
        state
            .apply(1, 7, session_role::VIEWER, 0, bits::FILE_READ)
            .unwrap();
        assert!(state.snapshot_seen());
        assert!(state.allows(bits::FILE_READ));
        assert!(!state.allows(bits::INPUT));

        assert_eq!(
            state.apply(1, 7, session_role::VIEWER, bits::FILE_READ, bits::INPUT),
            Err(PermissionError::StaleRevision {
                current: 1,
                incoming: 1
            })
        );
        assert_eq!(
            state.apply(2, 7, 9, bits::FILE_READ, bits::INPUT),
            Err(PermissionError::UnknownRole(9))
        );
        assert_eq!(
            state.apply(2, 7, session_role::VIEWER, bits::INPUT, bits::INPUT),
            Err(PermissionError::Drift {
                expected: PermissionSet::from_bits(bits::FILE_READ),
                got: PermissionSet::from_bits(bits::INPUT)
            })
        );
        state
            .apply(2, 7, session_role::CONTROLLER, bits::FILE_READ, bits::ALL)
            .unwrap();
        assert_eq!(state.revision(), 2);
        assert!(state.allows(bits::INPUT));
    }

    #[test]
    fn resume_snapshot_gate_ignores_the_local_snapshot_flag() {
        let mut state = PermissionState::owner();
        assert!(state.resume_snapshot_ok(1));
        assert!(!state.resume_snapshot_ok(0), "0 表示主机没带快照，必须拒绝");
        // 复位后仍然接受「主机当前 revision」：否则恢复快照永远装不上。
        state.reset_for_resume();
        assert!(state.resume_snapshot_ok(1));
        assert!(!state.allows(bits::INPUT), "快照到达前不得注入");
        // 同 revision 的快照在未见过快照时必须能装上。
        state
            .apply(1, 0, session_role::OWNER, 0, bits::ALL)
            .unwrap();
        assert!(state.snapshot_seen());
        assert!(state.allows(bits::INPUT));
        // 装上之后再走严格递增。
        assert_eq!(
            state.apply(1, 0, session_role::OWNER, bits::ALL, bits::ALL),
            Err(PermissionError::StaleRevision {
                current: 1,
                incoming: 1
            })
        );
    }

    #[test]
    fn queued_actions_are_rechecked_at_execution() {
        let mut queue = ActionQueue::new(4);
        queue
            .enqueue(PendingAction {
                op_id: Some(1),
                permission: bits::FILE_WRITE,
                queued_revision: 1,
                label: "mkdir".into(),
            })
            .unwrap();
        queue
            .enqueue(PendingAction {
                op_id: None,
                permission: bits::INPUT,
                queued_revision: 1,
                label: "cad".into(),
            })
            .unwrap();

        let mut state = PermissionState::unknown();
        state
            .apply(2, 7, session_role::VIEWER, 0, bits::FILE_READ)
            .unwrap();
        let rejected = queue.reauthorize(&state);
        assert_eq!(rejected.len(), 2);
        assert!(rejected
            .iter()
            .all(|r| r.info.code == ErrorCode::Unauthorized.code()));
        assert!(queue.is_empty());

        // 权限恢复后入队的动作可以下发。
        state
            .apply(3, 7, session_role::OWNER, bits::FILE_READ, bits::ALL)
            .unwrap();
        queue
            .enqueue(PendingAction {
                op_id: Some(2),
                permission: bits::FILE_WRITE,
                queued_revision: 3,
                label: "mkdir".into(),
            })
            .unwrap();
        assert!(queue.reauthorize(&state).is_empty());
        assert_eq!(queue.len(), 1);
    }

    #[test]
    fn queue_is_bounded() {
        let mut queue = ActionQueue::new(1);
        let action = PendingAction {
            op_id: None,
            permission: bits::INPUT,
            queued_revision: 1,
            label: "a".into(),
        };
        queue.enqueue(action.clone()).unwrap();
        assert_eq!(
            queue.enqueue(action),
            Err(PendingAction {
                op_id: None,
                permission: bits::INPUT,
                queued_revision: 1,
                label: "a".into()
            })
        );
    }

    #[test]
    fn cooldown_is_not_extended_by_new_failures() {
        let mut limiter = RateLimiter::new(RateLimitPolicy {
            max_failures: 2,
            cooldown_ms: 1_000,
            capacity: 8,
        });
        assert_eq!(limiter.check("key", 0), Ok(()));
        assert_eq!(limiter.record_failure("key", 0), Ok(()));
        let blocked = limiter.record_failure("key", 10).unwrap_err();
        assert_eq!(blocked.code, ErrorCode::TooManyAttempts.code());
        assert_eq!(blocked.retry_after_ms, 1_000);
        assert_eq!(blocked.class, crate::error::ErrorClass::NeedsUser.id());

        // 冷却期内继续失败：剩余时间单调减少，不被延长。
        let later = limiter.record_failure("key", 400).unwrap_err();
        assert_eq!(later.retry_after_ms, 610);
        let check = limiter.check("key", 900).unwrap_err();
        assert_eq!(check.retry_after_ms, 110);

        // 冷却结束后重新计数。
        assert_eq!(limiter.check("key", 1_010), Ok(()));
        assert_eq!(limiter.record_failure("key", 1_010), Ok(()));
        assert_eq!(
            limiter
                .record_failure("key", 1_020)
                .unwrap_err()
                .retry_after_ms,
            1_000
        );
    }

    #[test]
    fn full_rate_limit_table_rejects_new_keys_instead_of_evicting() {
        let mut limiter = RateLimiter::new(RateLimitPolicy {
            max_failures: 1,
            cooldown_ms: 1_000,
            capacity: 1,
        });
        limiter.record_failure("a", 0).unwrap_err();
        let err = limiter.check("b", 10).unwrap_err();
        assert_eq!(err.code, ErrorCode::TooManyAttempts.code());
        // 活跃记录仍在：原 key 仍按自己的冷却计时。
        assert_eq!(limiter.len(), 1);
    }

    #[test]
    fn success_clears_the_counter() {
        let mut limiter = RateLimiter::default();
        limiter.record_failure("k", 0).unwrap();
        limiter.record_success("k");
        assert!(limiter.is_empty());
    }

    #[test]
    fn audit_log_is_bounded() {
        let mut log = AuditLog::new();
        for i in 0..(MAX_AUDIT_EVENTS + 3) {
            log.push(AuditEvent::ControlOwnerChanged {
                from: None,
                to: i as u64,
            });
        }
        assert_eq!(log.len(), MAX_AUDIT_EVENTS);
        let first = log.iter().next().unwrap();
        assert_eq!(
            first,
            &AuditEvent::ControlOwnerChanged { from: None, to: 3 }
        );
    }
}
