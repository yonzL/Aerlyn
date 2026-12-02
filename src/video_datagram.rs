//! 视频 DATAGRAM 分片与重组。
//!
//! 视频走 DATAGRAM 时，单个 datagram 限制在 1100 B 以内；本模块只负责
//! 分片头、分片顺序和重组，不解码视频，也不依赖 QUIC 类型。真正的
//! `send_datagram`/`recv_datagram` 由 `Connection` 实现。

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;

use crate::codec::Codec;

/// 单个视频 DATAGRAM 的硬上限，含 20 B 分片头。
pub const VIDEO_DATAGRAM_MTU: usize = 1100;
/// 分片头长度：frame_id(4) + frag_index(2) + frag_count(2) + flags(2)
/// + codec(1) + reserved(1) + pts_us(8)。
pub const VIDEO_DATAGRAM_HEADER: usize = 20;
/// 单个分片可携带的视频字节数。
pub const VIDEO_DATAGRAM_PAYLOAD: usize = VIDEO_DATAGRAM_MTU - VIDEO_DATAGRAM_HEADER;
/// 单帧最多 1024 片，约 1.05 MiB；超出应走可靠视频流。
pub const MAX_VIDEO_FRAGMENTS: u16 = 1024;
/// 分片头 flags 的 KEY 位。
pub const VIDEO_DATAGRAM_KEY: u16 = 1 << 0;
/// 分片头 flags 的 FEC parity 位；`frag_index` 此时表示 parity group 序号，
/// `reserved` 表示 group 大小。
pub const VIDEO_DATAGRAM_PARITY: u16 = 1 << 1;
/// 默认每 16 个数据分片生成 1 个 XOR parity 分片。
pub const VIDEO_DATAGRAM_FEC_GROUP: u8 = 16;
/// 同时跟踪的未完成帧数上限，与可靠流 `MAX_PENDING_FRAMES` 对齐。
///
/// 最坏内存约为 8 × 1024 × 1080 B ≈ 8.8 MB。超过后按到达顺序淘汰最早的帧。
pub const MAX_PENDING_DATAGRAM_FRAMES: usize = 8;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoDatagramHeader {
    pub frame_id: u32,
    pub frag_index: u16,
    pub frag_count: u16,
    pub flags: u16,
    pub codec: u8,
    pub reserved: u8,
    pub pts_us: u64,
}

impl VideoDatagramHeader {
    pub fn is_key(&self) -> bool {
        self.flags & VIDEO_DATAGRAM_KEY != 0
    }

    pub fn is_parity(&self) -> bool {
        self.flags & VIDEO_DATAGRAM_PARITY != 0
    }

    pub fn encode(&self) -> [u8; VIDEO_DATAGRAM_HEADER] {
        let mut out = [0u8; VIDEO_DATAGRAM_HEADER];
        out[0..4].copy_from_slice(&self.frame_id.to_be_bytes());
        out[4..6].copy_from_slice(&self.frag_index.to_be_bytes());
        out[6..8].copy_from_slice(&self.frag_count.to_be_bytes());
        out[8..10].copy_from_slice(&self.flags.to_be_bytes());
        out[10] = self.codec;
        out[11] = self.reserved;
        out[12..20].copy_from_slice(&self.pts_us.to_be_bytes());
        out
    }

    pub fn decode(data: &[u8]) -> Result<Self, VideoDatagramError> {
        if data.len() < VIDEO_DATAGRAM_HEADER {
            return Err(VideoDatagramError::ShortHeader);
        }
        let mut frame_id = [0u8; 4];
        frame_id.copy_from_slice(&data[0..4]);
        let mut frag_index = [0u8; 2];
        frag_index.copy_from_slice(&data[4..6]);
        let mut frag_count = [0u8; 2];
        frag_count.copy_from_slice(&data[6..8]);
        let mut flags = [0u8; 2];
        flags.copy_from_slice(&data[8..10]);
        let mut pts_us = [0u8; 8];
        pts_us.copy_from_slice(&data[12..20]);
        let header = Self {
            frame_id: u32::from_be_bytes(frame_id),
            frag_index: u16::from_be_bytes(frag_index),
            frag_count: u16::from_be_bytes(frag_count),
            flags: u16::from_be_bytes(flags),
            codec: data[10],
            reserved: data[11],
            pts_us: u64::from_be_bytes(pts_us),
        };
        header.validate()?;
        Ok(header)
    }

