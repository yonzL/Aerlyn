//! 2.2.0 验收：输入扩展、显示模式回执、剪贴板来源/预算、侧效幂等与路径边界。

use aerlyn_wire::control::clip_format;
use aerlyn_wire::permission::{bits as permission, PermissionSet, SessionRole};
use aerlyn_wire::{
    Admit, ClipBudget, ControlMessage, DisplayMode, DisplayModeResult, ErrorCode, FileMkdir,
    InputBatch, InputEvent, InputQueue, KeyboardLayout, OkReply, Role, SessionMachine, Side,
};

fn host() -> SessionMachine {
    SessionMachine::new(Side::Host, Role::Control)
}

fn client() -> SessionMachine {
    SessionMachine::new(Side::Client, Role::Monitor)
}

#[test]
fn ime_and_pen_batches_survive_the_input_plane() {
    let batch = InputBatch {
        seq: 1,
        ts_us: 10,
        monitor: 0,
        events: vec![
            InputEvent::ImePreedit {
                text: "かな".into(),
            },
            InputEvent::ImeCommit {
                text: "仮名".into(),
            },
            InputEvent::Pen {
                id: 1,
                phase: aerlyn_wire::input_phase::DOWN,
                x: 10,
                y: 20,
                pressure: 30_000,
                tilt_x: 100,
                tilt_y: -100,
                buttons: 0,
            },
        ],
    };
    let bytes = batch.encode().unwrap();
    assert_eq!(InputBatch::decode(&bytes).unwrap(), batch);
    assert!(batch.events.iter().all(|e| e.required_feature().is_some()));
}

#[test]
fn queue_overflow_releases_pressed_state_before_reporting() {
    let mut queue = InputQueue::new(1);
    queue.push(InputEvent::Key {
        vk: 65,
        scan: 0,
        chr: 97,
        mods: 0,
        down: true,
    });
    let result = queue.push(InputEvent::Wheel {
        delta: 120,
        pan: 0,
        x: 0,
        y: 0,
    });
    assert!(result.overflowed);
    assert_eq!(result.releases.len(), 1);
    assert!(matches!(
        result.releases[0],
        InputEvent::Key {
            down: false,
            vk: 65,
            ..
        }
    ));
}

#[test]
fn display_mode_requires_a_matching_display_key() {
    let mut host_machine = host();
    let request = DisplayMode::new(7, 0xAABB, 1920, 1080, 60, 100);
    assert!(host_machine
        .handle(&ControlMessage::DisplayMode(request))
        .unwrap()
        .is_empty());
    assert_eq!(host_machine.display_modes[&0xAABB], request);

    // 越界取值在入口就被拒。
    let mut bad = DisplayMode::new(8, 0xAABB, 100, 100, 60, 100);
    bad.scale = 10;
    assert!(host_machine
        .handle(&ControlMessage::DisplayMode(bad))
        .is_err());
    // display_key = 0 不得用于模式请求。
    assert!(host_machine
        .handle(&ControlMessage::DisplayMode(DisplayMode::new(
            9, 0, 100, 100, 60, 100
        )))
        .is_err());

    // 客户端收到回执：display_key 不匹配即拒绝。
    let mut client_machine = client();
    client_machine.note_display_mode_request(request);
    let wrong = DisplayModeResult::new(
        &DisplayMode::new(7, 0xCCDD, 1920, 1080, 60, 100),
        true,
        1920,
        1080,
        60,
        100,
    );
    assert!(client_machine
        .handle(&ControlMessage::DisplayModeResult(wrong))
        .is_err());
    let right = DisplayModeResult::new(&request, true, 1920, 1080, 60, 100);
    client_machine
        .handle(&ControlMessage::DisplayModeResult(right))
        .unwrap();
    assert_eq!(client_machine.display_mode_results[&0xAABB], right);
}

#[test]
fn keyboard_layout_is_validated_and_stored() {
    let mut host_machine = host();
    host_machine
        .handle(&ControlMessage::KeyboardLayout(KeyboardLayout::new(
            1, "de-DE",
        )))
        .unwrap();
    assert_eq!(
        host_machine.keyboard_layout.as_ref().unwrap().layout,
        "de-DE"
    );
    let mut bad = KeyboardLayout::new(2, "de DE; rm -rf");
    bad.variant = String::new();
    assert!(bad.validate().is_err());
    assert!(host_machine
        .handle(&ControlMessage::KeyboardLayout(bad))
        .is_err());
}

