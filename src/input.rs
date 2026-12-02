//! 2.2.0 输入合并与队列语义（纯算法，不入线格式）。
//!
//! 合并规则只有四条，其余一律不合并：
//!
//! 1. 只有**同类型 + 同修饰 + 同触点集合**才能合并；
//! 2. 按键/按钮/滚轮边沿永不合并（边沿丢失就是丢事件）；
//! 3. 相对位移用饱和检查：加起来溢出就**停止合并**（保留两条），不回绕；
//! 4. 队列溢出时先释放所有按下态，再报告溢出。
//!
//! 这些规则是协议行为，不是实现细节：两端各自合并后仍必须得到同一次注入。

use std::collections::{BTreeSet, VecDeque};

use crate::data::{InputBatch, InputEvent, MAX_INPUT_EVENTS};

/// 触摸/笔的阶段值（`InputEvent::Touch.phase` / `Pen.phase`）。
pub mod phase {
    pub const DOWN: u8 = 0;
    pub const MOVE: u8 = 1;
    pub const UP: u8 = 2;
    pub const CANCEL: u8 = 3;
}

/// 合并两条**相邻**事件；返回 `None` 表示不合并。
///
/// `older` 已在队列里，`newer` 是刚到的那条；合并结果必须能在注入端产生
/// 与逐条注入等价的效果。
pub fn merge(older: &InputEvent, newer: &InputEvent) -> Option<InputEvent> {
    match (older, newer) {
        // 绝对移动：只保留最新位置。
        (InputEvent::Move { .. }, InputEvent::Move { .. }) => Some(newer.clone()),
        // 相对移动：求和；溢出即放弃合并（不回绕）。
        (InputEvent::MoveRel { dx: ax, dy: ay }, InputEvent::MoveRel { dx: bx, dy: by }) => {
            Some(InputEvent::MoveRel {
                dx: ax.checked_add(*bx)?,
                dy: ay.checked_add(*by)?,
            })
        }
        // 触摸移动：同触点 + 都是 MOVE 才合并。
        (
            InputEvent::Touch {
                id: aid,
                phase: aphase,
                ..
            },
            InputEvent::Touch {
                id: bid,
                phase: bphase,
                ..
            },
        ) if aid == bid && *aphase == phase::MOVE && *bphase == phase::MOVE => Some(newer.clone()),
        // 笔移动：同笔 + 同按键集合 + 都是 MOVE 才合并。
        (
            InputEvent::Pen {
                id: aid,
                phase: aphase,
                buttons: ab,
                ..
            },
            InputEvent::Pen {
                id: bid,
                phase: bphase,
                buttons: bb,
                ..
            },
        ) if aid == bid && ab == bb && *aphase == phase::MOVE && *bphase == phase::MOVE => {
            Some(newer.clone())
        }
        _ => None,
    }
}

/// 一次 `push` 的结果。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PushResult {
    /// 队列溢出：调用方必须**先**把 `releases` 发出去，再报告溢出。
    pub overflowed: bool,
    /// 释放所有按下态所需的事件（按 button/key/touch/pen 顺序生成）。
    pub releases: Vec<InputEvent>,
    /// 本次是否与队尾合并。
    pub merged: bool,
}

/// 有界输入队列：合并同类事件，并跟踪按下态，以便溢出时安全释放。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputQueue {
    capacity: usize,
    events: VecDeque<InputEvent>,
    buttons: BTreeSet<u8>,
    keys: BTreeSet<u16>,
    touches: BTreeSet<u8>,
    pens: BTreeSet<u8>,
}

