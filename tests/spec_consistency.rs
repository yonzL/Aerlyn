//! 线格式的规格一致性检查。
//!
//! 可执行校验一律钉在**唯一权威** `docs/architecture/protocol.md` 上；
//! `docs/design/protocol-v4-archive.md` 是 1.0 前的历史档案（已 `deprecated`），
//! 不再被任何断言读取。
//!
//! 这里只锁定“名称/编号存在且不漂移”，不替代人工评审字段语义。

use std::collections::BTreeSet;

use aerlyn_wire::data::{
    AudioHeader, ClipAck, ClipDataHeader, CursorPos, FileAck, FileChunkHeader,
};
use aerlyn_wire::error::ErrorCode;
use aerlyn_wire::media::MEDIA_HEADER_LEN;
use aerlyn_wire::message::{FrameAck, CONTROL_MESSAGE_TYPES};
use aerlyn_wire::payload::FileErrorPayload;
use aerlyn_wire::plane::{
    type_id, AudioFmt, CursorReset, CursorShapeHeader, FileChunkZstd, FileEnd, FileResumeHint,
    NetReport, SliceNack, StreamEnd, StreamHello,
};
use aerlyn_wire::{MAX_EXTENSIONS, MAX_EXT_BYTES};

const SPEC: &str = include_str!("../docs/architecture/protocol.md");
const ACCEPTANCE_MATRIX: &str = include_str!("../docs/architecture/acceptance-matrix.md");
const STATUS_DOC: &str = include_str!("../docs/architecture/implementation-status.md");
const DRIFT_DOC: &str = include_str!("../docs/architecture/drift-audit.md");
const REQUIREMENTS_DOC: &str = include_str!("../docs/architecture/requirements.md");

/// 取 `start` 之后、`end` 之前的片段。两端都必须存在，
/// 缺哪段就在 panic 里指名，避免悄悄降低断言强度。
fn spec_section(start: &str, end: &str) -> &'static str {
    let head = SPEC
        .find(start)
        .unwrap_or_else(|| panic!("docs/architecture/protocol.md 缺少 `{start}`"));
    let rest = &SPEC[head..];
    let tail = rest
        .find(end)
        .unwrap_or_else(|| panic!("docs/architecture/protocol.md 中 `{start}` 之后缺少 `{end}`"));
    &rest[..tail]
}

fn error_code_section() -> &'static str {
    spec_section("## 13. 错误码", "## 14. 超时预算")
}

fn data_plane_registry() -> &'static str {
    spec_section("## 附录 A 平面 `type` 注册表", "## 附录 B")
}

fn extension_section() -> &'static str {
    spec_section("### 3.4 扩展块", "### 3.5 子通道握手")
}

/// `VideoConfig` / `VideoReady` 的字段表在 §5.4。
fn video_field_section() -> &'static str {
    spec_section("### 5.4 相关消息", "## 6. 媒体平面")
}

/// `FileOffer` / `FileGet` / `FileList` / `FileCancel` 的字段表在 §12.6。
fn file_field_section() -> &'static str {
    spec_section("### 12.6 文件协商消息字段", "## 13. 错误码")
}

/// 取 `| `Name` | …` 这一行：字段校验必须落在本消息自己的行内。
/// `offset`/`dir`/`task_id` 这类名字在多行重复，整节搜索会让删掉某行的字段仍然变绿。
fn message_row<'a>(section: &'a str, name: &str) -> &'a str {
    let needle = format!("| `{name}`");
    section
        .lines()
        .find(|line| line.trim_start().starts_with(&needle))
        .unwrap_or_else(|| panic!("protocol.md 缺少 `{name}` 的字段表行"))
}

fn struct_block<'a>(src: &'a str, name: &str) -> &'a str {
    let needle = format!("pub struct {name} {{");
    let start = src
        .find(&needle)
        .unwrap_or_else(|| panic!("源码缺少 {name} 结构体"));
    let rest = &src[start..];
    let end = rest.find("\n}").expect("结构体缺少结束花括号");
    &rest[..end]
}

const CONTROL_SRC: &str = include_str!("../src/control.rs");
const MESSAGE_SRC: &str = include_str!("../src/message.rs");

/// 一条字段表登记：（消息名、字段表所在章节、文档片段、结构体源码、字段列表）。
type FieldRegistryEntry = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static [&'static str],
);

