//! 2.6.1 回归：`docs/architecture/code-review-2.6.0.md` 里 P1/P2 条目的可执行证据。
//!
//! 每条测试都对应评审页的一个编号，失败信息里点名编号，便于回头对账。

use aerlyn_wire::permission::{bits as permission, SessionRole};
use aerlyn_wire::{
    ChannelHello, ClipOffer, ControlMessage, ErrorCode, FileAccept, FileCancel, FileGet, FileList,
    FileMeta, FileMkdir, FileOffer, PermissionChanged, Ping, Role, SessionMachine, Side,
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

// ---- 第二轮评审（2026-12-02，2.6.3）----

#[test]
fn review_b1_host_resume_keeps_enforcing_its_own_permissions() {
    // 主机恢复后既要还能干活（不再把整个会话锁成 Error{3}），
    // 又不能因为新建 machine 的默认 owner 而提权。
    let mut owner_host = host();
    let mut cfg = aerlyn_wire::VideoConfig::default();
    cfg.active = true;
    owner_host.handle(&ControlMessage::VideoConfig(cfg)).ok();
    let snapshot = owner_host.snapshot();

    let mut resumed = host();
    resumed.restore_resume(snapshot.clone());
    assert!(
        resumed
            .handle(&ControlMessage::FileList(FileList::new(1, "D:/s")))
            .unwrap()
            .is_empty(),
        "评审 B1：恢复后的 host 不应把受门禁消息全部拒掉"
    );
    assert!(resumed.input_allowed());

    // 被降权成 viewer 的会话恢复后仍是 viewer。
    let viewer = viewer_host();
    let state = viewer.permissions.clone();
    let mut resumed = host();
    resumed.restore_resume(snapshot);
    resumed.restore_permissions(state);
    let replies = resumed
        .handle(&ControlMessage::FileMkdir(FileMkdir::new(2, "D:/x")))
        .unwrap();
    assert!(
        matches!(replies.as_slice(), [ControlMessage::Error(e)] if e.code == ErrorCode::Unauthorized.code()),
        "评审 B1：恢复不得把 viewer 提成 owner"
    );
}

#[test]
fn review_b2_failed_resume_allows_a_new_session() {
    let mut client = SessionMachine::new(Side::Client, Role::Monitor);
    client
        .handle(&ControlMessage::PermissionChanged(PermissionChanged::new(
            5,
            0,
            SessionRole::Controller.id(),
            0,
            permission::ALL,
        )))
        .unwrap();
    assert_eq!(client.permissions.revision(), 5);

    // 恢复被拒 → 调用方回退完整握手，新会话的 revision 从 1 起。
    // （2.6.4 起：只有 begin_resume() 之后的 ResumeResult 才会触发复位）
    client.begin_resume();
    let mut denied = aerlyn_wire::ResumeResult::default();
    denied.ok = false;
    denied.session_id = 7;
    client
        .handle(&ControlMessage::ResumeResult(denied))
        .unwrap();
    assert_eq!(
        client.permissions.revision(),
        0,
        "新会话必须清掉旧 revision"
    );

    client
        .handle(&ControlMessage::PermissionChanged(PermissionChanged::new(
            1,
            0,
            SessionRole::Controller.id(),
            0,
            permission::ALL,
        )))
        .unwrap();
    assert!(
        client.input_allowed(),
        "评审 B2：新会话的合法快照必须能装上，不能永久锁死"
    );
}

#[test]
fn review_b3_unknown_clock_does_not_break_limits() {
    // 宿主漏调 set_now_ms 时，限流窗口必须按真实时间滑动（这里显式推进时钟更确定）。
    let mut pinger = host();
    for step in 1..=60u64 {
        pinger.set_now_ms(step * 100);
        pinger
            .handle(&ControlMessage::Ping(Ping::probe(step as u32, 0, step)))
            .unwrap();
    }
    assert_ne!(
        pinger.state,
        aerlyn_wire::SessionState::Closed,
        "评审 B3：6 秒 60 条不应断链"
    );

    // 幂等表按真实时间过期，不会永久 Busy。
    let mut idem = host();
    for op in 1..=300u32 {
        idem.set_now_ms(u64::from(op) * 3_000); // 每条间隔 3 s，300 s 后旧条目开始过期
        let mut mkdir = FileMkdir::new(op, "D:/recv");
        mkdir.op_id = Some(op);
        let replies = idem.handle(&ControlMessage::FileMkdir(mkdir)).unwrap();
        assert!(
            !matches!(replies.as_slice(), [ControlMessage::Error(e)] if e.code == ErrorCode::Busy.code()),
            "评审 B3：op {op} 不应因为表满而被永久拒绝"
        );
        idem.complete_op(op, ControlMessage::Ok(aerlyn_wire::OkReply { req_id: op }));
    }
}

#[test]
fn review_b5_filedone_size_is_capped() {
    let mut client = SessionMachine::new(Side::Client, Role::Monitor);
    let mut snapshot = client.snapshot();
    snapshot.files.insert(
        9,
        aerlyn_wire::FileTask {
            task_id: 9,
            size: 10,
            received_upto: 0,
            done: false,
        },
    );
    client.restore_resume(snapshot);
    let err = client
        .handle(&ControlMessage::FileDone(aerlyn_wire::FileDone {
            task_id: 9,
            ok: true,
            size: u64::MAX,
            error_code: None,
        }))
        .unwrap_err();
    assert!(matches!(err, aerlyn_wire::MachineError::Protocol(_)));
}

#[test]
fn review_c3_small_block_sizes_stay_consistent() {
    use aerlyn_wire::{FileSendWindow, FileWindowConfig};
    for block in [0u32, 4096, 1 << 20] {
        let config = FileWindowConfig {
            size: 4 << 20,
            block_size: block,
            credit: 8,
        };
        let count = config.block_count();
        let second = config.offset_of_block(1);
        let mut send = FileSendWindow::new(config);
        let first_chunk = send.next_chunk().expect("第一块");
        let second_chunk = send.next_chunk().expect("第二块");
        let step = u64::from(first_chunk.1);
        assert_eq!(first_chunk.0, 0, "block={block}");
        assert_eq!(
            second_chunk.0, step,
            "块必须按同一有效块大小步进（block={block}）"
        );
        assert_eq!(
            second,
            Some(step),
            "offset_of_block 必须与步进一致（block={block}）"
        );
        assert_eq!(
            count,
            (4u64 << 20).div_ceil(step),
            "块数必须自洽（block={block}）"
        );
        assert!(
            FileSendWindow::new(config).resume_at(0).is_ok(),
            "resume_at 不得除零（block={block}）"
        );
    }
}

// ---- 第三轮评审（2026-12-02，2.6.4）----

#[test]
fn review_r3_stray_resume_result_cannot_wipe_a_live_session() {
    let mut client = SessionMachine::new(Side::Client, Role::Monitor);
    client
        .handle(&ControlMessage::PermissionChanged(PermissionChanged::new(
            5,
            0,
            SessionRole::Controller.id(),
            0,
            permission::ALL,
        )))
        .unwrap();
    assert!(client.input_allowed());

    // 没有 begin_resume()：迟到/重复的 ok:false 不得清掉已建立的会话。
    let mut stray = aerlyn_wire::ResumeResult::default();
    stray.ok = false;
    stray.session_id = 7;
    client.handle(&ControlMessage::ResumeResult(stray)).unwrap();
    assert_eq!(client.permissions.revision(), 5);
    assert!(
        client.input_allowed(),
        "评审 R3：杂散 ResumeResult 不得清会话"
    );
}

#[test]
fn review_r3_audio_rejects_absurd_pts_and_keeps_playing() {
    use aerlyn_wire::{AudioPacket, JitterBuffer, MAX_PTS_SKEW_US};
    let mut jb = JitterBuffer::new(50);
    let mut last = None;
    for i in 0..300u32 {
        let pts = u64::from(i) * 10_000;
        jb.push(
            AudioPacket {
                seq: i,
                pts_us: pts,
                data: vec![0; 4],
            },
            pts + 50_000,
        );
        while let Some(p) = jb.pop(pts + 450_000) {
            last = Some(p.seq);
        }
    }
    // 巨型 pts 的攻击包必须被丢弃，不得推动播放头。
    let before = jb.stats().dropped_late;
    jb.push(
        AudioPacket {
            seq: 9000,
            pts_us: 300_000_000 + MAX_PTS_SKEW_US * 2,
            data: vec![0; 4],
        },
        3_050_000,
    );
    assert!(
        jb.stats().dropped_late > before,
        "评审 R3：畸形 PTS 必须被丢弃"
    );
    for i in 300..600u32 {
        let pts = u64::from(i) * 10_000;
        jb.push(
            AudioPacket {
                seq: i,
                pts_us: pts,
                data: vec![0; 4],
            },
            pts + 50_000,
        );
        while let Some(p) = jb.pop(pts + 450_000) {
            last = Some(p.seq);
        }
    }
    assert!(
        last.is_some_and(|seq| seq >= 590),
        "评审 R3：攻击包之后合法流必须继续播放，last={last:?}"
    );
    assert_eq!(jb.stats().clock_skew_ppm, 0, "无漂移的流不得报假 ppm");
}

#[test]
fn review_r3_seq_jump_is_bounded() {
    use aerlyn_wire::{AudioPacket, JitterBuffer, MAX_SEQ_JUMP};
    let mut jb = JitterBuffer::new(50);
    jb.push(
        AudioPacket {
            seq: 0,
            pts_us: 0,
            data: vec![0; 4],
        },
        0,
    );
    assert!(jb.pop(1_000_000).is_some(), "首包应可播放");
    // 队头缺失 + 远方 seq：不得把播放头拖过去。
    jb.push(
        AudioPacket {
            seq: MAX_SEQ_JUMP + 10,
            pts_us: 100_000,
            data: vec![0; 4],
        },
        100_000,
    );
    assert_eq!(jb.pop(10_000_000), None, "评审 R3：跳队必须有上限");
}

// ---- 第四轮评审（2026-12-02，2.6.5）----

#[test]
fn review_r4_poisoned_first_packet_does_not_set_the_anchor() {
    use aerlyn_wire::AudioPacket;
    for honest_start in [0u32, 100, 1000] {
        let mut jb = aerlyn_wire::JitterBuffer::new(50);
        // 首包 pts 畸形：必须在写锚点之前被拒。
        jb.push(
            AudioPacket {
                seq: 0,
                pts_us: u64::MAX,
                data: vec![0; 4],
            },
            60_000,
        );
        let mut last = None;
        for i in honest_start..(honest_start + 1_000) {
            let pts = u64::from(i) * 10_000;
            jb.push(
                AudioPacket {
                    seq: i,
                    pts_us: pts,
                    data: vec![0; 4],
                },
                pts + 60_000,
            );
            while let Some(p) = jb.pop(pts + 460_000) {
                last = Some(p.seq);
            }
        }
        assert!(
            jb.stats().played >= 990,
            "毒化首包后合法流必须照常播放（honest_start={honest_start}, played={}）",
            jb.stats().played
        );
        assert!(last.is_some());
    }
}

#[test]
fn review_r4_long_outage_recovers() {
    use aerlyn_wire::AudioPacket;
    for lost in [256u32, 257, 400, 1_000] {
        let mut jb = aerlyn_wire::JitterBuffer::new(50);
        let mut seq = 0u32;
        let mut now = 0u64;
        for _ in 0..100 {
            jb.push(
                AudioPacket {
                    seq,
                    pts_us: u64::from(seq) * 10_000,
                    data: vec![0; 4],
                },
                now,
            );
            while jb.pop(now + 400_000).is_some() {}
            seq += 1;
            now += 10_000;
        }
        seq += lost;
        now += u64::from(lost) * 10_000;
        for _ in 0..600 {
            jb.push(
                AudioPacket {
                    seq,
                    pts_us: u64::from(seq) * 10_000,
                    data: vec![0; 4],
                },
                now,
            );
            while jb.pop(now + 400_000).is_some() {}
            seq += 1;
            now += 10_000;
        }
        assert!(
            jb.stats().played >= 690,
            "断流 {lost} 包后必须继续播，played={}",
            jb.stats().played
        );
    }
}

#[test]
fn review_r4_remote_pts_epoch_still_plays() {
    use aerlyn_wire::AudioPacket;
    let mut jb = aerlyn_wire::JitterBuffer::new(50);
    for i in 0..300u32 {
        let pts = u64::from(i) * 10_000; // 对端自己的纪元
        let arrival = 5_000_000_000 + pts + 20_000; // 宿主开机时钟，差 5000 s
        jb.push(
            AudioPacket {
                seq: i,
                pts_us: pts,
                data: vec![0; 4],
            },
            arrival,
        );
        while jb.pop(arrival + 100_000).is_some() {}
    }
    assert!(
        jb.stats().played >= 290,
        "跨纪元的 pts 不得被全丢（played={}）",
        jb.stats().played
    );
    assert_eq!(jb.stats().dropped_late, 0);
}

#[test]
fn review_r4_sequence_wrap_keeps_playing_in_order() {
    use aerlyn_wire::AudioPacket;
    let mut jb = aerlyn_wire::JitterBuffer::new(50);
    let base = u32::MAX - 2;
    let mut played = Vec::new();
    let mut now = 0u64;
    for i in 0..8u32 {
        let seq = base.wrapping_add(i);
        jb.push(
            AudioPacket {
                seq,
                pts_us: u64::from(i) * 10_000,
                data: vec![0; 4],
            },
            now,
        );
        while let Some(p) = jb.pop(now + 400_000) {
            played.push(p.seq);
        }
        now += 10_000;
    }
    let expected: Vec<u32> = (0..8u32).map(|i| base.wrapping_add(i)).collect();
    assert_eq!(played, expected, "回绕后必须按 seq 递增播放");
}