    fn validate(&self) -> Result<(), VideoDatagramError> {
        if self.frag_count == 0 || self.frag_count > MAX_VIDEO_FRAGMENTS {
            return Err(VideoDatagramError::BadFragmentCount(self.frag_count));
        }
        if self.frag_index >= self.frag_count {
            return Err(VideoDatagramError::BadFragmentIndex {
                index: self.frag_index,
                count: self.frag_count,
            });
        }
        if self.is_parity() {
            let group = u16::from(self.reserved);
            if !(2..=64).contains(&group) {
                return Err(VideoDatagramError::BadFecGroup(self.reserved));
            }
            // 尾组可以不足 `group` 片，组序号的合法范围是 `div_ceil`。
            let groups = self.frag_count.div_ceil(group);
            if self.frag_index >= groups {
                return Err(VideoDatagramError::BadFecGroup(self.reserved));
            }
            let raw_index = ((self.flags >> VIDEO_DATAGRAM_PARITY_INDEX_SHIFT) & 0xff) as u8;
            let valid = if self.is_rs_parity() {
                usize::from(raw_index) < crate::fec::RS_PARITY_SLOTS
            } else {
                // 非 RS 校验片的高字节无定义，只接受 0。
                raw_index == 0
            };
            if !valid {
                return Err(VideoDatagramError::BadParityIndex(raw_index));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoDatagram {
    pub header: VideoDatagramHeader,
    pub payload: Vec<u8>,
}

impl VideoDatagram {
    pub fn encode(&self) -> Result<Vec<u8>, VideoDatagramError> {
        let total = VIDEO_DATAGRAM_HEADER + self.payload.len();
        if total > VIDEO_DATAGRAM_MTU {
            return Err(VideoDatagramError::TooLarge(total));
        }
        let mut out = Vec::with_capacity(total);
        out.extend_from_slice(&self.header.encode());
        out.extend_from_slice(&self.payload);
        Ok(out)
    }

    pub fn decode(data: &[u8]) -> Result<Self, VideoDatagramError> {
        if data.len() > VIDEO_DATAGRAM_MTU {
            return Err(VideoDatagramError::TooLarge(data.len()));
        }
        let header = VideoDatagramHeader::decode(data)?;
        Ok(Self {
            header,
            payload: data[VIDEO_DATAGRAM_HEADER..].to_vec(),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoDatagramFrame {
    pub frame_id: u32,
    pub key: bool,
    pub codec: u8,
    pub pts_us: u64,
    pub payload: Vec<u8>,
}

/// 把一帧视频切成不超过 1100 B 的 datagram。
pub fn fragment_video(
    frame_id: u32,
    pts_us: u64,
    key: bool,
    codec: Codec,
    payload: &[u8],
) -> Result<Vec<VideoDatagram>, VideoDatagramError> {
    let count = if payload.is_empty() {
        1
    } else {
        payload.len().div_ceil(VIDEO_DATAGRAM_PAYLOAD)
    };
    if count > MAX_VIDEO_FRAGMENTS as usize {
        return Err(VideoDatagramError::FrameTooLarge(payload.len()));
    }
    let frag_count = count as u16;
    let flags = if key { VIDEO_DATAGRAM_KEY } else { 0 };
    let mut out = Vec::with_capacity(count);
    for index in 0..count {
        let begin = index * VIDEO_DATAGRAM_PAYLOAD;
        let end = (begin + VIDEO_DATAGRAM_PAYLOAD).min(payload.len());
        out.push(VideoDatagram {
            header: VideoDatagramHeader {
                frame_id,
                frag_index: index as u16,
                frag_count,
                flags,
                codec: codec.id(),
                reserved: 0,
                pts_us,
            },
            payload: payload[begin..end].to_vec(),
        });
    }
    Ok(out)
}

/// 在 `fragment_video` 的数据分片后追加 XOR FEC parity。
///
/// 只保护完整 group，且只保护**组内分片全部满长**的 group：最后一组不足
/// `group_size` 片时不生成 parity，避免需要额外传输原始帧长度；而帧尾分片
/// 短于 [`VIDEO_DATAGRAM_PAYLOAD`] 时，包含它的 group 也不生成 parity——
/// 校验片载荷恒为满长，给这种 group 发 parity 会让仍按旧规则还原的对端把
/// 尾槽补成满长，拼出长度错误的帧。
/// 受保护的 group 内，除帧尾那一格外，可恢复任意 1 个丢片。
pub fn fragment_video_fec(
    frame_id: u32,
    pts_us: u64,
    key: bool,
    codec: Codec,
    payload: &[u8],
    group_size: u8,
) -> Result<Vec<VideoDatagram>, VideoDatagramError> {
    if !(2..=64).contains(&group_size) {
        return Err(VideoDatagramError::BadFecGroup(group_size));
    }
    let mut out = fragment_video(frame_id, pts_us, key, codec, payload)?;
    let count = out.len();
    let group = usize::from(group_size);
    let key_flag = if key { VIDEO_DATAGRAM_KEY } else { 0 };
    // 帧尾分片可能不足满长，校验片无法表达它的真实长度；含它的那个 group 不生成 parity。
    let short_tail = payload.len() % VIDEO_DATAGRAM_PAYLOAD != 0;
    let groups = count / group;
    for group_index in 0..groups {
        let start = group_index * group;
        if short_tail && start + group == count {
            continue;
        }
        let mut parity = vec![0u8; VIDEO_DATAGRAM_PAYLOAD];
        for packet in out.iter().skip(start).take(group) {
            for (dst, src) in parity.iter_mut().zip(&packet.payload) {
                *dst ^= *src;
            }
        }
        out.push(VideoDatagram {
            header: VideoDatagramHeader {
                frame_id,
                frag_index: group_index as u16,
                frag_count: count as u16,
                flags: key_flag | VIDEO_DATAGRAM_PARITY,
                codec: codec.id(),
                reserved: group_size,
                pts_us,
            },
            payload: parity,
        });
    }
    Ok(out)
}

#[derive(Debug)]
pub struct VideoDatagramReassembler {
    pending: BTreeMap<u32, PendingFrame>,
    /// 到达顺序，用于淘汰最早的未完成帧；长度恒等于 `pending.len()`。
    order: VecDeque<u32>,
    completed: BTreeSet<u32>,
    /// 2.4.0：`FRAME_TAIL` 声明的尾长；可在数据分片之前到达。
    tails: BTreeMap<u32, u16>,
    /// `set_tail` 期间补齐、等待宿主的帧（`push` 的返回值拿不到它们）。
    ready: VecDeque<VideoDatagramFrame>,
    max_frames: usize,
}

impl Default for VideoDatagramReassembler {
    fn default() -> Self {
        Self::with_capacity(MAX_PENDING_DATAGRAM_FRAMES)
    }
}

#[derive(Debug, Clone)]
struct ParityShard {
    data: Vec<u8>,
    rs: bool,
}

#[derive(Debug)]
struct PendingFrame {
    key: bool,
    codec: u8,
    pts_us: u64,
    frag_count: u16,
    parts: Vec<Option<Vec<u8>>>,
    received: usize,
    fec_group: u8,
    /// `(组序号, 本组内校验片序号) -> 载荷`。XOR 的序号恒为 0。
    parity: BTreeMap<(u16, u8, bool), ParityShard>,
    /// 2.4.0：`FRAME_TAIL` 声明的末片有效长度。
    tail_len: Option<u16>,
}

impl PendingFrame {
    fn tail_slot(&self) -> usize {
        self.parts.len().saturating_sub(1)
    }

    fn recover_fec(&mut self) {
        self.recover_fec_groups(None);
    }

    /// 只恢复指定组（`None` = 全部）。
    ///
    /// 以前每次插入都全量扫描 parity 表，未受信输入可以把 CPU 放大到拒绝服务；
    /// 现在只处理被这次插入影响的那一组。
    fn recover_fec_groups(&mut self, only: Option<u16>) {
        let group = usize::from(self.fec_group);
        if group == 0 {
            return;
        }
        loop {
            let mut recovered = false;
            let groups: BTreeSet<u16> = match only {
                Some(g) => std::iter::once(g).collect(),
                None => self.parity.keys().map(|(g, _, _)| *g).collect(),
            };
            for group_index in groups {
                let start = group_index as usize * group;
                if start >= self.parts.len() {
                    continue;
                }
                // 尾组可以不足 `group` 片；旧代码要求 `start + group <= len`
                // 会把尾组整组排除在恢复之外（与 §6.5 的承诺相反）。
                let end = (start + group).min(self.parts.len());
                let missing: Vec<usize> = (start..end)
                    .filter(|index| self.parts[*index].is_none())
                    .collect();
                if missing.is_empty() {
                    continue;
                }
                if self.recover_group(group_index, start, end, &missing) {
                    recovered = true;
                }
            }
            if !recovered {
                break;
            }
        }
    }

    /// 本组校验片的合法长度。
    ///
    /// 规范要求校验片恒为满长（只含尾片的组按缺位 0 补齐）；但 2.6.2 自己曾经发过
    /// 「只有尾片那么长」的校验片，所以**也接受**等于 `tail_len` 的短校验片：
    /// 把它补零到满长后与零补齐的语义一致（评审 A2）。
    fn expected_shard_len(&self, start: usize, end: usize) -> usize {
        let _ = (start, end);
        VIDEO_DATAGRAM_PAYLOAD
    }

    fn shard_len_acceptable(&self, start: usize, end: usize, len: usize) -> bool {
        if len == self.expected_shard_len(start, end) {
            return true;
        }
        let only_tail = end == self.parts.len() && end - start == 1;
        only_tail && self.tail_len.is_some_and(|tail| usize::from(tail) == len)
    }

    /// RS 优先：一组里只要有 RS 校验片就用纠擦除；否则退回 1.2.3 的 XOR 规则。
    fn recover_group(
        &mut self,
        group_index: u16,
        start: usize,
        end: usize,
        missing: &[usize],
    ) -> bool {
        let expected_len = self.expected_shard_len(start, end);
        // 只采信长度合法（满长，或 2.6.2 的短尾组形式）的 RS 校验片：
        // 其他长度一律视为不可用，绝不用补零把它「凑成」一次成功恢复。
        let rs_shards: Vec<(u8, Vec<u8>)> = self
            .parity
            .iter()
            .filter(|((g, _, _), shard)| {
                *g == group_index
                    && shard.rs
                    && self.shard_len_acceptable(start, end, shard.data.len())
            })
            .map(|((_, index, _), shard)| (*index, shard.data.clone()))
            .collect();
        if !rs_shards.is_empty() {
            // 槽位数固定为 `RS_PARITY_SLOTS`，系数不再随「收到了几片」变化。
            let mut parity: Vec<Option<Vec<u8>>> = vec![None; crate::fec::RS_PARITY_SLOTS];
            for (index, data) in rs_shards {
                if let Some(slot) = parity.get_mut(usize::from(index)) {
                    *slot = Some(data);
                }
            }
            let k = end - start;
            // 帧尾槽位只有在收到 `FRAME_TAIL` 时才允许还原（规范 §6.5）。
            let tail = self.tail_slot();
            let recoverable: Vec<usize> = missing
                .iter()
                .copied()
                .filter(|index| *index != tail || self.tail_len.is_some())
                .collect();
            if recoverable.len() != missing.len() || recoverable.is_empty() {
                return false;
            }
            let mut slots: Vec<Option<Vec<u8>>> =
                (start..end).map(|i| self.parts[i].clone()).collect();
            // 参与运算的分片必须等长：先把已知的短尾片与校验片对齐到预期长度（补零），
            // 但**只**在长度确实短于预期时补，不做无条件的 resize。
            for slot in slots.iter_mut().flatten() {
                if slot.len() < expected_len {
                    slot.resize(expected_len, 0);
                }
            }
            let codec = match crate::fec::FecRs::new(k, crate::fec::RS_PARITY_SLOTS) {
                Ok(codec) => codec,
                Err(_) => return false,
            };
            if codec.decode(&mut slots, &parity).is_err() {
                return false;
            }
            let tail_len = self.tail_len;
            let mut applied = false;
            for (offset, slot) in slots.into_iter().enumerate() {
                let index = start + offset;
                if self.parts[index].is_some() {
                    continue;
                }
                let mut data = slot.expect("decoded slot");
                if index == tail {
                    if let Some(len) = tail_len {
                        data.truncate(usize::from(len));
                    }
                }
                self.parts[index] = Some(data);
                self.received += 1;
                applied = true;
            }
            return applied;
        }

        // 1.2.3 兼容路径：单丢片 + XOR 校验片；末槽只在有 `FRAME_TAIL` 时可还原。
        // 长度不符或带 RS 标记的校验片不得当 XOR 用（那会用错误数据“还原”出坏帧）。
        let Some(xor) = self.parity.get(&(group_index, 0, false)) else {
            return false;
        };
        if xor.rs || !self.shard_len_acceptable(start, end, xor.data.len()) {
            return false;
        }
        if missing.len() != 1 {
            return false;
        }
        let target = missing[0];
        let is_tail = target == self.tail_slot();
        if is_tail && self.tail_len.is_none() {
            return false;
        }
        let mut data = xor.data.clone();
        for (offset, part) in self.parts[start..end].iter().enumerate() {
            if start + offset == target {
                continue;
            }
            if let Some(part) = part {
                for (dst, src) in data.iter_mut().zip(part) {
                    *dst ^= *src;
                }
            }
        }
        if is_tail {
            if let Some(len) = self.tail_len {
                data.truncate(usize::from(len));
            }
        }
        self.parts[target] = Some(data);
        self.received += 1;
        true
    }

    fn is_complete(&self) -> bool {
        self.received == self.parts.len()
    }
}

impl VideoDatagramReassembler {
    pub fn new() -> Self {
        Self::default()
    }

    /// 自定义并发未完成帧上限；`max_frames` 为 0 时钳到 1。
    pub fn with_capacity(max_frames: usize) -> Self {
        Self {
            pending: BTreeMap::new(),
            order: VecDeque::new(),
            completed: BTreeSet::new(),
            tails: BTreeMap::new(),
            ready: VecDeque::new(),
            max_frames: max_frames.max(1),
        }
    }

    /// 同时跟踪的未完成帧数上限。
    pub fn max_frames(&self) -> usize {
        self.max_frames
    }

    pub fn pending_frames(&self) -> usize {
        self.pending.len()
    }

    /// 淘汰最早到达的未完成帧，腾出一个名额。
    fn evict_oldest(&mut self) {
        if let Some(oldest) = self.order.pop_front() {
            self.pending.remove(&oldest);
            self.tails.remove(&oldest);
        }
    }

    /// 指定帧的缺片位图，按 64 位分组；最多 16 个字（1024 片）。
    pub fn missing_words(&self, frame_id: u32) -> Vec<u64> {
        let Some(frame) = self.pending.get(&frame_id) else {
            return Vec::new();
        };
        let mut out = vec![0u64; frame.parts.len().div_ceil(64)];
        for (index, part) in frame.parts.iter().enumerate() {
            if part.is_none() {
                out[index / 64] |= 1u64 << (index % 64);
            }
        }
        out
    }

    pub fn push(
        &mut self,
        datagram: VideoDatagram,
    ) -> Result<Option<VideoDatagramFrame>, VideoDatagramError> {
        let header = datagram.header;
        header.validate()?;
        if self.completed.contains(&header.frame_id) {
            return Ok(None);
        }
        // `FRAME_TAIL` 声明了尾长时，末片长度必须与它一致（规范 §6.5.1），
        // 而且必须在**写入状态之前**判定：先写进去再报错的话，这一帧会卡在
        // pending 里且 `missing` 为 0，宿主既不重传也不请求 IDR（评审 A4）。
        if !header.is_parity() && header.frag_index == header.frag_count - 1 {
            let declared = self
                .pending
                .get(&header.frame_id)
                .and_then(|frame| frame.tail_len)
                .or_else(|| self.tails.get(&header.frame_id).copied());
            if let Some(tail) = declared {
                if datagram.payload.len() != usize::from(tail) {
                    let id = header.frame_id;
                    self.pending.remove(&id);
                    self.order.retain(|existing| *existing != id);
                    // 保留 `tails` 里的声明：重传的分片仍要被同一判据拦下。
                    return Err(VideoDatagramError::FrameMismatch(id));
                }
            }
        }
        if !self.pending.contains_key(&header.frame_id) {
            if self.pending.len() >= self.max_frames {
                self.evict_oldest();
            }
            self.order.push_back(header.frame_id);
        }
        let entry = self
            .pending
            .entry(header.frame_id)
            .or_insert_with(|| PendingFrame {
                key: header.is_key(),
                codec: header.codec,
                pts_us: header.pts_us,
                frag_count: header.frag_count,
                parts: vec![None; header.frag_count as usize],
                received: 0,
                fec_group: 0,
                parity: BTreeMap::new(),
                tail_len: self.tails.get(&header.frame_id).copied(),
            });
        if entry.frag_count != header.frag_count
            || entry.key != header.is_key()
            || entry.codec != header.codec
            || entry.pts_us != header.pts_us
        {
            return Err(VideoDatagramError::FrameMismatch(header.frame_id));
        }
        if header.is_parity() {
            if entry.fec_group != 0 && entry.fec_group != header.reserved {
                return Err(VideoDatagramError::FecMismatch(header.frame_id));
            }
            entry.fec_group = header.reserved;
            let rs = header.is_rs_parity();
            let key = (header.frag_index, header.parity_index(), rs);
            let slot = &mut entry.parity;
            match slot.get(&key) {
                Some(existing) if existing.data == datagram.payload && existing.rs == rs => {
                    return Ok(None)
                }
                Some(_) => return Err(VideoDatagramError::DuplicateConflict(header.frame_id)),
                None => {
                    // 未受信输入不得让 parity 表无上限增长（2.6.0 可到 ~1 GiB）。
                    // 上限与帧自洽：组数 × 槽位（小 G 时组数可以到 512，不能用常数 64 组）。
                    // 每组可同时存在 4 个 RS 槽位 + 1 个 XOR 槽位（§6.5.2 要求两者共存）。
                    let cap = usize::from(header.frag_count.div_ceil(u16::from(header.reserved)))
                        * (crate::fec::RS_PARITY_SLOTS + 1);
                    if slot.len() >= cap.min(MAX_PARITY_SHARDS_PER_FRAME) {
                        return Err(VideoDatagramError::TooManyParityShards(header.frame_id));
                    }
                    slot.insert(
                        key,
                        ParityShard {
                            data: datagram.payload,
                            rs,
                        },
                    );
                }
            }
        } else {
            let slot = &mut entry.parts[header.frag_index as usize];
            match slot {
                Some(existing) if existing == &datagram.payload => return Ok(None),
                Some(_) => return Err(VideoDatagramError::DuplicateConflict(header.frame_id)),
                None => {
                    *slot = Some(datagram.payload);
                    entry.received += 1;
                }
            }
        }
        // 只重算被这次插入影响的那一组：全量扫描会让未受信输入把 CPU 放大成 DoS。
        // 校验片的 `frag_index` **就是**组序号，数据片才需要用组大小换算。
        let group = usize::from(entry.fec_group);
        let affected = if group == 0 {
            None
        } else if header.is_parity() {
            Some(header.frag_index)
        } else {
            Some((u32::from(header.frag_index) / group as u32) as u16)
        };
        entry.recover_fec_groups(affected);
        if !entry.is_complete() {
            return Ok(None);
        }
        let pending = self.pending.remove(&header.frame_id).expect("entry exists");
        self.order.retain(|id| *id != header.frame_id);
        self.completed.insert(header.frame_id);
        while self.completed.len() > 1024 {
            if let Some(oldest) = self.completed.iter().next().copied() {
                self.completed.remove(&oldest);
            }
        }
        let mut payload = Vec::new();
        for part in pending.parts {
            payload.extend_from_slice(&part.expect("complete frame"));
        }
        Ok(Some(VideoDatagramFrame {
            frame_id: header.frame_id,
            key: pending.key,
            codec: pending.codec,
            pts_us: pending.pts_us,
            payload,
        }))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VideoDatagramError {
    ShortHeader,
    TooLarge(usize),
    BadFragmentCount(u16),
    BadFragmentIndex {
        index: u16,
        count: u16,
    },
    FrameTooLarge(usize),
    FrameMismatch(u32),
    DuplicateConflict(u32),
    BadFecGroup(u8),
    FecMismatch(u32),
    BadParityIndex(u8),
    UnevenShards,
    TooManyErasures {
        missing: usize,
        parity: usize,
    },
    FecSingular,
    /// 2.4.0：`FRAME_TAIL.tail_len` 超出 1..=1080。
    BadTailLen(u16),
    /// 单帧校验片数量超过 `MAX_PARITY_SHARDS_PER_FRAME`。
    TooManyParityShards(u32),
}

impl fmt::Display for VideoDatagramError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ShortHeader => write!(f, "video datagram shorter than header"),
            Self::TooLarge(n) => {
                write!(f, "video datagram is {n} bytes, limit {VIDEO_DATAGRAM_MTU}")
            }
            Self::BadFragmentCount(n) => write!(f, "invalid video fragment count {n}"),
            Self::BadFragmentIndex { index, count } => {
                write!(f, "video fragment index {index} out of range {count}")
            }
            Self::FrameTooLarge(n) => write!(
                f,
                "video frame is {n} bytes, exceeds datagram fragment limit"
            ),
            Self::FrameMismatch(id) => write!(f, "video frame {id} fragment metadata mismatch"),
            Self::DuplicateConflict(id) => {
                write!(f, "video frame {id} has conflicting duplicate fragment")
            }
            Self::BadFecGroup(group) => write!(f, "invalid video FEC group size {group}"),
            Self::FecMismatch(id) => write!(f, "video frame {id} FEC metadata mismatch"),
            Self::BadParityIndex(index) => write!(f, "invalid RS parity index {index}"),
            Self::UnevenShards => write!(f, "FEC shards must be evenly sized"),
            Self::TooManyErasures { missing, parity } => write!(
                f,
                "video frame has {missing} erasures but only {parity} usable parity shards"
            ),
            Self::FecSingular => write!(f, "FEC matrix is singular"),
            Self::BadTailLen(len) => write!(f, "FRAME_TAIL length {len} out of range"),
            Self::TooManyParityShards(id) => {
                write!(
                    f,
                    "video frame {id} exceeds the per-frame parity shard limit"
                )
            }
        }
    }
}

impl std::error::Error for VideoDatagramError {}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame_payload(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i % 251) as u8).collect()
    }

    /// 手算一个分组的 XOR 校验片，绕过编码端守门。
    fn xor_parity_of(
        fragments: &[VideoDatagram],
        group_index: usize,
        group_size: u8,
    ) -> VideoDatagram {
        let group = usize::from(group_size);
        let start = group_index * group;
        let mut parity = vec![0u8; VIDEO_DATAGRAM_PAYLOAD];
        for packet in fragments.iter().skip(start).take(group) {
            for (dst, src) in parity.iter_mut().zip(&packet.payload) {
                *dst ^= *src;
            }
        }
        VideoDatagram {
            header: VideoDatagramHeader {
                frame_id: fragments[0].header.frame_id,
                frag_index: group_index as u16,
                frag_count: fragments[0].header.frag_count,
                flags: fragments[0].header.flags | VIDEO_DATAGRAM_PARITY,
                codec: fragments[0].header.codec,
                reserved: group_size,
                pts_us: fragments[0].header.pts_us,
            },
            payload: parity,
        }
    }

    /// 尾片短于 1080 B 时，校验片无法表达它的真实长度；接收端不得把它填进尾槽。
    #[test]
    fn fec_does_not_reconstruct_the_final_fragment() {
        let payload = frame_payload(VIDEO_DATAGRAM_PAYLOAD * 16 - 780);
        let fragments = fragment_video(41, 3, true, Codec::Av1, &payload).unwrap();
        assert_eq!(fragments.len(), 16);
        assert!(fragments[15].payload.len() < VIDEO_DATAGRAM_PAYLOAD);
        // 外部实现仍可能发出这种校验片，接收端必须自己不采信。
        let parity = xor_parity_of(&fragments, 0, 16);

        let mut reassembler = VideoDatagramReassembler::new();
        for datagram in fragments.iter().take(15) {
            assert!(reassembler.push(datagram.clone()).unwrap().is_none());
        }
        assert!(reassembler.push(parity).unwrap().is_none());
        assert_eq!(reassembler.pending_frames(), 1);
        assert_eq!(reassembler.missing_words(41), vec![1u64 << 15]);
    }

    /// 含短尾片的满组不得生成校验片（它永远还原不出正确长度）。
    #[test]
    fn fec_skips_the_group_that_holds_a_short_tail_fragment() {
        let payload = frame_payload(VIDEO_DATAGRAM_PAYLOAD * 16 - 780);
        let fragments = fragment_video_fec(43, 5, true, Codec::H264, &payload, 16).unwrap();
        assert_eq!(fragments.len(), 16, "含短尾片的满组不得生成校验片");
        assert!(fragments.iter().all(|d| !d.header.is_parity()));
    }

    /// 尾片满长时保护照旧，不能把容错一并砍掉。
    #[test]
    fn fec_keeps_parity_when_every_fragment_is_full() {
        let payload = frame_payload(VIDEO_DATAGRAM_PAYLOAD * 16);
        let fragments = fragment_video_fec(44, 6, true, Codec::H264, &payload, 16).unwrap();
        assert_eq!(fragments.len(), 17);
        assert_eq!(fragments.iter().filter(|d| d.header.is_parity()).count(), 1);
    }

    /// 外部发送方仍可能给含短尾片的满组发校验片；此时非尾槽的丢片必须仍能正确还原。
    #[test]
    fn fec_still_recovers_a_middle_fragment_of_a_short_tail_group() {
        let payload = frame_payload(VIDEO_DATAGRAM_PAYLOAD * 16 - 780);
        let fragments = fragment_video(45, 7, true, Codec::Vp9, &payload).unwrap();
        assert_eq!(fragments.len(), 16);
        // 手造校验片：绕过编码端不为该组发 parity 的守门。
        let parity = xor_parity_of(&fragments, 0, 16);

        let mut reassembler = VideoDatagramReassembler::new();
        let mut frame = None;
        for (index, datagram) in fragments.iter().enumerate() {
            if index == 14 {
                continue;
            }
            frame = reassembler.push(datagram.clone()).unwrap().or(frame);
        }
        frame = reassembler.push(parity).unwrap().or(frame);
        let frame = frame.expect("非尾槽丢片应能用校验片还原");
        assert_eq!(frame.payload, payload);
    }

    /// 对端用不同 `frame_id` 发首片不得让 `pending` 无界增长（INV-05）。
    #[test]
    fn pending_frames_are_capped_and_oldest_is_evicted() {
        let payload = frame_payload(VIDEO_DATAGRAM_PAYLOAD * 2);
        let mut reassembler = VideoDatagramReassembler::new();
        for frame_id in 0..20u32 {
            let fragments = fragment_video(frame_id, 1, false, Codec::H264, &payload).unwrap();
            assert!(reassembler.push(fragments[0].clone()).unwrap().is_none());
        }
        assert_eq!(reassembler.pending_frames(), 8, "pending 必须有硬上限");
        // 最早到达的 0..=11 已被淘汰，最近 8 帧（12..=19）仍在。
        assert!(reassembler.missing_words(0).is_empty());
        assert_eq!(reassembler.missing_words(11).len(), 0);
        assert_eq!(reassembler.missing_words(12), vec![1u64 << 1]);
        assert_eq!(reassembler.missing_words(19), vec![1u64 << 1]);
    }

    /// 被淘汰的帧若再来分片，从零重开，而不是复活旧状态。
    #[test]
    fn evicted_frame_reopens_from_scratch() {
        let payload = frame_payload(VIDEO_DATAGRAM_PAYLOAD * 2);
        let mut reassembler = VideoDatagramReassembler::with_capacity(1);
        assert_eq!(reassembler.max_frames(), 1);

        let frame0 = fragment_video(0, 1, false, Codec::H264, &payload).unwrap();
        assert!(reassembler.push(frame0[0].clone()).unwrap().is_none());

        // 第二帧挤掉第一帧。
        let frame1 = fragment_video(1, 2, false, Codec::H264, &payload).unwrap();
        assert!(reassembler.push(frame1[0].clone()).unwrap().is_none());
        assert_eq!(reassembler.pending_frames(), 1);
        assert!(reassembler.missing_words(0).is_empty());

        // 旧帧的尾片重新开一帧：现在缺的是第 0 片。
        assert!(reassembler.push(frame0[1].clone()).unwrap().is_none());
        assert_eq!(reassembler.missing_words(0), vec![1u64]);
        assert_eq!(reassembler.pending_frames(), 1);
    }

    /// 端到端：丢帧尾分片不得产出长度错误的帧。
    #[test]
    fn short_tail_loss_is_not_recovered_into_an_oversized_frame() {
        let payload = frame_payload(VIDEO_DATAGRAM_PAYLOAD * 16 - 780);
        let fragments = fragment_video_fec(42, 4, true, Codec::H265, &payload, 16).unwrap();
        let mut reassembler = VideoDatagramReassembler::new();
        let mut frame = None;
        for (index, datagram) in fragments.into_iter().enumerate() {
            if index == 15 {
                continue;
            }
            frame = reassembler.push(datagram).unwrap().or(frame);
        }
        assert!(frame.is_none(), "尾片丢失不得产生长度错误的帧");
        assert_eq!(reassembler.pending_frames(), 1);
    }

    #[test]
    fn fragments_roundtrip_and_reassemble_out_of_order() {
        let payload = frame_payload(VIDEO_DATAGRAM_PAYLOAD * 2 + 17);
        let fragments = fragment_video(7, 123_456, true, Codec::H264, &payload).unwrap();
        assert_eq!(fragments.len(), 3);
        assert!(fragments.iter().all(|d| d.encode().unwrap().len() <= 1100));

        let mut reassembler = VideoDatagramReassembler::new();
        assert!(reassembler.push(fragments[2].clone()).unwrap().is_none());
        assert!(reassembler.push(fragments[0].clone()).unwrap().is_none());
        let frame = reassembler.push(fragments[1].clone()).unwrap().unwrap();
        assert_eq!(frame.frame_id, 7);
        assert!(frame.key);
        assert_eq!(frame.codec, Codec::H264.id());
        assert_eq!(frame.pts_us, 123_456);
        assert_eq!(frame.payload, payload);
        assert_eq!(reassembler.pending_frames(), 0);
    }

    #[test]
    fn duplicate_fragment_is_idempotent_and_conflict_is_rejected() {
        let payload = frame_payload(VIDEO_DATAGRAM_PAYLOAD + 10);
        let fragments = fragment_video(9, 1, false, Codec::Av1, &payload).unwrap();
        assert!(fragments.len() >= 2);
        let mut reassembler = VideoDatagramReassembler::new();
        assert!(reassembler.push(fragments[0].clone()).unwrap().is_none());
        assert!(reassembler.push(fragments[0].clone()).unwrap().is_none());

        let mut changed = fragments[0].clone();
        changed.payload[0] ^= 0xff;
        assert_eq!(
            reassembler.push(changed),
            Err(VideoDatagramError::DuplicateConflict(9))
        );
    }

    #[test]
    fn frame_metadata_mismatch_is_rejected() {
        let payload = frame_payload(VIDEO_DATAGRAM_PAYLOAD + 10);
        let fragments = fragment_video(11, 1, false, Codec::Vp9, &payload).unwrap();
        assert!(fragments.len() >= 2);
        let mut reassembler = VideoDatagramReassembler::new();
        assert!(reassembler.push(fragments[0].clone()).unwrap().is_none());
        let mut changed = fragments[0].clone();
        changed.header.pts_us = 2;
        assert_eq!(
            reassembler.push(changed),
            Err(VideoDatagramError::FrameMismatch(11))
        );
    }

    #[test]
    fn fec_recovers_one_missing_fragment_per_group() {
        let payload = frame_payload(VIDEO_DATAGRAM_PAYLOAD * 17 + 5);
        let fragments = fragment_video_fec(21, 7, true, Codec::H265, &payload, 8).unwrap();
        assert_eq!(fragments.len(), 18 + 2);
        let mut reassembler = VideoDatagramReassembler::new();
        let mut frame = None;
        for (index, datagram) in fragments.into_iter().enumerate() {
            if index == 3 {
                continue;
            }
            frame = reassembler.push(datagram).unwrap().or(frame);
        }
        let frame = frame.expect("FEC should recover the missing fragment");
        assert_eq!(frame.frame_id, 21);
        assert_eq!(frame.payload, payload);
        assert_eq!(reassembler.pending_frames(), 0);
    }

    #[test]
    fn large_frame_nack_covers_more_than_64_fragments() {
        use crate::fragment::SliceRecovery;
        let payload = frame_payload(VIDEO_DATAGRAM_PAYLOAD * 70);
        let fragments = fragment_video(31, 9, true, Codec::H264, &payload).unwrap();
        assert_eq!(fragments.len(), 70);
        let mut reassembler = VideoDatagramReassembler::new();
        for (index, datagram) in fragments.into_iter().enumerate() {
            if index == 3 || index == 67 {
                continue;
            }
            assert!(reassembler.push(datagram).unwrap().is_none());
        }
        let words = reassembler.missing_words(31);
        assert_eq!(words.len(), 2);
        let mut recovery = SliceRecovery::default();
        let nack = recovery.observe_words(31, &words, 0).unwrap();
        assert_eq!(nack.words().count(), 2);
        assert_eq!(nack.missing_count(), 2);
        let encoded = nack.encode();
        assert_eq!(encoded.len(), 12 + 8);
        assert_eq!(crate::plane::SliceNack::decode(&encoded).unwrap(), nack);
    }

    #[test]
    fn oversize_datagram_is_rejected() {
        let err = VideoDatagram::decode(&vec![0u8; VIDEO_DATAGRAM_MTU + 1]).unwrap_err();
        assert_eq!(err, VideoDatagramError::TooLarge(VIDEO_DATAGRAM_MTU + 1));
    }
}

/// 2.3.0 丢包预测：给定一帧当前的收片状态，判断「不再收到任何数据分片」时
/// 它是否已经**证明**凑不齐。
///
/// 判据只有一条：某组内缺失片数 > 该组可用校验片数（0 或 1），且缺的不是
/// 可以被后续重传补上的位置时——即 `missing - recoverable > 0`。
/// 帧尾槽位按 §6.5 不可用校验片还原，因此尾槽缺失也算不可恢复。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LossPrediction {
    /// 当前缺失的数据分片数。
    pub missing: u32,
    /// 其中已经确定无法由已有校验片还原的数量。
    pub unrecoverable: u32,
    /// 是否应立即 NACK/请求，而不是等 20 ms 定时路径。
    pub nack_now: bool,
}

impl VideoDatagramReassembler {
    /// 预测指定帧的可完成性；帧不在待重组表里时返回 `None`。
    pub fn predict(&self, frame_id: u32) -> Option<LossPrediction> {
        let frame = self.pending.get(&frame_id)?;
        let total = frame.parts.len();
        if total == 0 {
            return None;
        }
        let group = usize::from(frame.fec_group);
        let missing_indexes: Vec<usize> = (0..total)
            .filter(|index| frame.parts[*index].is_none())
            .collect();
        if missing_indexes.is_empty() {
            return Some(LossPrediction {
                missing: 0,
                unrecoverable: 0,
                nack_now: false,
            });
        }
        let mut unrecoverable = 0u32;
        if group == 0 {
            // 没有校验片信息：缺片一律无法自愈，只能等重传或 IDR。
            unrecoverable = missing_indexes.len() as u32;
        } else {
            let groups = total.div_ceil(group);
            for group_index in 0..groups {
                let start = group_index * group;
                let end = (start + group).min(total);
                let missing_in_group: Vec<usize> = (start..end)
                    .filter(|index| frame.parts[*index].is_none())
                    .collect();
                if missing_in_group.is_empty() {
                    continue;
                }
                let parity_available = frame
                    .parity
                    .keys()
                    .any(|(g, _, _)| usize::from(*g) == group_index);
                let tail_missing = missing_in_group.last().copied() == Some(total - 1);
                // 尾槽不被校验片保护（§6.5），所以它能吃掉的容错名额是 0。
                let recoverable = if parity_available && !tail_missing {
                    1
                } else {
                    0
                };
                unrecoverable += missing_in_group.len().saturating_sub(recoverable) as u32;
            }
        }
        Some(LossPrediction {
            missing: missing_indexes.len() as u32,
            unrecoverable,
            nack_now: unrecoverable > 0,
        })
    }

    /// 作废 `first..=last` 区间内仍在等片的帧，**释放 pending 名额**。
    ///
    /// 返回被丢弃的帧号；`completed` 集合不变（已完成帧本来就不占名额）。
    pub fn discard_range(&mut self, first: u32, last: u32) -> Vec<u32> {
        if first > last {
            return Vec::new();
        }
        let dropped: Vec<u32> = self
            .pending
            .keys()
            .copied()
            .filter(|id| *id >= first && *id <= last)
            .collect();
        for id in &dropped {
            self.pending.remove(id);
        }
        self.order.retain(|id| !(*id >= first && *id <= last));
        dropped
    }
}

/// 2.4.0：`flags` bit2 表示校验片是 Reed–Solomon 而不是 XOR。
pub const VIDEO_DATAGRAM_RS_PARITY: u16 = 1 << 2;
/// 2.4.0：RS 校验片在本组内的序号写在 `flags` 的 bit8–15。
pub const VIDEO_DATAGRAM_PARITY_INDEX_SHIFT: u32 = 8;
/// 每组最多的 RS 校验片数（与 `flags` 高字节取值域一致）。
pub const MAX_RS_PARITY_PER_GROUP: u8 = crate::fec::MAX_RS_PARITY as u8;

impl VideoDatagramHeader {
    pub fn is_rs_parity(&self) -> bool {
        self.is_parity() && self.flags & VIDEO_DATAGRAM_RS_PARITY != 0
    }

    /// RS 校验片在本组内的序号；非 RS 校验片恒为 0。
    pub fn parity_index(&self) -> u8 {
        if self.is_rs_parity() {
            ((self.flags >> VIDEO_DATAGRAM_PARITY_INDEX_SHIFT) & 0xff) as u8
        } else {
            0
        }
    }
}

/// 发送端的 FEC 策略。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FecPolicy {
    /// 组大小 `G`（2..=64）。
    pub group: u8,
    /// 每组校验片数：XOR 恒为 1，RS 允许 1..=4。
    pub parity: u8,
    /// 是否用 RS 后端（需 `FEATURE_FEC_RS`）。
    pub rs: bool,
    /// 是否允许为含短尾片的组生成校验片（需 `FEATURE_FEC_TAIL`）。
    pub protect_tail: bool,
}

impl Default for FecPolicy {
    fn default() -> Self {
        Self {
            group: VIDEO_DATAGRAM_FEC_GROUP,
            parity: 1,
            rs: false,
            protect_tail: false,
        }
    }
}

impl FecPolicy {
    pub fn validate(&self) -> Result<(), VideoDatagramError> {
        if !(2..=64).contains(&self.group) {
            return Err(VideoDatagramError::BadFecGroup(self.group));
        }
        if self.parity == 0
            || (!self.rs && self.parity > 1)
            || self.parity > MAX_RS_PARITY_PER_GROUP
        {
            return Err(VideoDatagramError::BadParityIndex(self.parity));
        }
        Ok(())
    }
}

/// 按策略生成数据分片 + 校验分片（2.4.0）。
///
/// - `rs = false` 时与 [`fragment_video_fec`] 逐字节等同（未协商的默认路径）；
/// - `protect_tail = false` 时仍跳过含短尾片的分组与不足 `G` 的尾组。
pub fn fragment_video_fec_policy(
    frame_id: u32,
    pts_us: u64,
    key: bool,
    codec: Codec,
    payload: &[u8],
    policy: FecPolicy,
) -> Result<Vec<VideoDatagram>, VideoDatagramError> {
    policy.validate()?;
    if !policy.rs && policy.parity == 1 {
        // XOR 只有 1 个校验片：保持 1.2.3 的实现与字节完全一致。
        if !policy.protect_tail {
            return fragment_video_fec(frame_id, pts_us, key, codec, payload, policy.group);
        }
        return fragment_video_fec_tail_protected(
            frame_id,
            pts_us,
            key,
            codec,
            payload,
            policy.group,
        );
    }
    let shards = fragment_video(frame_id, pts_us, key, codec, payload)?;
    let group = usize::from(policy.group);
    let mut out: Vec<VideoDatagram> = shards.clone();
    let groups = shards.len().div_ceil(group);
    for group_index in 0..groups {
        let start = group_index * group;
        let end = (start + group).min(shards.len());
        let members = &shards[start..end];
        if members.len() < group && !policy.protect_tail {
            // 不足一组的尾组：不生成校验片（与 1.2.3 一致）。
            continue;
        }
        let short_tail = members
            .last()
            .is_some_and(|m| m.payload.len() < VIDEO_DATAGRAM_PAYLOAD);
        if short_tail && !policy.protect_tail {
            continue;
        }
        // 校验片宽度恒为满长（见 §6.5）：只含尾片的组按缺位 0 补齐。
        let codec_len = VIDEO_DATAGRAM_PAYLOAD;
        let data: Vec<Vec<u8>> = members
            .iter()
            .map(|m| {
                let mut buf = m.payload.clone();
                buf.resize(codec_len, 0);
                buf
            })
            .collect();
        let fec = crate::fec::FecRs::new(data.len(), usize::from(policy.parity))
            .map_err(VideoDatagramError::from_fec)?;
        let parity = fec.encode(&data).map_err(VideoDatagramError::from_fec)?;
        for (index, shard) in parity.into_iter().enumerate() {
            out.push(VideoDatagram {
                header: VideoDatagramHeader {
                    frame_id,
                    frag_index: group_index as u16,
                    frag_count: shards[0].header.frag_count,
                    flags: shards[0].header.flags
                        | VIDEO_DATAGRAM_PARITY
                        | VIDEO_DATAGRAM_RS_PARITY
                        | ((index as u16) << VIDEO_DATAGRAM_PARITY_INDEX_SHIFT),
                    codec: codec.id(),
                    reserved: policy.group,
                    pts_us,
                },
                payload: shard,
            });
        }
    }
    Ok(out)
}

/// XOR 路径下允许保护含短尾片分组（需 `FEATURE_FEC_TAIL`）。
fn fragment_video_fec_tail_protected(
    frame_id: u32,
    pts_us: u64,
    key: bool,
    codec: Codec,
    payload: &[u8],
    group_size: u8,
) -> Result<Vec<VideoDatagram>, VideoDatagramError> {
    let shards = fragment_video(frame_id, pts_us, key, codec, payload)?;
    let group = usize::from(group_size);
    let mut out: Vec<VideoDatagram> = shards.clone();
    let groups = shards.len().div_ceil(group);
    for group_index in 0..groups {
        let start = group_index * group;
        let end = (start + group).min(shards.len());
        // 尾组可以不足 `group` 片：规范 §6.5.1 承诺「不足组按缺位 0 补齐」。
        // 校验片宽度**恒为** `VIDEO_DATAGRAM_PAYLOAD`（规范 §6.5 的显式不变量）：
        // 只含尾片的组也按缺位 0 补齐，否则对端按规范实现时会静默忽略（评审 A2）。
        let mut parity = vec![0u8; VIDEO_DATAGRAM_PAYLOAD];
        for member in &shards[start..end] {
            for (dst, src) in parity.iter_mut().zip(&member.payload) {
                *dst ^= *src;
            }
        }
        out.push(VideoDatagram {
            header: VideoDatagramHeader {
                frame_id,
                frag_index: group_index as u16,
                frag_count: shards[0].header.frag_count,
                flags: shards[0].header.flags | VIDEO_DATAGRAM_PARITY,
                codec: codec.id(),
                reserved: group_size,
                pts_us,
            },
            payload: parity,
        });
    }
    Ok(out)
}

impl VideoDatagramError {
    /// RS 码后端的错误在 DATAGRAM 层只表现为「这一组不可恢复」的配置错误。
    pub(crate) fn from_fec(err: crate::fec::FecError) -> Self {
        match err {
            crate::fec::FecError::BadParams { data, parity } => {
                Self::BadFecGroup(u8::try_from(parity).unwrap_or(u8::MAX)).or_bad_data(data)
            }
            crate::fec::FecError::UnevenShards => Self::UnevenShards,
            crate::fec::FecError::TooManyErasures { missing, parity } => {
                Self::TooManyErasures { missing, parity }
            }
            crate::fec::FecError::Singular | crate::fec::FecError::MissingParity => {
                Self::FecSingular
            }
        }
    }

    fn or_bad_data(self, _data: usize) -> Self {
        self
    }
}

impl VideoDatagramReassembler {
    /// 记录 `FRAME_TAIL` 声明的末片有效长度（2.4.0，需 `FEATURE_FEC_TAIL`）。
    ///
    /// 可以在数据分片之前到达；只保留最近 [`MAX_PENDING_DATAGRAM_FRAMES`] × 4 条。
    pub fn set_tail(&mut self, frame_id: u32, tail_len: u16) -> Result<(), VideoDatagramError> {
        if tail_len == 0 || usize::from(tail_len) > VIDEO_DATAGRAM_PAYLOAD {
            return Err(VideoDatagramError::BadTailLen(tail_len));
        }
        self.tails.insert(frame_id, tail_len);
        while self.tails.len() > MAX_PENDING_DATAGRAM_FRAMES * 4 {
            if let Some(oldest) = self.tails.keys().next().copied() {
                self.tails.remove(&oldest);
            } else {
                break;
            }
        }
        // 末片已经到达时做反向校验：声明值必须与它一致（评审 A4）。
        let mismatch = self
            .pending
            .get(&frame_id)
            .and_then(|frame| frame.parts.last().and_then(|p| p.as_ref()))
            .is_some_and(|last| last.len() != usize::from(tail_len));
        if mismatch {
            self.pending.remove(&frame_id);
            self.order.retain(|id| *id != frame_id);
            return Err(VideoDatagramError::FrameMismatch(frame_id));
        }
        if let Some(frame) = self.pending.get_mut(&frame_id) {
            frame.tail_len = Some(tail_len);
            frame.recover_fec();
            // `recover_fec()` 可能刚好把帧补齐。`set_tail` 不能返回帧，所以补完的
            // 帧必须进到可取出队列，否则它会永远卡在 pending（`missing` 为 0、
            // 不 NACK、还占一个并发名额）。
            if frame.is_complete() {
                let pending = self.pending.remove(&frame_id).expect("entry exists");
                self.order.retain(|id| *id != frame_id);
                let mut payload = Vec::new();
                for part in pending.parts {
                    payload.extend_from_slice(&part.expect("complete frame"));
                }
                self.ready.push_back(VideoDatagramFrame {
                    frame_id,
                    key: pending.key,
                    codec: pending.codec,
                    pts_us: pending.pts_us,
                    payload,
                });
            }
        }
        Ok(())
    }

    /// 取出 `set_tail` 期间补齐的帧。
    ///
    /// `FRAME_TAIL` 与 DATAGRAM 走两条路径、无跨路径顺序保证，所以尾长可能晚于
    /// 全部分片到达；`set_tail` 本身返回 `Result<(), _>`，宿主必须在这里收帧。
    pub fn take_ready(&mut self) -> Option<VideoDatagramFrame> {
        self.ready.pop_front()
    }

    /// 某帧已知的尾长。
    pub fn tail_len(&self, frame_id: u32) -> Option<u16> {
        self.tails.get(&frame_id).copied()
    }
}

#[cfg(test)]
mod tail_and_rs_tests {
    use super::*;

    fn payload(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i % 251) as u8).collect()
    }