impl InputQueue {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity,
            events: VecDeque::new(),
            buttons: BTreeSet::new(),
            keys: BTreeSet::new(),
            touches: BTreeSet::new(),
            pens: BTreeSet::new(),
        }
    }

    /// 默认容量与 §2.5 的 input 平面队列一致（4 096 条）。
    pub fn with_default_capacity() -> Self {
        Self::new(4_096)
    }

    pub fn len(&self) -> usize {
        self.events.len()
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// 是否还有按下未释放的状态。
    pub fn has_pressed(&self) -> bool {
        !self.buttons.is_empty()
            || !self.keys.is_empty()
            || !self.touches.is_empty()
            || !self.pens.is_empty()
    }

    /// 入队一条事件；返回是否合并、以及溢出时需要先发的释放事件。
    pub fn push(&mut self, event: InputEvent) -> PushResult {
        let mut result = PushResult::default();
        self.track_pressed(&event);

        if let Some(back) = self.events.back() {
            if let Some(merged) = merge(back, &event) {
                self.events.pop_back();
                self.events.push_back(merged);
                result.merged = true;
                return result;
            }
        }

        if self.events.len() >= self.capacity {
            // 溢出：先释放所有按下态，再报告溢出；新事件不保留。
            result.overflowed = true;
            result.releases = self.release_all();
            return result;
        }

        self.events.push_back(event);
        result
    }

    /// 生成释放所有按下态的事件并清空跟踪表。
    pub fn release_all(&mut self) -> Vec<InputEvent> {
        let buttons: Vec<u8> = self.buttons.iter().copied().collect();
        let keys: Vec<u16> = self.keys.iter().copied().collect();
        let touches: Vec<u8> = self.touches.iter().copied().collect();
        let pens: Vec<u8> = self.pens.iter().copied().collect();
        self.buttons.clear();
        self.keys.clear();
        self.touches.clear();
        self.pens.clear();

        let mut out = Vec::with_capacity(buttons.len() + keys.len() + touches.len() + pens.len());
        for button in buttons {
            out.push(InputEvent::Button {
                button,
                down: false,
                x: 0,
                y: 0,
            });
        }
        for vk in keys {
            out.push(InputEvent::Key {
                vk,
                scan: 0,
                chr: 0,
                mods: 0,
                down: false,
            });
        }
        for id in touches {
            out.push(InputEvent::Touch {
                id,
                phase: phase::UP,
                x: 0,
                y: 0,
            });
        }
        for id in pens {
            out.push(InputEvent::Pen {
                id,
                phase: phase::UP,
                x: 0,
                y: 0,
                pressure: 0,
                tilt_x: 0,
                tilt_y: 0,
                buttons: 0,
            });
        }
        out
    }

    /// 取走队列内容，按批切分（每批 ≤ `MAX_INPUT_EVENTS`）。
    pub fn drain_batches(
        &mut self,
        seq: impl FnMut() -> u32,
        monitor: u8,
        ts_us: u64,
    ) -> Vec<InputBatch> {
        let mut seq = seq;
        let mut out = Vec::new();
        let events: Vec<InputEvent> = self.events.drain(..).collect();
        for chunk in events.chunks(MAX_INPUT_EVENTS) {
            out.push(InputBatch {
                seq: seq(),
                ts_us,
                monitor,
                events: chunk.to_vec(),
            });
        }
        out
    }

    fn track_pressed(&mut self, event: &InputEvent) {
        match event {
            InputEvent::Button { button, down, .. } => {
                if *down {
                    self.buttons.insert(*button);
                } else {
                    self.buttons.remove(button);
                }
            }
            InputEvent::Key { vk, down, .. } => {
                if *down {
                    self.keys.insert(*vk);
                } else {
                    self.keys.remove(vk);
                }
            }
            InputEvent::Touch { id, phase, .. } => match *phase {
                phase::DOWN | phase::MOVE => {
                    self.touches.insert(*id);
                }
                _ => {
                    self.touches.remove(id);
                }
            },
            InputEvent::Pen {
                id, phase, buttons, ..
            } => match *phase {
                phase::DOWN | phase::MOVE => {
                    self.pens.insert(*id);
                    let _ = buttons;
                }
                _ => {
                    self.pens.remove(id);
                }
            },
            _ => {}
        }
    }
}

