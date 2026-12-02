//! 2.1.0 会话权限的验收用例：角色 × 权限矩阵、入口强制、revision 单调、
//! 恢复快照门禁与审计。

use aerlyn_wire::permission::{bits as permission, PermissionSet, SessionRole};
use aerlyn_wire::{
    AudioStart, AuditEvent, ClipOffer, ControlMessage, ErrorCode, FileList, FileMkdir,
    PermissionChanged, Role, SendCad, SessionMachine, Side,
};

fn host_with(role: SessionRole) -> SessionMachine {
    let mut host = SessionMachine::new(Side::Host, Role::Control);
    host.change_permissions(role, role.default_permissions(), 0);
    host
}

fn client_with(role: SessionRole) -> SessionMachine {
    let mut client = SessionMachine::new(Side::Client, Role::Control);
    client
        .handle(&ControlMessage::PermissionChanged(PermissionChanged::new(
            1,
            0,
            role.id(),
            0,
            role.default_permissions().bits(),
        )))
        .unwrap();
    client
}

fn reply_code(replies: &[ControlMessage]) -> Option<u16> {
    replies.iter().find_map(|m| match m {
        ControlMessage::Error(e) => Some(e.code),
        _ => None,
    })
}

#[test]
fn viewer_is_denied_every_side_effect_but_keeps_read_permissions() {
    let mut host = host_with(SessionRole::Viewer);

    // FILE_WRITE 被拒，且 req_id 原样带回。
    let replies = host
        .handle(&ControlMessage::FileMkdir(FileMkdir::new(21, "D:/recv")))
        .unwrap();
    assert_eq!(reply_code(&replies), Some(ErrorCode::Unauthorized.code()));
    match &replies[0] {
        ControlMessage::Error(e) => {
            assert_eq!(e.req_id, 21);
            assert_eq!(e.class(), Some(aerlyn_wire::ErrorClass::NeedsUser));
        }
        other => panic!("expected Error, got {other:?}"),
    }
    assert!(!host.files.contains_key(&21));

    // INPUT 被拒。
    let replies = host
        .handle(&ControlMessage::SendCad(SendCad::default()))
        .unwrap();
    assert_eq!(reply_code(&replies), Some(3));

    // CLIPBOARD_WRITE 被拒。
    let mut offer = ClipOffer::new(5, 2);
    offer.items.push(aerlyn_wire::control::ClipItem {
        format: aerlyn_wire::control::clip_format::TEXT,
        size: 4,
        sha256_prefix: Vec::new(),
    });
    let replies = host.handle(&ControlMessage::ClipOffer(offer)).unwrap();
    assert_eq!(reply_code(&replies), Some(3));

    // FILE_READ / AUDIO 仍可读。
    assert!(host
        .handle(&ControlMessage::FileList(FileList::new(22, "D:/share")))
        .unwrap()
        .is_empty());
    assert!(host.files.contains_key(&22));
    assert!(host
        .handle(&ControlMessage::AudioStart(AudioStart {
            codec: 0,
            rate: 48_000,
            ch: 2,
            frame_ms: 10,
        }))
        .unwrap()
        .is_empty());
}

#[test]
fn controller_and_owner_may_write() {
    for role in [SessionRole::Owner, SessionRole::Controller] {
        let mut host = host_with(role);
        let replies = host
            .handle(&ControlMessage::FileMkdir(FileMkdir::new(3, "D:/recv")))
            .unwrap();
        assert!(
            reply_code(&replies).is_none(),
            "{role:?} 应被允许写文件，实际 {replies:?}"
        );
    }
}

#[test]
fn denied_messages_are_audited() {
    let mut host = host_with(SessionRole::Viewer);
    host.handle(&ControlMessage::SendCad(SendCad::default()))
        .unwrap();
    let denied = host
        .audit
        .iter()
        .filter(|e| matches!(e, AuditEvent::Denied { .. }))
        .count();
    assert_eq!(denied, 1);
}

#[test]
fn client_applies_permission_changes_monotonically() {
    let mut client = SessionMachine::new(Side::Client, Role::Monitor);
    assert!(!client.input_allowed());
    assert_eq!(
        client.check_input(),
        Err(aerlyn_wire::permission::denied_info())
    );

    client
        .handle(&ControlMessage::PermissionChanged(PermissionChanged::new(
            2,
            7,
            SessionRole::Controller.id(),
            0,
            permission::ALL,
        )))
        .unwrap();
    assert!(client.input_allowed());
    assert_eq!(client.check_input(), Ok(()));

    // 重放同一 revision：状态不回退，也不重新应用。
    client
        .handle(&ControlMessage::PermissionChanged(PermissionChanged::new(
            2,
            7,
            SessionRole::Viewer.id(),
            permission::ALL,
            permission::FILE_READ,
        )))
        .unwrap();
    assert!(client.input_allowed(), "重放不得回退权限");
    assert_eq!(
        client.permissions.role(),
        SessionRole::Controller,
        "重放不得改角色"
    );

    // 漂移：before 与本端不符时不应用。
    client
        .handle(&ControlMessage::PermissionChanged(PermissionChanged::new(
            3,
            7,
            SessionRole::Viewer.id(),
            permission::INPUT,
            permission::FILE_READ,
        )))
        .unwrap();
    assert_eq!(client.permissions.revision(), 2);
    assert!(client.input_allowed());

    // 正常前进。
    client
        .handle(&ControlMessage::PermissionChanged(PermissionChanged::new(
            3,
            7,
            SessionRole::Viewer.id(),
            permission::ALL,
            permission::FILE_READ,
        )))
        .unwrap();
    assert_eq!(client.permissions.revision(), 3);
    assert!(!client.input_allowed());
}

