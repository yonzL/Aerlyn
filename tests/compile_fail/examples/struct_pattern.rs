//! 必须编译失败：`#[non_exhaustive]` 之后结构体模式必须带 `..`。

fn task_id(offer: &aerlyn_wire::FileOffer) -> u32 {
    let aerlyn_wire::FileOffer { task_id } = offer;
    *task_id
}

fn main() {
    let offer = aerlyn_wire::FileOffer::new(1, "d", "n", 0);
    let _ = task_id(&offer);
}
