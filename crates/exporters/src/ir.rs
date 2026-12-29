//! ir: DisplayList 唯一绘制指令流（单一真源 → 四路后端）。
//!
//! 所有渲染/导出后端（SVG/resvg、tiny-skia、DXF、evidence 预览）只消费 `&[DisplayOp]`，
//! 禁止再各自直接解读 `Document`。这一刀消灭“改了 A 漏了 B”的漂移源。

use ink_core::{
    color_to_hex_alpha, flatten_path_cmds, parse_cubic_path, text_width, BBox, BlendMode,
    Document, Element, Gradient, Id, LayerRole, Origin, Paint, PatternKind, RenderPurpose,
};
use motifs::{motif, Frame, Ink, Part, Shape as MotifShape, Style};
use std::fmt::Write as _;

/// 渲染用途：成品用主题配色，审计用来源色。诊断色绝不污染交付画面。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Theme { Delivery, Diagnostic }

/// 成品语义配色：按对象语义取色，全后端唯一色表，不再各写色值。
pub fn theme_color(label: &str, kind: &str) -> &'static str {
    let has = |k: &str| label.contains(k);
    if kind == "text" { return "#0f172a"; }
    if has("树") || has("森林") || has("山") || has("峰") { return "#2f7d5b"; }
    if has("船") || has("壳体") || has("舷") || has("水") { return "#1d5b8f"; }
    if has("救生圈") || has("圆环") { return "#c2413b"; }
    if has("山洞") || has("芝麻") || has("洞口") || has("拱门") { return "#8a6a3f"; }
    if has("球冠") || has("球面") || has("球体") { return "#2563a8"; }
    if has("人") || has("阿里巴巴") || has("主角") || has("大盗") || has("油罐") || has("坛") { return "#7a4b32"; }
    if has("兔") || has("龟") { return "#6b7f4a"; }
    if has("毛驴") || has("驴") || has("骡") { return "#8a6a4a"; }
    "#334155"
}

/// 来源色（仅 Diagnostic 模式使用）。
pub fn origin_hex(o: Origin) -> &'static str {
    match o {
        Origin::Geometric => "#1f2937",
        Origin::ModelGuess => "#d97706",
        Origin::UserSpecified => "#059669",
    }
}

/// DisplayList IR 几何原语（Cubic 为一等公民，不降级为折线）。
#[derive(Clone, Debug, PartialEq)]
pub enum IrShape {
    Line { from: (f64, f64), to: (f64, f64) },
    Poly { points: Vec<(f64, f64)> },
    Polygon { points: Vec<(f64, f64)> },
    Ellipse { cx: f64, cy: f64, rx: f64, ry: f64, rot: f64 },
    Cubic { d: String, closed: bool },
    Text { content: String, x: f64, y: f64, size: f64, leader_from: Option<(f64, f64)> },
}

/// 唯一绘制指令：每条可反查 `id` / `revision` / `explanation` / `layer` / `role`。
#[derive(Clone, Debug, PartialEq)]
pub struct DisplayOp {
    pub id: Id,
    pub layer: String,
    pub role: LayerRole,
    pub z: i32,
    pub label: String,
    pub shape: IrShape,
    pub paint: Paint,
    pub clip: Option<BBox>,
    pub composite: BlendMode,
    pub shadow: f32,
    pub origin: Origin,
    pub confidence: f32,
    pub revision: u64,
    pub explanation: String,
}

impl DisplayOp {
    pub fn bbox(&self) -> BBox { self.shape.bbox() }
    pub fn is_text(&self) -> bool { matches!(self.shape, IrShape::Text { .. }) }
}

impl IrShape {
    pub fn bbox(&self) -> BBox {
        let mut b = BBox { min_x: f64::MAX, min_y: f64::MAX, max_x: f64::MIN, max_y: f64::MIN };
        let mut add = |x: f64, y: f64| {
            b.min_x = b.min_x.min(x); b.min_y = b.min_y.min(y);
            b.max_x = b.max_x.max(x); b.max_y = b.max_y.max(y);
        };
        match self {
            IrShape::Line { from, to } => { add(from.0, from.1); add(to.0, to.1); }
            IrShape::Poly { points } | IrShape::Polygon { points } => {
                for &(x, y) in points { add(x, y); }
            }
            IrShape::Ellipse { cx, cy, rx, ry, .. } => {
                add(cx - rx, cy - ry); add(cx + rx, cy + ry);
            }
            IrShape::Cubic { d, .. } => {
                let cb = ink_core::cubic_path_bbox(d);
                add(cb.min_x, cb.min_y); add(cb.max_x, cb.max_y);
            }
            IrShape::Text { content, x, y, size, .. } => {
                let w = text_width(content, *size);
                add(*x, *y - size * 0.85); add(*x + w, *y + size * 0.25);
            }
        }
        if b.min_x > b.max_x { BBox::default() } else { b }
    }
}

fn default_stroke_paint(col: &str, width: f64, dash: Vec<f64>) -> Paint {
    Paint {
        fill: None,
        fill_opacity: 1.0,
        gradient: None,
        pattern: None,
        stroke: Some(col.to_string()),
        stroke_width: width,
        stroke_dash: dash,
        composite: BlendMode::SourceOver,
        shadow: 0.0,
        clip: None,
    }
}

fn element_to_ir_shape(e: &Element) -> Option<IrShape> {
    Some(match e {
        Element::Line { from, to } => IrShape::Line { from: *from, to: *to },
        Element::Rect { corners } => IrShape::Polygon { points: corners.to_vec() },
        Element::Triangle { vertices } => IrShape::Polygon { points: vertices.to_vec() },
        Element::Polyline { points } => IrShape::Poly { points: points.clone() },
        Element::Ellipse { center, semi_major, semi_minor, rotation } => IrShape::Ellipse {
            cx: center.0, cy: center.1, rx: *semi_major, ry: *semi_minor, rot: *rotation,
        },
        Element::CubicPath { d, closed } => IrShape::Cubic { d: d.clone(), closed: *closed },
        Element::Text { .. } | Element::SemanticInstance { .. } => return None,
    })
}