#[test]
fn invalid_permission_change_is_rejected_at_the_wire_level() {
    let mut client = SessionMachine::new(Side::Client, Role::Monitor);
    for bad in [
        PermissionChanged::new(1, 0, 9, 0, permission::INPUT),
        PermissionChanged::new(1, 0, SessionRole::Viewer.id(), 0, 0),
    ] {
        assert!(client
            .handle(&ControlMessage::PermissionChanged(bad))
            .is_err());
    }
    assert_eq!(client.permissions.revision(), 0);
}

#[test]
fn host_side_never_accepts_permission_changed_from_a_client() {
    let mut host = SessionMachine::new(Side::Host, Role::Control);
    let err = host
        .handle(&ControlMessage::PermissionChanged(PermissionChanged::new(
            9,
            1,
            SessionRole::Owner.id(),
            0,
            permission::ALL,
        )))
        .unwrap_err();
    assert!(matches!(
        err,
        aerlyn_wire::MachineError::WrongDirection { .. }
    ));
}

#[test]
fn resume_without_permission_snapshot_is_rejected() {
    let mut client = client_with(SessionRole::Controller);
    assert!(client.input_allowed());

    let mut result = aerlyn_wire::ResumeResult::default();
    result.ok = true;
    result.session_id = 42;
    // 主机没带快照：客户端必须以 Unauthorized 拒绝恢复，并回到「快照未知」。
    assert_eq!(
        client.check_resume_permissions(&result),
        Err(aerlyn_wire::permission::denied_info())
    );
    assert!(!client.input_allowed());

    // 带可用快照 revision 时才允许继续；但快照本身到达前仍不得注入。
    let mut client = client_with(SessionRole::Controller);
    result.permission_revision = client.permissions.revision();
    assert_eq!(client.check_resume_permissions(&result), Ok(()));
    assert!(
        !client.input_allowed(),
        "门禁通过后仍需等主机重发快照，否则旧权限会继续生效"
    );

    // 主机重发**同一 revision** 的快照：必须能装上并解锁注入。
    let revision = client.permissions.revision();
    let snapshot = ControlMessage::PermissionChanged(aerlyn_wire::PermissionChanged::new(
        revision,
        0,
        SessionRole::Controller.id(),
        client.permissions.set().bits(),
        client.permissions.set().bits(),
    ));
    client.handle(&snapshot).unwrap();
    assert!(client.input_allowed(), "同一 revision 的快照必须能解除锁定");
    assert_eq!(client.permissions.revision(), revision);

    // 主机侧恢复后要发的快照就是这一条。
    let mut host = SessionMachine::new(Side::Host, Role::Control);
    host.change_permissions(
        SessionRole::Controller,
        SessionRole::Controller.default_permissions(),
        0,
    );
    let Some(ControlMessage::PermissionChanged(pending)) = host.permission_snapshot() else {
        panic!("host 必须能重发权限快照");
    };
    assert_eq!(pending.revision, host.permissions.revision());
    assert_eq!(pending.before, pending.after);
}

#[test]
fn control_owner_transfer_is_audited() {
    let mut client = SessionMachine::new(Side::Client, Role::Monitor);
    client
        .handle(&ControlMessage::ControlOwner(aerlyn_wire::ControlOwner {
            owner: 8,
            since_ms: 1,
        }))
        .unwrap();
    let events: Vec<&AuditEvent> = client.audit.iter().collect();
    assert!(matches!(
        events.as_slice(),
        [AuditEvent::ControlOwnerChanged { from: None, to: 8 }]
    ));
    client
        .handle(&ControlMessage::ControlOwner(aerlyn_wire::ControlOwner {
            owner: 9,
            since_ms: 2,
        }))
        .unwrap();
    assert!(matches!(
        client.audit.iter().last(),
        Some(AuditEvent::ControlOwnerChanged {
            from: Some(8),
            to: 9
        })
    ));
}

#[test]
fn host_change_broadcast_carries_revision_and_sets() {
    let mut host = SessionMachine::new(Side::Host, Role::Control);
    let before = host.permissions.set();
    let msg = host.change_permissions(
        SessionRole::Viewer,
        SessionRole::Viewer.default_permissions(),
        42,
    );
    let ControlMessage::PermissionChanged(change) = msg else {
        panic!("expected PermissionChanged");
    };
    assert_eq!(change.revision, 2);
    assert_eq!(change.before, before.bits());
    assert_eq!(
        change.after,
        SessionRole::Viewer.default_permissions().bits()
    );
    assert_eq!(change.actor, 42);
    assert_eq!(host.permissions.revision(), 2);
    assert_eq!(
        host.permissions.set(),
        PermissionSet::from_bits(change.after)
    );
    // 变更本身也进审计。
    assert!(host
        .audit
        .iter()
        .any(|e| matches!(e, AuditEvent::PermissionChanged { revision: 2, .. })));
}

#[test]
fn too_many_attempts_is_a_needs_user_error_with_retry_after() {
    let info = aerlyn_wire::ErrorInfo::with_retry_after(ErrorCode::TooManyAttempts, 1_500);
    assert_eq!(info.code, 14);
    assert_eq!(info.class, aerlyn_wire::ErrorClass::NeedsUser.id());
    assert_eq!(info.retry_after_ms, 1_500);
    assert_eq!(
        ErrorCode::from_code(14),
        Some(ErrorCode::TooManyAttempts),
        "新错误码必须可在错误码表内往返"
    );
}
