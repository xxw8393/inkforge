//! layout：确定性的标注/文字避让（8 方向 × 3 距离候选槽位 + 打分）。
//! 零依赖、< 0.2ms 量级，纯 Rust 标准库；不引入布局引擎。
//!
//! 解决三个测试里肉眼可见的问题：文字互相压、文字压几何轮廓、文字贴死中轴线。

use ink_core::{text_width, BBox, Document, Element, Id, RenderPurpose};
use std::collections::HashMap;

#[derive(Clone, Debug)]
pub struct Placement { pub x: f64, pub y: f64, pub leader: bool }

fn tbox(x: f64, y: f64, size: f64, w: f64) -> BBox {
    BBox { min_x: x, min_y: y - size * 0.85, max_x: x + w, max_y: y + size * 0.25 }
}
fn overlap(a: &BBox, b: &BBox) -> f64 {
    let dx = (a.max_x.min(b.max_x) - a.min_x.max(b.min_x)).max(0.0);
    let dy = (a.max_y.min(b.max_y) - a.min_y.max(b.min_y)).max(0.0);
    dx * dy
}
fn area(b: &BBox) -> f64 { (b.max_x - b.min_x).max(1e-6) * (b.max_y - b.min_y).max(1e-6) }

/// 收集所有非文字可见图元的障碍包围盒（用于文字与轮廓碰撞的近似）。
fn obstacles(doc: &Document) -> Vec<BBox> {
    let mut out = Vec::new();
    for o in doc.visible_objects(RenderPurpose::Delivery) {
        if matches!(doc.role_of(&o.layer), ink_core::LayerRole::Background | ink_core::LayerRole::Seed | ink_core::LayerRole::Guide | ink_core::LayerRole::Annotation) {
            continue;
        }
        let pts: Vec<(f64, f64)> = match &o.element {
            Element::Text { .. } => continue,
            Element::SemanticInstance { label, bbox, .. } => {
                let frame = motifs::Frame { x0: bbox.min_x, y0: bbox.min_y,
                                            x1: bbox.max_x, y1: bbox.max_y };
                let mut v = Vec::new();
                for (a, b) in motifs::to_segments(&motifs::motif(label, &frame)) {
                    v.push(a); v.push(b);
                }
                v
            }
            Element::Line { from, to } => vec![*from, *to],
            Element::Rect { corners } => corners.to_vec(),
            Element::Triangle { vertices } => vertices.to_vec(),
            Element::Polyline { points } => points.clone(),
            Element::CubicPath { d, .. } => ink_core::cubic_path_points(d),
            Element::Ellipse { center, semi_major, semi_minor, .. } =>
                vec![(center.0 - semi_major, center.1 - semi_minor),
                     (center.0 + semi_major, center.1 + semi_minor)],
        };
        if pts.is_empty() { continue; }
        let mut b = BBox { min_x: f64::MAX, min_y: f64::MAX, max_x: f64::MIN, max_y: f64::MIN };
        for (x, y) in pts { b.min_x = b.min_x.min(x); b.min_y = b.min_y.min(y);
                            b.max_x = b.max_x.max(x); b.max_y = b.max_y.max(y); }
        out.push(b);
    }
    out
}