impl Default for InputQueue {
    fn default() -> Self {
        Self::with_default_capacity()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absolute_moves_keep_only_the_latest() {
        let a = InputEvent::Move { x: 1, y: 2 };
        let b = InputEvent::Move { x: 3, y: 4 };
        assert_eq!(merge(&a, &b), Some(b.clone()));
        let mut queue = InputQueue::new(4);
        assert!(!queue.push(a).merged);
        let result = queue.push(b);
        assert!(result.merged);
        assert_eq!(queue.len(), 1);
    }

    #[test]
    fn relative_moves_sum_and_stop_merging_on_overflow() {
        let a = InputEvent::MoveRel {
            dx: 1_000,
            dy: -1_000,
        };
        let b = InputEvent::MoveRel { dx: 2, dy: 3 };
        assert_eq!(
            merge(&a, &b),
            Some(InputEvent::MoveRel {
                dx: 1_002,
                dy: -997
            })
        );
        let big = InputEvent::MoveRel {
            dx: i32::MAX,
            dy: 0,
        };
        let one = InputEvent::MoveRel { dx: 1, dy: 0 };
        assert_eq!(merge(&big, &one), None, "溢出必须停止合并而不是回绕");
    }

    #[test]
    fn edges_never_merge() {
        let down = InputEvent::Button {
            button: 0,
            down: true,
            x: 1,
            y: 2,
        };
        let up = InputEvent::Button {
            button: 0,
            down: false,
            x: 1,
            y: 2,
        };
        assert_eq!(merge(&down, &up), None);
        let key_a = InputEvent::Key {
            vk: 65,
            scan: 0,
            chr: 97,
            mods: 0,
            down: true,
        };
        let key_b = InputEvent::Key {
            vk: 66,
            scan: 0,
            chr: 98,
            mods: 0,
            down: true,
        };
        assert_eq!(merge(&key_a, &key_b), None);
        let wheel = InputEvent::Wheel {
            delta: 120,
            pan: 0,
            x: 0,
            y: 0,
        };
        assert_eq!(merge(&wheel, &wheel), None);
        // 修饰键不同也不合并。
        let key_mod = InputEvent::Key {
            vk: 65,
            scan: 0,
            chr: 97,
            mods: 2,
            down: true,
        };
        assert_eq!(merge(&key_a, &key_mod), None);
    }

    #[test]
    fn touches_merge_only_for_the_same_contact_and_move_phase() {
        let mv = |id, phase| InputEvent::Touch {
            id,
            phase,
            x: 1,
            y: 1,
        };
        assert_eq!(
            merge(&mv(1, phase::MOVE), &mv(1, phase::MOVE)),
            Some(mv(1, phase::MOVE))
        );
        assert_eq!(merge(&mv(1, phase::MOVE), &mv(2, phase::MOVE)), None);
        assert_eq!(merge(&mv(1, phase::DOWN), &mv(1, phase::MOVE)), None);
    }

    #[test]
    fn pen_merges_only_with_the_same_button_set() {
        let pen = |buttons| InputEvent::Pen {
            id: 1,
            phase: phase::MOVE,
            x: 5,
            y: 5,
            pressure: 100,
            tilt_x: 0,
            tilt_y: 0,
            buttons,
        };
        assert_eq!(merge(&pen(0), &pen(0)), Some(pen(0)));
        assert_eq!(merge(&pen(0), &pen(1)), None);
    }

    #[test]
    fn overflow_releases_every_pressed_state_first() {
        let mut queue = InputQueue::new(2);
        queue.push(InputEvent::Button {
            button: 0,
            down: true,
            x: 0,
            y: 0,
        });
        queue.push(InputEvent::Key {
            vk: 65,
            scan: 0,
            chr: 97,
            mods: 0,
            down: true,
        });
        let overflow = queue.push(InputEvent::Move { x: 1, y: 1 });
        assert!(overflow.overflowed);
        assert!(!overflow.merged);
        assert_eq!(overflow.releases.len(), 2);
        assert!(matches!(
            &overflow.releases[0],
            InputEvent::Button {
                down: false,
                button: 0,
                ..
            }
        ));
        assert!(matches!(
            &overflow.releases[1],
            InputEvent::Key {
                down: false,
                vk: 65,
                ..
            }
        ));
        assert!(!queue.has_pressed(), "释放后不得残留按下态");
        assert_eq!(queue.len(), 2, "溢出只丢新事件，已在队列中的事件不丢");
    }

    #[test]
    fn drain_splits_into_wire_sized_batches() {
        let mut queue = InputQueue::new(64);
        for i in 0..(MAX_INPUT_EVENTS + 3) {
            queue.push(InputEvent::Move { x: i as i32, y: 0 });
        }
        // 绝对移动会被合并，所以这里换成不合并的按键。
        let mut queue = InputQueue::new(64);
        for i in 0..(MAX_INPUT_EVENTS + 3) {
            queue.push(InputEvent::Key {
                vk: i as u16,
                scan: 0,
                chr: 0,
                mods: 0,
                down: true,
            });
        }
        let mut seq = 0u32;
        let batches = queue.drain_batches(
            || {
                seq += 1;
                seq
            },
            0,
            1,
        );
        assert_eq!(batches.len(), 2);
        assert_eq!(batches[0].events.len(), MAX_INPUT_EVENTS);
        assert_eq!(batches[1].events.len(), 3);
        assert_eq!(batches[1].seq, 2);
        assert!(queue.is_empty());
    }
}