#[test]
fn control_field_registry_matches_spec() {
    let video = video_field_section();
    let file = file_field_section();
    let expected: &[FieldRegistryEntry] = &[
        (
            "VideoConfig",
            "protocol.md §5.4",
            video,
            MESSAGE_SRC,
            &[
                "req_id",
                "display",
                "codec_pref",
                "max_fps",
                "max_kbps",
                "active",
                "priority",
                "scale",
                "quality",
                "quality_mode",
                "chroma_pref",
                "bit_depth_pref",
            ],
        ),
        (
            "VideoReady",
            "protocol.md §5.4",
            video,
            MESSAGE_SRC,
            &[
                "req_id",
                "display",
                "codec",
                "profile",
                "level",
                "chroma",
                "bit_depth",
                "width",
                "height",
                "max_fps",
                "max_kbps",
                "hw",
            ],
        ),
        (
            "FileOffer",
            "protocol.md §12.6",
            file,
            CONTROL_SRC,
            &[
                "task_id",
                "dir",
                "name",
                "size",
                "sha256",
                "block_size",
                "credit",
                "block_sha_root",
                "mtime_ms",
                "conflict",
                "compress",
                "resume",
                "extensions",
            ],
        ),
        (
            "FileGet",
            "protocol.md §12.6",
            file,
            CONTROL_SRC,
            &["task_id", "dir", "name", "offset"],
        ),
        (
            "FileList",
            "protocol.md §12.6",
            file,
            CONTROL_SRC,
            &["task_id", "dir", "offset", "limit", "show_hidden"],
        ),
        (
            "FileCancel",
            "protocol.md §12.6",
            file,
            CONTROL_SRC,
            &["task_id", "reason"],
        ),
    ];

    for (name, where_, section, src, fields) in expected {
        let block = struct_block(src, name);
        let row = message_row(section, name);
        for field in *fields {
            // 字段在文档里有两种写法：§5.4 的 `name: 类型` 与 §12.6 的 `name`。
            // 两者都要求反引号紧贴字段名，所以 `display_id:` 不会误命中 `display`。
            let ok = row.contains(&format!("`{field}`")) || row.contains(&format!("`{field}:"));
            assert!(ok, "{where_} 的 {name} 行缺少字段 {field}");
            assert!(
                block.contains(&format!("pub {field}:")),
                "{name} 结构体缺少字段 {field}"
            );
        }
    }
}

/// 从 §12.6 的一行解析出（必填字段集、可省略字段集）。
fn file_row_columns(name: &str) -> (BTreeSet<String>, BTreeSet<String>) {
    let row = message_row(file_field_section(), name);
    let cells: Vec<&str> = row.split('|').map(str::trim).collect();
    assert_eq!(
        cells.len(),
        5,
        "§12.6 的 `{name}` 行必须是三列（消息 / 必填字段 / 可省略字段）"
    );
    (cell_fields(cells[2]), cell_fields(cells[3]))
}

/// 把一格里的 `` `a`（缺省）、`b`（缺省） `` 拆成字段名；括号里的缺省值不参与比较。
fn cell_fields(cell: &str) -> BTreeSet<String> {
    cell.split('、')
        .filter_map(|item| {
            let start = item.find('`')? + 1;
            let rest = &item[start..];
            let end = rest.find('`')?;
            Some(rest[..end].to_string())
        })
        .collect()
}

/// 结构体里带 `#[serde(default…)]` 的字段名。
fn serde_default_fields(block: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut pending = false;
    for line in block.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("#[serde(") {
            pending = trimmed.contains("default");
            continue;
        }
        if trimmed.starts_with("#[") {
            pending = false;
            continue;
        }
        if trimmed.starts_with("///") || trimmed.is_empty() {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("pub ") {
            if let Some((field, _)) = rest.split_once(':') {
                if pending {
                    out.insert(field.trim().to_string());
                }
            }
            pending = false;
        }
    }
    out
}

