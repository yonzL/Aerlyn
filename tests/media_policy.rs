//! 2.3.0 验收与基准：4 viewer 预算分配、参考帧作废区间、丢包预测、码率确认。
//!
//! 基准只测**协议层的分配算术**：帧率是预算折算出的上限，CPU 是分配循环自身
//! 的耗时（p95）。编码器 CPU 与端到端 p95 延迟属于宿主仓库（见
//! `docs/architecture/layering.md` 的分层边界），本仓库不伪造成绩。

use std::time::Instant;

use aerlyn_wire::{
    allocate_viewer_budget, preview_size, AdjustReason, BudgetPolicy, Codec, ContentController,
    ContentPolicy, ContentSample, ControlMessage, ErrorCode, RequestReference, Role,
    SessionMachine, SessionState, Side, VideoAdjusted, VideoConfig, VideoDatagramReassembler,
    VideoSession, ViewerDemand,
};

fn four_viewers() -> Vec<ViewerDemand> {
    vec![
        ViewerDemand::new(1, 4_000, 60),
        ViewerDemand::new(2, 4_000, 60),
        ViewerDemand::new(3, 2_000, 30).thumbnail(),
        ViewerDemand::new(4, 2_000, 30).thumbnail(),
    ]
}

fn measure_p95(ns: &mut [u128]) -> u128 {
    ns.sort_unstable();
    ns[ns.len() * 95 / 100]
}

/// 「按需求打满」：总预算足够满足所有需求。
#[test]
fn benchmark_four_viewers_at_demand() {
    let policy = BudgetPolicy {
        total_kbps: 20_000,
        ..BudgetPolicy::default()
    };
    let viewers = four_viewers();
    let allocation = allocate_viewer_budget(&policy, &viewers);
    assert!(!allocation.degraded);
    for viewer in &viewers {
        let share = allocation.share(viewer.viewer_id).unwrap();
        assert!(share.satisfied, "预算充足时每个 viewer 都应被满足");
        assert_eq!(share.fps, viewer.demand_fps);
    }
    assert_eq!(allocation.allocated_kbps, 12_000);
    assert_eq!(allocation.unused_kbps, 8_000);

    let mut samples = Vec::with_capacity(2_000);
    for _ in 0..2_000 {
        let start = Instant::now();
        let _ = allocate_viewer_budget(&policy, &viewers);
        samples.push(start.elapsed().as_nanos());
    }
    let p95 = measure_p95(&mut samples);
    println!(
        "scenario=demand viewers=4 active_fps=60 background_fps=30 allocated_kbps={} unused_kbps={} alloc_p95_us={:.2}",
        allocation.allocated_kbps,
        allocation.unused_kbps,
        p95 as f64 / 1_000.0
    );
    assert!(p95 < 200_000, "分配算术 p95 应在 200 µs 以内：{p95} ns");
}

/// 「按预算让出」：总预算远小于需求，展开窗拿大头，缩略图拿保底档。
#[test]
fn benchmark_four_viewers_yielding_to_budget() {
    let policy = BudgetPolicy {
        total_kbps: 2_000,
        ..BudgetPolicy::default()
    };
    let viewers = four_viewers();
    let allocation = allocate_viewer_budget(&policy, &viewers);
    assert!(!allocation.degraded, "2 000 kbps ≥ 4 × 300 保底，不算降级");
    assert_eq!(allocation.allocated_kbps, 2_000);
    assert_eq!(allocation.unused_kbps, 0);

    let expanded: u32 = [1, 2]
        .iter()
        .map(|id| allocation.share(*id).unwrap().kbps)
        .sum();
    let thumbnails: u32 = [3, 4]
        .iter()
        .map(|id| allocation.share(*id).unwrap().kbps)
        .sum();
    // 保底是等额的（300 × 4），权重只管余量：余量按 4:4:1:1 分。
    let guarantee = policy.guarantee_kbps;
    let expanded_extra = expanded - 2 * guarantee;
    let thumbnail_extra = thumbnails - 2 * guarantee;
    assert_eq!(expanded_extra, 4 * thumbnail_extra);
    assert_eq!(expanded, 1_240);
    assert_eq!(thumbnails, 760);
    for viewer in &viewers {
        assert!(
            allocation.share(viewer.viewer_id).unwrap().kbps > 0,
            "预算分配不得饿死任何可见 viewer"
        );
    }

    let mut samples = Vec::with_capacity(2_000);
    for _ in 0..2_000 {
        let start = Instant::now();
        let _ = allocate_viewer_budget(&policy, &viewers);
        samples.push(start.elapsed().as_nanos());
    }
    let p95 = measure_p95(&mut samples);
    println!(
        "scenario=yield viewers=4 expanded_kbps={expanded} thumbnail_kbps={thumbnails} alloc_p95_us={:.2}",
        p95 as f64 / 1_000.0
    );
    assert!(p95 < 200_000, "分配算术 p95 应在 200 µs 以内：{p95} ns");
}