fn motif_shape_to_ir(s: MotifShape) -> IrShape {
    match s {
        MotifShape::Line(a, b) => IrShape::Line { from: (a[0], a[1]), to: (b[0], b[1]) },
        MotifShape::Poly(v) => IrShape::Poly { points: v.into_iter().map(|q| (q[0], q[1])).collect() },
        MotifShape::Polygon(v) => IrShape::Polygon { points: v.into_iter().map(|q| (q[0], q[1])).collect() },
        MotifShape::Ellipse { cx, cy, rx, ry, rot } => IrShape::Ellipse { cx, cy, rx, ry, rot },
        MotifShape::Cubic { d, closed } => IrShape::Cubic { d, closed },
    }
}

/// 颜色向白（t > 0）或向深紫黑（t < 0）混合，用于主色块的体积渐变。
fn shift_hex(c: &str, t: f64) -> String {
    let [r, g, b, _] = ink_core::parse_css_color(c).unwrap_or([100, 116, 139, 255]);
    let to = if t >= 0.0 { [255.0, 255.0, 255.0] } else { [30.0, 27.0, 46.0] };
    let k = t.abs().min(1.0);
    let m = |v: u8, i: usize| (v as f64 + (to[i] - v as f64) * k).round() as u8;
    format!("#{:02x}{:02x}{:02x}", m(r, 0), m(g, 1), m(b, 2))
}

/// 模板部件 → Paint。显式 paint 只覆盖主色（fill）、线色（stroke）与线宽，明暗叠层保持不变；
/// 返回 None 表示该部件在当前主题下不绘制（诊断视图不画明暗叠层）。
fn paint_for_motif_part(style: Style, label: &str, frame_h: f64, col: &str, theme: Theme, explicit: Option<&Paint>) -> Option<Paint> {
    let ex_stroke = explicit.and_then(|p| p.stroke.clone());
    let ex_width = explicit.map(|p| p.stroke_width).filter(|w| *w > 0.0);
    let soft = |c: &str| Paint {
        fill: Some(c.to_string()),
        fill_opacity: if theme == Theme::Diagnostic { 0.12 } else { 0.16 },
        stroke: Some(c.to_string()),
        stroke_width: 1.7,
        ..Paint::default()
    };
    let line_only = |dflt_w: f64, dash: Vec<f64>| {
        let c = ex_stroke.clone().or_else(|| explicit.and_then(|p| p.fill.clone())).unwrap_or_else(|| col.to_string());
        default_stroke_paint(&c, ex_width.unwrap_or(dflt_w), dash)
    };
    match style {
        Style::Outline => Some(line_only(1.6, Vec::new())),
        Style::Dashed => Some(line_only(1.0, vec![5.0, 3.0])),
        Style::SoftFill => Some(explicit.cloned().unwrap_or_else(|| soft(col))),
        Style::Fill { ink, line } if theme == Theme::Diagnostic => {
            let overlay = matches!(ink, Ink::Shade | Ink::Light | Ink::Shadow | Ink::Glow);
            (!overlay).then(|| if line { soft(col) } else { Paint { stroke: None, stroke_width: 0.0, ..soft(col) } })
        }
        Style::Stroke { .. } if theme == Theme::Diagnostic => Some(default_stroke_paint(col, 0.8, Vec::new())),
        Style::Fill { ink, line } => {
            let pal = motifs::palette(label);
            let fill = match (ink, explicit.and_then(|p| p.fill.clone())) {
                (Ink::Primary, Some(f)) => f,
                _ => pal.color(ink).to_string(),
            };
            let lw = ex_width.unwrap_or((frame_h * 0.0065).clamp(0.8, 2.4));
            Some(Paint {
                fill: Some(fill),
                fill_opacity: 1.0,
                stroke: line.then(|| ex_stroke.unwrap_or_else(|| pal.line.to_string())),
                stroke_width: if line { lw } else { 0.0 },
                ..Paint::default()
            })
        }
        Style::Stroke { ink, w } => {
            let pal = motifs::palette(label);
            let c = match (ink, ex_stroke) {
                (Ink::Line, Some(s)) => s,
                _ => pal.color(ink).to_string(),
            };
            let lw = ex_width.unwrap_or((frame_h * 0.0065).clamp(0.8, 2.4));
            Some(default_stroke_paint(&c, lw * w as f64, Vec::new()))
        }
    }
}

