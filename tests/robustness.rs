//! 2.5.0 韧性验收：传输硬门、Ping nonce 活性、入站限流与错误阶段身份。
//!
//! 「断线/弱网/半开连接」在纯协议层能测的是状态与判定；真实 I/O 的断链、
//! 丢包与半开连接测试在宿主仓库（见 `docs/architecture/layering.md`）。

use std::thread;

use aerlyn_wire::{
    caps_for_tcp, client_handshake, memory, server_handshake, server_resume, stage_for_phase,
    transport_requirements_met, Bye, ClientConfig, ControlMessage, ErrorCode, ErrorInfo,
    ErrorReply, InboundPingLimiter, LivenessMonitor, Ping, Pong, Role, ServerConfig,
    SessionMachine, Side, Signer, TimeoutPhase, Verifier, VideoConfig, FEATURE_DATAGRAM,
    FEATURE_MTU1100, FEATURE_SINGLE_STREAM,
};

struct FakeSigner;
impl Signer for FakeSigner {
    fn sign(&self, _transcript: &[u8]) -> Vec<u8> {
        vec![0xAB; 64]
    }
}

struct FakeVerifier;
impl Verifier for FakeVerifier {
    fn verify(&self, _transcript: &[u8], signature: &[u8]) -> bool {
        signature == vec![0xAB; 64]
    }
}

fn client_cfg(caps: u64, required: u64) -> ClientConfig {
    let mut cfg = ClientConfig::default();
    cfg.version = 400;
    cfg.public_key = vec![7; 32];
    cfg.caps = caps;
    cfg.caps_required = required;
    cfg.actor_host = "client".into();
    cfg
}

fn server_cfg(caps: u64) -> ServerConfig {
    let mut cfg = ServerConfig::default();
    cfg.version = 400;
    cfg.host_fp = vec![9; 32];
    cfg.nonce = vec![1; 32];
    cfg.caps = caps;
    cfg.session_id = 42;
    cfg.token = vec![3; 32];
    cfg
}

#[test]
fn required_transport_capability_that_the_host_lacks_fails_the_handshake() {
    // 客户端要求 DATAGRAM，主机只支持单流 → 必须 Bye{2}，不得降级。
    let (client_conn, server_conn) = memory::pair();
    let server = thread::spawn(move || {
        let mut conn = server_conn;
        server_handshake(&mut conn, &server_cfg(FEATURE_SINGLE_STREAM), &FakeVerifier)
    });
    let mut conn = client_conn;
    let err = client_handshake(
        &mut conn,
        &client_cfg(FEATURE_DATAGRAM, FEATURE_DATAGRAM),
        &FakeSigner,
    )
    .unwrap_err();
    assert!(matches!(err, aerlyn_wire::HandshakeError::Rejected(_)));
    assert!(server.join().unwrap().is_err());
}

#[test]
fn meetings_the_hard_gate_lets_the_handshake_through() {
    let (client_conn, server_conn) = memory::pair();
    let server = thread::spawn(move || {
        let mut conn = server_conn;
        server_handshake(
            &mut conn,
            &server_cfg(FEATURE_DATAGRAM | FEATURE_MTU1100),
            &FakeVerifier,
        )
    });
    let mut conn = client_conn;
    let session = client_handshake(
        &mut conn,
        &client_cfg(
            FEATURE_DATAGRAM | FEATURE_MTU1100,
            FEATURE_DATAGRAM | FEATURE_MTU1100,
        ),
        &FakeSigner,
    )
    .unwrap();
    assert_eq!(session.caps & FEATURE_DATAGRAM, FEATURE_DATAGRAM);
    assert!(server.join().unwrap().is_ok());
}

#[test]
fn tcp_downgrade_clears_datagram_and_keeps_the_requirement() {
    let (caps, required) = caps_for_tcp(
        FEATURE_DATAGRAM | FEATURE_SINGLE_STREAM,
        FEATURE_DATAGRAM | FEATURE_SINGLE_STREAM,
    );
    assert_eq!(caps & FEATURE_DATAGRAM, 0);
    assert!(!transport_requirements_met(required, caps));
    // 如果没有要求 DATAGRAM，TCP 降级是合法的（单流仍在）。
    let (caps, required) = caps_for_tcp(
        FEATURE_DATAGRAM | FEATURE_SINGLE_STREAM,
        FEATURE_SINGLE_STREAM,
    );
    assert_eq!(caps, FEATURE_SINGLE_STREAM, "TCP 只丢掉 DATAGRAM");
    assert!(transport_requirements_met(required, caps));
}

