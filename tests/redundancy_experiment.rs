//! 2.4.0 自适应冗余率实验：恢复率 vs 冗余开销曲线。
//!
//! 判据不是「看起来更聪明」，而是同一批帧在不同丢包率下：
//!
//! 1. 自适应策略的冗余开销始终在预算内；
//! 2. 每个丢包档位的恢复率都不低于固定 1 片（XOR 等价档）；
//! 3. 高丢包档位显著优于固定 1 片，且不超过固定 4 片太多开销；
//! 4. 冗余片数随丢包单调不减（不抖动、不回退）。
//!
//! 丢包由确定性 LCG 注入（数据片与校验片都按同一概率丢），因此本实验可复现。
//! 编码器 CPU 与端到端延迟不在这里测（见 `docs/architecture/layering.md`）。

use aerlyn_wire::{
    fragment_video_fec_policy, parity_for_loss, Codec, FecPolicy, RedundancyController,
    RedundancyPolicy, VideoDatagramReassembler, VIDEO_DATAGRAM_PAYLOAD,
};

const GROUP: u8 = 32;
const FRAGMENTS: usize = 32;
const TRIALS: u32 = 200;

/// 确定性 LCG：同样的 seed 永远给同样的丢包序列。
struct Lcg(u64);

impl Lcg {
    fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }

    fn drops(&mut self, ppm: u32) -> bool {
        (self.next() % 1_000_000) < u64::from(ppm)
    }
}

#[derive(Debug, Clone, Copy)]
struct Strategy {
    label: &'static str,
    rs: bool,
    parity: u8,
}

const STRATEGIES: &[Strategy] = &[
    Strategy {
        label: "xor-1",
        rs: false,
        parity: 1,
    },
    Strategy {
        label: "rs-1",
        rs: true,
        parity: 1,
    },
    Strategy {
        label: "rs-2",
        rs: true,
        parity: 2,
    },
    Strategy {
        label: "rs-4",
        rs: true,
        parity: 4,
    },
];

struct Outcome {
    recovered: u32,
    trials: u32,
    data_bytes: u64,
    parity_bytes: u64,
}

impl Outcome {
    fn recovery_percent(&self) -> f64 {
        f64::from(self.recovered) * 100.0 / f64::from(self.trials)
    }

    fn overhead_percent(&self) -> f64 {
        if self.data_bytes == 0 {
            0.0
        } else {
            self.parity_bytes as f64 * 100.0 / self.data_bytes as f64
        }
    }
}

fn payload() -> Vec<u8> {
    // 32 个满长分片：尾片也满长，因此尾组保护不参与本实验（那是 2.4 的另一条门禁）。
    (0..VIDEO_DATAGRAM_PAYLOAD * FRAGMENTS)
        .map(|i| (i % 251) as u8)
        .collect()
}

fn run(strategy: Strategy, loss_ppm: u32, seed: u64) -> Outcome {
    let payload = payload();
    let policy = FecPolicy {
        group: GROUP,
        parity: strategy.parity,
        rs: strategy.rs,
        protect_tail: true,
    };
    let mut rng = Lcg::new(seed);
    let mut outcome = Outcome {
        recovered: 0,
        trials: TRIALS,
        data_bytes: 0,
        parity_bytes: 0,
    };
    for trial in 0..TRIALS {
        let frame_id = trial + 1;
        let datagrams =
            fragment_video_fec_policy(frame_id, 0, true, Codec::H264, &payload, policy).unwrap();
        let mut reassembler = VideoDatagramReassembler::new();
        reassembler
            .set_tail(frame_id, VIDEO_DATAGRAM_PAYLOAD as u16)
            .unwrap();
        if trial == 0 {
            for datagram in &datagrams {
                if datagram.header.is_parity() {
                    outcome.parity_bytes += datagram.payload.len() as u64;
                } else {
                    outcome.data_bytes += datagram.payload.len() as u64;
                }
            }
        }
        let mut frame = None;
        for datagram in datagrams {
            if rng.drops(loss_ppm) {
                continue;
            }
            if let Some(done) = reassembler.push(datagram).unwrap() {
                frame = Some(done);
            }
        }
        if frame.is_some() {
            outcome.recovered += 1;
        }
    }
    outcome
}

