//! 2.6.1 回归：`docs/architecture/code-review-2.6.0.md` 里 P1/P2 条目的可执行证据。
//!
//! 每条测试都对应评审页的一个编号，失败信息里点名编号，便于回头对账。

use aerlyn_wire::permission::{bits as permission, SessionRole};
use aerlyn_wire::{
    ChannelHello, ClipOffer, ControlMessage, ErrorCode, FileAccept, FileCancel, FileGet, FileList,
    FileMeta, FileMkdir, FileOffer, PermissionChanged, Role, SessionMachine, Side,
    DEFAULT_FILE_CREDIT, MAX_FILE_BYTES, MAX_FILE_CREDIT, MAX_FILE_TASKS, MIN_FILE_CREDIT,
};

fn host() -> SessionMachine {
    SessionMachine::new(Side::Host, Role::Control)
}

fn viewer_host() -> SessionMachine {
    let mut host = host();
    host.change_permissions(
        SessionRole::Viewer,
        SessionRole::Viewer.default_permissions(),
        0,
    );
    host
}

fn offer(task_id: u32) -> FileOffer {
    FileOffer::new(task_id, "D:/recv", "a.bin", 1024)
}

#[test]
fn review_6_file_cancel_requires_write_permission() {
    let mut host = viewer_host();
    // Viewer 能读（FILE_READ），但不能取消别人的任务。
    host.handle(&ControlMessage::FileGet(FileGet::new(
        1, "D:/share", "a.bin",
    )))
    .unwrap();
    let replies = host
        .handle(&ControlMessage::FileCancel(FileCancel::new(1)))
        .unwrap();
    assert!(
        matches!(replies.as_slice(), [ControlMessage::Error(e)] if e.code == ErrorCode::Unauthorized.code()),
        "评审 6：只读角色取消任务必须回 Error{{3}}"
    );
    assert!(host.files.contains_key(&1), "被拒的取消不得真的删任务");
}

#[test]
fn review_6_file_task_table_is_bounded() {
    let mut host = host();
    for task in 0..MAX_FILE_TASKS as u32 {
        host.handle(&ControlMessage::FileList(FileList::new(task, "D:/share")))
            .unwrap_or_else(|e| panic!("task {task} 被拒：{e:?}"));
    }
    assert_eq!(host.files.len(), MAX_FILE_TASKS);
    let err = host
        .handle(&ControlMessage::FileList(FileList::new(
            MAX_FILE_TASKS as u32,
            "D:/share",
        )))
        .unwrap_err();
    assert!(
        matches!(err, aerlyn_wire::MachineError::Protocol(_)),
        "评审 6：任务表必须有上限，实际 {err:?}"
    );
}

#[test]
fn review_6_file_offer_and_accept_are_validated() {
    let mut host = host();
    // block_size 越界（< 64 KiB）在入口被拒。
    let mut bad = offer(1);
    bad.block_size = 1024;
    assert!(
        host.handle(&ControlMessage::FileOffer(bad)).is_err(),
        "评审 6：非法 FileOffer 窗口参数必须拒绝"
    );

    // 合法 offer 之后，续传起点不得越过文件尾。
    host.handle(&ControlMessage::FileOffer(offer(2))).unwrap();
    let mut accept = FileAccept::new(2);
    accept.resume_offset = 2048; // > size = 1024
    assert!(
        host.handle(&ControlMessage::FileAccept(accept)).is_err(),
        "评审 6：resume_offset 越过文件尾必须拒绝"
    );

    // FileMeta 的大小也要封顶：它由主机发给客户端，所以要在客户端上验。
    let mut client = SessionMachine::new(Side::Client, Role::Monitor);
    let mut snap = client.snapshot();
    snap.files.insert(
        2,
        aerlyn_wire::FileTask {
            task_id: 2,
            size: 0,
            received_upto: 0,
            done: false,
        },
    );
    client.restore_resume(snap);
    let meta = |size: u64| FileMeta {
        task_id: 2,
        size,
        sha256: Vec::new(),
        mtime_ms: 0,
        block_size: 1 << 20,
        block_sha256: Vec::new(),
    };
    assert!(
        client
            .handle(&ControlMessage::FileMeta(meta(MAX_FILE_BYTES + 1)))
            .is_err(),
        "评审 6：FileMeta.size 必须封顶"
    );
    client
        .handle(&ControlMessage::FileMeta(meta(MAX_FILE_BYTES)))
        .unwrap();
    let _ = DEFAULT_FILE_CREDIT;
}