#[test]
fn hidden_viewer_pauses_without_starving_the_others() {
    let policy = BudgetPolicy::default();
    let viewers = vec![
        ViewerDemand::new(1, 4_000, 60),
        ViewerDemand::new(2, 4_000, 60).hidden(),
    ];
    let allocation = allocate_viewer_budget(&policy, &viewers);
    assert_eq!(allocation.share(2).unwrap().fps, 0);
    assert_eq!(allocation.share(2).unwrap().kbps, 0);
    assert_eq!(allocation.share(1).unwrap().fps, 60);
    assert_eq!(preview_size(320, 2560, 1440), (320, 180));
}

#[test]
fn reference_invalidation_frees_pending_slots() {
    let mut reassembler = VideoDatagramReassembler::new();
    // 8 帧在途，正好占满 pending 上限。
    for frame_id in 1..=8u32 {
        let payload = vec![0u8; 4_000];
        for datagram in
            aerlyn_wire::fragment_video_datagram(frame_id, 0, true, Codec::H264, &payload)
                .unwrap()
                .into_iter()
                .take(1)
        {
            reassembler.push(datagram).unwrap();
        }
    }
    assert_eq!(reassembler.pending_frames(), 8);
    let dropped = reassembler.discard_range(1, 4);
    assert_eq!(dropped.len(), 4);
    assert_eq!(
        reassembler.pending_frames(),
        4,
        "作废区间必须释放 pending 名额"
    );
    assert!(reassembler.predict(5).is_some());
    assert!(reassembler.predict(1).is_none(), "已作废的帧不再跟踪");

    // 主机侧：不支持该能力时回 UnsupportedCapability，而不是 CodecUnsupported。
    let mut host = SessionMachine::new(Side::Host, Role::Control);
    host.state = SessionState::Streaming;
    host.set_local_caps(0);
    let replies = host
        .handle(&ControlMessage::RequestReference(RequestReference::new(
            0, 1, 4,
        )))
        .unwrap();
    assert!(matches!(
        replies.as_slice(),
        [ControlMessage::Error(e)] if e.code == ErrorCode::UnsupportedCapability.code()
    ));

    host.set_local_caps(aerlyn_wire::FEATURE_REF_INVALIDATION);
    assert!(host
        .handle(&ControlMessage::RequestReference(RequestReference::new(
            0, 10, 12
        )))
        .unwrap()
        .is_empty());
    assert!(host.reference_invalidated(0, 11));
    assert!(!host.reference_invalidated(0, 13));
    assert!(host
        .handle(&ControlMessage::RequestReference(RequestReference::new(
            0, 12, 10
        )))
        .is_err());
}

