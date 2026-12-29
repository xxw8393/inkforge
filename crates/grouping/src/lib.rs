//! grouping: 停顿判定笔画组、文字分行、闭合度。纯逻辑，零模型。

pub mod cluster;
use ink_core::{BBox, Stroke};

pub const IDLE_MS: u64 = 1100; // 约 1.1s 静默 = 一个笔画组

#[derive(Clone, Debug)]
pub struct StrokeGroup {
    pub strokes: Vec<Stroke>,
    pub bbox: BBox,
    pub reason: String,
}

impl StrokeGroup {
    pub fn first_t(&self) -> u64 { self.strokes.first().map(|s| s.points[0].t).unwrap_or(0) }
    pub fn last_t(&self) -> u64 {
        self.strokes.iter().filter_map(|s| s.points.last().map(|p| p.t)).max().unwrap_or(0)
    }
}

/// 按时间静默 + 空间包围盒聚类切出"一次书写/一次绘制"。
pub fn group_bursts(strokes: &[Stroke], idle_ms: u64) -> Vec<StrokeGroup> {
    let mut sorted: Vec<Stroke> = strokes.iter().filter(|s| !s.is_empty()).cloned().collect();
    sorted.sort_by_key(|s| s.points[0].t);
    let mut out: Vec<StrokeGroup> = Vec::new();
    for s in sorted {
        let bb = s.bbox();
        // 停顿是笔画组的唯一判据：空间距离不参与合并，避免把相隔很远的两次绘制粘在一起
        let merge = out.last().map_or(false, |g| {
            let gap = s.points[0].t.saturating_sub(g.last_t());
            gap <= idle_ms
        });
        if merge {
            let g = out.last_mut().unwrap();
            g.bbox = g.bbox.union(&bb);
            g.strokes.push(s);
        } else {
            out.push(StrokeGroup { bbox: bb, strokes: vec![s], reason: "idle_or_space".into() });
        }
    }
    out
}

/// 文字分行：按 y 中心归入垂直范围包含它的行；短于最高行 40% 的小笔画折回最近行。
/// 行内恢复原始笔序（笔序是识别的强信号）。
pub fn group_lines(strokes: &[Stroke]) -> Vec<Vec<Stroke>> {
    let mut items: Vec<(Stroke, BBox)> = strokes.iter()
        .map(|s| (s.clone(), s.bbox())).collect();
    items.sort_by(|a, b| a.1.min_y.partial_cmp(&b.1.min_y).unwrap());
    let tallest = items.iter().map(|(_, b)| b.height()).fold(0.0, f64::max).max(1e-6);
    let mut lines: Vec<(f64, f64, Vec<Stroke>)> = Vec::new(); // (minY, maxY, strokes)
    for (s, b) in items {
        let cy = (b.min_y + b.max_y) / 2.0;
        if let Some(l) = lines.iter_mut().find(|l| cy >= l.0 && cy <= l.1) {
            l.0 = l.0.min(b.min_y); l.1 = l.1.max(b.max_y); l.2.push(s);
        } else {
            lines.push((b.min_y, b.max_y, vec![s]));
        }
    }
    // 折回小标记（i 的点、撇、重音）
    let mut small = Vec::new();
    let mut real: Vec<(f64, f64, Vec<Stroke>)> = Vec::new();
    for l in lines { if l.1 - l.0 < tallest * 0.4 { small.push(l); } else { real.push(l); } }
    for s in small {
        let cy = (s.0 + s.1) / 2.0;
        if let Some(l) = real.iter_mut().min_by(|a, b| {
            let da = (cy - (a.0 + a.1) / 2.0).abs();
            let db = (cy - (b.0 + b.1) / 2.0).abs();
            da.partial_cmp(&db).unwrap()
        }) { l.2.extend(s.2); }
    }
    real.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    real.into_iter().map(|l| {
        let mut v = l.2;
        v.sort_by_key(|s| s.points[0].t);
        v
    }).collect()
}

/// 首尾间隙 / 路径长，用于闭合度门槛防误报。
pub fn closure_ratio(stroke: &Stroke) -> f64 {
    let p = &stroke.points;
    if p.len() < 2 { return 1.0; }
    let len = stroke.path_len();
    if len < 1e-9 { return 1.0; }
    p[0].dist(&p[p.len() - 1]) / len
}

#[cfg(test)]
mod tests {
    use super::*;
    use ink_core::{Point, Tool};
    fn s(id: u64, pts: Vec<(f64, f64, u64)>) -> Stroke {
        Stroke { id, tool: Tool::Pen,
            points: pts.into_iter().map(|(x, y, t)| Point::new(x, y, t, 1.0)).collect() }
    }
    #[test]
    fn idle_splits_bursts() {
        let v = vec![s(1, vec![(0., 0., 0), (10., 0., 10)]),
                     s(2, vec![(0., 30., 5000), (10., 30., 5010)])];
        let g = group_bursts(&v, IDLE_MS);
        assert_eq!(g.len(), 2);
    }
    #[test]
    fn close_strokes_merge() {
        let v = vec![s(1, vec![(0., 0., 0), (10., 0., 10)]),
                     s(2, vec![(10., 0., 20), (20., 0., 30)])];
        assert_eq!(group_bursts(&v, IDLE_MS).len(), 1);
    }
}
