//! exporters: 分层 SVG、简易 DXF、场景 JSON、审计日志。
//! 过程产物（修订链、参数快照、证据、审计）同样是交付物。

pub mod aesthetics;
pub mod assembly;
pub mod drawing;
pub mod gates;
pub mod ir;
pub mod layout;
pub mod region_edit;
pub mod solver;
pub mod style;

pub use ir::{theme_color, Theme};

use ink_core::{Document, Element, RenderPurpose};
use std::fmt::Write as _;

fn f(v: f64) -> String { format!("{:.3}", v) }
fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// 分层 SVG：唯一路径 `Document → DisplayList IR → SVG`。
pub fn svg(doc: &Document) -> String { svg_themed(doc, Theme::Delivery, true) }

/// 几何等价性复核专用：同一 IR 流、仅省略 <text> 与引线。
pub fn svg_geometry(doc: &Document) -> String { svg_themed(doc, Theme::Delivery, false) }

pub fn svg_themed(doc: &Document, theme: Theme, include_text: bool) -> String {
    let purpose = match theme {
        Theme::Delivery => RenderPurpose::Delivery,
        Theme::Diagnostic => RenderPurpose::Diagnostic,
    };
    let mut ops = ir::build_display_list(doc, theme, purpose, include_text);
    style::apply_current_style(&mut ops);
    let vp = ir::compute_viewport(doc, 20.0);
    ir::svg_from_ir(&ops, vp, include_text)
}

pub(crate) fn element_points(e: &Element) -> Vec<(f64, f64)> {
    match e {
        Element::Line { from, to } => vec![*from, *to],
        Element::Rect { corners } => corners.to_vec(),
        Element::Triangle { vertices } => vertices.to_vec(),
        Element::Polyline { points } => points.clone(),
        Element::CubicPath { d, .. } => ink_core::cubic_path_points(d),
        Element::Ellipse { center, semi_major, semi_minor, .. } => vec![
            (center.0 - semi_major, center.1 - semi_minor), (center.0 + semi_major, center.1 + semi_minor)],
        Element::Text { content, x, y, size, .. } => {
            let w = ink_core::text_width(content, *size);
            vec![(*x, *y - size), (*x + w, *y + size * 0.2)]
        },
        Element::SemanticInstance { bbox, .. } => vec![(bbox.min_x, bbox.min_y), (bbox.max_x, bbox.max_y)],
    }
}

/// 简易 DXF（R12）：唯一路径 `Document → DisplayList IR → DXF`。
pub fn dxf(doc: &Document) -> String {
    let ops = ir::build_display_list(doc, Theme::Delivery, RenderPurpose::Delivery, false);
    ir::dxf_from_ir(&ops)
}

