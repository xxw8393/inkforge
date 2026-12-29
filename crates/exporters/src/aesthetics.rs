//! aesthetics：零模型确定性「视觉评估」（软指标，0..1 越高越好）。
//!
//! Hard Gates 只拦卫生问题（泄漏、碰撞、对比度），过了门禁不等于好看；
//! 本模块给出可爬升的构图 / 明暗 / 色彩分数与带部件名的修改建议，供 critic 循环回灌。
//! 几何指标只读 Document，像素指标在传入渲染 RGBA 时才计算。

use crate::ir::DisplayOp;
use ink_core::{BBox, Document, Element, Id, LayerRole, RenderPurpose};
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq)]
pub struct Criterion {
    pub key: &'static str,
    pub score: f64,
    pub weight: f64,
    pub detail: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AestheticReport {
    pub criteria: Vec<Criterion>,
    pub total: f64,
    pub advice: Vec<String>,
    pub raster: bool,
}

impl AestheticReport {
    pub fn get(&self, key: &str) -> Option<f64> {
        self.criteria.iter().find(|c| c.key == key).map(|c| c.score)
    }
    pub fn to_json(&self) -> String {
        let q = |s: &str| format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "'"));
        let cs: Vec<String> = self.criteria.iter()
            .map(|c| format!("{{\"key\":\"{}\",\"score\":{:.3},\"weight\":{:.2},\"detail\":{}}}", c.key, c.score, c.weight, q(&c.detail)))
            .collect();
        let adv: Vec<String> = self.advice.iter().map(|a| q(a)).collect();
        format!("{{\"total\":{:.3},\"raster\":{},\"criteria\":[{}],\"advice\":[{}]}}",
                self.total, self.raster, cs.join(","), adv.join(","))
    }
}

struct Obj {
    id: Id,
    name: String,
    role: LayerRole,
    bbox: BBox,
    floating: bool,
    character: bool,
    /// 语义实例且没有任何模板（画成虚线占位）
    placeholder: Option<bool>,
}

fn w(b: &BBox) -> f64 { (b.max_x - b.min_x).max(0.0) }
fn h(b: &BBox) -> f64 { (b.max_y - b.min_y).max(0.0) }
fn ramp(x: f64, lo: f64, hi: f64) -> f64 { ((x - lo) / (hi - lo)).clamp(0.0, 1.0) }

fn collect(doc: &Document, ops: &[DisplayOp]) -> Vec<Obj> {
    let names: HashMap<Id, &str> = doc.names.iter().map(|(n, id)| (*id, n.as_str())).collect();
    let mut op_box: HashMap<Id, BBox> = HashMap::new();
    let tethers = motifs::tether::tethers(doc);
    let acts = motifs::tether::acts(doc);
    for op in ops.iter().filter(|o| !o.is_text()) {
        let b = op.bbox();
        op_box.entry(op.id).and_modify(|u| {
            u.min_x = u.min_x.min(b.min_x); u.min_y = u.min_y.min(b.min_y);
            u.max_x = u.max_x.max(b.max_x); u.max_y = u.max_y.max(b.max_y);
        }).or_insert(b);
    }
    doc.visible_objects(RenderPurpose::Delivery).into_iter().filter_map(|o| {
        let (bbox, label) = match &o.element {
            Element::Text { .. } => return None,
            Element::SemanticInstance { label, bbox, .. } => {
                let f = motifs::Frame { x0: bbox.min_x, y0: bbox.min_y, x1: bbox.max_x, y1: bbox.max_y };
                let c = motifs::content_bbox(label, &f)?;
                (BBox { min_x: c[0], min_y: c[1], max_x: c[2], max_y: c[3] }, label.clone())
            }
            e => (*op_box.get(&o.id)?, e.kind().to_string()),
        };
        let class = match &o.element { Element::SemanticInstance { label, .. } => motifs::class(label), _ => None };
        let floating = class == Some(motifs::Class::Floating) || tethers.iter().any(|t| !t.lead && t.target == o.id)
            || acts.iter().any(|a| a.a == o.id && a.carries());
        let character = class == Some(motifs::Class::Character);
        let name = names.get(&o.id).map(|s| s.to_string()).unwrap_or_else(|| format!("{}#{}", label, o.id));
        let placeholder = match &o.element { Element::SemanticInstance { label, .. } => Some(motifs::is_placeholder(label)), _ => None };
        Some(Obj { id: o.id, name, role: doc.role_of(&o.layer), bbox, floating, character, placeholder })
    }).collect()
}