    /// 未协商（默认策略）必须与 1.2.3 逐字节等同。
    #[test]
    fn default_policy_is_byte_identical_to_legacy_xor() {
        let payload = payload(VIDEO_DATAGRAM_PAYLOAD * 16 - 700);
        let legacy = fragment_video_fec(7, 1, true, Codec::H264, &payload, 16).unwrap();
        let policy =
            fragment_video_fec_policy(7, 1, true, Codec::H264, &payload, FecPolicy::default())
                .unwrap();
        assert_eq!(legacy.len(), policy.len());
        for (a, b) in legacy.iter().zip(&policy) {
            assert_eq!(a.header, b.header);
            assert_eq!(a.payload, b.payload);
        }
    }

    /// 声明了尾长之后，短尾片可以还原，且帧长精确等于原帧。
    #[test]
    fn declared_tail_is_recovered_exactly() {
        let payload = payload(VIDEO_DATAGRAM_PAYLOAD * 16 - 700);
        let tail_len = payload.len() % VIDEO_DATAGRAM_PAYLOAD;
        assert!(tail_len > 0 && tail_len < VIDEO_DATAGRAM_PAYLOAD);
        let policy = FecPolicy {
            protect_tail: true,
            ..FecPolicy::default()
        };
        let fragments =
            fragment_video_fec_policy(11, 2, true, Codec::H264, &payload, policy).unwrap();
        assert!(
            fragments.iter().any(|d| d.header.is_parity()),
            "protect_tail 时含短尾片的组必须生成校验片"
        );

        let mut reassembler = VideoDatagramReassembler::new();
        reassembler.set_tail(11, tail_len as u16).unwrap();
        let mut completed = None;
        for datagram in fragments.iter() {
            // 丢掉最后一片（短尾片），只能靠校验片还原。
            if !datagram.header.is_parity() && datagram.header.frag_index == 15 {
                continue;
            }
            if let Some(frame) = reassembler.push(datagram.clone()).unwrap() {
                completed = Some(frame);
            }
        }
        let frame = completed.expect("声明尾长后应能用校验片还原短尾片");
        assert_eq!(frame.payload.len(), payload.len(), "帧长必须精确等于原帧");
        assert_eq!(frame.payload, payload);
    }