/// 唯一构建入口：Document + Theme + RenderPurpose → 有序 DisplayOp 流。
pub fn build_display_list(
    doc: &Document,
    theme: Theme,
    purpose: RenderPurpose,
    include_text: bool,
) -> Vec<DisplayOp> {
    let placements = super::layout::place_texts(doc);
    let objs = doc.visible_objects(purpose);
    let mut ops = Vec::with_capacity(objs.len() * 2);
    let tethers = motifs::tether::tethers(doc);
    let mut hands: Vec<(usize, String)> = Vec::new();
    let acts: Vec<_> = if doc.relations.is_empty() { Vec::new() } else { motifs::tether::acts(doc).into_iter().filter(|a| matches!(a.kind, "ride" | "hug")).collect() };
    let mut limbs: Vec<(usize, String)> = Vec::new();

    for o in objs {
        let role = doc.role_of(&o.layer);
        let z = role.z_base() + o.z_order;
        let explicit = o.paint.as_ref();
        let clip = explicit.and_then(|p| p.clip);
        let composite = explicit.map(|p| p.composite).unwrap_or(BlendMode::SourceOver);
        let shadow = explicit.map(|p| p.shadow).unwrap_or(0.0);

        match &o.element {
            Element::SemanticInstance { label, bbox, .. } => {
                let col = match theme {
                    Theme::Diagnostic => origin_hex(o.origin),
                    Theme::Delivery => theme_color(label, "semantic_instance"),
                };
                let frame = Frame { x0: bbox.min_x, y0: bbox.min_y, x1: bbox.max_x, y1: bbox.max_y };
                for Part { shape, style, slot } in motif(label, &frame) {
                    let fist = if tethers.is_empty() { None } else { slot.clone().filter(|s| motifs::is_hand(s)) };
                    let limb = if acts.is_empty() { None } else { slot.clone().filter(|s| acts.iter().any(|a| (a.a == o.id && a.tucks(s)) || (a.b == o.id && a.wraps(s)))) };
                    // 槽位覆盖：若存在 slot_overrides[slot]，直接替换模板原部件而非叠画
                    let ir_shape = if let Some(slot_name) = slot {
                        if let Some(patch) = o.slot_overrides.get(&slot_name) {
                            match element_to_ir_shape(patch) {
                                Some(s) => s,
                                None => motif_shape_to_ir(shape),
                            }
                        } else {
                            motif_shape_to_ir(shape)
                        }
                    } else {
                        motif_shape_to_ir(shape)
                    };
                    let Some(mut paint) = paint_for_motif_part(style, label, frame.h(), col, theme, explicit) else { continue };
                    if matches!(style, Style::Fill { ink: Ink::Primary, line: true }) && theme == Theme::Delivery {
                        let (b, base) = (ir_shape.bbox(), paint.fill.clone().unwrap_or_default());
                        paint.gradient = Some(Gradient::Linear {
                            from: (b.min_x, b.min_y), to: (b.min_x, b.max_y),
                            stops: vec![
                                ink_core::ColorStop { offset: 0.0, color: shift_hex(&base, 0.10) },
                                ink_core::ColorStop { offset: 1.0, color: shift_hex(&base, -0.12) },
                            ],
                        });
                    }
                    if let Some(l) = limb { limbs.push((ops.len(), l)); }
                    else if let Some(h) = fist { hands.push((ops.len(), h)); }

                    ops.push(DisplayOp {
                        id: o.id,
                        layer: o.layer.clone(),
                        role,
                        z,
                        label: label.clone(),
                        shape: ir_shape,
                        paint,
                        clip,
                        composite,
                        shadow,
                        origin: o.origin,
                        confidence: o.confidence,
                        revision: doc.revision,
                        explanation: o.explanation.clone(),
                    });
                }
            }
            Element::Text { content, x, y, size } => {
                if !include_text { continue; }
                let col = match theme {
                    Theme::Diagnostic => origin_hex(o.origin),
                    Theme::Delivery => theme_color("", "text"),
                };
                let (px, py, leader_from) = match placements.get(&o.id) {
                    Some(pl) => (pl.x, pl.y, if pl.leader { Some((*x, *y)) } else { None }),
                    None => (*x, *y, None),
                };
                let paint = match explicit {
                    Some(p) => {
                        let mut cp = p.clone();
                        if cp.fill.is_none() { cp.fill = Some(col.to_string()); }
                        cp
                    }
                    None => Paint {
                        fill: Some(col.to_string()),
                        fill_opacity: 1.0,
                        stroke: None,
                        stroke_width: 0.0,
                        ..Paint::default()
                    },
                };
                ops.push(DisplayOp {
                    id: o.id,
                    layer: o.layer.clone(),
                    role,
                    z,
                    label: content.clone(),
                    shape: IrShape::Text {
                        content: content.clone(), x: px, y: py, size: *size, leader_from,
                    },
                    paint,
                    clip,
                    composite,
                    shadow,
                    origin: o.origin,
                    confidence: o.confidence,
                    revision: doc.revision,
                    explanation: o.explanation.clone(),
                });
            }
            other => {
                let Some(ir_shape) = element_to_ir_shape(other) else { continue; };
                let col = match theme {
                    Theme::Diagnostic => origin_hex(o.origin),
                    Theme::Delivery => theme_color("", other.kind()),
                };
                let paint = match explicit {
                    Some(p) => p.clone(),
                    None => default_stroke_paint(col, 1.5, Vec::new()),
                };
                ops.push(DisplayOp {
                    id: o.id,
                    layer: o.layer.clone(),
                    role,
                    z,
                    label: String::new(),
                    shape: ir_shape,
                    paint,
                    clip,
                    composite,
                    shadow,
                    origin: o.origin,
                    confidence: o.confidence,
                    revision: doc.revision,
                    explanation: o.explanation.clone(),
                });
            }
        }
    }
    if limbs.is_empty() { return if tethers.is_empty() { ops } else { weave_tethers(ops, hands, &tethers, theme) }; }
    let (ops, hands) = weave_limbs(ops, hands, limbs, &acts);
    if tethers.is_empty() { ops } else { weave_tethers(ops, hands, &tethers, theme) }
}

/// 肢体穿插：骑手的远侧腿藏到坐骑身后，拥抱时两人的手臂互相搭在对方身上。
fn weave_limbs(ops: Vec<DisplayOp>, hands: Vec<(usize, String)>, limbs: Vec<(usize, String)>, acts: &[motifs::tether::Act])
    -> (Vec<DisplayOp>, Vec<(usize, String)>) {
    // 目标位置 → 插入项：(插入在第几笔之前, 原下标, 宿主)
    let mut moves: Vec<(usize, usize, usize)> = Vec::new();
    for a in acts {
        let span = |id: Id| Some((ops.iter().position(|o| o.id == id)?, ops.iter().rposition(|o| o.id == id)?));
        let (Some((a0, a1)), Some((b0, b1))) = (span(a.a), span(a.b)) else { continue };
        for (i, s) in &limbs {
            let id = ops[*i].id;
            if id == a.a && a.tucks(s) && b0 < a0 { moves.push((b0, *i, b0)); }
            else if id == a.b && a.wraps(s) && b1 < a1 { moves.push((a1 + 1, *i, a1)); }
        }
    }
    let moved: std::collections::HashSet<usize> = moves.iter().map(|m| m.1).collect();
    let mut order: Vec<(usize, usize)> = Vec::with_capacity(ops.len());
    for i in 0..=ops.len() {
        order.extend(moves.iter().filter(|m| m.0 == i).map(|m| (m.1, m.2)));
        if i < ops.len() && !moved.contains(&i) { order.push((i, i)); }
    }
    let mut index = vec![0; ops.len()];
    let out = order.iter().enumerate().map(|(n, &(i, host))| {
        index[i] = n;
        DisplayOp { layer: ops[host].layer.clone(), role: ops[host].role, z: ops[host].z, ..ops[i].clone() }
    }).collect();
    // 交错后对象不再连续占据一段；拳心所在段取近侧主体
    (out, hands.into_iter().map(|(i, h)| (index[i], h)).collect())
}