/// 场景 JSON：参数快照 + 修订链 + 来源标记，可重新导入继续迭代。
pub fn scene_json(doc: &Document) -> String {
    use ink_core::Origin;
    let mut s = String::new();
    writeln!(s, "{{").unwrap();
    writeln!(s, "  \"revision\": {},", doc.revision).unwrap();
    writeln!(s, "  \"layers\": [{}],",
             doc.layers.iter().map(|l| format!("\"{}\"", esc(l))).collect::<Vec<_>>().join(", ")).unwrap();
    writeln!(s, "  \"hidden_layers\": [{}],",
             doc.hidden_layers.iter().map(|l| format!("\"{}\"", esc(l))).collect::<Vec<_>>().join(", ")).unwrap();
    if let Some(vp) = doc.viewport {
        writeln!(s, "  \"viewport\": [{}, {}, {}, {}],", f(vp.min_x), f(vp.min_y), f(vp.max_x), f(vp.max_y)).unwrap();
    }
    let mut rs: Vec<_> = doc.regions.iter().collect(); rs.sort_by_key(|(k, _)| (*k).clone());
    writeln!(s, "  \"regions\": [{}],",
             rs.iter().map(|(k, b)| format!("{{\"name\":\"{}\",\"min_x\":{},\"min_y\":{},\"max_x\":{},\"max_y\":{}}}",
                esc(k), f(b.min_x), f(b.min_y), f(b.max_x), f(b.max_y))).collect::<Vec<_>>().join(", ")).unwrap();
    writeln!(s, "  \"parameters\": {{").unwrap();
    let mut ps: Vec<_> = doc.parameters.params.iter().collect(); ps.sort_by_key(|(k, _)| (*k).clone());
    for (i, (k, (v, mn, mx, u))) in ps.iter().enumerate() {
        writeln!(s, "    \"{}\": {{\"value\": {}, \"min\": {}, \"max\": {}, \"unit\": \"{}\"}}{}",
                 esc(k), f(*v), f(*mn), f(*mx), esc(u), if i + 1 < ps.len() { "," } else { "" }).unwrap();
    }
    writeln!(s, "  }},").unwrap();
    writeln!(s, "  \"objects\": [").unwrap();
    let mut ids: Vec<_> = doc.objects.keys().copied().collect(); ids.sort_unstable();
    for (i, id) in ids.iter().enumerate() {
        let o = &doc.objects[id];
        writeln!(s, "    {{\"id\": {}, \"kind\": \"{}\", \"layer\": \"{}\", \"role\": \"{}\", \"origin\": \"{:?}\", \"confidence\": {:.2}, \"locked\": {}, \"has_paint\": {}, \"source_strokes\": [{}], \"explanation\": \"{}\"}}{}",
                 id, o.element.kind(), esc(&o.layer), doc.role_of(&o.layer).as_str(),
                 o.origin, o.confidence, o.locked, o.paint.is_some(),
                 o.source_strokes.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(","),
                 esc(&o.explanation), if i + 1 < ids.len() { "," } else { "" }).unwrap();
        if !doc.relations.is_empty() {
            if let ink_core::Element::SemanticInstance { label, bbox, .. } = &o.element {
                let name = doc.names.iter().find(|(_, v)| *v == id).map(|(n, _)| n.as_str()).unwrap_or("");
                let end = s.len() - if i + 1 < ids.len() { 3 } else { 2 };
                s.insert_str(end, &format!(", \"name\": \"{}\", \"label\": \"{}\", \"bbox\": [{}, {}, {}, {}]", esc(name), esc(label), f(bbox.min_x), f(bbox.min_y), f(bbox.max_x), f(bbox.max_y)));
            }
        }
        let _ = Origin::Geometric;
    }
    writeln!(s, "  ],").unwrap();
    if !doc.relations.is_empty() {
        writeln!(s, "  \"relations\": [").unwrap();
        for (i, r) in doc.relations.iter().enumerate() {
            writeln!(s, "    {{\"tag\": \"{}\", \"rel\": {}}}{}", esc(&r.tag), r.json, if i + 1 < doc.relations.len() { "," } else { "" }).unwrap();
        }
        writeln!(s, "  ],").unwrap();
    }
    writeln!(s, "  \"audit\": [").unwrap();
    for (i, a) in doc.audit.iter().enumerate() {
        writeln!(s, "    {{\"revision\": {}, \"request_id\": \"{}\", \"action\": \"{}\", \"actor\": \"{}\", \"ok\": {}}}{}",
                 a.revision, esc(&a.request_id), esc(&a.action), esc(&a.actor), a.ok,
                 if i + 1 < doc.audit.len() { "," } else { "" }).unwrap();
    }
    writeln!(s, "  ]").unwrap();
    writeln!(s, "}}").unwrap();
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use ink_core::{Document, Element, Origin, SceneObject};
    use std::collections::HashMap;
    #[test]
    fn svg_and_dxf_carry_layer_and_origin() {
        let mut d = Document::new();
        d.layers.push("背景".into());
        d.objects.insert(1, SceneObject {
            id: 1, element: Element::Line { from: (0.0, 0.0), to: (10.0, 0.0) },
            source_strokes: vec![7], origin: Origin::Geometric, confidence: 1.0,
            locked: false, layer: "背景".into(), explanation: "正交吸附".into(),
            paint: None, z_order: 0, supersedes: vec![], slot_overrides: HashMap::new(),
        });
        let s = svg(&d);
        assert!(s.contains("data-origin=\"Geometric\""));
        assert!(s.contains("背景"));
        assert!(dxf(&d).contains("LINE"));
        assert!(scene_json(&d).contains("\"revision\""));
    }
}