/// §12.6 的「必填 / 可省略」两列必须与 `src/control.rs` 的 serde 属性逐字段对应：
/// 把两列对调（`size` 变可选、`credit` 变必填）必须失败。
#[test]
fn file_message_required_and_optional_match_code() {
    for name in ["FileOffer", "FileGet", "FileList", "FileCancel"] {
        let (required, optional) = file_row_columns(name);
        assert!(
            required.is_disjoint(&optional),
            "§12.6 的 `{name}` 行有字段同时出现在必填与可省略两列"
        );

        let block = struct_block(CONTROL_SRC, name);
        let declared: BTreeSet<String> = block
            .lines()
            .filter_map(|line| line.trim().strip_prefix("pub "))
            .filter_map(|rest| {
                rest.split_once(':')
                    .map(|(field, _)| field.trim().to_string())
            })
            .collect();
        let defaults = serde_default_fields(block);

        assert_eq!(
            optional, defaults,
            "§12.6 的 `{name}` 可省略列必须等于结构体里带 `#[serde(default…)]` 的字段"
        );
        let expected_required: BTreeSet<String> = declared.difference(&defaults).cloned().collect();
        assert_eq!(
            required, expected_required,
            "§12.6 的 `{name}` 必填列必须等于结构体里不带 `#[serde(default…)]` 的字段"
        );
    }
}

#[test]
fn reserved_error_code_52_stays_a_hole() {
    // 全表校验由 `protocol_spec_error_codes_match_code` 对比 `ErrorCode::ALL` 完成；
    // 这里只锁“52 永不复用”这一条不可回退的历史约定。
    let section = error_code_section();
    assert!(
        section.contains("| 52 | （保留，不得复用）"),
        "protocol.md §13 的 52 必须标为保留且不得复用"
    );
    assert!(ErrorCode::from_code(52).is_none(), "52 必须保持保留空洞");
}

#[test]
fn acceptance_matrix_counts_match_docs() {
    let mut ids = BTreeSet::new();
    let mut green = 0;
    let mut yellow = 0;
    let mut red = 0;
    for line in ACCEPTANCE_MATRIX.lines() {
        let cells: Vec<&str> = line.split('|').map(str::trim).collect();
        if cells.len() < 7 || !cells[1].starts_with('T') {
            continue;
        }
        let id = cells[1];
        let status = cells[4];
        assert!(ids.insert(id.to_string()), "T1–T22 重复行 {id}");
        match status {
            "绿" => green += 1,
            "黄" => yellow += 1,
            "红" => red += 1,
            other => panic!("{id} 状态非法: {other}"),
        }
    }
    assert_eq!(
        ids.len(),
        22,
        "docs/architecture/acceptance-matrix.md 应有 T1–T22 共 22 行，实际 {}",
        ids.len()
    );
    for n in 1..=22 {
        assert!(
            ids.contains(&format!("T{n}")),
            "docs/architecture/acceptance-matrix.md 缺少 T{n}"
        );
    }

    let summary = |label: &str| -> usize {
        let prefix = format!("| {label} |");
        ACCEPTANCE_MATRIX
            .lines()
            .find(|line| line.starts_with(&prefix))
            .unwrap_or_else(|| panic!("docs/architecture/acceptance-matrix.md 汇总表缺少 {label}"))
            .split('|')
            .nth(2)
            .expect("汇总行缺少数值")
            .trim()
            .parse()
            .expect("汇总数值不是整数")
    };
    assert_eq!(
        (summary("绿"), summary("黄"), summary("红")),
        (green, yellow, red)
    );
    assert_eq!(
        (green, yellow, red),
        (22, 0, 0),
        "docs/architecture/acceptance-matrix.md 矩阵计数已变化，请先更新汇总与 docs/architecture/implementation-status.md/52"
    );

    let summary_line = format!("{green} 绿 / {yellow} 黄 / {red} 红");
    assert!(
        STATUS_DOC.contains(&summary_line),
        "docs/architecture/implementation-status.md 未同步 {summary_line}"
    );
    assert!(
        DRIFT_DOC.contains(&summary_line),
        "docs/architecture/drift-audit.md 未同步 {summary_line}"
    );
}