#[test]
fn review_7_channel_token_fails_closed_without_a_bound_token() {
    let mut host = host();
    let replies = host
        .handle(&ControlMessage::ChannelHello(ChannelHello {
            channel: 3,
            session_id: 1,
            token: vec![0; 32],
        }))
        .unwrap();
    assert!(
        matches!(replies.as_slice(), [ControlMessage::Rejected(r)] if r.code == ErrorCode::TokenInvalid.code()),
        "评审 7：未绑定 token 时必须拒绝子通道，而不是放行"
    );

    // 绑定正确 token 后放行。
    host.set_channel_token(vec![7; 32]);
    let replies = host
        .handle(&ControlMessage::ChannelHello(ChannelHello {
            channel: 3,
            session_id: 1,
            token: vec![7; 32],
        }))
        .unwrap();
    assert!(matches!(
        replies.as_slice(),
        [ControlMessage::ChannelWelcome(w)] if w.channel == 3
    ));

    // 错误 token 仍被拒，且拒绝可观测。
    let replies = host
        .handle(&ControlMessage::ChannelHello(ChannelHello {
            channel: 4,
            session_id: 1,
            token: vec![8; 32],
        }))
        .unwrap();
    assert!(matches!(
        replies.as_slice(),
        [ControlMessage::Rejected(r)] if r.code == 13
    ));
    assert_eq!(host.last_rejected.map(|r| r.code), Some(13));
}

#[test]
fn review_7_token_ttl_uses_a_real_clock_when_the_host_forgets() {
    // 宿主没调 `set_now_ms`（now_ms == 0）时，旧代码把 TTL 判成永远有效。
    let mut machine = host();
    machine.set_channel_token(vec![3; 32]);
    assert!(
        machine.channel_token_valid(0),
        "未知时钟应回退到真实时钟：刚签发的 token 仍有效"
    );
    // 明确给出过期时钟时必须失效（签发时刻钉在 0）。
    let mut expired = host();
    expired.set_channel_token_at(vec![3; 32], 0);
    expired.set_now_ms(60_001);
    assert!(
        !expired.channel_token_valid(expired.now_ms),
        "评审 7：60 s 后必须失效"
    );
}

#[test]
fn review_4_resume_gate_runs_in_the_state_machine() {
    let mut client = SessionMachine::new(Side::Client, Role::Monitor);
    client
        .handle(&ControlMessage::PermissionChanged(PermissionChanged::new(
            1,
            0,
            SessionRole::Controller.id(),
            0,
            permission::ALL,
        )))
        .unwrap();
    assert!(client.input_allowed());

    // `handle` 收到 ResumeResult 时自己跑门禁：没有权限快照 → Bye{3}。
    let mut result = aerlyn_wire::ResumeResult::default();
    result.ok = true;
    result.session_id = 7;
    let replies = client
        .handle(&ControlMessage::ResumeResult(result))
        .unwrap();
    assert!(
        matches!(replies.as_slice(), [ControlMessage::Bye(b)] if b.code == ErrorCode::Unauthorized.code()),
        "评审 4：恢复缺少权限快照必须以 Bye{{3}} 拒绝，实际 {replies:?}"
    );
    assert_eq!(client.state, aerlyn_wire::SessionState::Closing);
}

