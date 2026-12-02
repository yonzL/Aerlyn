//! 2.3.0 多 viewer 预算分配（纯算术，不碰线格式）。
//!
//! 分配顺序是固定的，宿主不得自行发挥：
//!
//! 1. **只算可见 viewer**；不可见即 `fps = 0` 暂停（同设备另有可见独立窗口时
//!    由宿主把它标成可见）；
//! 2. 会话总预算不足「可见数 × 保底」时**等分**总预算（降级场景，不保底）；
//! 3. 否则每人先拿保底，余量按权重分配：展开/独立窗 = 缩略图 × 4；
//! 4. 任何人达到自己的 `demand_kbps` 后让出余量，按同一权重再分给其余人
//!    （注水式填充），最终剩下的是 `unused_kbps`；
//! 5. 音频、文件与普通连接不占这份预算；
//! 6. 单纯重分配不改编码参数，因此**不触发全体关键帧**。

/// 预算策略；数值是缺省值，宿主可覆盖。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BudgetPolicy {
    /// 会话视频总预算。
    pub total_kbps: u32,
    /// 每个可见 viewer 的保底带宽。
    pub guarantee_kbps: u32,
    /// 缩略图权重。
    pub thumbnail_weight: u32,
    /// 展开/独立窗权重。
    pub expanded_weight: u32,
    /// 预览默认最长边（像素）；宿主可配，规范不替产品定值。
    pub preview_max_edge: u16,
}

impl Default for BudgetPolicy {
    fn default() -> Self {
        Self {
            total_kbps: 8_000,
            guarantee_kbps: 300,
            thumbnail_weight: 1,
            expanded_weight: 4,
            preview_max_edge: PREVIEW_DEFAULT_MAX_EDGE,
        }
    }
}

/// 预览缩略图的默认最长边（像素）；规范只规定这是**默认值**。
pub const PREVIEW_DEFAULT_MAX_EDGE: u16 = 320;
/// 预览尺寸稳定窗口：目标尺寸连续不变这么久才真正切换编码尺寸。
pub const PREVIEW_STABLE_MS: u64 = 200;
/// 同时可见的 viewer 上限（与 `PreviewSubscription` 的 64 条状态上限无关，
/// 这是参与预算分配的硬上限）。
pub const MAX_VISIBLE_VIEWERS: usize = 16;

/// 一个 viewer 的可见性与需求。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ViewerDemand {
    pub viewer_id: u64,
    /// 是否可见；不可见时份额恒为 0。
    pub visible: bool,
    /// 展开/独立窗（权重 ×4）；false 表示缩略图。
    pub expanded: bool,
    /// 该 viewer 需要的码率上限。
    pub demand_kbps: u32,
    /// 该 viewer 需要的帧率上限。
    pub demand_fps: u16,
}

impl ViewerDemand {
    pub fn new(viewer_id: u64, demand_kbps: u32, demand_fps: u16) -> Self {
        Self {
            viewer_id,
            visible: true,
            expanded: true,
            demand_kbps,
            demand_fps,
        }
    }

    pub fn thumbnail(mut self) -> Self {
        self.expanded = false;
        self
    }

    pub fn hidden(mut self) -> Self {
        self.visible = false;
        self
    }
}

/// 分配给单个 viewer 的结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ViewerShare {
    pub viewer_id: u64,
    pub kbps: u32,
    pub fps: u16,
    /// 是否只拿到保底（余量不足以满足需求）。
    pub at_guarantee: bool,
    /// 需求是否被完全满足。
    pub satisfied: bool,
}

/// 一次分配的完整结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BudgetAllocation {
    pub shares: Vec<ViewerShare>,
    /// 实际分出去的码率。
    pub allocated_kbps: u32,
    /// 无人认领的余量。
    pub unused_kbps: u32,
    /// 总预算不足「可见数 × 保底」，已降级为等分。
    pub degraded: bool,
    /// 需要触发全体关键帧（重分配恒为 `false`）。
    pub global_keyframe: bool,
}