/// 直接从 `protocol.md` 附录 A 的表格解析：(行数, 解析出的三元组集合)。
/// 解析失败或数量不等就 panic，不允许静默跳行。
fn parse_plane_rows(section: &'static str) -> (usize, BTreeSet<(u8, u16, &'static str)>) {
    let mut rows = 0usize;
    let mut entries = BTreeSet::new();
    for line in section.lines() {
        let trimmed = line.trim_start();
        let Some(rest) = trimmed.strip_prefix("| ch") else {
            continue;
        };
        let channel: u8 = rest
            .split_whitespace()
            .next()
            .and_then(|n| n.parse().ok())
            .unwrap_or_else(|| panic!("附录 A 的通道号非法: {line}"));
        let cells: Vec<&str> = trimmed.split('|').map(str::trim).collect();
        let ids: Vec<&str> = cells[2].split('/').map(str::trim).collect();
        let names: Vec<&str> = cells[3].split('/').map(str::trim).collect();
        assert_eq!(
            ids.len(),
            names.len(),
            "附录 A 的 `{line}` 行 type 与名称数量不等"
        );
        rows += 1;
        for (id, name) in ids.iter().zip(names.iter()) {
            let type_id: u16 = id
                .parse()
                .unwrap_or_else(|_| panic!("附录 A 的 type 非法: {id}"));
            assert!(
                entries.insert((channel, type_id, name.trim_matches('`'))),
                "附录 A 重复登记 channel={channel} type={type_id}"
            );
        }
    }
    (rows, entries)
}

#[test]
fn data_plane_registry_matches_spec() {
    let section = data_plane_registry();
    let (rows, documented) = parse_plane_rows(section);

    // 期望的 (通道, type id) 直接来自公共常量 `plane::type_id::*`：
    // 附录 A 与代码任一侧改号都会在这里失败，不再有第三份手写副本。
    let expected: BTreeSet<(u8, u16)> = [
        (1, type_id::input::INPUT_BATCH),
        (2, type_id::video::STREAM_HELLO),
        (2, type_id::video::VIDEO_FRAME),
        (2, type_id::video::STREAM_END),
        (2, type_id::video::FRAME_TAIL),
        (3, type_id::file::FILE_CHUNK),
        (3, type_id::file::FILE_ACK),
        (3, type_id::file::FILE_END),
        (3, type_id::file::FILE_ERROR),
        (3, type_id::file::FILE_CHUNK_ZSTD),
        (3, type_id::file::FILE_RESUME_HINT),
        (4, type_id::cursor::CURSOR_SHAPE),
        (4, type_id::cursor::CURSOR_RESET),
        (4, type_id::cursor::CURSOR_POS),
        (4, type_id::cursor::CURSOR_STATE),
        (5, type_id::audio::AUDIO_FMT),
        (5, type_id::audio::AUDIO_FRAME),
        (6, type_id::feedback::FRAME_ACK),
        (6, type_id::feedback::NET_REPORT),
        (6, type_id::feedback::SLICE_NACK),
        (7, type_id::clipboard::CLIP_DATA),
        (7, type_id::clipboard::CLIP_ACK),
    ]
    .into_iter()
    .collect();

    let documented_ids: BTreeSet<(u8, u16)> = documented
        .iter()
        .map(|(channel, id, _)| (*channel, *id))
        .collect();
    assert_eq!(
        documented_ids, expected,
        "protocol.md 附录 A 与 plane::type_id 常量漂移"
    );

    // 名称列没有对应的代码常量，只锁形态与唯一性（parse 已保证每行 id 与名称数量相等）。
    let names: BTreeSet<&str> = documented.iter().map(|(_, _, name)| *name).collect();
    assert_eq!(names.len(), documented.len(), "附录 A 的名称必须唯一");
    for name in &names {
        let well_formed = !name.is_empty()
            && !name.starts_with('_')
            && name
                .chars()
                .all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_');
        assert!(
            well_formed,
            "附录 A 的名称 `{name}` 必须是大写 wire 常量名（如 `FILE_ACK`）"
        );
    }

    let channels: BTreeSet<u8> = documented.iter().map(|(channel, _, _)| *channel).collect();
    assert_eq!(
        channels,
        (1..=7).collect::<BTreeSet<u8>>(),
        "附录 A 必须为 ch1–ch7 各一行（ch0 是 control，不进平面注册表）"
    );
    assert_eq!(
        rows,
        channels.len(),
        "附录 A 的行数必须等于通道数：每通道一行"
    );
    assert_eq!(
        documented.len(),
        22,
        "附录 A 应恰好 22 个平面 type（含 CURSOR_STATE 与 FRAME_TAIL）；新增 type 必须同步这里与线格式常量"
    );

    assert_eq!(StreamHello::LEN, 14);
    assert_eq!(MEDIA_HEADER_LEN, 36);
    assert_eq!(StreamEnd::LEN, 1);
    assert_eq!(aerlyn_wire::FrameTail::LEN, 6);
    assert_eq!(FileChunkHeader { offset: 0 }.encode().len(), 8);
    assert_eq!(
        FileAck {
            received_upto: 0,
            credit: 0
        }
        .encode()
        .len(),
        10
    );
    assert_eq!(FileEnd::LEN, 32);
    assert_eq!(FileErrorPayload::LEN, 8);
    assert_eq!(FileChunkZstd::LEN, 12);
    assert_eq!(FileResumeHint::LEN, 12);
    assert_eq!(CursorShapeHeader::LEN, 15);
    assert_eq!(CursorReset::LEN, 2);
    assert_eq!(
        CursorPos {
            x: 0,
            y: 0,
            shape_id: 0,
            generation: 0,
            visible: false
        }
        .encode()
        .len(),
        15
    );
    assert_eq!(AudioFmt::LEN, 7);
    assert_eq!(AudioHeader { seq: 0, pts_us: 0 }.encode().len(), 12);
    assert_eq!(FrameAck::LEN, 20);
    assert_eq!(NetReport::LEN, 18);
    assert_eq!(SliceNack::LEN, 12);
    assert_eq!(
        ClipDataHeader {
            seq: 0,
            format: 0,
            offset: 0
        }
        .encode()
        .len(),
        10
    );
    assert_eq!(ClipAck::new(0, 0, 0).encode().len(), 10);
}