    /// 没有 `FRAME_TAIL` 时仍不得还原最后一槽（1.2.3 规则）。
    #[test]
    fn without_a_tail_declaration_the_last_slot_stays_unrecovered() {
        let payload = payload(VIDEO_DATAGRAM_PAYLOAD * 16 - 700);
        let policy = FecPolicy {
            protect_tail: true,
            ..FecPolicy::default()
        };
        let fragments =
            fragment_video_fec_policy(12, 2, true, Codec::H264, &payload, policy).unwrap();
        let mut reassembler = VideoDatagramReassembler::new();
        for datagram in fragments.iter() {
            if !datagram.header.is_parity() && datagram.header.frag_index == 15 {
                continue;
            }
            assert!(reassembler.push(datagram.clone()).unwrap().is_none());
        }
        assert_eq!(reassembler.pending_frames(), 1);
        assert_eq!(reassembler.missing_words(12), vec![1u64 << 15]);
        let prediction = reassembler.predict(12).unwrap();
        assert!(prediction.nack_now, "尾槽缺失且无尾长声明 → 只能重传/IDR");
    }

    /// RS 后端：丢 2 片可恢复。
    #[test]
    fn rs_recovers_two_erasures_in_a_group() {
        let payload = payload(VIDEO_DATAGRAM_PAYLOAD * 16);
        let policy = FecPolicy {
            rs: true,
            parity: 2,
            ..FecPolicy::default()
        };
        let fragments =
            fragment_video_fec_policy(21, 3, true, Codec::Av1, &payload, policy).unwrap();
        assert_eq!(fragments.iter().filter(|d| d.header.is_parity()).count(), 2);
        assert!(fragments
            .iter()
            .all(|d| !d.header.is_parity() || d.header.is_rs_parity()));

        let mut reassembler = VideoDatagramReassembler::new();
        let mut completed = None;
        for datagram in fragments.iter() {
            if !datagram.header.is_parity()
                && (datagram.header.frag_index == 4 || datagram.header.frag_index == 9)
            {
                continue;
            }
            if let Some(frame) = reassembler.push(datagram.clone()).unwrap() {
                completed = Some(frame);
            }
        }
        let frame = completed.expect("RS 下丢 2 片应可恢复");
        assert_eq!(frame.payload, payload);
    }

