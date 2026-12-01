//! 2.0.0 公开类型的可演进性契约。
//!
//! 这两条外部视角的事实由本文件锁定：
//!
//! 1. 路线图 §4.2 的 A 清单里每个类型都能在**仓库外**构造（`Default` 或构造器），
//!    下游不需要结构体字面量；
//! 2. `ControlMessage` / `ErrorCode` / `ErrorClass` 都能用通配分支匹配，
//!    新增变体不会让下游编译失败。
//!
//! 编译失败侧的证据在 `tests/compile_fail_check.rs`（`#[non_exhaustive]` 生效）。

use aerlyn_wire::{
    ClientConfig, ClipAccept, ClipAck, ClipData, ClipDataHeader, ClipOffer, CodecConfig,
    ControlMessage, DisplayChanged, DisplayInfo, DisplayList, ErrorClass, ErrorCode, ErrorInfo,
    FileAccept, FileCancel, FileDelete, FileGet, FileList, FileMkdir, FileOffer, FileRename,
    Hello, HostStats, InputConfig, InputState, InputStatus, Ping, Pong, PreviewSubscription,
    PrivacyState, ResumeResult, SendCad, ServerConfig, VideoAdjusted, VideoConfig, VideoReady,
    Welcome,
};

/// A 清单的每一个类型都必须能从这里构造出来；漏掉一个类型时本测试不会失败，
/// 但 `tests/compile_fail/` 的样例与 `docs/design/api-migration-2.0.md` 的清单会。
#[test]
fn every_listed_type_is_constructible_from_outside() {
    let messages = vec![
        ControlMessage::Ping(Ping::new(1, 0)),
        ControlMessage::Hello(Hello::new(400, vec![1; 32], 0)),
        ControlMessage::Welcome(Welcome::new(400, 0, 7, vec![2; 32])),
        ControlMessage::ResumeResult(ResumeResult::default()),
        ControlMessage::VideoConfig(VideoConfig::default()),
        ControlMessage::VideoReady(VideoReady::default()),
        ControlMessage::VideoAdjusted(VideoAdjusted::default()),
        ControlMessage::CodecConfig(CodecConfig::default()),
        ControlMessage::FileOffer(FileOffer::new(1, "D:/recv", "a.bin", 10)),
        ControlMessage::FileAccept(FileAccept::new(1)),
        ControlMessage::FileGet(FileGet::new(2, "D:/share", "b.bin")),
        ControlMessage::FileList(FileList::new(3, "D:/share")),
        ControlMessage::FileCancel(FileCancel::new(4)),
        ControlMessage::FileMkdir(FileMkdir::new(5, "D:/recv")),
        ControlMessage::FileDelete(FileDelete::new(6, "D:/recv", "a.bin")),
        ControlMessage::FileRename(FileRename::new(7, "D:/recv", "a.bin", "b.bin")),
        ControlMessage::ClipOffer(ClipOffer::new(8, 1)),
        ControlMessage::ClipAccept(ClipAccept::default()),
        ControlMessage::DisplayList(DisplayList::default()),
        ControlMessage::DisplayChanged(DisplayChanged::default()),
        ControlMessage::InputConfig(InputConfig::new(9)),
        ControlMessage::InputState(InputState::default()),
        ControlMessage::InputStatus(InputStatus::default()),
        ControlMessage::SendCad(SendCad::default()),
        ControlMessage::PreviewSubscription(PreviewSubscription::default()),
        ControlMessage::PrivacyState(PrivacyState::default()),
        ControlMessage::Pong(Pong::new(1, 0, 0)),
        ControlMessage::HostStats(HostStats::default()),
    ];
    // 每条都能往返 JSON；未知 type 的保留行为不依赖 A 清单。
    for message in &messages {
        let json = message.to_json().unwrap();
        assert_eq!(ControlMessage::from_json(&json).unwrap(), *message);
    }

    // 非 control 的 A 清单类型。
    let _ = ClientConfig::default();
    let _ = ServerConfig::default();
    let _ = ErrorInfo::default();
    let _ = DisplayInfo::new(0, 0, 0, 1920, 1080);
    let _ = ClipData::new(
        ClipDataHeader {
            seq: 0,
            format: 0,
            offset: 0,
        },
        vec![1],
    );
    let _ = ClipAck::new(0, 0, 4);
    let _ = ErrorCode::Unauthorized;
    let _ = ErrorClass::NeedsUser;
}

/// 下游的 `match` 必须带通配分支；这里就是下游写法。
#[test]
fn downstream_matches_need_only_a_wildcard() {
    let code = ErrorCode::from_code(9999);
    let classified = match code {
        Some(ErrorCode::Unauthorized) => "unauthorized",
        Some(other) => other.name(),
        None => "unknown",
    };
    assert_eq!(classified, "unknown");

    let class = ErrorClass::NeedsUser;
    let label = match class {
        ErrorClass::RetryableTransport => "transport",
        ErrorClass::Retryable => "retryable",
        ErrorClass::NeedsUser => "needs-user",
        _ => "future-class",
    };
    assert_eq!(label, "needs-user");

    let msg = ControlMessage::Ping(Ping::new(1, 2));
    let name = match &msg {
        ControlMessage::Ping(_) => "ping",
        _ => "other",
    };
    assert_eq!(name, "ping");
}

/// `Default` 的缺省值必须与线上的 serde 缺省一致，否则下游用 `Default` 构造的
/// 消息和省略字段解析出来的消息会不一致。
#[test]
fn defaults_agree_with_serde_defaults() {
    let offer: FileOffer =
        serde_json::from_str(r#"{"task_id":1,"dir":"d","name":"n","size":2}"#).unwrap();
    assert_eq!(offer.block_size, FileOffer::default().block_size);
    assert_eq!(offer.credit, FileOffer::default().credit);
    assert_eq!(offer.conflict, FileOffer::default().conflict);

    let list: FileList = serde_json::from_str(r#"{"task_id":1,"dir":"d"}"#).unwrap();
    assert_eq!(list.limit, FileList::default().limit);

    let input: InputConfig = serde_json::from_str(r#"{"req_id":1}"#).unwrap();
    assert_eq!(input.enabled, InputConfig::default().enabled);
    assert_eq!(input.keyboard, InputConfig::default().keyboard);

    let display: DisplayInfo =
        serde_json::from_str(r#"{"id":0,"x":0,"y":0,"w":1,"h":1}"#).unwrap();
    assert_eq!(display.scale, DisplayInfo::default().scale);
}