#[test]
fn extension_container_matches_spec() {
    let section = extension_section();
    assert_eq!(MAX_EXTENSIONS, 64);
    assert_eq!(MAX_EXT_BYTES, 4096);
    assert!(
        section.contains("count ≤ 64"),
        "protocol.md §3.4 缺扩展项数上限"
    );
    assert!(
        section.contains("≤ 4096 B"),
        "protocol.md §3.4 缺扩展总长上限"
    );
    assert!(
        section.contains("tag") && section.contains("value"),
        "protocol.md §3.4 缺 TLV 布局"
    );
    // §3.4 是 TLV 字节容器的唯一定义处；附录 C 只做引用，不得另写一套。
    // 只查 “§3.4” 不够：附录里再写一遍上限也能通过，所以同时禁止复述。
    let appendix_c = spec_section("## 附录 C 握手扩展 TLV", "## 附录 D");
    assert!(
        appendix_c.contains("§3.4"),
        "protocol.md 附录 C 必须引用 §3.4，不得重复定义"
    );
    for restated in ["count ≤", "4096 B", "u16 count", "tag: u16"] {
        assert!(
            !appendix_c.contains(restated),
            "protocol.md 附录 C 复述了 §3.4 的 `{restated}`；两处会各自漂移，请删掉附录的副本"
        );
    }
}

