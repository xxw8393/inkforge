//! 解释单 → 命令批次。

pub use crate::check::Check;
use crate::*;
use commands::{Batch, Executor};
use constrain::Geo;
use geom_snap::fit::{dist, resample};
use ink_core::{Document, Element};
use std::collections::BTreeMap;

pub const MAX_EXTRA: usize = 6;

#[derive(Clone, Debug, Default)]
pub struct Opts {
    pub intent: String,
    /// 用户钉死的解释：(编号, "毛驴" | "keep:名字" | "trace:名字" | "guide:名字" | "ignore")
    pub pins: Vec<(String, String)>,
}

#[derive(Debug)]
pub struct Outcome {
    pub doc: Document,
    pub check: Check,
    /// 生效的解释单（已并入用户标注）
    pub plan: String,
    pub batch: String,
    pub notes: Vec<String>,
}

#[derive(Clone, Debug)]
pub(crate) enum Use { Keep(Shape), Place { grounded: bool, want: [f64; 4], axis_h: bool }, Trace { expect: Vec<P>, from: [f64; 4] }, Guide }

#[derive(Clone, Debug)]
pub(crate) struct Target {
    pub name: String,
    pub prims: Vec<usize>,
    pub seed: [f64; 4],
    pub how: Use,
    /// 放宽原因
    pub relax: Option<String>,
    pub exempt: Option<String>,
    /// 描形代替的模板
    pub stands_for: Option<String>,
}

struct Item { name: String, kind: String, prims: Vec<usize>, refs: String, j: J, user: bool, auto: bool }

pub fn element_json(e: &Element) -> J {
    let list = |v: &[P]| J::Arr(v.iter().map(|&p| pj(p)).collect());
    match e {
        Element::Line { from, to } => obj(vec![("shape", s("line")), ("from", pj(*from)), ("to", pj(*to))]),
        Element::Rect { corners } => obj(vec![("shape", s("rect")), ("corners", list(corners))]),
        Element::Triangle { vertices } => obj(vec![("shape", s("triangle")), ("vertices", list(vertices))]),
        Element::Polyline { points } => obj(vec![("shape", s("polyline")), ("points", list(points))]),
        Element::Ellipse { center, semi_major, semi_minor, rotation } => obj(vec![("shape", s("ellipse")), ("center", pj(*center)),
            ("semi_major", num(*semi_major)), ("semi_minor", num(*semi_minor)), ("rotation", num(*rotation))]),
        Element::CubicPath { d, closed } => obj(vec![("shape", s("cubic_path")), ("d", s(d)), ("closed", J::Bool(*closed))]),
        _ => unreachable!(),
    }
}