fn rein_ops(t: &motifs::tether::Tether, host: &DisplayOp, holder: &DisplayOp, theme: Theme) -> Vec<DisplayOp> {
    let (main, tail) = t.rein();
    let w = (t.size * 0.016).clamp(1.4, 5.0);
    let op = |d: &str, col: &str, w: f64| DisplayOp {
        id: holder.id, layer: host.layer.clone(), role: host.role, z: host.z, label: "缰绳".into(),
        shape: IrShape::Cubic { d: d.into(), closed: false }, paint: default_stroke_paint(col, w, Vec::new()),
        clip: None, composite: BlendMode::SourceOver, shadow: 0.0, origin: holder.origin, confidence: holder.confidence,
        revision: holder.revision, explanation: holder.explanation.clone(),
    };
    if theme == Theme::Diagnostic { return vec![op(&main, origin_hex(holder.origin), 1.2), op(&tail, origin_hex(holder.origin), 1.2)]; }
    [tail, main].iter().flat_map(|d| [op(d, "#2a1a10", w * 1.7), op(d, "#8a5a32", w)]).collect()
}

/// 把缰绳和握着它的拳心插进绘制流：拳心始终压住绳头；b 在身前且为 grip 时拳心提到 b 之上。
fn weave_tethers(ops: Vec<DisplayOp>, hands: Vec<(usize, String)>, tethers: &[motifs::tether::Tether], theme: Theme) -> Vec<DisplayOp> {
    use motifs::tether::Occlusion;
    use std::collections::{HashMap, HashSet};
    let mut span: HashMap<Id, (usize, usize)> = HashMap::new();
    // 肢体穿插后同一对象可能分成几段，取最长的一段作主体
    let mut i = 0;
    while i < ops.len() {
        let mut e = i;
        while e + 1 < ops.len() && ops[e + 1].id == ops[i].id { e += 1; }
        let s = span.entry(ops[i].id).or_insert((i, e));
        if e - i > s.1 - s.0 { *s = (i, e); }
        i = e + 1;
    }
    let mut before: HashMap<usize, Vec<DisplayOp>> = HashMap::new();
    let mut lifted: HashSet<usize> = HashSet::new();
    for t in tethers {
        let (Some(&(h0, _)), Some(&(t0, t1))) = (span.get(&t.holder), span.get(&t.target)) else { continue };
        let fist: Vec<usize> = hands.iter().filter(|(i, h)| ops[*i].id == t.holder && *h == t.hand && !lifted.contains(i)).map(|(i, _)| *i).collect();
        let Some(&f0) = fist.first() else { continue };
        if t0 < h0 {
            if t.rope() { before.entry(f0).or_default().extend(rein_ops(t, &ops[f0], &ops[f0], theme)); }
            continue;
        }
        let host = &ops[t1];
        let slot = before.entry(t1 + 1).or_default();
        if t.rope() { slot.extend(rein_ops(t, host, &ops[f0], theme)); }
        // 对象被挪到身前时（含跨图层），lead 的拳心依然压住绳头
        if t.occlusion == Occlusion::Grip || (t.lead && t.occlusion == Occlusion::Behind) {
            for i in fist {
                lifted.insert(i);
                slot.push(DisplayOp { layer: host.layer.clone(), role: host.role, z: host.z, ..ops[i].clone() });
            }
        }
    }
    let n = ops.len();
    let mut out = Vec::with_capacity(n + 8);
    for (i, o) in ops.into_iter().enumerate() {
        if let Some(v) = before.remove(&i) { out.extend(v); }
        if !lifted.contains(&i) { out.push(o); }
    }
    if let Some(v) = before.remove(&n) { out.extend(v); }
    out
}

/// 视口计算：若 Document 声明了显式逻辑视口（如 Canvas IR 900×560），优先锁定之；
/// 否则从可见 IR 指令集包围盒外扩 `pad`。
pub fn compute_viewport(doc: &Document, pad: f64) -> BBox {
    if let Some(vp) = doc.viewport {
        return vp;
    }
    let ops = build_display_list(doc, Theme::Delivery, RenderPurpose::Delivery, true);
    let mut b = BBox { min_x: f64::MAX, min_y: f64::MAX, max_x: f64::MIN, max_y: f64::MIN };
    for op in &ops {
        let ob = op.bbox();
        if ob.min_x == 0.0 && ob.max_x == 0.0 && ob.min_y == 0.0 && ob.max_y == 0.0 { continue; }
        b.min_x = b.min_x.min(ob.min_x); b.min_y = b.min_y.min(ob.min_y);
        b.max_x = b.max_x.max(ob.max_x); b.max_y = b.max_y.max(ob.max_y);
    }
    if b.min_x > b.max_x {
        BBox { min_x: 0.0, min_y: 0.0, max_x: 100.0, max_y: 100.0 }
    } else {
        BBox { min_x: b.min_x - pad, min_y: b.min_y - pad, max_x: b.max_x + pad, max_y: b.max_y + pad }
    }
}

/// 反查完整性校验：每条 DisplayOp 必须带合法对象 id。
pub fn verify_traceability(ops: &[DisplayOp]) -> Result<(), String> {
    for (idx, op) in ops.iter().enumerate() {
        if op.id == 0 {
            return Err(format!("DisplayOp[{}] 缺有效 SceneObject id", idx));
        }
        if op.layer.is_empty() {
            return Err(format!("DisplayOp[{}] (id={}) 缺 layer", idx, op.id));
        }
    }
    Ok(())
}