#[test]
fn requirements_doc_covers_all_ids_and_key_constants() {
    const EXPECTED: &[&str] = &[
        "AW-REQ-001",
        "AW-REQ-002",
        "AW-REQ-003",
        "AW-REQ-004",
        "AW-REQ-005",
        "AW-REQ-006",
        "AW-REQ-010",
        "AW-REQ-011",
        "AW-REQ-012",
        "AW-REQ-013",
        "AW-REQ-014",
        "AW-REQ-015",
        "AW-REQ-016",
        "AW-REQ-017",
        "AW-REQ-018",
        "AW-REQ-019",
        "AW-REQ-020",
        "AW-REQ-021",
        "AW-REQ-022",
        "AW-REQ-023",
        "AW-REQ-030",
        "AW-REQ-031",
        "AW-REQ-032",
        "AW-REQ-033",
        "AW-REQ-034",
        "AW-REQ-035",
        "AW-REQ-036",
        "AW-REQ-037",
        "AW-REQ-038",
        "AW-REQ-040",
        "AW-REQ-041",
        "AW-REQ-042",
        "AW-REQ-043",
        "AW-REQ-044",
        "AW-REQ-045",
        "AW-REQ-046",
        "AW-REQ-050",
        "AW-REQ-051",
        "AW-REQ-052",
        "AW-REQ-053",
        "AW-REQ-054",
        "AW-REQ-055",
        "AW-REQ-056",
        "AW-REQ-057",
        "AW-REQ-060",
        "AW-REQ-061",
        "AW-REQ-062",
        "AW-REQ-063",
        "AW-REQ-064",
        "AW-REQ-065",
        "AW-REQ-066",
        "AW-REQ-067",
        "AW-REQ-068",
        "AW-REQ-069",
        "AW-REQ-070",
        "AW-REQ-071",
        "AW-REQ-072",
        "AW-REQ-073",
        "AW-REQ-074",
        "AW-REQ-075",
        "AW-REQ-076",
        "AW-REQ-077",
        "AW-REQ-078",
        "AW-REQ-079",
        "AW-REQ-080",
        "AW-REQ-081",
        "AW-REQ-082",
        "AW-REQ-083",
        "AW-REQ-084",
        "AW-REQ-085",
        "AW-REQ-086",
        "AW-REQ-087",
        "AW-REQ-088",
        "AW-REQ-089",
        "AW-REQ-090",
        "AW-REQ-091",
        "AW-REQ-092",
        "AW-REQ-093",
        "AW-REQ-094",
        "AW-REQ-095",
        "AW-REQ-096",
        "AW-REQ-097",
        "AW-REQ-098",
        "AW-REQ-099",
        "AW-REQ-100",
        "AW-REQ-101",
        "AW-REQ-102",
        "AW-REQ-103",
        "AW-REQ-104",
        "AW-REQ-105",
        "AW-REQ-106",
        "AW-REQ-107",
        "AW-REQ-108",
        "AW-REQ-109",
        "AW-REQ-110",
        "AW-REQ-111",
        "AW-REQ-112",
        "AW-REQ-113",
        "AW-REQ-114",
        "INV-01",
        "INV-02",
        "INV-03",
        "INV-04",
        "INV-05",
        "INV-06",
    ];
    let expected: BTreeSet<&str> = EXPECTED.iter().copied().collect();
    let found: BTreeSet<&str> = REQUIREMENTS_DOC
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
        .filter(|token| token.starts_with("AW-REQ-") || token.starts_with("INV-"))
        .collect();
    assert_eq!(
        found, expected,
        "docs/architecture/requirements.md 的需求 ID 集合漂移"
    );
    // 控制类型数量由注册表长度推出，不得写死：新增 control 类型时这里先失败，
    // 再同步 docs/architecture/requirements.md，而不是把文档冻在某个旧数字上。
    let control_count = format!("{} 个已结构化类型", CONTROL_MESSAGE_TYPES.len());
    assert!(
        REQUIREMENTS_DOC.contains(&control_count),
        "docs/architecture/requirements.md 缺少关键常量 {control_count}（CONTROL_MESSAGE_TYPES.len() = {}）",
        CONTROL_MESSAGE_TYPES.len()
    );
    for needle in [
        "Auth→Welcome 3 s",
        "clock_skew_ppm",
        "36 B",
        "1100 B",
        "1024 片",
        "8192 块",
        "48 kHz",
        "64 MiB",
        "128 KiB",
        "16 MiB",
        "256 KiB",
        "20 ms",
        "132 B",
    ] {
        assert!(
            REQUIREMENTS_DOC.contains(needle),
            "docs/architecture/requirements.md 缺少关键常量 {needle}"
        );
    }
}

/// `protocol.md` §12.1 的名单与数量必须随 `CONTROL_MESSAGE_TYPES` 一起变：
/// 否则新增一个 control 类型时，改规范不会有任何测试信号。
#[test]
fn protocol_spec_control_registry_matches_code() {
    let start = SPEC
        .find("### 12.1 编码")
        .expect("docs/architecture/protocol.md 缺少 §12.1 编码");
    let rest = &SPEC[start..];
    let open = rest.find("```").expect("§12.1 缺少名单代码块开始") + 3;
    let close = rest[open..].find("```").expect("§12.1 缺少名单代码块结束") + open;
    let mut from_doc: Vec<&str> = rest[open..close].split_whitespace().collect();
    let mut from_code: Vec<&str> = CONTROL_MESSAGE_TYPES.to_vec();
    from_doc.sort_unstable();
    from_code.sort_unstable();
    assert_eq!(
        from_doc, from_code,
        "protocol.md §12.1 名单与 CONTROL_MESSAGE_TYPES 漂移"
    );
    assert!(
        rest[..open].contains(&format!("注册表共 {} 项", from_code.len())),
        "protocol.md §12.1 的数量声明必须是 {} 项",
        from_code.len()
    );
}