/// 给每条可见文字算一个不打架的位置。返回 id → (x, y, 是否需要引线)。
pub fn place_texts(doc: &Document) -> HashMap<Id, Placement> {
    let obs = obstacles(doc);
    let mut texts: Vec<(Id, String, f64, f64, f64)> = Vec::new();
    for o in doc.visible_objects(RenderPurpose::Delivery) {
        if let Element::Text { content, x, y, size } = &o.element {
            texts.push((o.id, content.clone(), *x, *y, *size));
        }
    }
    // 大字号（标题/主公式）优先占位
    texts.sort_by(|a, b| b.4.partial_cmp(&a.4).unwrap().then(a.0.cmp(&b.0)));

    // 画布安全边距由显式视口或所有可见元素决定
    let mut bounds = if let Some(vp) = doc.viewport {
        vp
    } else {
        let mut b = BBox { min_x: f64::MAX, min_y: f64::MAX, max_x: f64::MIN, max_y: f64::MIN };
        for o in doc.visible_objects(RenderPurpose::Delivery) {
            for (x, y) in super::element_points(&o.element) {
                b.min_x = b.min_x.min(x); b.min_y = b.min_y.min(y);
                b.max_x = b.max_x.max(x); b.max_y = b.max_y.max(y);
            }
        }
        b
    };
    if bounds.min_x > bounds.max_x { bounds = BBox { min_x: 0., min_y: 0., max_x: 1000., max_y: 1000. }; }

    let mut placed: Vec<BBox> = Vec::new();
    let mut out = HashMap::new();
    // 收集标注层上显式填充的文字衬底/印章/牌匾，落在其中的文字锁定原位，绝不被推飞
    let plaques: Vec<BBox> = doc.visible_objects(RenderPurpose::Delivery).into_iter()
        .filter(|o| doc.role_of(&o.layer) == ink_core::LayerRole::Annotation)
        .filter(|o| o.paint.as_ref().map(|p| p.fill.is_some() || p.gradient.is_some()).unwrap_or(false))
        .filter_map(|o| {
            let pts = super::element_points(&o.element);
            if pts.is_empty() { return None; }
            let mut b = BBox { min_x: f64::MAX, min_y: f64::MAX, max_x: f64::MIN, max_y: f64::MIN };
            for (x, y) in pts { b.min_x = b.min_x.min(x); b.min_y = b.min_y.min(y); b.max_x = b.max_x.max(x); b.max_y = b.max_y.max(y); }
            Some(b)
        })
        .collect();
    let dirs: [(f64, f64); 8] = [(1.,0.),(-1.,0.),(0.,1.),(0.,-1.),
                                 (0.7,0.7),(-0.7,0.7),(0.7,-0.7),(-0.7,-0.7)];
    for (id, content, x0, y0, size) in texts {
        let w = text_width(&content, size);
        let orig = tbox(x0, y0, size, w);
        let in_plaque = plaques.iter().any(|pb|
            orig.min_x >= pb.min_x - 2.0 && orig.max_x <= pb.max_x + 2.0
            && orig.min_y >= pb.min_y - 2.0 && orig.max_y <= pb.max_y + 2.0
        );
        if in_plaque {
            placed.push(orig);
            out.insert(id, Placement { x: x0, y: y0, leader: false });
            continue;
        }
        let gap = size * 1.3;
        let mut best: Option<(f64, Placement)> = None;
        // 候选：原位 + 8 方向 × 3 档距离
        for (di, (dx, dy)) in std::iter::once((0.,0.)).chain(dirs.iter().copied()).enumerate() {
            for &k in &[0.0f64, 1.0, 1.8, 2.6] {
                let (x, y) = (x0 + dx * gap * k, y0 + dy * gap * k);
                let b = tbox(x, y, size, w);
                let mut cost = 0.0;
                // 与已放置文字零容忍
                for p in &placed { cost += 1000.0 * overlap(&b, p) / area(&b).min(area(p)); }
                // 与几何轮廓碰撞（保留少量容差，标题可压在背景上）
                for ob in &obs { cost += 400.0 * overlap(&b, ob) / area(&b); }
                // 出安全边距
                if b.min_x < bounds.min_x - 40.0 || b.max_x > bounds.max_x + 60.0
                    || b.min_y < bounds.min_y - 40.0 || b.max_y > bounds.max_y + 60.0 { cost += 20.0; }
                // 尽量不挪、不拐方向
                cost += 5.0 * k + if k > 0.0 { 2.0 * di as f64 } else { 0.0 };
                if best.as_ref().map(|(c, _)| cost < *c).unwrap_or(true) {
                    best = Some((cost, Placement { x, y, leader: k >= 1.8 }));
                }
            }
        }
        let p = best.unwrap().1;
        placed.push(tbox(p.x, p.y, size, w));
        out.insert(id, p);
    }
    out
}
