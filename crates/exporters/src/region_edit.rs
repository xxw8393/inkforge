//! region_edit: 局部锁定与框选增量重绘辅助。
//!
//! 支撑“用户框选区域 → 锁定外部对象 → 仅增量细化/覆盖槽位 → 审阅 IR Diff”。

use crate::ir::DisplayOp;
use ink_core::BBox;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, PartialEq)]
pub struct RegionSelection {
    pub active_bbox: BBox,
    pub editable_ids: Vec<u64>,
    pub locked_ids: Vec<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IrDiffSummary {
    pub added: Vec<u64>,
    pub removed: Vec<u64>,
    pub changed: Vec<u64>,
    pub unchanged: usize,
}

fn op_anchor(op: &DisplayOp) -> (f64, f64) {
    match &op.shape {
        crate::ir::IrShape::Line { from, to } => ((from.0 + to.0) * 0.5, (from.1 + to.1) * 0.5),
        crate::ir::IrShape::Poly { points } | crate::ir::IrShape::Polygon { points } => {
            if points.is_empty() { return (0.0, 0.0); }
            let sx: f64 = points.iter().map(|p| p.0).sum();
            let sy: f64 = points.iter().map(|p| p.1).sum();
            (sx / points.len() as f64, sy / points.len() as f64)
        }
        crate::ir::IrShape::Ellipse { cx, cy, .. } => (*cx, *cy),
        crate::ir::IrShape::Cubic { .. } => {
            let b = op.bbox();
            ((b.min_x + b.max_x) * 0.5, (b.min_y + b.max_y) * 0.5)
        }
        crate::ir::IrShape::Text { x, y, .. } => (*x, *y),
    }
}

/// 按框选区域划分可编辑对象与锁定对象。
pub fn partition_by_region(ops: &[DisplayOp], region: BBox) -> RegionSelection {
    let mut editable_ids = Vec::new();
    let mut locked_ids = Vec::new();
    for op in ops {
        let (x, y) = op_anchor(op);
        let inside = x >= region.min_x && x <= region.max_x && y >= region.min_y && y <= region.max_y;
        if inside {
            editable_ids.push(op.id);
        } else {
            locked_ids.push(op.id);
        }
    }
    editable_ids.sort_unstable();
    editable_ids.dedup();
    locked_ids.sort_unstable();
    locked_ids.dedup();
    RegionSelection { active_bbox: region, editable_ids, locked_ids }
}

/// 计算前后两版 `DisplayOp` 的结构化差异摘要。
pub fn diff_ir_summary(before: &[DisplayOp], after: &[DisplayOp]) -> IrDiffSummary {
    let map_b: HashMap<u64, &DisplayOp> = before.iter().map(|o| (o.id, o)).collect();
    let map_a: HashMap<u64, &DisplayOp> = after.iter().map(|o| (o.id, o)).collect();
    let ids_b: HashSet<u64> = map_b.keys().copied().collect();
    let ids_a: HashSet<u64> = map_a.keys().copied().collect();

    let mut added: Vec<u64> = ids_a.difference(&ids_b).copied().collect();
    let mut removed: Vec<u64> = ids_b.difference(&ids_a).copied().collect();
    let mut changed = Vec::new();
    let mut unchanged = 0usize;

    for id in ids_a.intersection(&ids_b) {
        let b = map_b[id];
        let a = map_a[id];
        if b.revision != a.revision || b.shape != a.shape || b.paint != a.paint {
            changed.push(*id);
        } else {
            unchanged += 1;
        }
    }
    added.sort_unstable();
    removed.sort_unstable();
    changed.sort_unstable();
    IrDiffSummary { added, removed, changed, unchanged }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::IrShape;
    use ink_core::{BlendMode, LayerRole, Origin, Paint};

    fn mk(id: u64, x: f64, y: f64, rev: u64) -> DisplayOp {
        DisplayOp {
            id, layer: "main".into(), role: LayerRole::Foreground, z: 0, label: "p".into(),
            shape: IrShape::Ellipse { cx: x, cy: y, rx: 5.0, ry: 5.0, rot: 0.0 },
            paint: Paint::default(), clip: None, composite: BlendMode::SourceOver,
            shadow: 0.0, origin: Origin::Geometric, confidence: 1.0, revision: rev,
            explanation: String::new(),
        }
    }

    #[test]
    fn partitions_region_and_diffs_revisions() {
        let before = vec![mk(1, 10.0, 10.0, 1), mk(2, 100.0, 100.0, 1)];
        let sel = partition_by_region(&before, BBox { min_x: 0.0, min_y: 0.0, max_x: 50.0, max_y: 50.0 });
        assert_eq!(sel.editable_ids, vec![1]);
        assert_eq!(sel.locked_ids, vec![2]);

        let after = vec![mk(1, 12.0, 10.0, 2), mk(2, 100.0, 100.0, 1), mk(3, 20.0, 20.0, 2)];
        let diff = diff_ir_summary(&before, &after);
        assert_eq!(diff.added, vec![3]);
        assert_eq!(diff.changed, vec![1]);
        assert_eq!(diff.unchanged, 1);
    }

    #[test]
    fn cubic_motif_anchor_uses_path_bbox_not_origin() {
        let mut op = mk(9, 0.0, 0.0, 1);
        op.shape = IrShape::Cubic { d: "M 200 180 C 220 160 260 160 280 180 L 280 240 L 200 240 Z".into(), closed: true };
        let sel = partition_by_region(&[op], BBox { min_x: 180.0, min_y: 150.0, max_x: 300.0, max_y: 260.0 });
        assert_eq!(sel.editable_ids, vec![9], "cubic 锚点落在原点会把模板误判到区域外");
        assert!(sel.locked_ids.is_empty());
    }
}