#[test]
fn protocol_spec_error_codes_match_code() {
    let start = SPEC
        .find("## 13. 错误码")
        .expect("docs/architecture/protocol.md 缺少 §13 错误码");
    let rest = &SPEC[start..];
    let end = rest.find("\n## 14.").expect("§13 缺少 §14 边界");
    let section = &rest[..end];

    let mut documented = BTreeSet::new();
    for line in section.lines() {
        let cells: Vec<&str> = line.split('|').map(str::trim).collect();
        if cells.len() < 5 {
            continue;
        }
        let Ok(code) = cells[1].parse::<u16>() else {
            continue;
        };
        if code == 52 {
            assert!(cells[2].contains("保留"), "§13 的 52 必须标为保留");
            continue;
        }
        documented.insert((code, cells[2].trim_matches('`').to_owned()));
    }

    let expected: BTreeSet<(u16, String)> = ErrorCode::ALL
        .iter()
        .map(|code| (code.code(), code.name().to_owned()))
        .collect();
    assert_eq!(
        documented, expected,
        "protocol.md §13 错误码表与 ErrorCode::ALL 漂移"
    );
    assert!(ErrorCode::from_code(52).is_none(), "52 必须保持保留空洞");
}

const MIGRATION_DOC: &str = include_str!("../docs/design/api-migration-2.0.md");
const LIB_SOURCES: &[(&str, &str)] = &[
    ("src/control.rs", include_str!("../src/control.rs")),
    ("src/message.rs", include_str!("../src/message.rs")),
    ("src/error.rs", include_str!("../src/error.rs")),
    ("src/data.rs", include_str!("../src/data.rs")),
    ("src/payload.rs", include_str!("../src/payload.rs")),
    ("src/handshake.rs", include_str!("../src/handshake.rs")),
];

/// `#[non_exhaustive]` 是给下游看的承诺，必须写进迁移指南；新增一个这样的公开
/// 类型却忘了更新指南，这里就会失败。
#[test]
fn migration_guide_lists_every_non_exhaustive_type() {
    let mut listed = 0;
    for (file, src) in LIB_SOURCES {
        let lines: Vec<&str> = src.lines().collect();
        for (i, line) in lines.iter().enumerate() {
            if line.trim() != "#[non_exhaustive]" {
                continue;
            }
            let decl = lines
                .get(i + 1)
                .unwrap_or_else(|| panic!("{file} 的 `#[non_exhaustive]` 后面没有类型声明"));
            let name = decl
                .trim()
                .strip_prefix("pub struct ")
                .or_else(|| decl.trim().strip_prefix("pub enum "))
                .and_then(|rest| rest.split(&[' ', '{'][..]).next())
                .unwrap_or_else(|| panic!("{file} 的 `{decl}` 不是 pub struct/enum"));
            let in_migration = MIGRATION_DOC.contains(&format!("`{name}`"));
            let in_spec = SPEC.contains(&format!("`{name}`"));
            assert!(
                in_migration || in_spec,
                "`#[non_exhaustive]` 的 {name}（{file}）既没进 docs/design/api-migration-2.0.md，也没进 protocol.md"
            );
            listed += 1;
        }
    }
    assert!(
        listed >= 30,
        "应该至少有 30 个公开类型带 #[non_exhaustive]，实际 {listed}"
    );
}

const LAYERING_DOC: &str = include_str!("../docs/architecture/layering.md");

/// 指标导出契约（A18）是**宿主本地**契约：不进 wire，但必须一直写在这里，
/// 否则宿主会自己发明字段名。本测试只锁文档，不伪造宿主指标测试。
#[test]
fn metrics_contract_stays_documented() {
    assert!(
        LAYERING_DOC.contains("单条导出 ≤ 64 KiB"),
        "layering.md 缺少单条导出上限"
    );
    for needle in [
        "禁止导出",
        "屏幕像素",
        "剪贴板内容",
        "SDP",
        "凭据",
        "测试在宿主仓库",
    ] {
        assert!(
            LAYERING_DOC.contains(needle),
            "layering.md 的指标契约缺少 `{needle}`"
        );
    }
    for group in [
        "| 连接 |",
        "| 视频 |",
        "| 文件 |",
        "| 音频 |",
        "| 恢复 |",
        "| 错误 |",
    ] {
        assert!(
            LAYERING_DOC.contains(group),
            "layering.md 的指标字段表缺少 `{group}` 组"
        );
    }
    // 指标不得进协议门禁：protocol.md 不定义指标字段名。
    for leaked in ["fps_target", "bytes_received", "reconnect_count"] {
        assert!(
            !SPEC.contains(leaked),
            "指标字段 `{leaked}` 不得进 protocol.md（指标是宿主契约）"
        );
    }
}