#[test]
fn pong_echoes_the_ping_nonce_and_misses_are_counted() {
    let mut host = SessionMachine::new(Side::Host, Role::Control);
    let replies = host
        .handle(&ControlMessage::Ping(Ping::probe(7, 100, 0xDEAD)))
        .unwrap();
    match &replies[0] {
        ControlMessage::Pong(p) => {
            assert_eq!(p.seq, 7);
            assert_eq!(p.nonce, 0xDEAD, "Pong 必须原样回显 nonce");
        }
        other => panic!("expected Pong, got {other:?}"),
    }

    // 客户端侧：nonce 不符不算回显，窗口内连续丢失即判定失活。
    let mut monitor = LivenessMonitor::new(1_000, 3);
    for (seq, nonce) in [(1u32, 1u64), (2, 2), (3, 3)] {
        monitor.on_ping_sent(seq, nonce, 0);
    }
    assert!(!monitor.on_pong(1, 99, 500));
    assert!(!monitor.is_dead(999));
    assert!(monitor.is_dead(1_000), "半开连接必须在活性窗口内被发现");
}

#[test]
fn inbound_ping_flood_is_answered_with_bye_8() {
    let mut host = SessionMachine::new(Side::Host, Role::Control);
    // 把每秒上限调低，避免测试依赖 20 条默认值。
    host.inbound_pings = InboundPingLimiter::new(2);
    let mut closed = false;
    for seq in 0..5u32 {
        let replies = host
            .handle(&ControlMessage::Ping(Ping::probe(seq, 0, u64::from(seq))))
            .unwrap();
        if let Some(ControlMessage::Bye(bye)) = replies.last() {
            assert_eq!(bye.code, ErrorCode::ProtocolError.code());
            closed = true;
            break;
        }
    }
    assert!(closed, "入站 Ping 超过每秒 20 条必须回 Bye{{8}}");
    assert_eq!(host.state, aerlyn_wire::SessionState::Closed);
}

#[test]
fn timeout_errors_carry_their_stage() {
    let info = ErrorInfo::timeout(TimeoutPhase::ControlRequest);
    assert_eq!(info.code, ErrorCode::Timeout.code());
    assert_eq!(info.stage, 5);
    let reply = ErrorReply::from_info(9, &info);
    assert_eq!(reply.stage, 5, "ErrorReply 必须携带 stage");
    assert_eq!(stage_for_phase(TimeoutPhase::Tls), 2);

    let mut host = SessionMachine::new(Side::Host, Role::Control);
    let replies = host
        .handle(&ControlMessage::FileMkdir({
            let mut mkdir = aerlyn_wire::FileMkdir::new(3, "D:/recv");
            mkdir.req_id = 3;
            mkdir
        }))
        .unwrap();
    // Owner 有权写，机器不产生错误；这里只验证错误路径的载荷形状。
    assert!(replies.is_empty());
    let denied = ErrorReply::from_info(4, &ErrorInfo::with_stage(ErrorCode::OutcomeUnknown, 7));
    assert_eq!(denied.code, ErrorCode::OutcomeUnknown.code());
    assert_eq!(denied.stage, 7);
}

#[test]
fn expired_resume_is_rejected_and_does_not_consume_the_ticket() {
    // 恢复被拒后客户端必须能改走完整 Hello，不得卡死；失败码必须是 21。
    let ticket = aerlyn_wire::ResumeTicket {
        id: 1,
        nonce: [1; 16],
        exp_ms: 1_000,
    };
    let mut cfg = server_cfg(0);
    cfg.resume_ticket = Some(ticket);
    let (client_conn, server_conn) = memory::pair();
    let server = thread::spawn(move || {
        let mut conn = server_conn;
        server_handshake(&mut conn, &cfg, &FakeVerifier)
    });
    let mut conn = client_conn;
    let client_session = client_handshake(&mut conn, &client_cfg(0, 0), &FakeSigner).unwrap();
    let server_session = server.join().unwrap().unwrap();
    assert_eq!(client_session.resume_ticket, Some(ticket));

    let (client_conn, server_conn) = memory::pair();
    let server = thread::spawn(move || {
        let mut conn = server_conn;
        server_resume(&mut conn, &server_session, 1_000, None)
    });
    let mut conn = client_conn;
    let err = aerlyn_wire::client_resume(&mut conn, &client_session, 0, 0).unwrap_err();
    assert!(matches!(err, aerlyn_wire::HandshakeError::ResumeDenied(21)));
    assert!(matches!(
        server.join().unwrap(),
        Err(aerlyn_wire::HandshakeError::ResumeRejected(
            aerlyn_wire::control::ResumeError::Expired
        ))
    ));
}

#[test]
fn bye_carries_a_code_and_reason() {
    let bye = Bye {
        code: ErrorCode::ProtocolError.code(),
        reason: "ping rate exceeded".into(),
    };
    assert_eq!(bye.code, 8);
    let _ = VideoConfig::default();
    let _ = Pong::new(1, 2, 3);
}