    /// RS 下丢 3 片（m=2）不得被错误还原，只能等重传。
    #[test]
    fn rs_does_not_invent_a_frame_from_three_erasures() {
        let payload = payload(VIDEO_DATAGRAM_PAYLOAD * 16);
        let policy = FecPolicy {
            rs: true,
            parity: 2,
            ..FecPolicy::default()
        };
        let fragments =
            fragment_video_fec_policy(22, 3, true, Codec::Av1, &payload, policy).unwrap();
        let mut reassembler = VideoDatagramReassembler::new();
        for datagram in fragments.iter() {
            if !datagram.header.is_parity() && matches!(datagram.header.frag_index, 1 | 5 | 12) {
                continue;
            }
            assert!(reassembler.push(datagram.clone()).unwrap().is_none());
        }
        assert_eq!(reassembler.pending_frames(), 1);
        let prediction = reassembler.predict(22).unwrap();
        assert!(prediction.nack_now);
    }

    /// RS 校验片的序号写在 `flags` 高字节，`reserved` 仍是组大小。
    #[test]
    fn rs_parity_index_lives_in_the_high_flags_byte() {
        let header = VideoDatagramHeader {
            frame_id: 1,
            frag_index: 0,
            frag_count: 16,
            flags: VIDEO_DATAGRAM_PARITY
                | VIDEO_DATAGRAM_RS_PARITY
                | ((3u16) << VIDEO_DATAGRAM_PARITY_INDEX_SHIFT),
            codec: 0,
            reserved: 16,
            pts_us: 0,
        };
        let decoded = VideoDatagramHeader::decode(&header.encode()).unwrap();
        assert_eq!(decoded, header);
        assert!(decoded.is_rs_parity());
        assert_eq!(decoded.parity_index(), 3);
        assert_eq!(decoded.reserved, 16);
    }