// ---------- DisplayList → SVG（唯一序列化路径，不读 Document） ----------

fn f(v: f64) -> String { format!("{:.4}", v) }
fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}
fn poly_pts(v: &[(f64, f64)]) -> String {
    v.iter().map(|(x, y)| format!("{},{}", f(*x), f(*y))).collect::<Vec<_>>().join(" ")
}

fn write_gradient_def(defs: &mut String, id: &str, g: &Gradient) {
    match g {
        Gradient::Linear { from, to, stops } => {
            writeln!(defs, "    <linearGradient id=\"{}\" gradientUnits=\"userSpaceOnUse\" x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\">",
                     id, f(from.0), f(from.1), f(to.0), f(to.1)).unwrap();
            for st in stops {
                let (hex, a) = color_to_hex_alpha(&st.color);
                writeln!(defs, "      <stop offset=\"{:.4}\" stop-color=\"{}\" stop-opacity=\"{:.4}\"/>",
                         st.offset.clamp(0.0, 1.0), hex, a).unwrap();
            }
            writeln!(defs, "    </linearGradient>").unwrap();
        }
        Gradient::Radial { center, radius, stops } => {
            writeln!(defs, "    <radialGradient id=\"{}\" gradientUnits=\"userSpaceOnUse\" cx=\"{}\" cy=\"{}\" r=\"{}\">",
                     id, f(center.0), f(center.1), f(radius.max(1e-3))).unwrap();
            for st in stops {
                let (hex, a) = color_to_hex_alpha(&st.color);
                writeln!(defs, "      <stop offset=\"{:.4}\" stop-color=\"{}\" stop-opacity=\"{:.4}\"/>",
                         st.offset.clamp(0.0, 1.0), hex, a).unwrap();
            }
            writeln!(defs, "    </radialGradient>").unwrap();
        }
    }
}

fn write_pattern_def(defs: &mut String, kind: PatternKind) {
    match kind {
        PatternKind::Hatch => {
            writeln!(defs, "    <pattern id=\"pat-hatch\" width=\"16\" height=\"16\" patternUnits=\"userSpaceOnUse\">").unwrap();
            for i in (-16..32).step_by(5) {
                writeln!(defs, "      <line x1=\"{}\" y1=\"0\" x2=\"{}\" y2=\"16\" stroke=\"#1e405a\" stroke-opacity=\"0.22\" stroke-width=\"1.4\"/>",
                         i, i + 16).unwrap();
            }
            writeln!(defs, "    </pattern>").unwrap();
        }
        PatternKind::Dots => {
            writeln!(defs, "    <pattern id=\"pat-dots\" width=\"16\" height=\"16\" patternUnits=\"userSpaceOnUse\">").unwrap();
            for i in (2..16).step_by(6) {
                for j in (2..16).step_by(6) {
                    writeln!(defs, "      <circle cx=\"{}\" cy=\"{}\" r=\"1.1\" fill=\"#1e405a\" fill-opacity=\"0.20\"/>",
                             i, j).unwrap();
                }
            }
            writeln!(defs, "    </pattern>").unwrap();
        }
    }
}

fn shape_svg_geom(shape: &IrShape) -> Option<String> {
    Some(match shape {
        IrShape::Line { from, to } => format!(
            "<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\"", f(from.0), f(from.1), f(to.0), f(to.1)),
        IrShape::Poly { points } => format!("<polyline points=\"{}\"", poly_pts(points)),
        IrShape::Polygon { points } => format!("<polygon points=\"{}\"", poly_pts(points)),
        IrShape::Ellipse { cx, cy, rx, ry, rot } => format!(
            "<ellipse cx=\"{}\" cy=\"{}\" rx=\"{}\" ry=\"{}\" transform=\"rotate({} {} {})\"",
            f(*cx), f(*cy), f(*rx), f(*ry), f(rot * 180.0 / std::f64::consts::PI), f(*cx), f(*cy)),
        IrShape::Cubic { d, closed } => {
            let trimmed = d.trim();
            let full = if *closed && !trimmed.ends_with('Z') && !trimmed.ends_with('z') {
                format!("{} Z", trimmed)
            } else {
                trimmed.to_string()
            };
            format!("<path d=\"{}\"", full)
        }
        IrShape::Text { .. } => return None,
    })
}