#[test]
fn loss_prediction_fires_before_the_timer_when_provably_incomplete() {
    let payload = vec![7u8; aerlyn_wire::VIDEO_DATAGRAM_PAYLOAD * 16];
    let fragments =
        aerlyn_wire::fragment_video_fec_datagram(9, 0, true, Codec::Av1, &payload, 16).unwrap();
    assert!(fragments.iter().any(|d| d.header.is_parity()));
    let mut reassembler = VideoDatagramReassembler::new();
    // 丢 2 片：同组两片缺失，1 个校验片只能救 1 片 → 立即可判定凑不齐。
    for (index, datagram) in fragments.iter().enumerate() {
        if index == 2 || index == 3 {
            continue;
        }
        reassembler.push(datagram.clone()).unwrap();
    }
    let prediction = reassembler.predict(9).unwrap();
    assert_eq!(prediction.missing, 2);
    assert!(prediction.nack_now, "丢 2 片时必须立刻判定，不必等 20 ms");
    assert!(prediction.unrecoverable >= 1);

    // 丢 1 片且有校验片：当场就能恢复，帧直接完成，不需要 NACK。
    let mut reassembler = VideoDatagramReassembler::new();
    let mut completed = None;
    for (index, datagram) in fragments.iter().enumerate() {
        if index == 2 {
            continue;
        }
        if let Some(frame) = reassembler.push(datagram.clone()).unwrap() {
            completed = Some(frame);
        }
    }
    let frame = completed.expect("单丢片应被 XOR 校验片当场还原");
    assert_eq!(frame.frame_id, 9);
    assert_eq!(frame.payload.len(), payload.len());
    assert!(reassembler.predict(9).is_none(), "已完成的帧不再预测");
}

#[test]
fn content_controller_feeds_video_adjusted_with_content_reason() {
    let mut controller = ContentController::new(ContentPolicy::default(), 4_000);
    let advice = controller
        .observe(ContentSample {
            encoded_bytes: 50_000,
            qp: 48,
            fps: 60,
            target_kbps: 4_000,
            now_ms: 0,
        })
        .unwrap();
    assert_eq!(advice.reason, AdjustReason::Content);
    let mut adjusted = VideoAdjusted::default();
    adjusted.max_fps = 60;
    adjusted.applied_kbps = advice.target_kbps;
    adjusted.accepted = true;
    adjusted.reason = advice.reason;
    let message = ControlMessage::VideoAdjusted(adjusted);
    assert!(message.to_json().unwrap().contains("\"CONTENT\""));
}

#[test]
fn unaccepted_rate_changes_do_not_advance_client_state() {
    let mut client = SessionMachine::new(Side::Client, Role::Control);
    let mut config = VideoConfig::default();
    config.max_fps = 60;
    config.max_kbps = 8_000;
    config.active = true;
    // 方向：`VideoConfig` 只能发给 host，客户端收到即错。
    assert!(client.handle(&ControlMessage::VideoConfig(config)).is_err());
    // 直接构造流状态：模拟已在推流。
    client.state = SessionState::Streaming;
    client.video = Some(VideoSession {
        display: 0,
        codec: 0,
        max_fps: 60,
        actual_fps: 60,
        max_kbps: 8_000,
        active: true,
    });

    let mut rejected = VideoAdjusted::default();
    rejected.max_fps = 30;
    rejected.actual_fps = 30;
    rejected.applied_kbps = 1_500;
    rejected.accepted = false;
    client
        .handle(&ControlMessage::VideoAdjusted(rejected))
        .unwrap();
    let video = client.video.as_ref().unwrap();
    assert_eq!(video.max_fps, 60, "未 accepted 的变更不得推进本地策略");
    assert_eq!(video.max_kbps, 8_000);

    let mut accepted = VideoAdjusted::default();
    accepted.max_fps = 30;
    accepted.actual_fps = 29;
    accepted.applied_kbps = 1_500;
    accepted.accepted = true;
    client
        .handle(&ControlMessage::VideoAdjusted(accepted))
        .unwrap();
    let video = client.video.as_ref().unwrap();
    assert_eq!(video.max_fps, 30);
    assert_eq!(video.max_kbps, 1_500);
}