#[test]
fn adaptive_redundancy_beats_fixed_one_shard_within_budget() {
    let policy = RedundancyPolicy::default();
    let losses = [0u32, 5_000, 10_000, 20_000, 50_000, 100_000];
    let mut previous_parity = 0u8;
    println!("loss  strategy   recovery%  overhead%  parity");
    for (index, loss) in losses.iter().enumerate() {
        let parity = parity_for_loss(&policy, *loss, GROUP);
        assert!(
            parity >= previous_parity,
            "冗余率必须随丢包单调不减：{previous_parity} → {parity}（loss={loss}）"
        );
        previous_parity = parity;

        let seed = 0x5EED_0000 + index as u64;
        let mut baseline = None;
        let mut fixed_four = None;
        for strategy in STRATEGIES {
            let outcome = run(*strategy, *loss, seed);
            println!(
                "{:>4.1}% {:<10} {:>8.1}  {:>8.2}  {}",
                f64::from(*loss) / 10_000.0,
                strategy.label,
                outcome.recovery_percent(),
                outcome.overhead_percent(),
                strategy.parity
            );
            match strategy.label {
                "xor-1" => baseline = Some(outcome),
                "rs-4" => fixed_four = Some(outcome),
                _ => {}
            }
        }

        let adaptive = run(
            Strategy {
                label: "adaptive",
                rs: true,
                parity,
            },
            *loss,
            seed,
        );
        println!(
            "{:>4.1}% {:<10} {:>8.1}  {:>8.2}  {}",
            f64::from(*loss) / 10_000.0,
            "adaptive",
            adaptive.recovery_percent(),
            adaptive.overhead_percent(),
            parity
        );

        let baseline = baseline.expect("xor baseline");
        let fixed_four = fixed_four.expect("rs-4 baseline");
        // 1. 开销预算：默认 20%，这里给 25% 的余量。
        assert!(
            adaptive.overhead_percent() <= 25.0,
            "loss={loss} 时自适应冗余开销 {}% 超预算",
            adaptive.overhead_percent()
        );
        // 2. 任何档位都不比固定 1 片差（同样丢包序列下）。
        assert!(
            adaptive.recovery_percent() + 0.5 >= baseline.recovery_percent(),
            "loss={loss}：自适应 {:?}% 低于固定 1 片 {:?}%",
            adaptive.recovery_percent(),
            baseline.recovery_percent()
        );
        // 3. 高丢包档位要有实质收益，但不能为了收益把开销翻几倍。
        if *loss >= 50_000 {
            assert!(
                adaptive.recovery_percent() > baseline.recovery_percent() + 10.0,
                "loss={loss}：自适应相对固定 1 片的收益不足"
            );
            assert!(
                adaptive.overhead_percent() <= fixed_four.overhead_percent() + 0.01,
                "loss={loss}：自适应开销不应超过固定 4 片"
            );
        }
        // 4. 无丢包时一切策略都应当全收。
        if *loss == 0 {
            assert_eq!(adaptive.recovery_percent(), 100.0);
            assert_eq!(baseline.recovery_percent(), 100.0);
        }
    }
}

#[test]
fn controller_reacts_to_net_report_loss_with_hysteresis() {
    let mut controller = RedundancyController::new(RedundancyPolicy::default(), GROUP, 0).unwrap();
    assert_eq!(controller.parity(), 1);
    // NetReport 报 5% 丢包：冗余跳到上限。
    let raised = controller.observe(50_000, 0).expect("应当提高冗余");
    assert!(raised > 1);
    assert_eq!(controller.parity(), raised);
    // 保持在窗口内的小幅回落不改动。
    assert_eq!(controller.observe(48_000, 500), None);
    // 网络恢复后冗余回落。
    let lowered = controller.observe(0, 1_000).expect("应当回落");
    assert_eq!(lowered, 1);
    assert_eq!(controller.fec_policy(true, true).parity, 1);
}

#[test]
fn adaptive_policy_stays_inside_the_flags_encoding_range() {
    // flags bit8–15 只能表示 0…255，且实现上限是每组 4 片校验。
    for loss in [0u32, 1, 5_000, 50_000, 500_000, 1_000_000] {
        let parity = parity_for_loss(&RedundancyPolicy::default(), loss, GROUP);
        assert!(
            (1..=4).contains(&parity),
            "loss={loss} 得到非法冗余率 {parity}"
        );
    }
    // 组太小 + 预算太紧时，也不能退化成 0 片。
    let tight = RedundancyPolicy {
        overhead_ppm: 10_000,
        ..RedundancyPolicy::default()
    };
    assert_eq!(parity_for_loss(&tight, 500_000, 4), 1);
}