#[test]
fn review_4_restore_resume_locks_input_until_the_snapshot() {
    let mut client = SessionMachine::new(Side::Client, Role::Monitor);
    client
        .handle(&ControlMessage::PermissionChanged(PermissionChanged::new(
            3,
            0,
            SessionRole::Controller.id(),
            0,
            permission::ALL,
        )))
        .unwrap();
    assert!(client.input_allowed());

    let snapshot = client.snapshot();
    client.restore_resume(snapshot);
    assert!(
        !client.input_allowed(),
        "评审 4 路径 B：恢复后必须先等权限快照，不能沿用旧权限"
    );

    // 主机重发同一 revision 的快照 → 解锁（不再是死锁）。
    client
        .handle(&ControlMessage::PermissionChanged(PermissionChanged::new(
            3,
            0,
            SessionRole::Controller.id(),
            permission::ALL,
            permission::ALL,
        )))
        .unwrap();
    assert!(
        client.input_allowed(),
        "评审 4 路径 A：同一 revision 必须能装上"
    );
    assert_eq!(client.permissions.revision(), 3);

    // 掩码对比：clippy 不想看到未使用的导入。
    let _ = ClipOffer::new(0, 0);
    let _ = FileMkdir::new(0, "");
    let _ = FileList::new(0, "");
    let _ = FileGet::new(0, "", "");
    let _ = FileCancel::new(0);
    let _ = FileMeta {
        task_id: 0,
        size: 0,
        sha256: Vec::new(),
        mtime_ms: 0,
        block_size: 1 << 20,
        block_sha256: Vec::new(),
    };
}

// ---- 评审 8/9/11/12（P3/P4）：2.6.2 ----

#[test]
fn review_8_peer_credit_is_clamped_to_the_protocol_range() {
    use aerlyn_wire::{FileAck, FileSendWindow, FileWindowConfig};

    let config = FileWindowConfig::with_block(1 << 20, 1 << 20, 8).unwrap();
    let mut send = FileSendWindow::new(config);
    let _ = send.next_chunk();

    // 65535 → 夹到 64。
    send.on_ack(FileAck {
        received_upto: 0,
        credit: 65_535,
    })
    .unwrap();
    assert_eq!(
        send.peer_credit(),
        MAX_FILE_CREDIT,
        "评审 8：credit 必须夹到 64"
    );

    // 1 → 夹到 2。
    send.on_ack(FileAck {
        received_upto: 0,
        credit: 1,
    })
    .unwrap();
    assert_eq!(
        send.peer_credit(),
        MIN_FILE_CREDIT,
        "评审 8：credit 1 按下限处理"
    );

    // 0 是合法的「暂停」。
    send.on_ack(FileAck {
        received_upto: 0,
        credit: 0,
    })
    .unwrap();
    assert_eq!(send.peer_credit(), 0, "评审 8：0 表示暂停，保持 0");
    assert_eq!(send.available(), 0);

    // 非块对齐的 received_upto 必须拒绝。
    let config = FileWindowConfig::with_block(1 << 20, 1 << 20, 8).unwrap();
    let mut send = FileSendWindow::new(config);
    send.next_chunk();
    send.next_chunk();
    assert!(
        send.on_ack(FileAck {
            received_upto: 1000,
            credit: 8,
        })
        .is_err(),
        "评审 8：普通窗口也要校验块对齐"
    );
}