impl BudgetAllocation {
    pub fn share(&self, viewer_id: u64) -> Option<&ViewerShare> {
        self.shares.iter().find(|s| s.viewer_id == viewer_id)
    }
}

/// 按策略把会话预算分给各 viewer。
pub fn allocate(policy: &BudgetPolicy, viewers: &[ViewerDemand]) -> BudgetAllocation {
    let mut visible: Vec<&ViewerDemand> = viewers.iter().filter(|v| v.visible).collect();
    visible.sort_by_key(|v| v.viewer_id);
    visible.truncate(MAX_VISIBLE_VIEWERS);

    let mut shares: Vec<ViewerShare> = viewers
        .iter()
        .map(|v| ViewerShare {
            viewer_id: v.viewer_id,
            kbps: 0,
            fps: 0,
            at_guarantee: false,
            satisfied: false,
        })
        .collect();
    let index_of =
        |shares: &Vec<ViewerShare>, id: u64| shares.iter().position(|s| s.viewer_id == id);
    let set = |shares: &mut Vec<ViewerShare>,
               id: u64,
               kbps: u32,
               fps: u16,
               at_guarantee: bool,
               satisfied: bool| {
        if let Some(index) = index_of(shares, id) {
            shares[index] = ViewerShare {
                viewer_id: id,
                kbps,
                fps,
                at_guarantee,
                satisfied,
            };
        }
    };

    if visible.is_empty() {
        return BudgetAllocation {
            shares,
            allocated_kbps: 0,
            unused_kbps: policy.total_kbps,
            degraded: false,
            global_keyframe: false,
        };
    }

    let count = visible.len() as u32;
    let floor = policy.guarantee_kbps.saturating_mul(count);
    if policy.total_kbps < floor {
        // 降级：总预算不足保底，等分总预算。
        let each = policy.total_kbps / count;
        let mut allocated = 0u32;
        for viewer in &visible {
            let kbps = each.min(viewer.demand_kbps.max(1));
            allocated += kbps;
            set(
                &mut shares,
                viewer.viewer_id,
                kbps,
                viewer.demand_fps,
                true,
                kbps >= viewer.demand_kbps,
            );
        }
        return BudgetAllocation {
            shares,
            allocated_kbps: allocated,
            unused_kbps: policy.total_kbps.saturating_sub(allocated),
            degraded: true,
            global_keyframe: false,
        };
    }

    // 保底。
    let mut weights: Vec<(u64, u32, u32, u16)> = Vec::with_capacity(visible.len());
    for viewer in &visible {
        let weight = if viewer.expanded {
            policy.expanded_weight
        } else {
            policy.thumbnail_weight
        };
        weights.push((
            viewer.viewer_id,
            weight.max(1),
            viewer.demand_kbps,
            viewer.demand_fps,
        ));
        set(
            &mut shares,
            viewer.viewer_id,
            policy.guarantee_kbps.min(viewer.demand_kbps.max(1)),
            viewer.demand_fps,
            true,
            policy.guarantee_kbps >= viewer.demand_kbps,
        );
    }

    // 余量注水：每轮按权重分，达到需求的退出，把余量留给别人。
    let mut remaining = policy.total_kbps - floor;
    let mut open: Vec<usize> = (0..weights.len()).collect();
    while remaining > 0 && !open.is_empty() {
        let total_weight: u64 = open.iter().map(|i| u64::from(weights[*i].1)).sum();
        if total_weight == 0 {
            break;
        }
        let mut gave = 0u32;
        let mut next_open = Vec::new();
        for &i in &open {
            let (id, weight, demand, fps) = weights[i];
            let share = (u64::from(remaining) * u64::from(weight) / total_weight) as u32;
            if share == 0 {
                next_open.push(i);
                continue;
            }
            let current = shares[index_of(&shares, id).expect("share exists")].kbps;
            let want = demand.saturating_sub(current);
            let give = share.min(want);
            if give == 0 {
                // 已满足需求，退出注水。
                continue;
            }
            gave += give;
            let new_kbps = current + give;
            set(&mut shares, id, new_kbps, fps, false, new_kbps >= demand);
            if new_kbps < demand {
                next_open.push(i);
            }
        }
        if gave == 0 {
            break;
        }
        remaining -= gave.min(remaining);
        open = next_open;
    }

    let allocated: u32 = shares.iter().map(|s| s.kbps).sum();
    for share in shares.iter_mut() {
        if share.kbps == 0 {
            share.fps = 0;
        }
    }
    BudgetAllocation {
        shares,
        allocated_kbps: allocated,
        unused_kbps: policy.total_kbps.saturating_sub(allocated),
        degraded: false,
        global_keyframe: false,
    }
}