    #[test]
    fn bad_tail_length_is_rejected() {
        let mut reassembler = VideoDatagramReassembler::new();
        assert_eq!(
            reassembler.set_tail(1, 0),
            Err(VideoDatagramError::BadTailLen(0))
        );
        assert_eq!(
            reassembler.set_tail(1, (VIDEO_DATAGRAM_PAYLOAD + 1) as u16),
            Err(VideoDatagramError::BadTailLen(
                (VIDEO_DATAGRAM_PAYLOAD + 1) as u16
            ))
        );
        assert_eq!(reassembler.tail_len(1), None);
    }
}

/// 单帧允许积压的校验片**硬**上限（绝对封顶，不是每帧实际上限）。
///
/// 2.6.0 没有这个上限，未受信对端可让单帧 parity 表长到 ~141 MB。每帧的实际上限是
/// `div_ceil(frag_count, G) × RS_PARITY_SLOTS`（小 G 时组数可到 512），但不得超这里：
/// `MAX_VIDEO_FRAGMENTS.div_ceil(2) × 4 = 2048` 片 ≈ 2.2 MB/帧。
pub const MAX_PARITY_SHARDS_PER_FRAME: usize =
    (MAX_VIDEO_FRAGMENTS as usize).div_ceil(2) * (crate::fec::RS_PARITY_SLOTS + 1);