#[test]
fn clipboard_origin_suppresses_echo_and_budget_is_session_wide() {
    let mut client_machine = client();
    client_machine
        .handle(&ControlMessage::PermissionChanged(
            aerlyn_wire::PermissionChanged::new(1, 0, SessionRole::Owner.id(), 0, permission::ALL),
        ))
        .unwrap();

    let item = |size: u32| aerlyn_wire::control::ClipItem {
        format: clip_format::TEXT,
        size,
        sha256_prefix: Vec::new(),
    };

    // 来自对端注入的内容不回送。
    let mut peer = aerlyn_wire::ClipOffer::new(1, 2);
    peer.items.push(item(1024));
    peer.origin = aerlyn_wire::control::clip_origin::PEER;
    assert!(!peer.should_echo_back());
    peer.origin = aerlyn_wire::control::clip_origin::LOCAL;
    assert!(peer.should_echo_back());

    // 四个 16 MiB 条目占满会话预算，第五条即使很小也拒绝。
    for seq in 10..14 {
        let mut offer = aerlyn_wire::ClipOffer::new(seq, 1);
        offer.items.push(item(16 << 20));
        assert!(client_machine
            .handle(&ControlMessage::ClipOffer(offer))
            .unwrap()
            .is_empty());
    }
    let mut fifth = aerlyn_wire::ClipOffer::new(14, 1);
    fifth.items.push(item(1));
    let replies = client_machine
        .handle(&ControlMessage::ClipOffer(fifth))
        .unwrap();
    assert!(matches!(
        replies.as_slice(),
        [ControlMessage::Error(e)] if e.code == ErrorCode::ClipboardTooLarge.code()
    ));
    assert_eq!(client_machine.clip_budget.used(), 64 << 20);

    // 预算只由 `ClipDone`（或宿主超时）释放，新 seq 不释放旧条目。
    client_machine
        .handle(&ControlMessage::ClipDone(aerlyn_wire::ClipDone { seq: 13 }))
        .unwrap();
    assert_eq!(client_machine.clip_budget.used(), 48 << 20);

    let _ = ClipBudget::default();
}

#[test]
fn side_effect_replay_returns_the_first_result() {
    let mut host_machine = host();
    let mut mkdir = FileMkdir::new(21, "D:/recv");
    mkdir.op_id = Some(5);
    assert!(host_machine
        .handle(&ControlMessage::FileMkdir(mkdir.clone()))
        .unwrap()
        .is_empty());

    // 首次尚未出结果：可能已生效。
    let pending = host_machine
        .handle(&ControlMessage::FileMkdir(mkdir.clone()))
        .unwrap();
    assert!(matches!(
        pending.as_slice(),
        [ControlMessage::Error(e)] if e.code == ErrorCode::OutcomeUnknown.code()
    ));

    host_machine.complete_op(5, ControlMessage::Ok(OkReply { req_id: 21 }));
    let replay = host_machine
        .handle(&ControlMessage::FileMkdir(mkdir))
        .unwrap();
    assert_eq!(
        replay,
        vec![ControlMessage::Ok(OkReply { req_id: 21 })],
        "重放必须回首次结果而不是再执行一次"
    );
    assert_eq!(host_machine.idempotency.len(), 1);
}

#[test]
fn path_escapes_are_rejected_at_the_entry() {
    let mut host_machine = host();
    let mut mkdir = FileMkdir::new(1, "D:/recv/../secret");
    mkdir.op_id = None;
    assert!(host_machine
        .handle(&ControlMessage::FileMkdir(mkdir))
        .is_err());

    let mut list = aerlyn_wire::FileList::new(2, "D:/share");
    list.dir = "D:/share\0x".into();
    assert!(host_machine
        .handle(&ControlMessage::FileList(list))
        .is_err());
    // 合法路径仍然通过。
    assert!(host_machine
        .handle(&ControlMessage::FileList(aerlyn_wire::FileList::new(
            3, "D:/share"
        )))
        .unwrap()
        .is_empty());
    let _ = PermissionSet::NONE;
}

#[test]
fn idempotency_replay_is_bounded() {
    let mut table = aerlyn_wire::IdempotencyTable::new(1_000, 1);
    assert_eq!(table.admit(1, 0), Admit::Fresh);
    table.complete(1, 0, ControlMessage::Ok(OkReply { req_id: 1 }));
    assert_eq!(table.admit(2, 1), Admit::Full);
}