/// 从 `DisplayOp` 指令流直接序列化分层 SVG（含渐变/图案/clip/阴影/混合模式/三次贝塞尔）。
pub fn svg_from_ir(ops: &[DisplayOp], vp: BBox, include_text: bool) -> String {
    let w = (vp.max_x - vp.min_x).max(1.0);
    let h = (vp.max_y - vp.min_y).max(1.0);
    let mut defs = String::new();
    let mut body = String::new();
    let mut has_hatch = false;
    let mut has_dots = false;
    let mut grad_idx = 0usize;
    let mut clip_idx = 0usize;
    let mut flt_idx = 0usize;

    let rev = ops.first().map(|o| o.revision).unwrap_or(0);
    let mut cur_layer: Option<&str> = None;

    for op in ops {
        if !include_text && op.is_text() { continue; }
        if cur_layer != Some(op.layer.as_str()) {
            if cur_layer.is_some() { writeln!(body, "  </g>").unwrap(); }
            writeln!(body, "  <g inkscape:groupmode=\"layer\" id=\"layer-{}\" data-layer=\"{}\" data-role=\"{}\">",
                     esc(&op.layer), esc(&op.layer), op.role.as_str()).unwrap();
            cur_layer = Some(&op.layer);
        }

        let meta = format!(
            "data-id=\"{}\" data-origin=\"{:?}\" data-confidence=\"{:.2}\" data-revision=\"{}\" data-explanation=\"{}\"{}",
            op.id, op.origin, op.confidence, op.revision, esc(&op.explanation),
            if op.label.is_empty() { String::new() } else { format!(" data-label=\"{}\"", esc(&op.label)) }
        );

        let mut clip_attr = String::new();
        if let Some(cb) = op.clip {
            clip_idx += 1;
            let cid = format!("clip-{}", clip_idx);
            writeln!(defs, "    <clipPath id=\"{}\"><rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\"/></clipPath>",
                     cid, f(cb.min_x), f(cb.min_y), f((cb.max_x - cb.min_x).max(0.0)), f((cb.max_y - cb.min_y).max(0.0))).unwrap();
            clip_attr = format!(" clip-path=\"url(#{})\"", cid);
        }

        let mut filter_attr = String::new();
        if op.shadow > 0.0 {
            flt_idx += 1;
            let fid = format!("flt-{}", flt_idx);
            let sd = (op.shadow as f64) * 0.5;
            let ob = op.bbox();
            let pad = (op.shadow as f64) * 2.0 + 6.0;
            writeln!(defs, "    <filter id=\"{}\" filterUnits=\"userSpaceOnUse\" x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\"><feDropShadow dx=\"0\" dy=\"0\" stdDeviation=\"{:.4}\" flood-color=\"#0f172a\" flood-opacity=\"0.28\"/></filter>",
                     fid, f(ob.min_x - pad), f(ob.min_y - pad),
                     f((ob.max_x - ob.min_x) + pad * 2.0), f((ob.max_y - ob.min_y) + pad * 2.0), sd).unwrap();
            filter_attr = format!(" filter=\"url(#{})\"", fid);
        }

        let blend_style = match op.composite {
            BlendMode::SourceOver => String::new(),
            m => format!(" style=\"mix-blend-mode:{}\"", m.as_str()),
        };

        if let IrShape::Text { content, x, y, size, leader_from } = &op.shape {
            let (fill_hex, fill_a) = op.paint.fill.as_deref().map(color_to_hex_alpha)
                .unwrap_or_else(|| ("#0f172a".into(), 1.0));
            if let Some((lx, ly)) = leader_from {
                let uy = *y + size * 0.18;
                let elbow_x = if *x >= *lx { *x - 6.0 } else { *x + text_width(content, *size) + 6.0 };
                let end_x = if *x >= *lx { *x + text_width(content, *size).min(48.0) } else { *x };
                writeln!(body, "    <circle cx=\"{}\" cy=\"{}\" r=\"2.2\" fill=\"#475569\" opacity=\"0.9\"/>",
                         f(*lx), f(*ly)).unwrap();
                writeln!(body, "    <polyline points=\"{},{} {},{} {},{}\" fill=\"none\" stroke=\"#475569\" stroke-width=\"0.85\" stroke-linejoin=\"round\" opacity=\"0.85\"/>",
                         f(*lx), f(*ly), f(elbow_x), f(uy), f(end_x), f(uy)).unwrap();
            }
            let op_attr = if fill_a < 0.999 { format!(" fill-opacity=\"{:.4}\"", fill_a) } else { String::new() };
            writeln!(body, "    <text x=\"{}\" y=\"{}\" font-size=\"{}\" font-family=\"Noto Sans CJK SC, sans-serif\" fill=\"{}\"{}{}{}{} {}>{}</text>",
                     f(*x), f(*y), f(*size), fill_hex, op_attr, clip_attr, filter_attr, blend_style, meta, esc(content)).unwrap();
            continue;
        }

        let Some(tag_head) = shape_svg_geom(&op.shape) else { continue; };

        let dash_attr = if op.paint.stroke_dash.is_empty() {
            String::new()
        } else {
            format!(" stroke-dasharray=\"{}\"",
                    op.paint.stroke_dash.iter().map(|v| format!("{:.3}", v)).collect::<Vec<_>>().join(" "))
        };

        let stroke_attrs = if op.paint.stroke_width > 0.0 {
            if let Some(sc) = &op.paint.stroke {
                let (hex, sa) = color_to_hex_alpha(sc);
                let op_a = if sa < 0.999 { format!(" stroke-opacity=\"{:.4}\"", sa) } else { String::new() };
                format!("stroke=\"{}\"{} stroke-width=\"{}\" stroke-linejoin=\"round\" stroke-linecap=\"round\"{}",
                        hex, op_a, f(op.paint.stroke_width), dash_attr)
            } else { "stroke=\"none\"".into() }
        } else { "stroke=\"none\"".into() };

        // fill 属性：优先渐变，其次纯色
        let fill_attrs = if let Some(g) = &op.paint.gradient {
            grad_idx += 1;
            let gid = format!("grad-{}", grad_idx);
            write_gradient_def(&mut defs, &gid, g);
            if op.paint.fill_opacity < 0.999 {
                format!("fill=\"url(#{})\" fill-opacity=\"{:.4}\"", gid, op.paint.fill_opacity)
            } else {
                format!("fill=\"url(#{})\"", gid)
            }
        } else if let Some(fc) = &op.paint.fill {
            let (hex, fa) = color_to_hex_alpha(fc);
            let combined = (fa * op.paint.fill_opacity).clamp(0.0, 1.0);
            if combined < 0.999 {
                format!("fill=\"{}\" fill-opacity=\"{:.4}\"", hex, combined)
            } else {
                format!("fill=\"{}\"", hex)
            }
        } else {
            "fill=\"none\"".into()
        };

        // 开放曲线若有渐变但无描边（如高光弧 id=17），用渐变描边保持语义
        let has_blend = !blend_style.is_empty();
        let has_cf = !clip_attr.is_empty() || !filter_attr.is_empty();
        if has_blend {
            writeln!(body, "    <g{}>", blend_style).unwrap();
        }
        if has_cf {
            let ind = if has_blend { "      " } else { "    " };
            writeln!(body, "{}<g{}{}>", ind, clip_attr, filter_attr).unwrap();
        }
        let indent = match (has_blend, has_cf) {
            (true, true) => "        ",
            (true, false) | (false, true) => "      ",
            (false, false) => "    ",
        };

        let closed_or_fill = matches!(op.shape, IrShape::Polygon { .. } | IrShape::Ellipse { .. })
            || matches!(op.shape, IrShape::Cubic { closed: true, .. })
            || op.paint.fill.is_some()
            || op.paint.gradient.is_some();

        let eff_fill = if closed_or_fill { fill_attrs } else { "fill=\"none\"".into() };

        // 若同时有 pattern：先画 fill(gradient/color)，再叠 pattern，最后画描边（避免重复触发 shadow）
        if let Some(pat) = op.paint.pattern {
            match pat {
                PatternKind::Hatch if !has_hatch => { write_pattern_def(&mut defs, pat); has_hatch = true; }
                PatternKind::Dots if !has_dots => { write_pattern_def(&mut defs, pat); has_dots = true; }
                _ => {}
            }
            if eff_fill != "fill=\"none\"" {
                writeln!(body, "{}{} {} stroke=\"none\" {}/>", indent, tag_head, eff_fill, meta).unwrap();
            }
            writeln!(body, "{}{} fill=\"url(#pat-{})\" stroke=\"none\" {}/>", indent, tag_head, pat.as_str(), meta).unwrap();
            if op.paint.stroke_width > 0.0 && op.paint.stroke.is_some() {
                writeln!(body, "{}{} fill=\"none\" {} {}/>", indent, tag_head, stroke_attrs, meta).unwrap();
            }
        } else {
            writeln!(body, "{}{} {} {} {}/>", indent, tag_head, eff_fill, stroke_attrs, meta).unwrap();
        }
        if has_cf {
            let ind = if has_blend { "      " } else { "    " };
            writeln!(body, "{}</g>", ind).unwrap();
        }
        if has_blend {
            writeln!(body, "    </g>").unwrap();
        }
    }
    if cur_layer.is_some() { writeln!(body, "  </g>").unwrap(); }

    let mut s = String::new();
    writeln!(s, "<?xml version=\"1.0\" encoding=\"UTF-8\"?>").unwrap();
    writeln!(s, "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:inkscape=\"http://www.inkscape.org/namespaces/inkscape\" width=\"{}\" height=\"{}\" viewBox=\"{} {} {} {}\">",
             f(w), f(h), f(vp.min_x), f(vp.min_y), f(w), f(h)).unwrap();
    writeln!(s, "  <!-- revision {} | ops {} -->", rev, ops.len()).unwrap();
    if !defs.is_empty() {
        writeln!(s, "  <defs>").unwrap();
        s.push_str(&defs);
        writeln!(s, "  </defs>").unwrap();
    }
    s.push_str(&body);
    writeln!(s, "</svg>").unwrap();
    s
}

