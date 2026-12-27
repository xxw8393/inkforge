//! gates: 零模型确定性「构图与卫生硬门禁」（Hard Gates）。
//!
//! 可直接接入 `inkforge_verify` 与 `critic::run_loop` 的 score；
//! 任一硬门禁失败即 `all_pass = false`，阻断交付。

use crate::ir::DisplayOp;
use ink_core::{parse_css_color, BBox, Document, Element, LayerRole, RenderPurpose};

#[derive(Clone, Debug)]
pub struct HardGateReport {
    pub downgrade_total: usize,
    pub seed_leak_count: usize,
    pub text_collision_count: usize,
    pub duplicate_iou_count: usize,
    pub aspect_distortion_max: f64,
    pub wcag_contrast_min: f64,
    pub all_pass: bool,
    pub failures: Vec<String>,
}

impl HardGateReport {
    /// 供 `critic::run_loop` 使用的误差分（0.0 = 完美通过，越大越差）。
    pub fn score(&self) -> f64 {
        let mut s = 0.0;
        s += self.downgrade_total as f64 * 10.0;
        s += self.seed_leak_count as f64 * 10.0;
        s += self.text_collision_count as f64 * 2.0;
        s += self.duplicate_iou_count as f64 * 3.0;
        if self.aspect_distortion_max > 1.01 {
            s += (self.aspect_distortion_max - 1.01) * 5.0;
        }
        if self.wcag_contrast_min < 4.5 {
            s += (4.5 - self.wcag_contrast_min) * 1.0;
        }
        s
    }
    pub fn to_json(&self) -> String {
        let fs: Vec<String> = self.failures.iter()
            .map(|x| format!("\"{}\"", x.replace('"', "'"))).collect();
        format!(
            "{{\"downgrade_total\":{},\"seed_leak_count\":{},\"text_collision_count\":{},\"duplicate_iou_count\":{},\"aspect_distortion_max\":{:.4},\"wcag_contrast_min\":{:.2},\"score\":{:.4},\"all_pass\":{},\"failures\":[{}]}}",
            self.downgrade_total, self.seed_leak_count, self.text_collision_count,
            self.duplicate_iou_count, self.aspect_distortion_max, self.wcag_contrast_min,
            self.score(), self.all_pass, fs.join(",")
        )
    }
}

fn overlap_area(a: &BBox, b: &BBox) -> f64 {
    let dx = (a.max_x.min(b.max_x) - a.min_x.max(b.min_x)).max(0.0);
    let dy = (a.max_y.min(b.max_y) - a.min_y.max(b.min_y)).max(0.0);
    dx * dy
}

fn bbox_area(b: &BBox) -> f64 {
    (b.max_x - b.min_x).max(0.0) * (b.max_y - b.min_y).max(0.0)
}

fn iou(a: &BBox, b: &BBox) -> f64 {
    let inter = overlap_area(a, b);
    let uni = bbox_area(a) + bbox_area(b) - inter;
    if uni <= 1e-9 { 0.0 } else { inter / uni }
}