/// 评估视觉质量；`raster` 为与 `vp` 对齐的 RGBA（可选）。
pub fn evaluate(doc: &Document, ops: &[DisplayOp], vp: BBox, raster: Option<(&[u8], u32, u32)>) -> AestheticReport {
    evaluate_focus(doc, ops, vp, raster, &[])
}

/// 同 [`evaluate`]，但主体 / 接地 / 出画 / 相切只看 `focus` 里的对象（不论图层）：
/// 局部生成时评的是本次意图新画的东西，画面里原有内容只当承托面和背景，不被点名、不被当成主体。
/// `focus` 为空等同 `evaluate`（看前景层）。
pub fn evaluate_focus(doc: &Document, ops: &[DisplayOp], vp: BBox, raster: Option<(&[u8], u32, u32)>, focus: &[Id]) -> AestheticReport {
    let objs = collect(doc, ops);
    let (vw, vh) = (w(&vp).max(1.0), h(&vp).max(1.0));
    let fg: Vec<&Obj> = objs.iter().filter(|o| o.role == LayerRole::Foreground).collect();
    let focused: Vec<&Obj> = objs.iter().filter(|o| focus.contains(&o.id)).collect();
    let subj: Vec<&Obj> = if focused.is_empty() { fg.clone() } else { focused };
    let mut criteria = Vec::new();
    let mut advice = Vec::new();

    // 0. 模板覆盖：无模板的语义实例只是虚线占位，先补模板再谈构图
    let semantic = objs.iter().filter(|o| o.placeholder.is_some()).count();
    let missing: Vec<&Obj> = objs.iter().filter(|o| o.placeholder == Some(true)).collect();
    if semantic > 0 {
        for o in &missing {
            advice.push(format!("{} 无模板（虚线占位）：用 define_motif 画出模板（0..1 归一化三次贝塞尔 + ink 色调角色），或 base 派生已有模板", o.name));
        }
        criteria.push(Criterion { key: "template_coverage", score: 1.0 - missing.len() as f64 / semantic as f64, weight: 0.12,
            detail: if missing.is_empty() { format!("{} 个语义实例均有模板", semantic) }
                    else { format!("无模板：{}", missing.iter().map(|o| o.name.as_str()).collect::<Vec<_>>().join(",")) } });
    }

    // 1. 主体尺度：最大前景主体高度占画面比例
    fn tallest<'a>(pool: impl Iterator<Item = &'a Obj>) -> Option<&'a Obj> {
        pool.max_by(|a, b| h(&a.bbox).total_cmp(&h(&b.bbox)))
    }
    let main = tallest(subj.iter().copied().filter(|o| o.character))
        .or_else(|| tallest(subj.iter().copied().filter(|o| !o.floating)));
    let (s_scale, d_scale) = match main {
        None => {
            advice.push("缺少前景主体：把角色 / 主要物体放到 foreground 层".into());
            (0.0, "无前景主体".to_string())
        }
        Some(m) => {
            let r = h(&m.bbox) / vh;
            let s = if r < 0.28 { r / 0.28 } else if r > 0.78 { (1.0 - (r - 0.78) / 0.22).max(0.0) } else { 1.0 };
            if r < 0.28 { advice.push(format!("主体偏小：{} 高度仅占画面 {:.0}%，建议 30%~70%（用 ratio h 放大）", m.name, r * 100.0)); }
            if r > 0.78 { advice.push(format!("主体过大：{} 高度占画面 {:.0}%，留出呼吸空间", m.name, r * 100.0)); }
            (s, format!("{} 占画面高 {:.0}%", m.name, r * 100.0))
        }
    };
    criteria.push(Criterion { key: "subject_scale", score: s_scale, weight: 0.18, detail: d_scale });

    // 2. 接地：前景物体脚下必须有承托面
    // 扁平物（地平线、台面线）本身就是承托面，不要求落地
    let flat = |o: &Obj| h(&o.bbox) <= 4.0f64.max(0.02 * vh) || w(&o.bbox) > 8.0 * h(&o.bbox);
    let grounded_pool: Vec<&Obj> = subj.iter().copied().filter(|o| !o.floating && !flat(o)).collect();
    let mut floating_names = Vec::new();
    for o in &grounded_pool {
        let (cx, foot) = ((o.bbox.min_x + o.bbox.max_x) / 2.0, o.bbox.max_y);
        let near_top = 4.0f64.max(0.08 * h(&o.bbox));
        let supported = foot >= vp.max_y - 2.0 || objs.iter().any(|s| {
            if s.id == o.id || s.floating || !(s.bbox.min_x - 1.0 <= cx && cx <= s.bbox.max_x + 1.0) { return false; }
            let on_top_edge = (foot - s.bbox.min_y).abs() <= near_top;
            let ground_plane = s.bbox.max_y >= vp.max_y - 2.0 && s.bbox.min_y > vp.min_y + 2.0
                && s.bbox.min_y <= foot + 1.0;
            on_top_edge || ground_plane
        }) || doc.regions.values().any(|r| r.min_x - 1.0 <= cx && cx <= r.max_x + 1.0 && (foot - r.max_y).abs() <= near_top);
        if !supported { floating_names.push(o.name.clone()); }
    }
    let s_ground = if grounded_pool.is_empty() { 1.0 } else { 1.0 - floating_names.len() as f64 / grounded_pool.len() as f64 };
    for n in &floating_names { advice.push(format!("{} 悬空：脚下没有承托面（用 on 关系落到地面上）", n)); }
    criteria.push(Criterion { key: "grounding", score: s_ground, weight: 0.15,
        detail: if floating_names.is_empty() { "前景全部接地".into() } else { format!("悬空：{}", floating_names.join(",")) } });

    // 3. 出画 / 贴边：前景主体被画框切掉或紧贴边缘
    let mut cut = Vec::new();
    for o in subj.iter().filter(|o| !flat(o)) {
        let m = 0.01 * vw.min(vh);
        let out = (vp.min_x - o.bbox.min_x).max(0.0) + (o.bbox.max_x - vp.max_x).max(0.0)
            + (vp.min_y - o.bbox.min_y).max(0.0) + (o.bbox.max_y - vp.max_y).max(0.0);
        let near = o.bbox.min_x - vp.min_x < m || vp.max_x - o.bbox.max_x < m || o.bbox.min_y - vp.min_y < m;
        if out > 0.05 * w(&o.bbox).max(h(&o.bbox)) { cut.push(format!("{} 出画", o.name)); }
        else if near && o.bbox.max_y < vp.max_y - m { cut.push(format!("{} 贴边", o.name)); }
    }
    let s_frame = if subj.is_empty() { 1.0 } else { (1.0 - cut.len() as f64 / subj.len() as f64).max(0.0) };
    for c in &cut { advice.push(format!("{}：与画框保持至少 3% 边距（inside canvas margin）", c)); }
    criteria.push(Criterion { key: "framing", score: s_frame, weight: 0.08,
        detail: if cut.is_empty() { "无出画贴边".into() } else { cut.join(",") } });

    // 4. 相切：两个前景轮廓恰好擦边（0~3px）会制造视觉紧张，要么明确重叠要么拉开
    let mut tangent = Vec::new();
    let tethers = motifs::tether::tethers(doc);
    let acts = motifs::tether::acts(doc);
    for i in 0..subj.len() {
        for j in (i + 1)..subj.len() {
            let (p, q) = (subj[i].id, subj[j].id);
            if tethers.iter().any(|t| (t.holder == p && t.target == q) || (t.holder == q && t.target == p)) { continue; }
            if acts.iter().any(|a| (a.a == p && a.b == q) || (a.a == q && a.b == p)) { continue; }
            let (a, b) = (&subj[i].bbox, &subj[j].bbox);
            let gx = (a.min_x.max(b.min_x) - a.max_x.min(b.max_x)).max(0.0);
            let gy = (a.min_y.max(b.min_y) - a.max_y.min(b.max_y)).max(0.0);
            let ox = a.max_x.min(b.max_x) - a.min_x.max(b.min_x);
            let oy = a.max_y.min(b.max_y) - a.min_y.max(b.min_y);
            let kiss = (gx > 0.0 && gx < 3.0 && oy > 0.0) || (gy > 0.0 && gy < 3.0 && ox > 0.0)
                || (ox.abs() < 1.0 && oy > 0.0) || (oy.abs() < 1.0 && ox > 0.0);
            if kiss { tangent.push(format!("{}/{}", subj[i].name, subj[j].name)); }
        }
    }
    for t in &tangent { advice.push(format!("{} 轮廓相切：拉开间距或明确前后重叠", t)); }
    criteria.push(Criterion { key: "tangency", score: (1.0 - 0.25 * tangent.len() as f64).max(0.0), weight: 0.05,
        detail: if tangent.is_empty() { "无相切".into() } else { tangent.join(",") } });

    // 5. 景深层次：背景面 + 前景主体
    let big_bg = objs.iter().filter(|o| o.role == LayerRole::Background && w(&o.bbox) * h(&o.bbox) > 0.04 * vw * vh).count();
    let s_depth = match (big_bg, fg.len()) { (0, 0) => 0.0, (0, _) | (_, 0) => 0.5, (1, _) => 0.8, _ => 1.0 };
    if big_bg == 0 { advice.push("缺少背景面：补天空 / 地面 / 远景，建立空间".into()); }
    criteria.push(Criterion { key: "depth", score: s_depth, weight: 0.06, detail: format!("背景面 {} 个，前景 {} 个", big_bg, fg.len()) });

    // 像素指标
    let mut has_raster = false;
    let geo_balance = || {
        let (mut mx, mut m) = (0.0, 0.0);
        for o in &fg { let a = w(&o.bbox) * h(&o.bbox); mx += a * (o.bbox.min_x + o.bbox.max_x) / 2.0; m += a; }
        if m > 0.0 { (mx / m - (vp.min_x + vw / 2.0)) / vw } else { 0.0 }
    };
    let balance_dx;
    if let Some((rgba, rw, rh)) = raster.filter(|(px, rw, rh)| *rw > 4 && *rh > 4 && px.len() >= (*rw * *rh * 4) as usize) {
        has_raster = true;
        let px = |x: u32, y: u32| { let i = ((y * rw + x) * 4) as usize; (rgba[i] as f64 / 255.0, rgba[i + 1] as f64 / 255.0, rgba[i + 2] as f64 / 255.0) };
        let lum = |(r, g, b): (f64, f64, f64)| 0.2126 * r + 0.7152 * g + 0.0722 * b;
        let step = ((rw * rh) as f64 / 60_000.0).sqrt().max(1.0) as u32;
        let (mut ls, mut hues, mut sat_sum, mut n) = (Vec::new(), [0.0f64; 12], 0.0f64, 0.0f64);
        let mut edges = 0usize;
        let mut samples = Vec::new();
        let mut y = 0;
        while y < rh {
            let mut x = 0;
            while x < rw {
                let c = px(x, y);
                let l = lum(c);
                let (mx, mn) = (c.0.max(c.1).max(c.2), c.0.min(c.1).min(c.2));
                let s = if mx > 1e-6 { (mx - mn) / mx } else { 0.0 };
                if s > 0.25 && mx > 0.2 {
                    let d = mx - mn;
                    let hdeg = if (mx - c.0).abs() < 1e-9 { 60.0 * (((c.1 - c.2) / d) % 6.0) }
                        else if (mx - c.1).abs() < 1e-9 { 60.0 * ((c.2 - c.0) / d + 2.0) }
                        else { 60.0 * ((c.0 - c.1) / d + 4.0) };
                    hues[(((hdeg + 360.0) % 360.0) / 30.0) as usize % 12] += s;
                }
                if x + 1 < rw && y + 1 < rh {
                    let g = (lum(px(x + 1, y)) - l).abs().max((lum(px(x, y + 1)) - l).abs());
                    if g > 0.12 { edges += 1; }
                }
                sat_sum += s; n += 1.0;
                ls.push(l);
                samples.push((x, y, l, s));
                x += step;
            }
            y += step;
        }
        ls.sort_by(|a, b| a.total_cmp(b));
        let pct = |p: f64| ls[((ls.len() - 1) as f64 * p) as usize];
        let spread = pct(0.95) - pct(0.05);
        let s_value = ramp(spread, 0.10, 0.50);
        if spread < 0.35 { advice.push(format!("明暗跨度不足（{:.2}）：加深暗部或提亮受光面，拉开前后景明度", spread)); }
        criteria.push(Criterion { key: "value_range", score: s_value, weight: 0.12, detail: format!("明度 p5~p95 跨度 {:.2}", spread) });

        let lmean = ls.iter().sum::<f64>() / ls.len() as f64;
        let (mut wx, mut wsum) = (0.0, 0.0);
        for &(x, _, l, s) in &samples { let wt = (l - lmean).abs() + 0.6 * s; wx += wt * x as f64; wsum += wt; }
        balance_dx = if wsum > 0.0 { wx / wsum / rw as f64 - 0.5 } else { 0.0 };

        // 视觉中心：主体区域的显著度（明度偏差 + 饱和度）应高于全图平均
        if let Some(m) = main {
            let sc = (rw as f64 / vw).min(rh as f64 / vh);
            let (ox, oy) = ((rw as f64 - vw * sc) / 2.0, (rh as f64 - vh * sc) / 2.0);
            let to_px = |x: f64, y: f64| (ox + (x - vp.min_x) * sc, oy + (y - vp.min_y) * sc);
            let ((x0, y0), (x1, y1)) = (to_px(m.bbox.min_x, m.bbox.min_y), to_px(m.bbox.max_x, m.bbox.max_y));
            let (mut inside, mut ni) = (0.0, 0.0);
            for &(x, y, l, s) in &samples {
                let (xf, yf) = (x as f64, y as f64);
                if xf >= x0 && xf <= x1 && yf >= y0 && yf <= y1 { inside += (l - lmean).abs() + 0.6 * s; ni += 1.0; }
            }
            let ratio = if ni > 0.0 && wsum > 0.0 { (inside / ni) / (wsum / samples.len() as f64) } else { 1.0 };
            if ratio < 1.2 { advice.push(format!("视觉中心不突出：{} 与周围明度 / 饱和度接近（{:.2}×），加大主体对比或压低背景", m.name, ratio)); }
            criteria.push(Criterion { key: "focal", score: ramp(ratio, 0.9, 1.5), weight: 0.10, detail: format!("{} 显著度 {:.2}× 全图均值", m.name, ratio) });
        }

        let total_h: f64 = hues.iter().sum();
        let s_harmony = if total_h / n.max(1.0) < 0.02 { 1.0 } else {
            let mut sorted = hues; sorted.sort_by(|a, b| b.total_cmp(a));
            let (mut acc, mut k) = (0.0, 0);
            while acc < 0.85 * total_h && k < 12 { acc += sorted[k]; k += 1; }
            let base: f64 = match k { 0..=3 => 1.0, 4 => 0.85, 5 => 0.65, _ => 0.45 };
            let mean_sat = sat_sum / n.max(1.0);
            if k > 4 { advice.push(format!("色相过散（{} 个主色相）：收拢到 2~4 个色相，其余降饱和", k)); }
            if mean_sat > 0.6 { advice.push(format!("整体饱和度过高（{:.2}）：背景降饱和，把纯色留给视觉中心", mean_sat)); }
            base - if mean_sat > 0.6 { 0.2 } else { 0.0 }
        };
        criteria.push(Criterion { key: "color_harmony", score: s_harmony.max(0.0), weight: 0.10, detail: format!("饱和像素占比 {:.2}", total_h / n.max(1.0)) });

        let density = edges as f64 / n.max(1.0);
        let s_clutter = if density < 0.02 { density / 0.02 } else if density > 0.22 { (1.0 - (density - 0.22) / 0.2).max(0.0) } else { 1.0 };
        if density < 0.02 { advice.push("画面空洞：内容过少，补充中景或细节".into()); }
        if density > 0.22 { advice.push(format!("画面过碎（边缘密度 {:.2}）：合并小元素、加大留白", density)); }
        criteria.push(Criterion { key: "clutter", score: s_clutter, weight: 0.10, detail: format!("边缘密度 {:.3}", density) });
    } else {
        balance_dx = geo_balance();
    }

    // 6. 视觉平衡：视觉重心偏离中心过多
    let s_bal = 1.0 - ramp(balance_dx.abs(), 0.10, 0.35);
    if balance_dx.abs() > 0.15 {
        advice.push(format!("视觉重心偏{}（偏离 {:.0}%）：在另一侧补中景或移动主体", if balance_dx > 0.0 { "右" } else { "左" }, balance_dx.abs() * 100.0));
    }
    criteria.push(Criterion { key: "balance", score: s_bal, weight: 0.16, detail: format!("重心水平偏移 {:+.2}", balance_dx) });

    let wsum: f64 = criteria.iter().map(|c| c.weight).sum();
    let total = criteria.iter().map(|c| c.score * c.weight).sum::<f64>() / wsum.max(1e-9);
    AestheticReport { criteria, total, advice, raster: has_raster }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ink_core::{Document, Element, LayerRole, Origin, SceneObject};

    fn doc_with(objs: &[(&str, &str, Element)]) -> Document {
        let mut d = Document::new();
        d.viewport = Some(BBox { min_x: 0.0, min_y: 0.0, max_x: 960.0, max_y: 640.0 });
        for l in ["背景", "主体"] { d.layers.push(l.into()); }
        d.layer_roles.insert("背景".into(), LayerRole::Background);
        d.layer_roles.insert("主体".into(), LayerRole::Foreground);
        for (name, layer, e) in objs {
            let id = d.alloc_id();
            d.objects.insert(id, SceneObject {
                id, element: e.clone(), source_strokes: Vec::new(), origin: Origin::Geometric, confidence: 1.0,
                locked: false, layer: layer.to_string(), explanation: String::new(), paint: None, z_order: 0,
                supersedes: Vec::new(), slot_overrides: HashMap::new(),
            });
            d.names.insert(name.to_string(), id);
        }
        d
    }
    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Element { Element::Rect { corners: [(x0, y0), (x1, y0), (x1, y1), (x0, y1)] } }
    fn motif(label: &str, x0: f64, y0: f64, x1: f64, y1: f64) -> Element {
        Element::SemanticInstance { label: label.into(), bbox: BBox { min_x: x0, min_y: y0, max_x: x1, max_y: y1 }, locked: false }
    }
    fn eval(d: &Document) -> AestheticReport {
        let ops = crate::ir::build_display_list(d, crate::Theme::Delivery, RenderPurpose::Delivery, false);
        evaluate(d, &ops, d.viewport.unwrap(), None)
    }

    #[test]
    fn focus_scores_only_the_new_objects_and_region_bottom_is_ground() {
        // 原有内容（演示种子）里有悬空的兔子；本次意图新画的人画在“背景”层、站在区域底边
        let mut d = doc_with(&[
            ("天空", "背景", rect(0.0, 0.0, 960.0, 640.0)),
            ("兔", "主体", motif("兔子", 60.0, 40.0, 200.0, 180.0)),
            ("人", "背景", motif("阿里巴巴", 300.0, 150.0, 650.0, 500.0)),
        ]);
        d.regions.insert("背景区".into(), BBox { min_x: 200.0, min_y: 150.0, max_x: 700.0, max_y: 500.0 });
        let ops = crate::ir::build_display_list(&d, crate::Theme::Delivery, RenderPurpose::Delivery, false);
        let person = d.names["人"];
        let all = evaluate(&d, &ops, d.viewport.unwrap(), None);
        assert!(all.advice.iter().any(|a| a.contains("兔 悬空")), "不限定时原有内容照样被点名：{:?}", all.advice);
        let r = evaluate_focus(&d, &ops, d.viewport.unwrap(), None, &[person]);
        assert!(!r.advice.iter().any(|a| a.contains("兔")), "原有内容不被点名、不被当主体：{:?}", r.advice);
        assert_eq!(r.get("grounding"), Some(1.0), "站在区域底边 = 接地：{:?}", r.advice);
        assert!(r.criteria.iter().any(|c| c.key == "subject_scale" && c.detail.starts_with("人 ")), "{:?}", r.criteria.iter().map(|c| &c.detail).collect::<Vec<_>>());
    }

    #[test]
    fn grounded_well_scaled_scene_scores_higher_than_floating_tiny_one() {
        let good = doc_with(&[
            ("天空", "背景", rect(0.0, 0.0, 960.0, 450.0)), ("地面", "背景", rect(0.0, 450.0, 960.0, 640.0)),
            ("人", "主体", motif("阿里巴巴", 300.0, 200.0, 600.0, 560.0)),
        ]);
        let bad = doc_with(&[
            ("天空", "背景", rect(0.0, 0.0, 960.0, 450.0)),
            ("人", "主体", motif("阿里巴巴", 40.0, 20.0, 110.0, 100.0)),
        ]);
        let (g, b) = (eval(&good), eval(&bad));
        assert!(g.total > b.total + 0.2, "{:.3} vs {:.3}", g.total, b.total);
        assert_eq!(g.get("grounding"), Some(1.0));
        assert_eq!(b.get("grounding"), Some(0.0));
        assert!(b.advice.iter().any(|a| a.contains("人 悬空")), "{:?}", b.advice);
        assert!(b.advice.iter().any(|a| a.contains("主体偏小")), "{:?}", b.advice);
    }

    #[test]
    fn sun_and_clouds_do_not_need_ground() {
        let d = doc_with(&[
            ("地面", "背景", rect(0.0, 450.0, 960.0, 640.0)),
            ("太阳", "主体", motif("太阳", 700.0, 40.0, 800.0, 140.0)),
            ("人", "主体", motif("阿里巴巴", 300.0, 200.0, 600.0, 560.0)),
        ]);
        assert_eq!(eval(&d).get("grounding"), Some(1.0));
    }

    #[test]
    fn placeholder_motifs_lower_coverage_and_lead_the_advice() {
        let d = doc_with(&[
            ("地面", "背景", rect(0.0, 450.0, 960.0, 640.0)),
            ("骆驼", "主体", motif("测试评估用无模板兽", 300.0, 200.0, 600.0, 460.0)),
            ("人", "主体", motif("阿里巴巴", 620.0, 200.0, 800.0, 460.0)),
        ]);
        let r = eval(&d);
        assert_eq!(r.get("template_coverage"), Some(0.5));
        assert!(r.advice[0].contains("骆驼 无模板") && r.advice[0].contains("define_motif"), "{:?}", r.advice);
    }

    #[test]
    fn ground_line_is_a_support_not_a_floating_object() {
        let d = doc_with(&[
            ("地平线", "主体", Element::Line { from: (0.0, 500.0), to: (960.0, 500.0) }),
            ("兔", "主体", motif("兔子", 300.0, 200.0, 600.0, 500.0)),
        ]);
        let r = eval(&d);
        assert_eq!(r.get("grounding"), Some(1.0), "{:?}", r.advice);
        assert!(!r.advice.iter().any(|a| a.contains("地平线")), "{:?}", r.advice);
    }

    #[test]
    fn raster_metrics_reward_value_contrast() {
        let d = doc_with(&[("地面", "背景", rect(0.0, 450.0, 960.0, 640.0))]);
        let ops = crate::ir::build_display_list(&d, crate::Theme::Delivery, RenderPurpose::Delivery, false);
        let flat = vec![200u8; 64 * 48 * 4];
        let mut split = flat.clone();
        for (i, p) in split.chunks_exact_mut(4).enumerate() {
            let v = if (i % 64) < 32 { 30 } else { 230 };
            p[0] = v; p[1] = v; p[2] = v;
        }
        let vp = d.viewport.unwrap();
        let a = evaluate(&d, &ops, vp, Some((&flat, 64, 48)));
        let b = evaluate(&d, &ops, vp, Some((&split, 64, 48)));
        assert!(a.raster && b.raster);
        assert!(b.get("value_range").unwrap() > a.get("value_range").unwrap() + 0.5);
        assert!(a.advice.iter().any(|x| x.contains("明暗跨度不足")));
    }
}