#[cfg(test)]
mod review_fix_tests {
    use super::*;

    fn frame_payload(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i % 251) as u8).collect()
    }

    /// 评审 3：丢掉序号更高的校验片后，仍必须用正确系数还原（不能静默坏帧）。
    #[test]
    fn losing_a_higher_indexed_parity_shard_still_recovers_correctly() {
        let codec = crate::fec::FecRs::new(8, 2).unwrap();
        let shards: Vec<Vec<u8>> = (0..8).map(|i| vec![i as u8 + 1; 32]).collect();
        let parity = codec.encode(&shards).unwrap();
        // 只收到 index=0，index=1 丢了；缺一个数据片。
        let decoder = crate::fec::FecRs::new(8, crate::fec::RS_PARITY_SLOTS).unwrap();
        let mut received: Vec<Option<Vec<u8>>> = shards.iter().cloned().map(Some).collect();
        received[2] = None;
        let mut parity_view: Vec<Option<Vec<u8>>> = vec![None; crate::fec::RS_PARITY_SLOTS];
        parity_view[0] = Some(parity[0].clone());
        assert_eq!(decoder.decode(&mut received, &parity_view), Ok(1));
        assert_eq!(
            received[2].as_ref().unwrap(),
            &shards[2],
            "必须还原出原字节，而不是 Ok 的坏帧"
        );
    }

    /// 评审 2：parity_index 不得超出槽位数；非 RS 校验片的高字节必须是 0。
    #[test]
    fn parity_index_from_the_wire_is_bounded() {
        let mut header = VideoDatagramHeader {
            frame_id: 1,
            frag_index: 0,
            frag_count: 64,
            flags: VIDEO_DATAGRAM_PARITY | VIDEO_DATAGRAM_RS_PARITY,
            codec: 0,
            reserved: 16,
            pts_us: 0,
        };
        header.flags |= 5u16 << VIDEO_DATAGRAM_PARITY_INDEX_SHIFT;
        assert_eq!(
            header.encode().len(),
            VIDEO_DATAGRAM_HEADER,
            "编码不做校验，解码/解析才判"
        );
        assert_eq!(
            VideoDatagramHeader::decode(&header.encode()),
            Err(VideoDatagramError::BadParityIndex(5))
        );
        // 非 RS 校验片不允许携带高字节。
        let xor_with_index = VideoDatagramHeader {
            flags: VIDEO_DATAGRAM_PARITY | (3u16 << VIDEO_DATAGRAM_PARITY_INDEX_SHIFT),
            ..header
        };
        assert_eq!(
            VideoDatagramHeader::decode(&xor_with_index.encode()),
            Err(VideoDatagramError::BadParityIndex(3))
        );
    }

    /// 评审 2：单帧校验片数量必须有上限，否则未受信对端能撑爆内存。
    #[test]
    fn per_frame_parity_shards_cover_the_worst_case() {
        // 最坏配置：frag_count=1024、G=2 → 512 组 × 4 槽 = 2048 片，必须全部收得下。
        // （2.6.1 用常数 256 做上限，会把 G=2 的合法发送端整帧打掉。）
        assert_eq!(
            MAX_PARITY_SHARDS_PER_FRAME,
            512 * (crate::fec::RS_PARITY_SLOTS + 1),
            "硬上限必须覆盖最坏组数（每组 4 个 RS 槽 + 1 个 XOR 槽）"
        );
        let mut reassembler = VideoDatagramReassembler::new();
        let mut pushed = 0usize;
        for group in 0..512u16 {
            // 每组：4 个 RS 槽位 + 1 个 XOR 槽位（§6.5.2 要求两者共存）
            for slot in 0..=crate::fec::RS_PARITY_SLOTS as u16 {
                let flags = if slot < crate::fec::RS_PARITY_SLOTS as u16 {
                    VIDEO_DATAGRAM_PARITY
                        | VIDEO_DATAGRAM_RS_PARITY
                        | (slot << VIDEO_DATAGRAM_PARITY_INDEX_SHIFT)
                } else {
                    VIDEO_DATAGRAM_PARITY
                };
                let datagram = VideoDatagram {
                    header: VideoDatagramHeader {
                        frame_id: 1,
                        frag_index: group,
                        frag_count: 1024,
                        flags,
                        codec: 0,
                        reserved: 2,
                        pts_us: 0,
                    },
                    payload: vec![0u8; VIDEO_DATAGRAM_PAYLOAD],
                };
                reassembler
                    .push(datagram)
                    .unwrap_or_else(|e| panic!("group={group} slot={slot} 被拒：{e:?}"));
                pushed += 1;
            }
        }
        assert_eq!(pushed, MAX_PARITY_SHARDS_PER_FRAME);
        // 超出槽位的 parity_index 与超出组数的 frag_index 都被头校验挡住。
        let too_many_index = VideoDatagram {
            header: VideoDatagramHeader {
                frame_id: 2,
                frag_index: 0,
                frag_count: 1024,
                flags: VIDEO_DATAGRAM_PARITY
                    | VIDEO_DATAGRAM_RS_PARITY
                    | ((crate::fec::RS_PARITY_SLOTS as u16) << VIDEO_DATAGRAM_PARITY_INDEX_SHIFT),
                codec: 0,
                reserved: 2,
                pts_us: 0,
            },
            payload: vec![0u8; VIDEO_DATAGRAM_PAYLOAD],
        };
        assert!(matches!(
            reassembler.push(too_many_index),
            Err(VideoDatagramError::BadParityIndex(_))
        ));
        let too_many_groups = VideoDatagram {
            header: VideoDatagramHeader {
                frame_id: 3,
                frag_index: 600,
                frag_count: 1024,
                flags: VIDEO_DATAGRAM_PARITY,
                codec: 0,
                reserved: 2,
                pts_us: 0,
            },
            payload: vec![0u8; VIDEO_DATAGRAM_PAYLOAD],
        };
        assert!(reassembler.push(too_many_groups).is_err());
    }

    /// 评审 10：短尾组（`frag_count % G != 0`）现在能生成也能恢复。
    #[test]
    fn short_tail_group_is_protected_and_recovered() {
        // 17 片：16 满 + 1 短；G=16 → 第二组只有 1 片。
        let payload = frame_payload(VIDEO_DATAGRAM_PAYLOAD * 16 + 500);
        let tail_len = (payload.len() - VIDEO_DATAGRAM_PAYLOAD * 16) as u16;
        for policy in [
            FecPolicy {
                group: 16,
                parity: 1,
                rs: false,
                protect_tail: true,
            },
            FecPolicy {
                group: 16,
                parity: 2,
                rs: true,
                protect_tail: true,
            },
        ] {
            let datagrams =
                fragment_video_fec_policy(7, 0, true, Codec::H264, &payload, policy).unwrap();
            let tail_parity: Vec<_> = datagrams
                .iter()
                .filter(|d| d.header.is_parity() && d.header.frag_index == 1)
                .collect();
            assert_eq!(
                tail_parity.len(),
                usize::from(policy.parity),
                "尾组必须生成校验片"
            );

            let mut reassembler = VideoDatagramReassembler::new();
            reassembler.set_tail(7, tail_len).unwrap();
            let mut completed = None;
            for datagram in &datagrams {
                // 丢掉尾片本身，只能靠尾组校验片还原。
                if !datagram.header.is_parity() && datagram.header.frag_index == 16 {
                    continue;
                }
                if let Some(frame) = reassembler.push(datagram.clone()).unwrap() {
                    completed = Some(frame);
                }
            }
            let frame = completed.expect("尾组保护后应能还原短尾片");
            assert_eq!(
                frame.payload, payload,
                "rs={} 时帧内容必须逐字节一致",
                policy.rs
            );
        }
    }

    /// 评审 10：`tail_len` 与实际末片长度不一致时必须丢弃整帧。
    #[test]
    fn tail_len_must_match_the_actual_last_fragment() {
        let payload = frame_payload(VIDEO_DATAGRAM_PAYLOAD * 3 + 10);
        let datagrams = fragment_video(9, 0, true, Codec::H264, &payload).unwrap();
        let mut reassembler = VideoDatagramReassembler::new();
        // 声明一个错误的尾长（比真实末片长 1 字节）。
        reassembler.set_tail(9, 11).unwrap();
        let mut last_err = None;
        for datagram in datagrams {
            if let Err(e) = reassembler.push(datagram) {
                last_err = Some(e);
                break;
            }
        }
        assert_eq!(
            last_err,
            Some(VideoDatagramError::FrameMismatch(9)),
            "尾长与末片不一致必须报错，不能按错误的长度拼接"
        );
    }

    /// 校验片长度不对时视为不可用，不得补零后「成功恢复」。
    #[test]
    fn truncated_parity_shard_is_not_used_for_recovery() {
        let payload = frame_payload(VIDEO_DATAGRAM_PAYLOAD * 4);
        let policy = FecPolicy {
            group: 4,
            parity: 1,
            rs: true,
            protect_tail: false,
        };
        let datagrams =
            fragment_video_fec_policy(11, 0, true, Codec::H264, &payload, policy).unwrap();
        let mut reassembler = VideoDatagramReassembler::new();
        for datagram in datagrams {
            if datagram.header.is_parity() {
                // 发一个 10 字节的短校验片：必须被忽略。
                let mut bad = datagram.clone();
                bad.payload = vec![0u8; 10];
                assert!(reassembler.push(bad).unwrap().is_none());
                continue;
            }
            if datagram.header.frag_index == 2 {
                continue; // 丢一片数据
            }
            assert!(reassembler.push(datagram).unwrap().is_none());
        }
        assert_eq!(reassembler.pending_frames(), 1, "不得用短校验片拼出帧");
    }
}