#[test]
fn review_9_audio_buffer_is_bounded_and_survives_absurd_pts() {
    use aerlyn_wire::{AudioPacket, JitterBuffer, MAX_JITTER_PACKETS, MAX_PTS_SKEW_US};

    let mut buffer = JitterBuffer::new(50);
    for seq in 0..(MAX_JITTER_PACKETS as u32 + 100) {
        buffer.push(
            AudioPacket {
                seq,
                pts_us: u64::from(seq) * 10_000,
                data: vec![0u8; 4],
            },
            u64::from(seq) * 10_000,
        );
    }
    assert!(
        buffer.len() <= MAX_JITTER_PACKETS,
        "评审 9：抖动缓冲必须有上限，实际 {}",
        buffer.len()
    );

    // 一条 u64::MAX 的 PTS 不得 panic，也不得把播放时间推到无穷。
    let mut buffer = JitterBuffer::new(50);
    buffer.push(
        AudioPacket {
            seq: 1,
            pts_us: 0,
            data: vec![1; 4],
        },
        0,
    );
    buffer.push(
        AudioPacket {
            seq: 2,
            pts_us: u64::MAX,
            data: vec![2; 4],
        },
        10_000,
    );
    // 相对首包的偏移被夹到 MAX_PTS_SKEW_US，因此过了这个上限就能播。
    let far = 50_000 + MAX_PTS_SKEW_US + 1;
    assert!(buffer.pop(far).is_some(), "畸形 PTS 不得把包永久卡在队头");
}

#[test]
fn review_11_clock_baseline_ignores_outliers_and_can_reanchor() {
    use aerlyn_wire::ClockBaseline;

    let mut baseline = ClockBaseline::new();
    // 正常三帧：本地比远端快 10 ms。
    for i in 0..3 {
        baseline.observe(1_000_000 + i * 10_000, i * 10_000, 0);
    }
    let good = baseline.baseline_us().unwrap();
    // 一条极大的 ts_us 把 delta 拉到极负（旧实现会把基线永久拉过去）。
    let delta = baseline.observe(1_000_000, u64::MAX / 2, 5_000);
    assert!(delta < good, "返回值仍应是这条样本自己的 delta");
    assert_eq!(
        baseline.baseline_us().unwrap(),
        good,
        "评审 11：离群样本不得污染基线"
    );
    // 延迟读数不应被这条样本拉爆。
    assert_eq!(baseline.latency_us(1_000_000, 0), Some(0));
    // 显式重锚（§7.5）。
    baseline.reanchor();
    assert!(baseline.baseline_us().is_none());
    baseline.observe(2_000_000, 0, 6_000);
    assert_eq!(baseline.baseline_us(), Some(2_000_000));
}

#[test]
fn review_12_channel_numbers_are_consistent_on_read_and_write() {
    use aerlyn_wire::channel::{encode_frame, read_frame};
    use aerlyn_wire::CH_VIDEO;

    assert!(encode_frame(CH_VIDEO, 1, 0, b"x").is_ok());
    assert!(
        encode_frame(8, 1, 0, b"x").is_err(),
        "评审 12：写端也不得接受 ch8"
    );
    assert!(encode_frame(0, 1, 0, b"x").is_err());

    // 读端：构造一条 channel=8 的帧，必须被拒。
    let mut buf = vec![8u8];
    buf.extend_from_slice(&1u16.to_be_bytes());
    buf.extend_from_slice(&0u16.to_be_bytes());
    buf.extend_from_slice(&1u32.to_be_bytes());
    buf.push(b'x');
    use aerlyn_wire::MessageIo;
    let (mut writer, mut reader) = aerlyn_wire::memory::pair();
    writer.send(&buf).unwrap();
    assert!(
        read_frame(&mut reader).is_err(),
        "评审 12：读端也必须拒绝 ch8"
    );
}

#[test]
fn review_12_zero_block_size_does_not_panic() {
    use aerlyn_wire::{ClipWindowConfig, FileWindowConfig};

    // 字段是 pub 的，字面量可以绕过 `with_block`。
    let config = FileWindowConfig {
        size: 1 << 20,
        block_size: 0,
        credit: 8,
    };
    assert!(
        config.block_count() >= 1,
        "评审 12：block_size=0 不得触发 div_ceil(0)"
    );
    let mut clip = ClipWindowConfig::new(1, 1024).unwrap();
    clip.block_size = 0;
    assert_eq!(clip.size, 1024);
}