fn batch(id: &str, rev: u64, cmds: Vec<J>) -> String {
    format!(r#"{{"request_id":"{}","revision":{},"commands":{}}}"#, id, rev, J::Arr(cmds).dump())
}
fn layer(n: &str, role: &str) -> J { obj(vec![("op", s("layer")), ("action", s("add")), ("name", s(n)), ("role", s(role))]) }
fn exec(doc: &mut Document, text: &str) -> Result<Vec<String>, String> {
    let b = Batch::from_json(text).map_err(|e| e.to_string())?;
    Executor { actor: "refine".into() }.apply(doc, &b).map(|r| r.notes).map_err(|e| e.to_string())
}
fn idj(v: &[u64]) -> J { J::Arr(v.iter().map(|&i| J::Num(i as f64)).collect()) }
fn seed_name(p: &Prim) -> String { format!("底稿.{}", p.id) }

/// 底稿写入 seed 层的初始文档，及其批次。
pub fn seed(d: &Draft) -> Result<(Document, String), String> {
    let mut doc = Document::new();
    for (id, pts) in &d.strokes {
        doc.ink.insert(*id, Stroke { id: *id, tool: Tool::Pen, points: pts.iter().map(|p| Point::new(p.0, p.1, p.2, 0.5)).collect() });
    }
    let parts = d.prims.iter().map(|p| obj(vec![("name", s(&seed_name(p))), ("shape", s("geometry")), ("fixed", J::Bool(true)),
        ("geometry", element_json(&p.fit.shape.element())), ("source_strokes", idj(&p.sources)),
        ("confidence", num(p.fit.confidence)), ("explanation", s(&format!("{} {}", p.id, p.fit.shape.kind())))])).collect();
    let text = batch("draft-seed", 0, vec![
        obj(vec![("op", s("viewport")), ("bbox", bj(d.viewport))]),
        layer("seed", "seed"), layer("background", "background"), layer("main", "foreground"),
        layer("annotation", "annotation"), layer("guide", "guide"),
        obj(vec![("op", s("compose")), ("layer", s("seed")), ("origin", s("geometric")), ("explanation", s("草图底稿")), ("parts", J::Arr(parts))]),
    ]);
    exec(&mut doc, &text)?;
    Ok((doc, text))
}

struct MotifScope(Vec<(String, Option<motifs::MotifDef>)>);
impl Drop for MotifScope {
    fn drop(&mut self) { for (n, prev) in self.0.drain(..).rev() { motifs::restore_user(&n, prev); } }
}

pub(crate) fn pin_item(id: &str, v: &str) -> J {
    let v = v.trim();
    let mut j = obj(vec![("use", J::Arr(id.split('+').map(|x| s(x.trim())).collect())), ("pinned", J::Bool(true))]);
    let (kind, arg) = match v.split_once([':', '：']) { Some((k, a)) if matches!(k, "keep" | "trace" | "guide" | "place" | "ignore") => (k, a.trim()), _ if matches!(v, "keep" | "trace" | "guide" | "ignore") => (v, ""), _ => ("place", v) };
    put(&mut j, "as", s(kind));
    if kind == "place" { put(&mut j, "motif", s(arg)); }
    else if kind == "ignore" { put(&mut j, "why", s(if arg.is_empty() { "用户指定" } else { arg })); }
    else if !arg.is_empty() { put(&mut j, "name", s(arg)); }
    j
}

pub(crate) fn refs_of(j: &J) -> Vec<String> {
    match j.get("use") {
        Some(J::Str(t)) => t.split([',', '+', '，']).map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect(),
        _ => get_a(j, "use").iter().filter_map(|x| x.str().map(|t| t.trim().to_string())).collect(),
    }
}

pub(crate) fn select_all(d: &Draft, refs: &[String]) -> Result<Vec<usize>, String> {
    let mut v = vec![];
    for r in refs { for i in d.select(r)? { if !v.contains(&i) { v.push(i); } } }
    v.sort();
    Ok(v)
}

fn near_motifs(label: &str) -> String {
    let base = motifs::split_label(label).0;
    let lib = motifs::library();
    let mut hit: Vec<&str> = lib.iter().filter(|m| m.name.chars().any(|c| base.contains(c))).map(|m| m.name.as_str()).collect();
    if hit.is_empty() { hit = lib.iter().filter(|m| m.builtin).map(|m| m.name.as_str()).collect(); }
    hit.truncate(12);
    hit.join("、")
}

pub(crate) fn color(v: &str) -> Option<String> {
    let v = v.trim();
    if ink_core::parse_css_color(v).is_some() { return Some(v.into()); }
    let named = match v { "white" => "#ffffff", "black" => "#111827", "red" => "#dc2626", "green" => "#16a34a", "blue" => "#2563eb", "yellow" => "#eab308",
        "orange" => "#ea580c", "gray" | "grey" => "#9ca3af", "brown" => "#8b5a2b", "purple" => "#7d4e9f", _ => "" };
    if !named.is_empty() { return Some(named.into()); }
    let t = v.trim_end_matches('色').trim_start_matches(['深', '浅', '淡', '暗', '亮']);
    motifs::color_value(t)
}

fn paint(j: Option<&J>, closed: bool, default_fill: Option<&str>, stroke_w: f64) -> Result<J, String> {
    let mut p = match j { Some(x @ J::Obj(_)) => x.clone(), Some(J::Str(c)) => obj(vec![(if closed { "fill" } else { "stroke" }, s(c))]), _ => J::Obj(vec![]) };
    for k in ["fill", "stroke"] {
        if let Some(c) = get_s(&p, k).map(String::from) {
            if c == "none" || c == "transparent" { drop_key(&mut p, k); } else { put(&mut p, k, s(&color(&c).ok_or(format!("无法识别的颜色 {}，请用 #rrggbb", c))?)); }
        }
    }
    if !closed { drop_key(&mut p, "fill"); drop_key(&mut p, "gradient"); }
    else if get_s(&p, "fill").is_none() { if let Some(f) = default_fill { put(&mut p, "fill", s(f)); } }
    if get_s(&p, "stroke").is_none() {
        let c = match get_s(&p, "fill").and_then(ink_core::parse_css_color) {
            Some([r, g, b, _]) => { let k = |x: u8| (x as f64 * 0.6) as u8; format!("#{:02x}{:02x}{:02x}", k(r), k(g), k(b)) }
            None => "#1f2937".into(),
        };
        put(&mut p, "stroke", s(&c));
    }
    if get_n(&p, "width").is_none() && get_n(&p, "stroke_width").is_none() { put(&mut p, "width", num(stroke_w)); }
    drop_key(&mut p, "clip");
    Ok(p)
}

fn grounded(label: &str) -> bool { !matches!(motifs::class(label), Some(motifs::Class::Floating | motifs::Class::Diagram)) }

fn grounded_char(label: &str) -> bool { motifs::class(label) == Some(motifs::Class::Character) }

fn content(label: &str) -> f64 {
    let c = motifs::content_bbox(label, &motifs::Frame { x0: 0.0, y0: 0.0, x1: 1.0, y1: 1.0 }).unwrap_or([0.0, 0.0, 1.0, 1.0]);
    (w(c) / h(c).max(1e-6)).clamp(0.05, 20.0)
}

/// 模板放进草图范围：取面积相近的等比框。(框, 是否贴地, 主尺寸是否为高)
fn fit_motif(label: &str, mut b: [f64; 4], fd: f64) -> ([f64; 4], bool, bool) {
    let g = grounded(label);
    let c = ctr(b);
    let min = 0.03 * fd;
    if w(b) < min * 0.3 || h(b) < min * 0.3 {
        // 一条线当作范围时按长边展开
        let side = w(b).max(h(b)).max(min);
        let a = content(label);
        let (bw, bh) = if w(b) < h(b) { (side * a, side) } else { (side, side / a) };
        b = [c.0 - bw / 2.0, c.1 - bh / 2.0, c.0 + bw / 2.0, c.1 + bh / 2.0];
    }
    if !motifs::is_contain_label(label) { return (b, g, true); }
    let a = content(label);
    let inside = (h(b)).min(w(b) / a);
    let equal = (w(b) * h(b) / a).sqrt();
    // 角色以画出的身高为主（火柴人往往很窄），并按不带姿态的体型换算；其余介于“完全装下”和“面积相等”之间
    let th = if grounded_char(label) {
        let still = motifs::with_params(label, &[("pose", String::new())]);
        let sa = content(&still);
        let tall = |l: &str| h(motifs::content_bbox(l, &motifs::Frame { x0: 0.0, y0: 0.0, x1: 1.0, y1: 1.0 }).unwrap_or([0.0, 0.0, 1.0, 1.0])).max(1e-6);
        let k = (tall(label) / tall(&still)).clamp(0.7, 1.2);
        (h(b) * 0.75 + (w(b) * h(b) / sa).sqrt() * 0.25).min(h(b).min(w(b) / sa) * 1.8) * k
    } else { ((inside + equal) / 2.0).min(inside * 1.35) };
    let tw = th * a;
    let y1 = if g { b[3] } else { c.1 + th / 2.0 };
    ([c.0 - tw / 2.0, y1 - th, c.0 + tw / 2.0, y1], g, h(b) >= w(b) / a || g)
}

fn hull(mut v: Vec<P>) -> Vec<P> {
    v.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    v.dedup();
    if v.len() < 3 { return v; }
    let cr = |o: P, a: P, b: P| (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0);
    let mut out: Vec<P> = vec![];
    for pass in 0..2 {
        let start = out.len();
        let it: Vec<P> = if pass == 0 { v.clone() } else { v.iter().rev().copied().collect() };
        for p in it { while out.len() >= start + 2 && cr(out[out.len() - 2], out[out.len() - 1], p) <= 0.0 { out.pop(); } out.push(p); }
        out.pop();
    }
    out
}

/// 贪心串接多条开放线；接不上返回 None
pub(crate) fn chain(mut parts: Vec<Vec<P>>, tol: f64) -> Option<Vec<P>> {
    let mut out = parts.remove(0);
    while !parts.is_empty() {
        let (h0, t0) = (out[0], out[out.len() - 1]);
        let mut best = (f64::MAX, 0, false, false);
        for (i, p) in parts.iter().enumerate() {
            let (a, b) = (p[0], p[p.len() - 1]);
            for (dd, head, rev) in [(dist(t0, a), false, false), (dist(t0, b), false, true), (dist(h0, b), true, false), (dist(h0, a), true, true)] {
                if dd < best.0 { best = (dd, i, head, rev); }
            }
        }
        if best.0 > tol { return None; }
        let mut p = parts.remove(best.1);
        if best.3 { p.reverse(); }
        if best.2 { p.extend(out); out = p; } else { out.extend(p); }
    }
    Some(out)
}

fn uv_points(j: &J) -> Result<(Vec<P>, Vec<bool>), String> {
    let (mut v, mut hard) = (vec![], vec![]);
    for q in j.arr().ok_or("点列应为 [[u,v],…]")? {
        let a = q.arr().filter(|a| a.len() >= 2).ok_or("点应为 [u,v]")?;
        if v.len() >= 200 { return Err("点列最多 200 个点".into()); }
        v.push((a[0].num().ok_or("u 非数字")?, a[1].num().ok_or("v 非数字")?));
        hard.push(a.len() > 2 && a.last().and_then(|x| x.num()) == Some(0.0));
    }
    if v.len() < 2 { return Err("点列至少两个点".into()); }
    Ok((v, hard))
}
fn from_uv(b: [f64; 4], p: P) -> P { (b[0] + p.0 * w(b), b[1] + p.1 * h(b)) }

/// 一条走向 → 路径。(Element, 需要贴合笔迹的那段)
fn trace_path(path: &[P], natural: bool, close: &str, style: Option<&str>, angular: bool) -> Result<(Element, Vec<P>), String> {
    let hard = match style { Some("sharp") => true, Some("smooth") => false, _ => angular };
    let mode = match close { "auto" => if natural { "loop" } else { "open" }, "direct" | "closed" => if natural { "loop" } else { "direct" }, "open" | "bottom" | "loop" => close, o => return Err(format!("未知 close {}（可用 auto/open/direct/bottom）", o)) };
    let mut body: Vec<P> = path.to_vec();
    if natural && mode == "loop" && dist(body[0], body[body.len() - 1]) < 1e-6 { body.pop(); }
    let looped = mode == "loop" || (mode == "bottom" && natural);
    let k: Vec<P> = if hard { body.clone() } else {
        let mut ring = body.clone();
        if looped { ring.push(body[0]); }
        let dense = resample(&ring, 97);
        fit::knots(&dense[..if looped { 96 } else { 97 }], looped, 32)
    };
    let mk = |v: &[P], c: bool, sharp: &[bool]| if hard { fit::poly_d(v, c) } else { fit::smooth_d(v, c, sharp) };
    let inner = mk(&k, looped, &[]);
    let expect = fit::flatten(&inner);
    let d = match mode {
        "direct" => format!("{} Z", inner),
        "bottom" if !looped => inner + &to_bottom(&k),
        _ => inner,
    };
    Ok((Element::CubicPath { d, closed: mode != "open" }, expect))
}

fn to_bottom(k: &[P]) -> String {
    let bb = fit::bbox(k);
    let (y, eps) = (bb[3], 1e-3 * diag(bb).max(1e-6));
    let (a, b) = (k[0], k[k.len() - 1]);
    let mut ext = String::new();
    if y - b.1 > eps { ext += &format!(" L {} {}", n2(b.0), n2(y)); }
    if y - a.1 > eps { ext += &format!(" L {} {}", n2(a.0), n2(y)); }
    ext + " Z"
}

fn box_of(e: &Element) -> [f64; 4] { let b = commands::compose::visual_bbox(e); [b.min_x, b.min_y, b.max_x, b.max_y] }

fn is_closed(e: &Element) -> bool { !matches!(e, Element::Line { .. } | Element::Polyline { .. } | Element::CubicPath { closed: false, .. }) }

pub use crate::terrain::trace_terrain;

fn in_intent(intent: &str, v: f64) -> bool {
    crate::numbers::mentions(intent, v)
}

pub(crate) fn rel_names(r: &J) -> Vec<String> {
    let mut v: Vec<String> = ["a", "b", "item"].iter().filter_map(|k| get_s(r, k).map(String::from)).collect();
    v.extend(get_a(r, "items").iter().filter_map(|x| x.str().map(String::from)));
    v
}

/// 校验用户标注，返回 (引用名, 生效名字, 说明)
pub fn pinned(d: &Draft, opts: &Opts) -> Result<Vec<(String, String, String)>, String> {
    let mut out: Vec<(String, String, String)> = vec![];
    let mut used = std::collections::HashSet::new();
    for (id, v) in &opts.pins {
        let j = pin_item(id, v);
        for i in select_all(d, &refs_of(&j))? { if !used.insert(i) { return Err(format!("标注 {} 与别的标注重复用了 {}", id, d.prims[i].id)); } }
        let kind = get_s(&j, "as").unwrap();
        let what = get_s(&j, "motif");
        if let Some(m) = what { if motifs::resolve(m).is_none() { return Err(format!("标注 {}：没有模板「{}」。相近的有：{}", id, m, near_motifs(m))); } }
        let mut name = get_s(&j, "name").or(what.map(|m| motifs::split_label(m).0)).unwrap_or(id).trim().to_string();
        let base = name.clone(); let mut k = 2;
        while out.iter().any(|o| o.1 == name) { name = format!("{}{}", base, k); k += 1; }
        out.push((id.clone(), name, what.map(|m| format!("place {}", m)).unwrap_or(kind.into())));
    }
    Ok(out)
}

/// 兜底：全部图元按规整几何输出
pub fn plain(d: &Draft) -> Result<Outcome, String> {
    let items = d.groups.iter().map(|g| obj(vec![("use", J::Arr(vec![s(&g.id)])), ("as", s("keep"))])).collect();
    compile(d, obj(vec![("items", J::Arr(items))]), &Opts::default(), true)
}

pub fn run(d: &Draft, plan: &str, opts: &Opts) -> Result<Outcome, String> {
    let plan = json::parse(plan).map_err(|e| format!("解释单不是合法 JSON：{}", e))?;
    if plan.get("items").and_then(|x| x.arr()).is_none() { return Err("解释单缺 items 数组".into()); }
    compile(d, plan, opts, false)
}

pub(crate) fn compile(d: &Draft, mut plan: J, opts: &Opts, local: bool) -> Result<Outcome, String> {
    let fd = diag(d.viewport);
    let sw = (fd * 0.0025).max(0.5);
    let mut notes = vec![];
    let (mut doc, _) = seed(d)?;

    // 内联模板：先临时注册以便量尺寸，退出时还原；真正入库由调用方决定
    let mut defs = vec![];
    let mut scope = MotifScope(vec![]);
    for m in get_a(&plan, "motifs") {
        let body = m.get("motif").unwrap_or(m).clone();
        let def = motifs::MotifDef::from_j(&body).map_err(|e| format!("motifs：{}", e))?;
        if motifs::is_builtin(&def.name) { return Err(format!("motifs：{} 与内置模板同名，请换个名字", def.name)); }
        let prev = motifs::user_def(&def.name);
        // 回放同一份解释单时内容相同，放行
        if let Some(old) = &prev {
            let mut shaded = def.clone(); shaded.auto_shade = true;
            if old.to_json() != def.to_json() && old.to_json() != shaded.to_json() { return Err(format!("motifs：模板库里已有 {}，请换个名字以它为 base 派生", def.name)); }
        }
        scope.0.push((def.name.clone(), prev));
        motifs::register(def).map_err(|e| format!("motifs：{}", e))?;
        defs.push(obj(vec![("op", s("define_motif")), ("motif", body)]));
    }

    // 收集条目，用户标注优先
    let mut raw: Vec<(J, bool)> = opts.pins.iter().map(|(k, v)| (pin_item(k, v), true)).collect();
    let mut owner: Vec<Option<usize>> = vec![None; d.prims.len()];
    let mut pinned = std::collections::HashSet::new();
    for (j, _) in &raw { pinned.extend(select_all(d, &refs_of(j))?); }
    let mut alias: Vec<(String, usize)> = vec![];
    for it in get_a(&plan, "items") {
        let ids = select_all(d, &refs_of(it))?;
        if let Some(&i) = ids.iter().find(|i| pinned.contains(*i)) {
            if let Some(n) = get_s(it, "name") { alias.push((n.into(), i)); }
            notes.push(format!("{} 已由用户标注，忽略解释单中的对应条目", d.prims[i].id));
            continue;
        }
        raw.push((it.clone(), false));
    }
    let mut items: Vec<Item> = vec![];
    for (j, user) in raw {
        let refs = refs_of(&j);
        let ids = select_all(d, &refs)?;
        if ids.is_empty() { return Err(format!("条目缺 use：{}", j.dump())); }
        let kind = get_s(&j, "as").ok_or(format!("{} 缺 as", refs.join("+")))?.to_string();
        if !matches!(kind.as_str(), "keep" | "place" | "trace" | "guide" | "ignore") { return Err(format!("未知用法 {}（可用 keep/place/trace/guide/ignore）", kind)); }
        let mut name = get_s(&j, "name").or(if kind == "place" { get_s(&j, "motif").or(get_s(&j, "label")).map(|m| motifs::split_label(m).0) } else { None })
            .map(|n| n.trim().to_string()).unwrap_or(refs.join("+"));
        if name == "canvas" || name.starts_with("底稿.") || name.contains('#') { name = format!("{}_{}", name.replace('#', ""), refs[0]); }
        if items.iter().any(|i| i.name == name) {
            if let Some(o) = items.iter().find(|i| i.name == name && i.user && get_s(&j, "name").is_some()) { return Err(format!("名字 {} 已被用户标注的 {} 占用，请换个名字", name, o.refs)); }
            if get_s(&j, "name").is_some() && !user && !local { return Err(format!("名字 {} 重复", name)); }
            let base = name.clone(); let mut k = 2;
            while items.iter().any(|i| i.name == format!("{}{}", base, k)) { k += 1; }
            name = format!("{}{}", base, k);
        }
        for &i in &ids {
            if owner[i].is_some() { return Err(format!("{} 被用了不止一次", d.prims[i].id)); }
            owner[i] = Some(items.len());
        }
        items.push(Item { name, kind, prims: ids, refs: refs.join("+"), j, user, auto: false });
    }
    let effective: Vec<J> = items.iter().map(|i| { let mut j = i.j.clone(); put(&mut j, "name", s(&i.name)); j }).collect();
    put(&mut plan, "items", J::Arr(effective));
    let mut unmentioned = vec![];
    for i in 0..d.prims.len() {
        if owner[i].is_none() {
            unmentioned.push(d.prims[i].id.clone());
            owner[i] = Some(items.len());
            let n = if items.iter().any(|x| x.name == d.prims[i].id) { format!("{}_", d.prims[i].id) } else { d.prims[i].id.clone() };
            items.push(Item { name: n, kind: "keep".into(), prims: vec![i], refs: d.prims[i].id.clone(), j: J::Obj(vec![]), user: false, auto: true });
        }
    }

    // 几何与部件名
    let mut parts_of: Vec<(usize, usize, String)> = vec![]; // (item, prim, partname)
    let mut geo = Geo { d, shapes: BTreeMap::new(), names: items.iter().map(|i| (i.name.clone(), i.prims.clone())).collect() };
    let mut swapped = std::collections::HashSet::new();
    let mut sized: Vec<usize> = vec![];
    let mut held: Vec<(usize, &str)> = vec![]; // 已定死的宽高
    for (k, it) in items.iter().enumerate() {
        if it.kind != "keep" { continue; }
        if let Some(want) = get_s(&it.j, "shape") {
            let p = &d.prims[it.prims[0]];
            if p.fit.shape.kind() != want {
                match &p.fit.alt { Some(a) if a.kind() == want && it.prims.len() == 1 => { geo.shapes.insert(it.prims[0], a.clone()); swapped.insert(it.prims[0]); }
                    _ => return Err(format!("{} 不能改成 {}（当前 {}，备选 {}）", p.id, want, p.fit.shape.kind(), p.fit.alt.as_ref().map(|a| a.kind()).unwrap_or("无"))) }
            }
        }
        let main = *it.prims.iter().max_by(|&&a, &&b| diag(d.prims[a].bbox).total_cmp(&diag(d.prims[b].bbox))).unwrap();
        for &i in &it.prims {
            geo.shapes.entry(i).or_insert_with(|| d.prims[i].fit.shape.clone());
            parts_of.push((k, i, if i == main { it.name.clone() } else { format!("{}.{}", it.name, d.prims[i].id) }));
        }
    }
    let item_of = |n: &str| -> Option<(usize, Option<usize>)> {
        if let Some(k) = items.iter().position(|i| i.name == n) { return Some((k, None)); }
        if let Some(&(_, i)) = alias.iter().find(|a| a.0 == n) { return Some((owner[i].unwrap(), None)); }
        let ids = d.select(n).ok()?;
        let k = owner[ids[0]]?;
        if ids.iter().any(|&i| owner[i] != Some(k)) {
            // 被拆开的组由占满它的那个图元代表
            let gb = d.bounds(&ids);
            let m = *ids.iter().max_by(|&&a, &&b| diag(d.prims[a].bbox).total_cmp(&diag(d.prims[b].bbox)))?;
            if diag(d.prims[m].bbox) < 0.8 * diag(gb) { return None; }
            let k = owner[m]?;
            return Some((k, (items[k].prims.len() > 1).then_some(m)));
        }
        Some((k, (ids.len() == 1 && items[k].prims.len() > 1).then_some(ids[0])))
    };
    let resolve = |n: &str| -> Option<String> {
        let (k, one) = item_of(n)?;
        if items[k].kind == "ignore" { return None; }
        Some(one.and_then(|i| parts_of.iter().find(|p| p.1 == i)).map(|p| p.2.clone()).unwrap_or(items[k].name.clone()))
    };
    for (_, i, n) in &parts_of { geo.names.retain(|x| &x.0 != n); geo.names.push((n.clone(), vec![*i])); }
    let prim_ref = |n: &str| -> Option<usize> {
        let (k, one) = item_of(n)?;
        one.or_else(|| parts_of.iter().find(|p| p.2 == items[k].name).map(|p| p.1))
    };

    // 尺寸
    let mut line_rels: Vec<J> = vec![];
    let mut labels: Vec<(String, String, String)> = vec![]; // (part, text, where)
    let mut exempt: BTreeMap<usize, String> = BTreeMap::new();
    let mut spans: Vec<(String, String, String)> = vec![];
    let mut cmds = defs;
    let mut scale = (1.0, String::new());
    let map_edge = |n: &str| -> String {
        let (b, e) = n.rsplit_once(".e").filter(|x| x.1.parse::<u32>().is_ok()).map(|(b, e)| (b, format!(".e{}", e))).unwrap_or((n, String::new()));
        match prim_ref(b) { Some(i) => format!("{}{}", d.prims[i].id, e), None => n.into() }
    };
    let is_edge = |n: &str, dim: &str| dim == "len" || n.rsplit_once(".e").is_some_and(|x| x.1.parse::<u32>().is_ok());
    let dim_of = |geo: &Geo, j: &J| -> Result<(String, String, f64, f64, usize), String> {
        let of = map_edge(get_s(j, "of").ok_or("尺寸缺 of")?);
        let val = get_n(j, "value").filter(|v| *v > 0.0).ok_or(format!("{} 的尺寸 value 应为正数", of))?;
        let edge = of.contains(".e");
        let dim = get_s(j, "dim").or(get_s(j, "prop")).unwrap_or(if edge { "len" } else { "w" }).to_string();
        if is_edge(&of, &dim) {
            let (i, e) = geo.edge_ref(&of)?;
            let (a, b) = geo.shapes[&i].edges()[e];
            return Ok((of, "len".into(), dist(a, b), val, i));
        }
        let i = prim_ref(&of).ok_or(format!("尺寸 {} 只能标在 keep 的图元上", of))?;
        Ok((of, dim.clone(), constrain::measure(&geo.shapes[&i], &dim)?, val, i))
    };
    let pname = |i: usize| parts_of.iter().find(|p| p.1 == i).unwrap().2.clone();
    let text = |dim: &str, v: f64, u: &str| format!("{}{}{}", match dim { "d" => "Ø", "r" => "R", _ => "" }, n1(v), u);
    if let Some(sc) = plan.get("scale").filter(|x| x.obj().is_some_and(|o| !o.is_empty())) {
        let (_, dim, px, val, i) = dim_of(&geo, sc)?;
        let unit: String = get_s(sc, "unit").unwrap_or("mm").chars().take(5).collect();
        scale = (val / px, unit.clone());
        cmds.push(obj(vec![("op", s("param")), ("name", s(&format!("{}_per_px", unit))), ("value", J::Num(scale.0)), ("min", J::Num(0.0)), ("max", J::Num(scale.0 * 1e3)), ("unit", s(&unit))]));
        hold(&mut held, i, &dim, &geo.shapes[&i]);
        labels.push((pname(i), text(&dim, val, &unit), dim));
    }
    for dm in get_a(&plan, "dims") {
        let (of, dim, px, val, i) = dim_of(&geo, dm)?;
        let target = val / scale.0;
        if (target - px).abs() / px > 0.6 { return Err(format!("{} 的 {}={} 与草图量出的 {} 相差太远", of, dim, val, n1(px * scale.0))); }
        sized.push(i);
        if in_intent(&opts.intent, val) { exempt.insert(i, format!("用户指定 {}={}", dim, n1(val))); }
        let axis = if dim == "len" { constrain::rect_axis(&geo.shapes[&i], geo.edge_ref(&of)?.1) } else { Some(dim.as_str()) };
        match axis {
            Some(x) => { let sh = constrain::resize(&geo.shapes[&i], x, target)?; geo.shapes.insert(i, sh); hold(&mut held, i, x, &geo.shapes[&i]); }
            None => { hold(&mut held, i, "len", &geo.shapes[&i]); line_rels.push(obj(vec![("rel", s("length")), ("a", s(&of)), ("value", num(target))])); }
        }
        labels.push((pname(i), text(&dim, val, &scale.1), dim));
    }

    // 关系
    let mut rels: Vec<(J, bool)> = vec![];
    let mut touches = vec![];
    for c in get_a(&plan, "accept") {
        let id = c.str().unwrap_or("");
        let cand = d.candidates.iter().find(|c| c.id == id).ok_or(format!("没有候选关系 {}", id))?;
        rels.push((cands::relation(cand), true));
    }
    for r in get_a(&plan, "relations") { rels.push((r.clone(), false)); }
    let extras: Vec<J> = get_a(&plan, "extra").to_vec();
    if extras.len() > MAX_EXTRA { return Err(format!("extra 最多 {} 个", MAX_EXTRA)); }
    let mut crel: Vec<J> = vec![];
    let mut carried: Vec<(String, String)> = vec![];
    let mut sized_by_rel: Vec<String> = vec![];
    let mut bound: Vec<(String, String)> = vec![];
    let mut rect_pairs: Vec<((usize, &'static str), (usize, &'static str))> = vec![];
    let mut equal_pairs: Vec<(usize, usize, &str)> = vec![];
    let (mut hosts, mut links): (Vec<usize>, Vec<(usize, usize)>) = (vec![], vec![]);
    'rel: for (mut r, from_c) in rels {
        let kind = get_s(&r, "rel").ok_or("关系缺 rel")?.to_string();
        let names = rel_names(&r);
        let is_extra = |n: &str| extras.iter().any(|e| get_s(e, "name") == Some(n));
        // 候选关系落在同一对象内部或被忽略的对象上：略过
        if from_c {
            let base: Vec<&str> = names.iter().map(|n| n.split(".e").next().unwrap()).collect();
            let ks: Vec<Option<usize>> = base.iter().map(|n| item_of(n).map(|x| x.0)).collect();
            let dead = ks.iter().any(|k| k.map_or(true, |k| items[k].kind == "ignore"));
            let geo_kind = constrain::KINDS.contains(&kind.as_str());
            let merged = !dead && ks.len() == 2 && ks[0] == ks[1] && !geo_kind && ks[0].is_some_and(|k| items[k].kind != "keep");
            let misfit = geo_kind && ks.iter().any(|k| items.get(k.unwrap_or(0)).is_some_and(|i| i.kind != "keep"));
            if dead || merged || misfit { notes.push(format!("略过不适用的候选关系 {}", r.dump())); continue; }
        }
        if constrain::KINDS.contains(&kind.as_str()) {
            for k in ["a", "b"] { if let Some(n) = get_s(&r, k).map(String::from) { put(&mut r, k, s(&map_edge(&n))); } }
            let base = |k: &str| get_s(&r, k).and_then(|n| prim_ref(n.split(".e").next().unwrap_or(n)));
            if let (Some(i), Some(q)) = (base("a"), base("b")) { links.push((i, q)); }
            if kind == "length" {
                let v = get_n(&r, "value").or(get_n(&r, "dist")).ok_or("length 缺 value")?;
                if in_intent(&opts.intent, v) { let (i, _) = geo.edge_ref(get_s(&r, "a").unwrap_or(""))?; exempt.insert(i, format!("用户指定长度 {}", n1(v))); }
                put(&mut r, "value", num(v / scale.0));
                let (i, e) = geo.edge_ref(get_s(&r, "a").unwrap_or(""))?;
                if let (Some(x), true) = (constrain::rect_axis(&geo.shapes[&i], e), v > 0.0) {
                    let sh = constrain::resize(&geo.shapes[&i], x, v / scale.0)?; geo.shapes.insert(i, sh);
                    sized.push(i); hold(&mut held, i, x, &geo.shapes[&i]);
                    continue;
                }
            }
            if kind == "equal_length" {
                let x = geo.edge_ref(get_s(&r, "a").unwrap_or(""));
                let y = geo.edge_ref(get_s(&r, "b").unwrap_or(""));
                if let (Ok((i, e)), Ok((q, f))) = (x, y) {
                    if let (Some(m), Some(n)) = (constrain::rect_axis(&geo.shapes[&i], e), constrain::rect_axis(&geo.shapes[&q], f)) {
                        rect_pairs.push(((i, m), (q, n)));
                        continue;
                    }
                }
            }
            line_rels.push(r);
            continue;
        }
        for n in &names {
            if n != "canvas" && !is_extra(n) && resolve(n).is_none() {
                if local { continue 'rel; }
                return Err(format!("关系 {} 引用了无法对应到成品对象的 {}（请用条目的 name 或单个图元编号）", kind, n));
            }
        }
        for k in ["a", "b", "item"] { if let Some(n) = get_s(&r, k).and_then(resolve) { put(&mut r, k, s(&n)); } }
        if r.get("items").is_some() { let v = get_a(&r, "items").iter().filter_map(|x| x.str()).map(|n| s(&resolve(n).unwrap_or(n.into()))).collect(); put(&mut r, "items", J::Arr(v)); }
        let (a, b) = (get_s(&r, "a").unwrap_or("").to_string(), get_s(&r, "b").unwrap_or("").to_string());
        if kind == "center_distance" && !scale.1.is_empty() {
            let v = get_n(&r, "dist").ok_or("center_distance 缺 dist")?;
            if in_intent(&opts.intent, v) { for n in [&a, &b] { if let Some(i) = prim_ref(n) { exempt.insert(i, format!("用户指定中心距 {}", n1(v))); } } }
            put(&mut r, "dist", num(v / scale.0));
            if get_s(&r, "a").is_some() && prim_ref(&a).is_some() && prim_ref(&b).is_some() { spans.push((a.clone(), b.clone(), text("", v, &scale.1))); }
        }
        if kind == "symmetric" && get_n(&r, "axis").is_none() {
            if let (Some((i, _)), Some((q, _))) = (item_of(&a), item_of(&b)) {
                let both = d.bounds(&[items[i].prims.clone(), items[q].prims.clone()].concat());
                let about = get_s(&r, "about").and_then(item_of).map(|x| ctr(d.bounds(&items[x.0].prims)).0);
                let host = d.prims.iter().filter(|p| p.fit.shape.closed() && p.bbox[0] <= both[0] && p.bbox[2] >= both[2] && p.bbox[1] <= both[1] && p.bbox[3] >= both[3] && (ctr(p.bbox).0 - ctr(both).0).abs() < 0.1 * w(p.bbox)).map(|p| ctr(p.bbox).0).next();
                put(&mut r, "axis", num(about.or(host).unwrap_or(ctr(both).0)));
                drop_key(&mut r, "about");
            }
        }
        if kind == "touch" { touches.push((a, b)); continue; }
        if names.len() >= 2 && rel_names(&r).windows(2).any(|x| x[0] == x[1]) { if from_c || local { continue; } return Err(format!("关系 {} 的两端是同一个对象 {}", kind, names[0])); }
        if kind == "equal_radius" {
            if let (Some(i), Some(q)) = (prim_ref(&a), prim_ref(&b)) { equal_pairs.push((i, q, "d")); }
        }
        if kind == "same" {
            let ids: Vec<usize> = get_a(&r, "items").iter().filter_map(|x| prim_ref(x.str()?)).collect();
            let axes: &[&str] = match get_s(&r, "prop").unwrap_or("size") { "size" => &["w", "h"], "w" | "width" => &["w"], "h" | "height" => &["h"], _ => &[] };
            for pair in ids.windows(2) { for x in axes { equal_pairs.push((pair[0], pair[1], x)); } }
        }
        if kind == "center_in" { if let (Some(_), Some(q)) = (prim_ref(&a), prim_ref(&b)) { hosts.push(q); } }
        if kind == "concentric" {
            // 没有指定尺寸时让小的去凑大的
            if let (Some(i), Some(q)) = (prim_ref(&a), prim_ref(&b)) { hosts.push(if diag(d.prims[i].bbox) >= diag(d.prims[q].bbox) { i } else { q }); }
        }
        let act = motifs::tether::act_kind(&kind);
        if kind == "lead" || kind == "hold" || act.is_some() {
            let seat = matches!(act, Some("ride" | "sit_on" | "in"));
            if !seat && kind != "hold" && get_s(&r, "side").is_none() {
                if let (Some((ka, _)), Some((kb, _))) = (item_of(&a), item_of(&b)) {
                    let dx = ctr(d.bounds(&items[kb].prims)).0 - ctr(d.bounds(&items[ka].prims)).0;
                    put(&mut r, "side", s(if dx >= 0.0 { "right" } else { "left" }));
                }
            }
            let apart = matches!(act, Some("look_at" | "point_at" | "face" | "chase" | "confront")) && get_n(&r, "gap").is_none() && item_of(&a).is_some() && item_of(&b).is_some();
            if apart { put(&mut r, "keep_gap", J::Bool(true)); }
            let why = format!("互动 {}", kind);
            if let Some(i) = get_s(&r, "item") { carried.push((i.into(), why.clone())); bound.push((a.clone(), i.into())); bound.push((b.clone(), i.into())); }
            if act != Some("face") { if matches!(act, Some("ride" | "sit_on" | "in" | "hug" | "lean_on")) || kind == "hold" { bound.push((a.clone(), b.clone())); } }
            if seat || act == Some("lean_on") { carried.push((a.clone(), why)); }
            else if kind == "hold" { carried.push((b.clone(), why)); }
            else if !matches!(act, Some("look_at" | "point_at" | "face")) { carried.push((b.clone(), why.clone())); carried.push((a.clone(), why)); }
        }
        if kind == "true_scale" {
            let why = get_s(&r, "why").map(String::from).or((opts.intent.contains("比例") || opts.intent.contains("真实")).then(|| "用户要求".into()));
            let list = rel_names(&r);
            for n in list.iter().skip(1) { sized_by_rel.push(n.clone()); if let Some(w) = &why { carried.push((n.clone(), format!("真实比例：{}", w))); } }
        }
        drop_key(&mut r, "why");
        if matches!(kind.as_str(), "same" | "equal_radius" | "ratio" | "aspect") { sized_by_rel.extend(rel_names(&r)); }
        if kind == "set" && matches!(get_s(&r, "prop"), Some("w" | "h")) { sized_by_rel.push(a.clone()); }
        let mutual = matches!(kind.as_str(), "concentric" | "equal_radius" | "center_h" | "center_v" | "tangent");
        let twin = mutual && crel.iter().any(|x| get_s(x, "rel") == Some(&kind) && ((get_s(x, "a") == Some(&a) && get_s(x, "b") == Some(&b)) || (get_s(x, "a") == Some(&b) && get_s(x, "b") == Some(&a))));
        if !twin && !crel.contains(&r) { crel.push(r); }
    }
    // 指定过的尺寸沿等大关系传下去，避免被求解器折中
    let fixed_on = |held: &[(usize, &str)], i: usize, x: &str| held.iter().any(|&(q, y)| q == i && (x == "d" || x == y));
    for _ in 0..equal_pairs.len() {
        for &(i, q, x) in &equal_pairs {
            let (src, dst) = match (fixed_on(&held, i, x), fixed_on(&held, q, x)) { (true, false) => (i, q), (false, true) => (q, i), _ => continue };
            if let (Ok(v), Ok(_)) = (constrain::measure(&geo.shapes[&src], x), constrain::measure(&geo.shapes[&dst], x)) {
                let sh = constrain::resize(&geo.shapes[&dst], x, v)?; geo.shapes.insert(dst, sh);
                sized.push(dst); hold(&mut held, dst, x, &geo.shapes[&dst]);
            }
        }
    }
    // 矩形之间的等长边：按宽高传递，都没定时取平均
    for step in 0..=rect_pairs.len() {
        for &((i, m), (q, n)) in &rect_pairs {
            if (i, m) == (q, n) { continue; }
            let (u, v) = (constrain::measure(&geo.shapes[&i], m)?, constrain::measure(&geo.shapes[&q], n)?);
            let to = match (fixed_on(&held, i, m), fixed_on(&held, q, n)) {
                (true, false) => u, (false, true) => v,
                (true, true) if (u - v).abs() > 0.01 => return Err(format!("{} 与 {} 的等长边和各自已定的尺寸冲突", d.prims[i].id, d.prims[q].id)),
                (false, false) if step == rect_pairs.len() => (u + v) / 2.0,
                _ => continue,
            };
            for (k, ax) in [(i, m), (q, n)] {
                let sh = constrain::resize(&geo.shapes[&k], ax, to)?; geo.shapes.insert(k, sh);
                sized.push(k); hold(&mut held, k, ax, &geo.shapes[&k]);
            }
        }
    }
    links.extend(equal_pairs.iter().map(|e| (e.0, e.1)));
    for _ in 0..links.len() {
        for &(i, q) in &links {
            for (x, y) in [(i, q), (q, i)] { if !exempt.contains_key(&y) { if let Some(e) = exempt.get(&x).cloned() { exempt.insert(y, format!("随 {} 联动（{}）", d.prims[x].id, e)); } } }
        }
    }
    constrain::apply(&mut geo, &line_rels)?;

    // 补画的对象去凑锚点，锚点尽量不动
    let mut anchored: Vec<String> = vec![];
    for r in crel.iter_mut() {
        let kind = get_s(r, "rel").unwrap_or("").to_string();
        let is_x = |n: &str| extras.iter().any(|e| get_s(e, "name") == Some(n));
        let (Some(a), Some(b)) = (get_s(r, "a").map(String::from), get_s(r, "b").map(String::from)) else { continue };
        if is_x(&a) == is_x(&b) { continue; }
        let flip = match kind.as_str() { "left_of" => "right_of", "right_of" => "left_of", "above" => "below", "below" => "above", _ => "" };
        if is_x(&b) && !flip.is_empty() { put(r, "rel", s(flip)); put(r, "a", s(&b)); put(r, "b", s(&a)); anchored.push(a); }
        else if is_x(&a) && (!flip.is_empty() || matches!(kind.as_str(), "on" | "center_in" | "attach" | "inside")) { anchored.push(b); }
    }

    // 部件
    let mut parts: Vec<J> = vec![];
    let mut targets: Vec<Target> = vec![];
    let mut after: Vec<(String, String)> = vec![];
    // 大的先画，同层内小的压在上面
    let mut order: Vec<usize> = (0..items.len()).filter(|&k| items[k].kind != "ignore").collect();
    let size = |k: usize| { let b = d.bounds(&items[k].prims); (w(b).max(1.0)) * h(b).max(1.0) };
    order.sort_by(|&a, &b| size(b).total_cmp(&size(a)).then(a.cmp(&b)));
    let mut follow_rels = vec![];
    let rel_count = |n: &str| crel.iter().filter(|r| get_s(r, "rel") != Some("front") && rel_names(r).iter().any(|x| x == n)).count();
    let movable = |n: &str| crel.iter().any(|r| {
        let k = get_s(r, "rel").unwrap_or("");
        if k == "front" || !rel_names(r).iter().any(|x| x == n) { return false; }
        let bx = |key: &str| parts_of.iter().find(|p| Some(p.2.as_str()) == get_s(r, key)).map(|p| geo.shapes[&p.1].bbox());
        if let (true, Some(x), Some(y)) = (k == "inside", bx("a"), bx("b")) {
            // 草图里本来就在里面，不必动
            let m = get_n(r, "margin").unwrap_or(0.0);
            if x[0] >= y[0] + m && x[1] >= y[1] + m && x[2] <= y[2] - m && x[3] <= y[3] - m { return false; }
        }
        if k == "inside" && get_s(r, "b") == Some(n) { return false; }
        if matches!(k, "concentric" | "center_in") && hosts.iter().any(|&i| pname(i) == n) { return false; }
        // 只给占位对象当支撑时钉住
        let other_keep = rel_names(r).iter().any(|x| x != n && parts_of.iter().any(|p| &p.2 == x));
        let subject_of_passive = get_s(r, "b") == Some(n) && (matches!(k, "on" | "above" | "below" | "left_of" | "right_of" | "center_in" | "attach") || motifs::tether::act_kind(k).is_some());
        !(subject_of_passive && !other_keep)
    });
    for (z, &k) in order.iter().enumerate() {
        let it = &items[k];
        let why = get_s(&it.j, "why").map(|x| format!("，{}", x)).unwrap_or_default();
        let expl = if it.auto { format!("{} 未被解释，原样保留", it.refs) } else { format!("{} → {}{}", it.refs, it.kind, why) };
        let lay = match get_s(&it.j, "layer") { Some("background" | "bg" | "背景") => "background", Some("annotation" | "标注") => "annotation", _ => "main" };
        let lay = if it.kind == "guide" { "guide" } else { lay };
        let mode_origin = if it.user { "user_specified" } else { "model_guess" };
        let conf = get_n(&it.j, "confidence").unwrap_or(0.8).clamp(0.0, 1.0);
        let part = |name: &str, ids: &[usize], origin: &str, conf: f64| {
            let src: Vec<u64> = ids.iter().flat_map(|&i| d.prims[i].sources.clone()).collect();
            let sup: Vec<u64> = ids.iter().map(|&i| doc.object_by_name(&seed_name(&d.prims[i])).unwrap()).collect();
            obj(vec![("name", s(name)), ("layer", s(lay)), ("source_strokes", idj(&src)), ("supersedes", idj(&sup)),
                ("origin", s(origin)), ("confidence", num(conf)), ("explanation", s(&expl)), ("z_order", J::Num(z as f64 * 10.0))])
        };
        let seed_b = d.bounds(&it.prims);
        let relax = carried.iter().find(|c| c.0 == it.name).map(|c| c.1.clone());
        let mut geo_part = |name: &str, ids: &[usize], e: &Element, pnt: Option<J>, origin: &str, conf: f64, fixed: bool| {
            let mut p = part(name, ids, origin, conf);
            geom(&mut p, e, pnt, fixed);
            parts.push(p);
        };
        let target = |how: Use| Target { name: it.name.clone(), prims: it.prims.clone(), seed: seed_b, how, relax: relax.clone(), exempt: None, stands_for: None };
        match it.kind.as_str() {
            "keep" => {
                let mut mine: Vec<_> = parts_of.iter().filter(|p| p.0 == k).collect();
                mine.sort_by(|a, b| diag(d.prims[b.1].bbox).total_cmp(&diag(d.prims[a.1].bbox)));
                for (_, i, n) in mine {
                    let (i, p) = (*i, &d.prims[*i]);
                    let sh = &geo.shapes[&i];
                    let e = sh.element();
                    let changed = swapped.contains(&i) || *sh != p.fit.shape || movable(n);
                    let (o, c) = if it.user { ("user_specified", 1.0) } else if changed { ("model_guess", conf) } else { ("geometric", p.fit.confidence) };
                    geo_part(n, &[i], &e, Some(paint(it.j.get("paint"), is_closed(&e), None, sw)?), o, c, !movable(n));
                    targets.push(Target { name: n.clone(), prims: vec![i], seed: p.bbox, how: Use::Keep(p.fit.shape.clone()), relax: None, exempt: exempt.get(&i).cloned(), stands_for: None });
                }
            }
            "guide" => {
                let e = if it.prims.len() == 1 { d.prims[it.prims[0]].fit.shape.element() } else { rect_el(seed_b) };
                geo_part(&it.name, &it.prims, &e, None, mode_origin, conf, true);
                targets.push(target(Use::Guide));
            }
            "place" => {
                let mut label = motif_label(&it.j)?;
                if motifs::resolve(&label).is_none() { return Err(format!("没有模板「{}」。相近的有：{}；否则改用 trace 或在 motifs 里定义", label, near_motifs(&label))); }
                if let Some(f) = get_s(&it.j, "facing") { label = motifs::with_params(&label, &[("facing", f.into())]); }
                let (want, g, axis_h) = fit_motif(&label, seed_b, fd);
                let pulled = crel.iter().any(|r| rel_names(r).contains(&it.name) && !get_s(r, "a").is_some_and(|a| extras.iter().any(|e| get_s(e, "name") == Some(a))) && get_s(r, "rel") != Some("front"));
                let mut p = part(&it.name, &it.prims, mode_origin, conf);
                put(&mut p, "shape", s("motif")); put(&mut p, "label", s(&label)); put(&mut p, "hint", bj(want));
                if anchored.contains(&it.name) && !pulled { put(&mut p, "fixed", J::Bool(true)); }
                if motifs::is_contain_label(&label) && !sized_by_rel.contains(&it.name) && relax.is_none() { put(&mut p, "h", num(h(want))); }
                if let Some(x @ J::Obj(_)) = it.j.get("paint") { let mut x = x.clone(); if let Some(c) = get_s(&x, "fill").and_then(color) { put(&mut x, "fill", s(&c)); } put(&mut p, "paint", x); }
                parts.push(p);
                targets.push(target(Use::Place { grounded: g, want, axis_h }));
            }
            _ => { // trace
                let close = get_s(&it.j, "close").unwrap_or("auto");
                let style = get_s(&it.j, "style");
                let merge = get_s(&it.j, "merge").unwrap_or("auto");
                let stroke_paths: Vec<Vec<P>> = it.prims.iter().map(|&i| d.prims[i].fit.shape.outline()).collect();
                let one = |i: usize, path: &Vec<P>| { let sh = &d.prims[i].fit.shape; trace_path(path, sh.closed(), close, style, sh.vertices().is_some()) };
                let fill_of = |e: &Element, given: Option<&J>| paint(given, is_closed(e), None, sw);
                let mut outs: Vec<(String, Vec<usize>, Element, Option<Vec<P>>)> = vec![];
                if let Some(t) = it.j.get("through") {
                    let (v, hard) = uv_points(t)?;
                    let v: Vec<P> = v.into_iter().map(|q| from_uv(seed_b, q)).collect();
                    let closed = match close { "auto" => it.prims.iter().any(|&i| d.prims[i].fit.shape.closed()) || it.prims.len() > 1, "open" | "bottom" => false, "direct" | "closed" => true, o => return Err(format!("未知 close {}", o)) };
                    let inner = fit::smooth_d(&v, closed, &hard);
                    let x = fit::flatten(&inner);
                    let e = if close == "bottom" { Element::CubicPath { d: inner + &to_bottom(&v), closed: true } } else { Element::CubicPath { d: inner, closed } };
                    outs.push((it.name.clone(), it.prims.clone(), e, Some(x)));
                } else if it.prims.len() == 1 {
                    let (e, x) = one(it.prims[0], &stroke_paths[0])?;
                    outs.push((it.name.clone(), it.prims.clone(), e, Some(x)));
                } else {
                    let all_open = it.prims.iter().all(|&i| !d.prims[i].fit.shape.closed());
                    let chained = if all_open && (merge == "auto" || merge == "chain") { chain(it.prims.iter().map(|&i| d.prims[i].raw.clone()).collect(), 0.15 * diag(seed_b)) } else { None };
                    if merge == "chain" && chained.is_none() { return Err(format!("{} 的笔画首尾接不上，改用 merge=hull 或 each", it.name)); }
                    let filled = it.j.get("paint").is_some_and(|p| get_s(p, "fill").is_some());
                    if let Some(c) = chained {
                        let looped = dist(c[0], c[c.len() - 1]) < 0.2 * diag(seed_b);
                        let (e, x) = trace_path(&c, looped, close, style, false)?;
                        outs.push((it.name.clone(), it.prims.clone(), e, Some(x)));
                    } else if merge == "hull" || (merge == "auto" && (close == "direct" || close == "bottom" || (filled && all_open))) {
                        let mut hv = hull(it.prims.iter().flat_map(|&i| d.prims[i].fit.shape.outline()).collect());
                        if hv.len() < 3 { return Err(format!("{} 的笔画围不出外形", it.name)); }
                        hv.push(hv[0]);
                        let e = if style == Some("sharp") { Element::CubicPath { d: fit::poly_d(&hv[..hv.len() - 1], true), closed: true } } else { let r = resample(&hv, 97); Element::CubicPath { d: fit::smooth_d(&r[..96].iter().step_by(6).copied().collect::<Vec<_>>(), true, &[]), closed: true } };
                        outs.push((it.name.clone(), it.prims.clone(), e, None));
                    } else {
                        let main = *it.prims.iter().max_by(|&&a, &&b| diag(d.prims[a].bbox).total_cmp(&diag(d.prims[b].bbox))).unwrap();
                        let mut idx: Vec<usize> = (0..it.prims.len()).collect();
                        idx.sort_by(|&a, &b| diag(d.prims[it.prims[b]].bbox).total_cmp(&diag(d.prims[it.prims[a]].bbox)));
                        for q in idx {
                            let i = it.prims[q];
                            let (e, x) = one(i, &stroke_paths[q])?;
                            outs.push((if i == main { it.name.clone() } else { format!("{}.{}", it.name, d.prims[i].id) }, vec![i], e, Some(x)));
                        }
                    }
                }
                let host = box_of(&outs.iter().find(|o| o.0 == it.name).unwrap().2);
                for (n, ids, e, x) in outs {
                    let pnt = fill_of(&e, it.j.get("paint"))?;
                    let mut p = part(&n, &ids, mode_origin, conf);
                    geom(&mut p, &e, Some(pnt), rel_count(&n) == 0);
                    parts.push(p);
                    let (how, sb) = match x { Some(x) => (Use::Trace { expect: x, from: box_of(&e) }, d.bounds(&ids)), None => (Use::Place { grounded: false, want: box_of(&e), axis_h: true }, seed_b) };
                    targets.push(Target { name: n, prims: ids, seed: sb, how, relax: relax.clone(), exempt: None, stands_for: get_s(&it.j, "instead_of").map(String::from) });
                }
                let movable_trace = rel_count(&it.name) > 0;
                for (q, det) in get_a(&it.j, "details").iter().take(16).enumerate() {
                    let e = detail(det, seed_b).map_err(|e| format!("{} 的 details[{}]：{}", it.name, q, e))?;
                    let mut pnt = paint(det.get("paint"), is_closed(&e), Some("#ffffff"), sw * 0.7)?;
                    let follow = movable_trace && w(host) > 1e-6 && h(host) > 1e-6;
                    let area = fit::union(seed_b, host);
                    if !follow { put(&mut pnt, "clip", bj(area)); }
                    let n = format!("{}.d{}", it.name, q + 1);
                    let mut p = part(&n, &it.prims, mode_origin, conf);
                    geom(&mut p, &e, Some(pnt), !follow);
                    put(&mut p, "z_order", J::Num(z as f64 * 10.0 + 1.0));
                    parts.push(p);
                    let b = commands::compose::visual_bbox(&e);
                    // 细节跟着宿主走
                    if follow {
                        let c = b.center();
                        follow_rels.push(obj(vec![("rel", s("attach")), ("a", s(&n)), ("b", s(&it.name)), ("b_at", pj(((c.0 - host[0]) / w(host), (c.1 - host[1]) / h(host))))]));
                    }
                }
            }
        }
        if let Some(t) = get_s(&it.j, "text") { if it.kind != "guide" { after.push((it.name.clone(), t.into())); } }
    }

    // 定过的尺寸在改大小的关系里也不让步
    for (_, i, n) in parts_of.iter().filter(|(_, i, n)| sized.contains(i) && sized_by_rel.contains(n)) {
        let eb = box_of(&geo.shapes[i].element());
        let Some(p) = parts.iter_mut().find(|p| get_s(p, "name") == Some(n)) else { continue };
        for (x, v) in [("w", w(eb)), ("h", h(eb))] { if v > 1e-6 && fixed_on(&held, *i, x) { put(p, x, num(v)); } }
    }

    for e in &extras {
        let name = get_s(e, "name").ok_or("extra 缺 name")?.to_string();
        let anchor = crel.iter().filter(|r| get_s(r, "rel") != Some("front")).map(rel_names).find(|ns| ns.contains(&name) && ns.iter().any(|n| resolve(n).is_some() && !extras.iter().any(|x| get_s(x, "name") == Some(n))))
            .and_then(|ns| ns.into_iter().find_map(|n| item_of(&n)));
        let (kb, _) = anchor.ok_or(format!("extra {} 必须用一条关系挂到草图里的对象上", name))?;
        if items.iter().any(|i| i.name == name) { return Err(format!("extra 名字 {} 重复", name)); }
        let ab = d.bounds(&items[kb].prims);
        let label = get_s(e, "motif").or(get_s(e, "label")).map(|_| motif_label(e)).transpose()?;
        let eh = get_n(e, "h").unwrap_or(h(ab).max(0.05 * fd)).clamp(0.01 * fd, h(d.viewport));
        let kind = if label.is_some() { "motif" } else { get_s(e, "shape").unwrap_or("rect") };
        if let Some(l) = &label { if motifs::resolve(l).is_none() { return Err(format!("没有模板「{}」。相近的有：{}", l, near_motifs(l))); } }
        let ew = get_n(e, "w").unwrap_or(eh * label.as_deref().map(content).unwrap_or(1.0)).clamp(0.01 * fd, w(d.viewport));
        let mut c = ctr(ab);
        for r in &crel {
            if get_s(r, "a") != Some(&name) { continue; }
            let g = get_n(r, "gap").or(get_n(r, "min_gap")).unwrap_or(if matches!(get_s(r, "rel"), Some("on")) { 0.0 } else { 0.03 * fd });
            match get_s(r, "rel") {
                Some("left_of") => c.0 = ab[0] - g - ew / 2.0, Some("right_of") => c.0 = ab[2] + g + ew / 2.0,
                Some("above" | "on") => c.1 = ab[1] - g - eh / 2.0, Some("below") => c.1 = ab[3] + g + eh / 2.0, _ => {}
            }
        }
        let mut p = obj(vec![("name", s(&name)), ("shape", s(kind)), ("hint", bj([c.0 - ew / 2.0, c.1 - eh / 2.0, c.0 + ew / 2.0, c.1 + eh / 2.0])),
            ("h", num(eh)), ("origin", s("model_guess")), ("confidence", num(0.6)), ("explanation", s("草图之外补画")), ("z_order", J::Num(order.len() as f64 * 10.0)),
            ("layer", s(if get_s(e, "layer") == Some("background") { "background" } else { "main" }))]);
        match label {
            Some(l) => {
                if carried.iter().any(|c| c.0 == name) && get_n(e, "h").is_none() { drop_key(&mut p, "h"); }
                if !motifs::is_contain_label(&l) { put(&mut p, "w", num(ew)); }
                put(&mut p, "label", s(&l)); }
            None if matches!(kind, "rect" | "ellipse") => { put(&mut p, "w", num(ew)); put(&mut p, "paint", paint(e.get("paint"), true, Some("#e5e7eb"), sw)?); }
            None => return Err(format!("extra {} 需要 motif，或 shape 为 rect/ellipse", name)),
        }
        parts.push(p);
    }
    crel.extend(follow_rels);
    if parts.is_empty() { return Err("所有图元都被忽略，没有可输出的内容".into()); }
    cmds.push(obj(vec![("op", s("compose")), ("layer", s("main")), ("explanation", s("草图细化")), ("parts", J::Arr(parts)), ("relations", J::Arr(crel))]));

    // 文字要放在求解后的位置上：先试算，再并入同一批次
    let (text, ns) = if after.is_empty() && labels.is_empty() && spans.is_empty() { let t = batch("refine", doc.revision, cmds); let n = exec(&mut doc, &t)?; (t, n) } else {
        let mut probe = doc.clone();
        exec(&mut probe, &batch("probe", doc.revision, cmds.clone()))?;
        let fs = fd * 0.016;
        let mut words = vec![];
        for (n, t) in after.iter().map(|(a, b)| (a, b)) {
            let b = commands::compose::visual_bbox(&probe.objects[&probe.object_by_name(n).unwrap()].element);
            let fits = ink_core::text_width(t, fs) < b.width() * 0.95 && fs < b.height() * 0.8 && !matches!(probe.objects[&probe.object_by_name(n).unwrap()].element, Element::SemanticInstance { .. });
            words.push((n.clone(), t.clone(), b, if fits { "center" } else { "below" }.to_string()));
        }
        for (n, t, dim) in &labels {
            let b = commands::compose::visual_bbox(&probe.objects[&probe.object_by_name(n).unwrap()].element);
            words.push((n.clone(), t.clone(), b, match dim.as_str() { "h" => "left", "d" | "r" => "in", "w" => "below", _ => "above" }.to_string()));
        }
        for (a, b, t) in &spans {
            let bx = |n: &str| commands::compose::visual_bbox(&probe.objects[&probe.object_by_name(n).unwrap()].element);
            let (x, y) = (bx(a), bx(b));
            let (p, q) = (x.center(), y.center());
            let mut m = ink_core::BBox { min_x: (p.0 + q.0) / 2.0, max_x: (p.0 + q.0) / 2.0, min_y: (p.1 + q.1) / 2.0, max_y: (p.1 + q.1) / 2.0 };
            if (p.0 - q.0).abs() > (p.1 - q.1).abs() { m.min_y = x.min_y.min(y.min_y); }
            words.push((a.clone(), t.clone(), m, "above".into()));
        }
        let mut used: Vec<[f64; 4]> = vec![];
        let mut tp = vec![];
        for (q, (n, t, b, at)) in words.into_iter().enumerate() {
            let tw = ink_core::text_width(&t, fs);
            let c = b.center();
            let (mut x, mut y) = match at.as_str() {
                "center" | "in" => (c.0 - tw / 2.0, c.1 + fs * 0.4),
                "left" => (b.min_x - tw - fs * 0.6, c.1 + fs * 0.4),
                "above" => (c.0 - tw / 2.0, b.min_y - fs * 0.5),
                _ => (c.0 - tw / 2.0, b.max_y + fs * 1.3),
            };
            x = x.min(d.viewport[2] - tw - 2.0).max(d.viewport[0] + 2.0);
            y = y.min(d.viewport[3] - fs * 0.3).max(d.viewport[1] + fs);
            while used.iter().any(|u| u[0] < x + tw * 1.15 && x < u[2] && u[1] < y + fs * 0.3 && y - fs * 1.2 < u[3]) { y += fs * 1.6; }
            used.push([x, y - fs * 1.2, x + tw * 1.15, y + fs * 0.3]);
            tp.push(obj(vec![("name", s(&format!("{}.字{}", n, q + 1))), ("shape", s("text")), ("content", s(&t)), ("hint", bj([x, y - fs, x + tw, y])), ("fixed", J::Bool(true)),
                ("paint", obj(vec![("fill", s("#111827"))])), ("explanation", s(&format!("{} 的标注", n)))]));
        }
        cmds.push(obj(vec![("op", s("compose")), ("layer", s("annotation")), ("origin", s("model_guess")), ("confidence", num(0.8)), ("explanation", s("草图细化")), ("parts", J::Arr(tp))]));
        let t = batch("refine", doc.revision, cmds);
        let n = exec(&mut doc, &t)?;
        (t, n)
    };
    for n in ns { match n.strip_prefix("compose: ") { Some(t) => notes.extend(t.split('；').skip(1).map(String::from)), None => notes.push(n) } }
    let check = crate::check::evaluate(d, &doc, &targets, &touches, &bound, unmentioned, &opts.intent);
    drop(scope);
    Ok(Outcome { doc, check, plan: plan.dump(), batch: text, notes })
}

fn hold(held: &mut Vec<(usize, &'static str)>, i: usize, dim: &str, sh: &Shape) {
    let dim = if matches!(sh.kind(), "circle" | "arc") { "d" } else { dim };
    for x in ["w", "h"] { if (dim == x || !matches!(dim, "w" | "h")) && !held.contains(&(i, x)) { held.push((i, x)); } }
}

fn geom(p: &mut J, e: &Element, pnt: Option<J>, fixed: bool) {
    put(p, "shape", s("geometry")); put(p, "geometry", element_json(e));
    if let Some(x) = pnt { put(p, "paint", x); }
    if fixed { put(p, "fixed", J::Bool(true)); }
}

fn rect_el(b: [f64; 4]) -> Element { Element::Rect { corners: [(b[0], b[1]), (b[2], b[1]), (b[2], b[3]), (b[0], b[3])] } }

pub(crate) fn motif_label(j: &J) -> Result<String, String> {
    let l = get_s(j, "motif").or(get_s(j, "label")).ok_or("place 缺 motif")?.trim().to_string();
    let kv: Vec<(&str, String)> = j.get("params").and_then(|x| x.obj()).unwrap_or(&[]).iter()
        .map(|(k, v)| (k.as_str(), v.str().map(String::from).unwrap_or_else(|| v.dump()))).collect();
    Ok(if kv.is_empty() { l } else { motifs::with_params(&l, &kv) })
}

fn detail(j: &J, b: [f64; 4]) -> Result<Element, String> {
    let shape = get_s(j, "shape").unwrap_or(if j.get("points").is_some() || j.get("through").is_some() { "curve" } else { "ellipse" });
    if matches!(shape, "rect" | "ellipse" | "circle") {
        let v: Vec<f64> = get_a(j, "box").iter().filter_map(|x| x.num()).map(|x| x.clamp(0.0, 1.0)).collect();
        if v.len() != 4 { return Err("缺 box [u0,v0,u1,v1]".into()); }
        let (p, q) = (from_uv(b, (v[0], v[1])), from_uv(b, (v[2], v[3])));
        let r = fit::bbox(&[p, q]);
        if w(r) < 1e-3 || h(r) < 1e-3 { return Err("box 太小".into()); }
        return Ok(if shape == "rect" { rect_el(r) } else { Element::Ellipse { center: ctr(r), semi_major: w(r) / 2.0, semi_minor: h(r) / 2.0, rotation: 0.0 } });
    }
    let (v, hard) = uv_points(j.get("through").or(j.get("points")).ok_or("缺 points")?)?;
    let v: Vec<P> = v.into_iter().map(|q| from_uv(b, (q.0.clamp(0.0, 1.0), q.1.clamp(0.0, 1.0)))).collect();
    let closed = j.get("closed").and_then(|x| x.bool()).unwrap_or(shape == "polygon");
    Ok(match shape {
        "line" => Element::Line { from: v[0], to: v[v.len() - 1] },
        "poly" | "polyline" | "polygon" => if closed { Element::CubicPath { d: fit::poly_d(&v, true), closed } } else { Element::Polyline { points: v } },
        "curve" | "path" => Element::CubicPath { d: fit::smooth_d(&v, closed, &hard), closed },
        o => return Err(format!("未知细节形状 {}（rect/ellipse/line/poly/polygon/curve）", o)),
    })
}