#[cfg(test)]
mod round2_fix_tests {
    use super::*;

    fn payload(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i % 251) as u8).collect()
    }

    /// 评审 A2：按规范（满 1080 B、缺位补 0）发来的尾组校验片必须能用。
    #[test]
    fn spec_form_full_width_tail_parity_is_accepted() {
        let payload = payload(VIDEO_DATAGRAM_PAYLOAD * 16 + 500);
        let tail_len = (payload.len() - VIDEO_DATAGRAM_PAYLOAD * 16) as u16;
        let policy = FecPolicy {
            group: 16,
            parity: 1,
            rs: false,
            protect_tail: true,
        };
        let datagrams =
            fragment_video_fec_policy(1, 0, true, Codec::H264, &payload, policy).unwrap();
        // 发送端现在恒为满长。
        let tail_parity = datagrams
            .iter()
            .find(|d| d.header.is_parity() && d.header.frag_index == 1)
            .expect("尾组校验片");
        assert_eq!(tail_parity.payload.len(), VIDEO_DATAGRAM_PAYLOAD);

        let mut reassembler = VideoDatagramReassembler::new();
        reassembler.set_tail(1, tail_len).unwrap();
        let mut completed = None;
        for datagram in &datagrams {
            if !datagram.header.is_parity() && datagram.header.frag_index == 16 {
                continue; // 丢尾片，只能靠校验片还原
            }
            if let Some(frame) = reassembler.push(datagram.clone()).unwrap() {
                completed = Some(frame);
            }
        }
        assert_eq!(completed.expect("满长尾组校验片应能还原").payload, payload);
    }

    /// 评审 A4：尾长不符时必须**丢弃整帧**，不能卡在 pending 里。
    #[test]
    fn mismatched_tail_len_discards_the_frame() {
        let payload = payload(VIDEO_DATAGRAM_PAYLOAD * 3 + 10);
        let datagrams = fragment_video(9, 0, true, Codec::H264, &payload).unwrap();
        let mut reassembler = VideoDatagramReassembler::new();
        reassembler.set_tail(9, 11).unwrap(); // 实际末片 10 B
        let mut err = None;
        for datagram in datagrams {
            if let Err(e) = reassembler.push(datagram) {
                err = Some(e);
                break;
            }
        }
        assert_eq!(err, Some(VideoDatagramError::FrameMismatch(9)));
        assert_eq!(
            reassembler.pending_frames(),
            0,
            "坏帧必须被丢弃，不能留在 pending"
        );
        assert_eq!(
            reassembler.tail_len(9),
            Some(11),
            "重传的分片仍必须被同一判据拦下（保留声明）"
        );
    }

    /// 评审 A4：`FRAME_TAIL` 晚到也要做反向校验。
    #[test]
    fn late_tail_declaration_is_validated() {
        let payload = payload(VIDEO_DATAGRAM_PAYLOAD * 2 + 10);
        let datagrams = fragment_video(12, 0, true, Codec::H264, &payload).unwrap();
        let mut reassembler = VideoDatagramReassembler::new();
        // 留第一片不收：末片已到（长度可见），帧仍在 pending，正好测反向校验。
        for datagram in datagrams.iter().filter(|d| d.header.frag_index != 0) {
            assert!(reassembler.push(datagram.clone()).unwrap().is_none());
        }
        assert_eq!(reassembler.pending_frames(), 1);
        // 迟到的错误声明：末片已经到达且长度不符，必须直接丢帧。
        assert_eq!(
            reassembler.set_tail(12, 999),
            Err(VideoDatagramError::FrameMismatch(12))
        );
        assert_eq!(reassembler.pending_frames(), 0);
    }

    /// 评审 A5：同组同槽位的 RS 与 XOR 不得互相判成 DuplicateConflict。
    #[test]
    fn rs_and_xor_on_the_same_slot_do_not_collide() {
        let mut reassembler = VideoDatagramReassembler::new();
        let header = |flags: u16| VideoDatagramHeader {
            frame_id: 1,
            frag_index: 0,
            frag_count: 8,
            flags,
            codec: 0,
            reserved: 4,
            pts_us: 0,
        };
        let rs = VideoDatagram {
            header: header(VIDEO_DATAGRAM_PARITY | VIDEO_DATAGRAM_RS_PARITY),
            payload: vec![1u8; VIDEO_DATAGRAM_PAYLOAD],
        };
        let xor = VideoDatagram {
            header: header(VIDEO_DATAGRAM_PARITY),
            payload: vec![2u8; VIDEO_DATAGRAM_PAYLOAD],
        };
        assert!(reassembler.push(rs).unwrap().is_none());
        assert!(
            reassembler.push(xor).unwrap().is_none(),
            "XOR 不得与 RS 冲突"
        );
        // 同一类别同槽位重复且内容不同才是冲突。
        let conflicting = VideoDatagram {
            header: header(VIDEO_DATAGRAM_PARITY | VIDEO_DATAGRAM_RS_PARITY),
            payload: vec![3u8; VIDEO_DATAGRAM_PAYLOAD],
        };
        assert_eq!(
            reassembler.push(conflicting),
            Err(VideoDatagramError::DuplicateConflict(1))
        );
    }
}

#[cfg(test)]
mod round3_fix_tests {
    use super::*;

    fn payload(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i % 251) as u8).collect()
    }

    /// 第三轮评审：`set_tail` 补齐的帧必须能取出，不能卡在 pending。
    #[test]
    fn a_late_tail_that_completes_a_frame_is_delivered() {
        let payload = payload(VIDEO_DATAGRAM_PAYLOAD * 3 + 10);
        let tail_len = 10u16;
        let policy = FecPolicy {
            group: 4,
            parity: 1,
            rs: false,
            protect_tail: true,
        };
        let datagrams =
            fragment_video_fec_policy(5, 0, true, Codec::H264, &payload, policy).unwrap();
        let mut reassembler = VideoDatagramReassembler::new();
        // 尾长还没到：先喂全部分片（尾槽缺失时无法用校验片还原）。
        let mut completed = None;
        for datagram in &datagrams {
            if !datagram.header.is_parity() && datagram.header.frag_index == 3 {
                continue;
            }
            if let Some(frame) = reassembler.push(datagram.clone()).unwrap() {
                completed = Some(frame);
            }
        }
        // 尾长迟到 → set_tail 期间补齐。
        reassembler.set_tail(5, tail_len).unwrap();
        let frame = reassembler
            .take_ready()
            .expect("set_tail 补齐的帧必须能取出");
        assert_eq!(frame.frame_id, 5);
        assert_eq!(frame.payload, payload);
        assert!(completed.is_none());
        assert_eq!(reassembler.pending_frames(), 0);
    }

    /// 第三轮评审：尾长不符丢弃后，重传仍必须被拦下（声明不能被删）。
    #[test]
    fn discard_keeps_the_tail_declaration_so_retransmits_stay_rejected() {
        let payload = payload(VIDEO_DATAGRAM_PAYLOAD * 3 + 10);
        let datagrams = fragment_video(9, 0, true, Codec::H264, &payload).unwrap();
        let mut reassembler = VideoDatagramReassembler::new();
        reassembler.set_tail(9, 11).unwrap(); // 实际末片 10 B
        let mut err = None;
        for datagram in datagrams.clone() {
            if let Err(e) = reassembler.push(datagram) {
                err = Some(e);
                break;
            }
        }
        assert_eq!(err, Some(VideoDatagramError::FrameMismatch(9)));
        // 重传同一批分片：仍然要被同一判据拦下，不得拼出「声明 11 实际 10」的帧。
        let mut delivered = None;
        let mut second_err = None;
        for datagram in datagrams {
            match reassembler.push(datagram) {
                Ok(frame) => delivered = delivered.or(frame),
                Err(e) => {
                    second_err = Some(e);
                    break;
                }
            }
        }
        assert!(delivered.is_none(), "重传不得绕过尾长校验");
        assert_eq!(second_err, Some(VideoDatagramError::FrameMismatch(9)));
    }
}

#[cfg(test)]
mod round3_width_tests {
    use super::*;

    fn payload(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i % 251) as u8).collect()
    }

    /// 2.6.2 曾把「只含尾片那一组」的校验片按 `tail_len` 宽发出；
    /// 2.6.3+ 统一满宽，但接收端必须继续接受这种短形式（补零等价）。
    #[test]
    fn legacy_short_width_tail_parity_still_recovers() {
        for rs in [false, true] {
            let payload = payload(VIDEO_DATAGRAM_PAYLOAD * 16 + 500);
            let tail_len = (payload.len() - VIDEO_DATAGRAM_PAYLOAD * 16) as u16;
            let policy = FecPolicy {
                group: 16,
                parity: 1,
                rs,
                protect_tail: true,
            };
            let datagrams =
                fragment_video_fec_policy(11, 0, true, Codec::H264, &payload, policy).unwrap();
            let mut reassembler = VideoDatagramReassembler::new();
            reassembler.set_tail(11, tail_len).unwrap();
            let mut completed = None;
            for datagram in &datagrams {
                let mut datagram = datagram.clone();
                // 把只含尾片那组的校验片缩成 2.6.2 的短形式。
                if datagram.header.is_parity() && datagram.header.frag_index == 1 {
                    datagram.payload.truncate(usize::from(tail_len));
                }
                if !datagram.header.is_parity() && datagram.header.frag_index == 16 {
                    continue;
                }
                if let Some(frame) = reassembler.push(datagram).unwrap() {
                    completed = Some(frame);
                }
            }
            let frame = completed.expect("短形式尾组校验片必须能还原");
            assert_eq!(frame.payload, payload, "rs={rs}");
        }
    }
}