/// 从 `DisplayOp` 指令流导出工程 DXF（R12）：
/// 支持 `LTYPE` 表（CONTINUOUS / DASHED / CENTER）、原生 `CIRCLE`、`TEXT` 及线型映射。
pub fn dxf_from_ir(ops: &[DisplayOp]) -> String {
    let mut s = String::new();
    let mut out = |code: i32, val: &str| { writeln!(s, "{}\n{}", code, val).unwrap(); };
    let mut layers: Vec<String> = Vec::new();
    for op in ops {
        if !layers.contains(&op.layer) { layers.push(op.layer.clone()); }
    }
    out(0, "SECTION"); out(2, "HEADER"); out(9, "$ACADVER"); out(1, "AC1009"); out(0, "ENDSEC");
    out(0, "SECTION"); out(2, "TABLES");
    // 线型表
    out(0, "TABLE"); out(2, "LTYPE"); out(70, "3");
    out(0, "LTYPE"); out(2, "CONTINUOUS"); out(70, "0"); out(3, "Solid line"); out(72, "65"); out(73, "0"); out(40, "0.0");
    out(0, "LTYPE"); out(2, "DASHED"); out(70, "0"); out(3, "Dashed __ __"); out(72, "65"); out(73, "2"); out(40, "8.0"); out(49, "5.0"); out(49, "-3.0");
    out(0, "LTYPE"); out(2, "CENTER"); out(70, "0"); out(3, "Center ____ _ ____"); out(72, "65"); out(73, "4"); out(40, "18.0"); out(49, "10.0"); out(49, "-3.0"); out(49, "2.0"); out(49, "-3.0");
    out(0, "ENDTAB");
    // 图层表
    out(0, "TABLE"); out(2, "LAYER"); out(70, &layers.len().to_string());
    for l in &layers { out(0, "LAYER"); out(2, l); out(70, "0"); out(62, "7"); out(6, "CONTINUOUS"); }
    out(0, "ENDTAB"); out(0, "ENDSEC");
    out(0, "SECTION"); out(2, "ENTITIES");
    let lt_of = |dash: &[f64]| -> &'static str {
        if dash.len() >= 4 { "CENTER" }
        else if !dash.is_empty() { "DASHED" }
        else { "CONTINUOUS" }
    };
    let f_val = |v: f64| format!("{v:.3}");
    let emit_line = |s: &mut String, layer: &str, lt: &str, a: (f64, f64), b: (f64, f64)| {
        let mut o = |code: u32, v: &str| { s.push_str(&format!("{code}\n{v}\n")); };
        o(0, "LINE"); o(8, layer); o(6, lt);
        o(10, &f_val(a.0)); o(20, &f_val(a.1)); o(30, "0.0");
        o(11, &f_val(b.0)); o(21, &f_val(b.1)); o(31, "0.0");
    };
    for op in ops {
        let lt = lt_of(&op.paint.stroke_dash);
        match &op.shape {
            IrShape::Line { from, to } => emit_line(&mut s, &op.layer, lt, *from, *to),
            IrShape::Poly { points } => {
                for w in points.windows(2) { emit_line(&mut s, &op.layer, lt, w[0], w[1]); }
            }
            IrShape::Polygon { points } => {
                if points.len() >= 2 {
                    for w in points.windows(2) { emit_line(&mut s, &op.layer, lt, w[0], w[1]); }
                    emit_line(&mut s, &op.layer, lt, points[points.len() - 1], points[0]);
                }
            }
            IrShape::Ellipse { cx, cy, rx, ry, rot } => {
                if (rx - ry).abs() < 1e-3 && *rx > 1e-3 {
                    // 原生 DXF CIRCLE
                    s.push_str(&format!("0\nCIRCLE\n8\n{}\n6\n{lt}\n10\n{}\n20\n{}\n30\n0.0\n40\n{}\n",
                        op.layer, f_val(*cx), f_val(*cy), f_val(*rx)));
                } else {
                    let (co, si) = (rot.cos(), rot.sin());
                    let pt = |a: f64| {
                        let (u, v) = (rx * a.cos(), ry * a.sin());
                        (cx + u * co - v * si, cy + u * si + v * co)
                    };
                    for i in 0..64 {
                        emit_line(&mut s, &op.layer, lt,
                            pt(i as f64 / 64.0 * std::f64::consts::TAU),
                            pt((i + 1) as f64 / 64.0 * std::f64::consts::TAU));
                    }
                }
            }
            IrShape::Cubic { d, closed } => {
                let cmds = parse_cubic_path(d);
                let mut segs = flatten_path_cmds(&cmds, 16);
                if *closed && !d.contains('Z') && !d.contains('z') {
                    if let (Some(first), Some(last)) = (segs.first(), segs.last()) {
                        segs.push((last.1, first.0));
                    }
                }
                for (a, b) in segs { emit_line(&mut s, &op.layer, lt, a, b); }
            }
            IrShape::Text { content, x, y, size, .. } => {
                s.push_str(&format!("0\nTEXT\n8\n{}\n10\n{}\n20\n{}\n30\n0.0\n40\n{}\n1\n{content}\n",
                    op.layer, f_val(*x), f_val(*y), f_val(*size)));
            }
        }
    }
    // 填充闭合形出剖面线；每个对象跨度出一条线性尺寸。不改 LINE 条数。
    let mut spans: std::collections::BTreeMap<u64, (String, ink_core::BBox)> = std::collections::BTreeMap::new();
    for op in ops {
        if op.is_text() { continue; }
        let b = op.bbox();
        if op.paint.fill.is_some() && b.max_x > b.min_x && b.max_y > b.min_y {
            s.push_str(&crate::assembly::dxf_hatch_rect(&op.layer, b.min_x, b.min_y, b.max_x, b.max_y, 4.0));
        }
        spans.entry(op.id).and_modify(|(_, bb)| {
            bb.min_x = bb.min_x.min(b.min_x); bb.min_y = bb.min_y.min(b.min_y);
            bb.max_x = bb.max_x.max(b.max_x); bb.max_y = bb.max_y.max(b.max_y);
        }).or_insert((op.layer.clone(), b));
    }
    for (layer, b) in spans.values() {
        if b.max_x - b.min_x > 1e-6 {
            s.push_str(&crate::assembly::dxf_dimension_linear(layer, b.min_x, b.max_y, b.max_x, b.max_y, 8.0));
        }
    }
    s.push_str("0\nENDSEC\n0\nEOF\n");
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn red() -> Paint { Paint { fill: Some("#ff0000".into()), ..Paint::default() } }

    #[test]
    fn explicit_fill_overrides_only_primary_tone() {
        let p = |ink| paint_for_motif_part(Style::Fill { ink, line: true }, "毛驴", 200.0, "#000", Theme::Delivery, Some(&red())).unwrap();
        assert_eq!(p(Ink::Primary).fill.as_deref(), Some("#ff0000"));
        let pal = motifs::palette("毛驴");
        assert_eq!(p(Ink::Secondary).fill.as_deref(), Some(pal.secondary.as_str()));
        assert_eq!(p(Ink::Shade).fill.as_deref(), Some(pal.color(Ink::Shade)));
    }

    #[test]
    fn open_stroke_parts_are_never_filled_even_with_explicit_fill() {
        for theme in [Theme::Delivery, Theme::Diagnostic] {
            let p = paint_for_motif_part(Style::Stroke { ink: Ink::Line, w: 1.0 }, "毛驴", 200.0, "#000", theme, Some(&red())).unwrap();
            assert!(p.fill.is_none(), "{:?}", p);
        }
        let o = paint_for_motif_part(Style::Outline, "毛驴", 200.0, "#000", Theme::Delivery, Some(&red())).unwrap();
        assert!(o.fill.is_none() && o.stroke.as_deref() == Some("#ff0000"), "{:?}", o);
    }

    #[test]
    fn diagnostic_theme_drops_tone_overlays() {
        for ink in [Ink::Shade, Ink::Light, Ink::Shadow, Ink::Glow] {
            assert!(paint_for_motif_part(Style::Fill { ink, line: false }, "山洞", 200.0, "#000", Theme::Diagnostic, None).is_none());
        }
    }

    #[test]
    fn dxf_export_emits_hatch_for_fills_and_dimension_for_object_spans() {
        let op = DisplayOp {
            id: 1, layer: "剖面".into(), role: LayerRole::Foreground, z: 0, label: "板".into(),
            shape: IrShape::Polygon { points: vec![(0.0, 0.0), (40.0, 0.0), (40.0, 20.0), (0.0, 20.0)] },
            paint: Paint { fill: Some("#cccccc".into()), stroke: Some("#111111".into()), stroke_width: 1.0, ..Paint::default() },
            clip: None, composite: BlendMode::SourceOver, shadow: 0.0, origin: Origin::Geometric,
            confidence: 1.0, revision: 1, explanation: String::new(),
        };
        let dxf = dxf_from_ir(&[op]);
        assert!(dxf.contains("HATCH"), "{}", dxf);
        assert!(dxf.contains("DIMENSION"), "{}", dxf);
        assert!(dxf.contains("40.0") || dxf.contains("40.000"), "宽度尺寸：{}", dxf);
    }
}