/// 预览请求尺寸：按**物理像素**的源尺寸等比缩放到最长边 `max_edge`。
///
/// 结果至少 1×1；不做偶数对齐（编码器对齐由宿主决定）。
pub fn preview_size(max_edge: u16, width: u32, height: u32) -> (u16, u16) {
    if width == 0 || height == 0 || max_edge == 0 {
        return (0, 0);
    }
    let longest = width.max(height);
    if longest <= u32::from(max_edge) {
        return (
            width.min(u32::from(u16::MAX)) as u16,
            height.min(u32::from(u16::MAX)) as u16,
        );
    }
    let scale = f64::from(max_edge) / f64::from(longest);
    let scaled_w = (f64::from(width) * scale).round().max(1.0) as u32;
    let scaled_h = (f64::from(height) * scale).round().max(1.0) as u32;
    (
        scaled_w.min(u32::from(u16::MAX)) as u16,
        scaled_h.min(u32::from(u16::MAX)) as u16,
    )
}

/// 预览尺寸稳定器：目标尺寸连续 `PREVIEW_STABLE_MS` 不变才返回新尺寸。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PreviewSizeStabilizer {
    pending: Option<((u16, u16), u64)>,
    stable: Option<(u16, u16)>,
}

impl PreviewSizeStabilizer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn stable(&self) -> Option<(u16, u16)> {
        self.stable
    }

    /// 观察一次目标尺寸；只有稳定满窗口才回 `Some(新尺寸)`。
    pub fn observe(
        &mut self,
        max_edge: u16,
        width: u32,
        height: u32,
        now_ms: u64,
    ) -> Option<(u16, u16)> {
        let target = preview_size(max_edge, width, height);
        if self.stable == Some(target) {
            self.pending = None;
            return None;
        }
        match self.pending {
            Some((pending, since)) if pending == target => {
                if now_ms.saturating_sub(since) >= PREVIEW_STABLE_MS {
                    self.stable = Some(target);
                    self.pending = None;
                    return Some(target);
                }
                None
            }
            _ => {
                self.pending = Some((target, now_ms));
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn demand(id: u64, expanded: bool) -> ViewerDemand {
        let base = ViewerDemand::new(id, 4_000, 60);
        if expanded {
            base
        } else {
            base.thumbnail()
        }
    }

    #[test]
    fn guaranteed_floor_is_paid_before_weights() {
        let policy = BudgetPolicy::default();
        let viewers = vec![demand(1, true), demand(2, true)];
        let allocation = allocate(&policy, &viewers);
        assert_eq!(
            allocation.allocated_kbps + allocation.unused_kbps,
            policy.total_kbps
        );
        for viewer in &viewers {
            let share = allocation.share(viewer.viewer_id).unwrap();
            assert!(share.kbps >= policy.guarantee_kbps.min(viewer.demand_kbps));
            assert_eq!(share.fps, 60);
        }
    }

    #[test]
    fn expanded_viewers_get_four_times_the_thumbnail_weight() {
        let policy = BudgetPolicy {
            total_kbps: 3_000,
            guarantee_kbps: 200,
            // 需求足够大，保证余量全部按权重分掉。
            ..BudgetPolicy::default()
        };
        let viewers = vec![
            ViewerDemand::new(1, 100_000, 60),
            ViewerDemand::new(2, 100_000, 60).thumbnail(),
        ];
        let allocation = allocate(&policy, &viewers);
        let expanded = allocation.share(1).unwrap().kbps;
        let thumbnail = allocation.share(2).unwrap().kbps;
        assert!(
            expanded > thumbnail * 2,
            "展开窗 {expanded} 应显著高于缩略图 {thumbnail}"
        );
        assert!(!allocation.degraded);
    }

    #[test]
    fn satisfied_viewers_yield_the_remainder() {
        let policy = BudgetPolicy {
            total_kbps: 4_000,
            guarantee_kbps: 500,
            ..BudgetPolicy::default()
        };
        let viewers = vec![
            ViewerDemand::new(1, 600, 30),
            ViewerDemand::new(2, 3_000, 60),
        ];
        let allocation = allocate(&policy, &viewers);
        assert_eq!(allocation.share(1).unwrap().kbps, 600);
        assert!(allocation.share(1).unwrap().satisfied);
        assert!(allocation.share(2).unwrap().kbps >= 3_000);
        assert!(allocation.share(2).unwrap().satisfied);
        assert_eq!(allocation.allocated_kbps, 3_600);
        assert_eq!(
            allocation.unused_kbps, 400,
            "两人都满足后剩下的余量归 unused"
        );
    }

    #[test]
    fn insufficent_budget_degrades_to_equal_split() {
        let policy = BudgetPolicy {
            total_kbps: 500,
            guarantee_kbps: 400,
            ..BudgetPolicy::default()
        };
        let viewers = vec![
            ViewerDemand::new(1, 4_000, 60),
            ViewerDemand::new(2, 4_000, 60),
            ViewerDemand::new(3, 4_000, 60),
        ];
        let allocation = allocate(&policy, &viewers);
        assert!(allocation.degraded, "总预算不足保底时必须标记降级");
        for viewer in &viewers {
            assert_eq!(allocation.share(viewer.viewer_id).unwrap().kbps, 166);
        }
    }

    #[test]
    fn hidden_viewers_get_nothing_and_fps_zero() {
        let policy = BudgetPolicy::default();
        let viewers = vec![demand(1, true), demand(2, true).hidden()];
        let allocation = allocate(&policy, &viewers);
        let hidden = allocation.share(2).unwrap();
        assert_eq!(hidden.kbps, 0);
        assert_eq!(hidden.fps, 0);
        assert!(allocation.allocated_kbps <= policy.total_kbps);
    }

    #[test]
    fn reallocation_never_asks_for_a_global_keyframe() {
        let policy = BudgetPolicy::default();
        let heavy = |id: u64, expanded: bool| {
            let base = ViewerDemand::new(id, 100_000, 60);
            if expanded {
                base
            } else {
                base.thumbnail()
            }
        };
        let first = allocate(&policy, &[heavy(1, true), heavy(2, false)]);
        let second = allocate(&policy, &[heavy(2, true), heavy(1, false)]);
        assert!(!first.global_keyframe);
        assert!(!second.global_keyframe);
        assert_ne!(first.share(1), second.share(1));
    }

    #[test]
    fn preview_size_keeps_the_aspect_ratio_on_physical_pixels() {
        assert_eq!(preview_size(320, 3840, 2160), (320, 180));
        assert_eq!(preview_size(320, 1920, 1080), (320, 180));
        assert_eq!(preview_size(320, 320, 200), (320, 200));
        assert_eq!(preview_size(0, 100, 100), (0, 0));
    }

    #[test]
    fn preview_size_updates_only_after_the_stability_window() {
        let mut stabilizer = PreviewSizeStabilizer::new();
        assert_eq!(stabilizer.observe(320, 1920, 1080, 0), None);
        assert_eq!(stabilizer.observe(320, 1920, 1080, 199), None);
        assert_eq!(stabilizer.observe(320, 1920, 1080, 200), Some((320, 180)));
        assert_eq!(stabilizer.stable(), Some((320, 180)));
        // 尺寸抖动不会立刻切编码尺寸。
        assert_eq!(stabilizer.observe(320, 2560, 1440, 250), None);
        assert_eq!(stabilizer.observe(320, 1920, 1080, 260), None);
        assert_eq!(stabilizer.stable(), Some((320, 180)));
    }
}