fn rel_luma(rgb: [u8; 3]) -> f64 {
    let ch = |c: u8| {
        let s = c as f64 / 255.0;
        if s <= 0.03928 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * ch(rgb[0]) + 0.7152 * ch(rgb[1]) + 0.0722 * ch(rgb[2])
}

pub fn wcag_contrast(fg: [u8; 3], bg: [u8; 3]) -> f64 {
    let (l1, l2) = (rel_luma(fg), rel_luma(bg));
    (l1.max(l2) + 0.05) / (l1.min(l2) + 0.05)
}

fn elem_bbox(e: &Element) -> Option<BBox> {
    let mut b = BBox { min_x: f64::MAX, min_y: f64::MAX, max_x: f64::MIN, max_y: f64::MIN };
    let mut add = |x: f64, y: f64| {
        b.min_x = b.min_x.min(x); b.min_y = b.min_y.min(y);
        b.max_x = b.max_x.max(x); b.max_y = b.max_y.max(y);
    };
    match e {
        Element::SemanticInstance { bbox, .. } => Some(*bbox),
        Element::Rect { corners } => { for &(x, y) in corners { add(x, y); } Some(b) }
        Element::Triangle { vertices } => { for &(x, y) in vertices { add(x, y); } Some(b) }
        Element::Ellipse { center, semi_major, semi_minor, .. } => Some(BBox {
            min_x: center.0 - semi_major, min_y: center.1 - semi_minor,
            max_x: center.0 + semi_major, max_y: center.1 + semi_minor,
        }),
        Element::Polyline { points } => {
            if points.is_empty() { return None; }
            for &(x, y) in points { add(x, y); }
            Some(b)
        }
        Element::CubicPath { d, .. } => Some(ink_core::cubic_path_bbox(d)),
        Element::Line { .. } | Element::Text { .. } => None,
    }
}

/// 评估 6 项 Hard Gates；可选传入与 `vp` 对齐的几何层 RGBA 像素以精确采样文字背景对比度。
pub fn evaluate_gates(
    doc: &Document,
    delivery_ops: &[DisplayOp],
    vp: BBox,
    downgrade_total: usize,
    backdrop: Option<(&[u8], u32, u32)>,
) -> HardGateReport {
    let mut failures = Vec::new();

    // 1. 降级项全零
    if downgrade_total > 0 {
        failures.push(format!("downgrade_total={}", downgrade_total));
    }

    // 2. Seed / Guide 泄漏检测
    let seed_leak_count = delivery_ops.iter()
        .filter(|op| matches!(op.role, LayerRole::Seed | LayerRole::Guide))
        .count();
    if seed_leak_count > 0 {
        failures.push(format!("seed_leak={}", seed_leak_count));
    }

    // 3. 文字碰撞数
    let text_boxes: Vec<BBox> = delivery_ops.iter()
        .filter(|op| op.is_text())
        .map(|op| op.bbox())
        .collect();
    let mut text_collision_count = 0usize;
    for i in 0..text_boxes.len() {
        for j in (i + 1)..text_boxes.len() {
            if overlap_area(&text_boxes[i], &text_boxes[j]) > 1.0 {
                text_collision_count += 1;
            }
        }
    }
    if text_collision_count > 0 {
        failures.push(format!("text_collision={}", text_collision_count));
    }

    // 4. 同层同类重复叠加检测（IoU > 0.65）
    let vis = doc.visible_objects(RenderPurpose::Delivery);
    let mut items: Vec<(&str, String, BBox)> = Vec::new();
    for o in &vis {
        let key = match &o.element {
            Element::SemanticInstance { label, .. } => format!("sem:{}", label),
            Element::Rect { .. } => "rect".into(),
            Element::Triangle { .. } => "triangle".into(),
            Element::Ellipse { .. } => "ellipse".into(),
            _ => continue,
        };
        if let Some(bb) = elem_bbox(&o.element) {
            if bbox_area(&bb) > 1.0 { items.push((&o.layer, key, bb)); }
        }
    }
    let mut duplicate_iou_count = 0usize;
    for i in 0..items.len() {
        for j in (i + 1)..items.len() {
            if items[i].0 == items[j].0 && items[i].1 == items[j].1 && iou(&items[i].2, &items[j].2) > 0.65 {
                duplicate_iou_count += 1;
            }
        }
    }
    if duplicate_iou_count > 0 {
        failures.push(format!("duplicate_iou={}", duplicate_iou_count));
    }

    // 5. 语义图元等比畸变检测（对比目标 bbox 与 100×100 正方参考帧内的同一图元比例）
    let mut aspect_distortion_max = 1.0f64;
    let sq = motifs::Frame { x0: 0.0, y0: 0.0, x1: 100.0, y1: 100.0 };
    for o in &vis {
        if let Element::SemanticInstance { label, bbox, .. } = &o.element {
            if motifs::is_contain_label(label) {
                let frame = motifs::Frame { x0: bbox.min_x, y0: bbox.min_y, x1: bbox.max_x, y1: bbox.max_y };
                let parts = motifs::motif(label, &frame);
                let ref_parts = motifs::motif(label, &sq);
                for (p, rp) in parts.iter().zip(ref_parts.iter()) {
                    if let (motifs::Shape::Ellipse { rx, ry, .. }, motifs::Shape::Ellipse { rx: rrx, ry: rry, .. }) = (&p.shape, &rp.shape) {
                        if *rx > 1e-6 && *ry > 1e-6 && *rrx > 1e-6 && *rry > 1e-6 {
                            let sx = rx / rrx;
                            let sy = ry / rry;
                            let dist = (sx / sy).max(sy / sx);
                            aspect_distortion_max = aspect_distortion_max.max(dist);
                        }
                    }
                }
            }
        }
    }
    if aspect_distortion_max > 1.01 {
        failures.push(format!("aspect_distortion={:.3}", aspect_distortion_max));
    }

    // 6. WCAG 文字对比度检测（>= 4.5:1）
    let mut wcag_contrast_min = 21.0f64;
    let vw = (vp.max_x - vp.min_x).max(1e-6);
    let vh = (vp.max_y - vp.min_y).max(1e-6);
    for op in delivery_ops {
        if !op.is_text() { continue; }
        let fg = op.paint.fill.as_deref().and_then(parse_css_color)
            .map(|c| [c[0], c[1], c[2]])
            .unwrap_or([15, 23, 42]);
        let bg = match backdrop {
            Some((rgba, bw, bh)) if bw > 0 && bh > 0 => {
                let s = (bw as f64 / vw).min(bh as f64 / vh);
                let tx = (bw as f64 - vw * s) / 2.0;
                let ty = (bh as f64 - vh * s) / 2.0;
                let tb = op.bbox();
                let mut rs = 0u64; let mut gs = 0u64; let mut bs = 0u64; let mut cnt = 0u64;
                for &fx in &[0.15, 0.5, 0.85] {
                    for &fy in &[0.2, 0.5, 0.8] {
                        let lx = tb.min_x + (tb.max_x - tb.min_x) * fx;
                        let ly = tb.min_y + (tb.max_y - tb.min_y) * fy;
                        let px = (tx + (lx - vp.min_x) * s).clamp(0.0, (bw - 1) as f64) as usize;
                        let py = (ty + (ly - vp.min_y) * s).clamp(0.0, (bh - 1) as f64) as usize;
                        let idx = (py * bw as usize + px) * 4;
                        if idx + 2 < rgba.len() {
                            rs += rgba[idx] as u64; gs += rgba[idx+1] as u64; bs += rgba[idx+2] as u64; cnt += 1;
                        }
                    }
                }
                if cnt > 0 { [(rs/cnt) as u8, (gs/cnt) as u8, (bs/cnt) as u8] } else { [255, 255, 255] }
            }
            _ => [255, 255, 255],
        };
        wcag_contrast_min = wcag_contrast_min.min(wcag_contrast(fg, bg));
    }
    if wcag_contrast_min < 4.5 {
        failures.push(format!("wcag_contrast={:.2}", wcag_contrast_min));
    }

    let all_pass = failures.is_empty();
    HardGateReport {
        downgrade_total,
        seed_leak_count,
        text_collision_count,
        duplicate_iou_count,
        aspect_distortion_max,
        wcag_contrast_min,
        all_pass,
        failures,
    }
}