/// 错误码的 `class` 也必须与 §13 表一致。
///
/// 2.6.0 的评审发现：§13 把 `Busy`/`Timeout`/`VideoStalled` 等 10 个码标成 `Fatal`，
/// 而 `ErrorCode::class()` 判为 `Retryable`；旧测试只比 code+name，漏了类别。
/// 现在两边的类别必须相等——谁先改就谁失败。
#[test]
fn protocol_spec_error_classes_match_code() {
    let start = SPEC
        .find("## 13. 错误码")
        .expect("docs/architecture/protocol.md 缺少 §13 错误码");
    let rest = &SPEC[start..];
    let end = rest.find("\n## 14.").expect("§13 缺少 §14 边界");
    let section = &rest[..end];

    let name_of = |class: aerlyn_wire::ErrorClass| match class {
        aerlyn_wire::ErrorClass::RetryableTransport => "RetryableTransport",
        aerlyn_wire::ErrorClass::Retryable => "Retryable",
        aerlyn_wire::ErrorClass::NeedsUser => "NeedsUser",
        _ => "Fatal",
    };

    let mut documented = BTreeSet::new();
    for line in section.lines() {
        let cells: Vec<&str> = line.split('|').map(str::trim).collect();
        if cells.len() < 5 {
            continue;
        }
        let Ok(code) = cells[1].parse::<u16>() else {
            continue;
        };
        if code == 52 {
            continue;
        }
        documented.insert((code, cells[3].to_owned()));
    }
    let expected: BTreeSet<(u16, String)> = ErrorCode::ALL
        .iter()
        .map(|code| (code.code(), name_of(code.class()).to_owned()))
        .collect();
    assert_eq!(
        documented, expected,
        "protocol.md §13 的类别列与 ErrorCode::class() 漂移"
    );
}

/// 2.6 补丁新增的边界常量必须与规范文本同步（评审 C4）。
///
/// 这几个数值写在 `protocol.md` 的正文句子里，代码改一边、文档不改就不会有人发现。
#[test]
fn patch_bound_constants_match_spec() {
    // 音频抖动缓冲：512 包 ≈ 5.1 s
    assert!(
        SPEC.contains(&format!(
            "`MAX_JITTER_PACKETS = {}`",
            aerlyn_wire::MAX_JITTER_PACKETS
        )),
        "protocol.md §10.3 缺少 MAX_JITTER_PACKETS = {} 的声明",
        aerlyn_wire::MAX_JITTER_PACKETS
    );
    // PTS 偏移上限：5 分钟
    assert_eq!(aerlyn_wire::MAX_PTS_SKEW_US, 300_000_000);
    assert!(
        SPEC.contains("`MAX_PTS_SKEW_US`（5 分钟）"),
        "protocol.md §10.3 缺少 PTS 偏移上限"
    );
    // 时钟基线离群阈值与连续次数
    assert_eq!(aerlyn_wire::ClockBaseline::OUTLIER_US, 5_000_000);
    assert!(
        SPEC.contains("`OUTLIER_US`（5 s）"),
        "protocol.md §7.5 缺少离群阈值"
    );
    // file credit 区间
    assert_eq!(aerlyn_wire::MIN_FILE_CREDIT, 2);
    assert_eq!(aerlyn_wire::MAX_FILE_CREDIT, 64);
    assert!(
        SPEC.contains("`2..=64`"),
        "protocol.md §8.3 缺少 credit 区间声明"
    );
    // 每帧校验片硬上限
    assert_eq!(
        aerlyn_wire::MAX_PARITY_SHARDS_PER_FRAME,
        512 * (aerlyn_wire::MAX_RS_PARITY + 1),
        "每组 4 个 RS 槽位 + 1 个 XOR 槽位"
    );
    assert_eq!(aerlyn_wire::MAX_SEQ_JUMP, 256);
}
