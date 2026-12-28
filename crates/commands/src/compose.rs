//! compose：关系构图命令。模型声明部件与关系（接地、贴合、同尺度、对齐、包含、前后），
//! 由 `kernels::layout` 解出坐标，再落成普通图元；冲突整批拒绝，欠约束分量回报给模型。

use crate::json::{self, J};
use crate::{parse_paint, pt, ContractError};
use ink_core::{BBox, Document, Element, Origin, Paint, RelationRecord};
use kernels::layout::{self, Axis, Cmp, Prop, Relation, Tagged};

#[derive(Clone, Debug, PartialEq)]
pub enum PartShape {
    Rect,
    Ellipse,
    /// 语义模板（motifs）：毛驴 / 阿里巴巴 / 山洞 …
    Motif(String),
    /// 文字：盒高 = 字号，盒宽由字宽推出
    Text(String),
    /// 归一化 0..1 坐标的三次贝塞尔模板，按部件盒非等比映射
    Path { d: String, closed: bool },
    /// 归一化 0..1 折线；closed 时输出闭合路径
    Poly { points: Vec<(f64, f64)>, closed: bool },
    /// 归一化端点直线，缺省为盒内水平中线
    Line { from: (f64, f64), to: (f64, f64) },
}

#[derive(Clone, Debug, PartialEq)]
pub struct ComposePart {
    pub name: String,
    pub shape: PartShape,
    pub hint: Option<[f64; 4]>,
    /// 模板在 x / y 上无跨度（如水平线），对应部件宽 / 高恒为 0
    pub flat: (bool, bool),
    pub w: Option<f64>,
    pub h: Option<f64>,
    pub aspect: Option<f64>,
    pub layer: Option<String>,
    pub paint: Option<Paint>,
    pub z_order: i32,
    pub locked: Option<bool>,
    pub explanation: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum RelSpec {
    Linear { a: String, pa: Prop, cmp: Cmp, k: f64, b: Option<(String, Prop)>, c: f64 },
    Attach { a: String, a_at: (f64, f64), b: String, b_at: (f64, f64), offset: (f64, f64) },
    Inside { a: String, b: String, margin: f64 },
    Aspect { a: String, ratio: f64 },
    Distribute { items: Vec<String>, axis: Axis, gap: Option<f64> },
    Front { a: String, b: String },
    /// a 站在 b 上：b 是实体时 a 底边接 b 顶边；b 是区域 / canvas 时 a 站在它的底边（落在区域里）
    On { a: String, b: String },
    /// 按模板标称高度（米）统一比例尺：a.h / height(a) = b.h / height(b)
    TrueScale { items: Vec<String> },
}

#[derive(Clone, Debug, PartialEq)]
pub struct NamedRel { pub rel: RelSpec, pub tag: String }

#[derive(Clone, Debug, PartialEq)]
pub struct ComposeSpec {
    pub layer: String,
    pub region: Option<String>,
    pub origin: Origin,
    pub confidence: f32,
    pub locked: bool,
    pub explanation: String,
    pub parts: Vec<ComposePart>,
    pub relations: Vec<NamedRel>,
    /// 落地后持久化的关系 (tag, json)，含部件级 w/h/aspect 与区域包含
    pub records: Vec<(String, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RelayoutSpec {
    pub parts: Vec<String>,
    pub relations: Vec<NamedRel>,
    pub records: Vec<(String, String)>,
}

/// 求解后待落地的图元（由 Executor 走与 add_object 相同的契约检查）
pub struct Placed {
    pub name: String,
    /// 同名同模板的已有部件：原地更新而不是新建
    pub existing: Option<ink_core::Id>,
    pub element: Element,
    /// 实际画出的范围（区域蒙版按它检查）
    pub visual: BBox,
    pub layer: String,
    pub paint: Option<Paint>,
    pub z_order: i32,
    pub locked: bool,
    pub explanation: String,
}

pub struct Lowered {
    pub placed: Vec<Placed>,
    pub note: String,
    /// 被重新声明取代的旧持久关系 tag（落地时移除）
    pub superseded: Vec<String>,
}

// ---------- JSON → ComposeSpec ----------

fn perr(s: impl Into<String>) -> ContractError { ContractError::Parse(s.into()) }

fn s_of(j: &J, k: &str) -> Result<String, ContractError> {
    j.get(k).and_then(|x| x.str()).map(|s| s.to_string()).ok_or_else(|| perr(format!("compose 关系缺 {}", k)))
}
fn prop_of(j: &J, k: &str) -> Result<Prop, ContractError> {
    let s = j.get(k).and_then(|x| x.str()).ok_or_else(|| perr(format!("compose 关系缺 {}", k)))?;
    Prop::from_name(s).ok_or_else(|| perr(format!("未知属性 {}（可用 left/top/right/bottom/cx/cy/w/h）", s)))
}
fn items_of(j: &J) -> Result<Vec<String>, ContractError> {
    let a = j.get("items").and_then(|x| x.arr()).ok_or_else(|| perr("compose 关系缺 items"))?;
    let v: Vec<String> = a.iter().filter_map(|x| x.str().map(|s| s.to_string())).collect();
    if v.len() < 2 { return Err(perr("items 至少 2 个部件")); }
    Ok(v)
}
fn at_of(j: &J, k: &str, default: (f64, f64)) -> Result<(f64, f64), ContractError> {
    match j.get(k) { Some(v) => pt(v).map_err(perr), None => Ok(default) }
}

fn lin(a: &str, pa: Prop, cmp: Cmp, b: Option<(&str, Prop)>, c: f64) -> RelSpec {
    RelSpec::Linear { a: a.into(), pa, cmp, k: 1.0, b: b.map(|(n, p)| (n.to_string(), p)), c }
}

fn rel_tag(j: &J, idx: usize) -> String {
    let kind = j.get("rel").and_then(|x| x.str()).unwrap_or("?");
    match (j.get("a").and_then(|x| x.str()), j.get("b").and_then(|x| x.str())) {
        (Some(a), Some(b)) => format!("{}({},{})#{}", kind, a, b, idx),
        (Some(a), None) => format!("{}({})#{}", kind, a, idx),
        _ => format!("{}#{}", kind, idx),
    }
}

fn parse_relation(j: &J, tag: &str, out: &mut Vec<NamedRel>) -> Result<(), ContractError> {
    let kind = j.get("rel").and_then(|x| x.str()).ok_or_else(|| perr("compose 关系缺 rel"))?;
    let num = |k: &str| j.get(k).and_then(|x| x.num());
    let mut add = |rel: RelSpec| out.push(NamedRel { rel, tag: tag.to_string() });
    match kind {
        "on" => add(RelSpec::On { a: s_of(j, "a")?, b: s_of(j, "b")? }),
        "left_of" | "right_of" | "above" | "below" => {
            let (a, b) = (s_of(j, "a")?, s_of(j, "b")?);
            let (pa, pb, before) = match kind {
                "left_of" => (Prop::X1, Prop::X0, true),
                "right_of" => (Prop::X0, Prop::X1, false),
                "above" => (Prop::Y1, Prop::Y0, true),
                _ => (Prop::Y0, Prop::Y1, false),
            };
            let sign = if before { -1.0 } else { 1.0 };
            match num("gap") {
                Some(g) => add(lin(&a, pa, Cmp::Eq, Some((&b, pb)), sign * g)),
                None => {
                    let g = num("min_gap").unwrap_or(0.0);
                    add(lin(&a, pa, if before { Cmp::Le } else { Cmp::Ge }, Some((&b, pb)), sign * g));
                }
            }
        }
        "align" => {
            let items = items_of(j)?;
            let edge = prop_of(j, "edge")?;
            for it in &items[1..] { add(lin(it, edge, Cmp::Eq, Some((&items[0], edge)), 0.0)); }
        }
        "same" => {
            let items = items_of(j)?;
            let props: Vec<Prop> = match j.get("prop").and_then(|x| x.str()).unwrap_or("size") {
                "size" => vec![Prop::W, Prop::H],
                p => vec![Prop::from_name(p).ok_or_else(|| perr(format!("未知属性 {}", p)))?],
            };
            for it in &items[1..] { for &p in &props { add(lin(it, p, Cmp::Eq, Some((&items[0], p)), 0.0)); } }
        }
        "ratio" => {
            let (a, b) = (s_of(j, "a")?, s_of(j, "b")?);
            let pa = prop_of(j, "prop")?;
            // 模型常把 b 的属性也写成 "prop"（重复键）：第二个 prop 视作 b_prop
            let second = match j { J::Obj(kv) => kv.iter().filter(|(k, _)| k == "prop").nth(1).and_then(|(_, v)| v.str()), _ => None };
            let pb = if j.get("b_prop").is_some() { prop_of(j, "b_prop")? } else {
                match second { Some(n) => Prop::from_name(n).ok_or_else(|| perr(format!("未知属性 {}", n)))?, None => pa }
            };
            let k = num("k").ok_or_else(|| perr("ratio 缺 k"))?;
            add(RelSpec::Linear { a, pa, cmp: Cmp::Eq, k, b: Some((b, pb)), c: num("c").unwrap_or(0.0) });
        }
        "set" => {
            let a = s_of(j, "a")?;
            let v = num("value").ok_or_else(|| perr("set 缺 value"))?;
            add(lin(&a, prop_of(j, "prop")?, Cmp::Eq, None, v));
        }
        "range" => {
            let a = s_of(j, "a")?;
            let p = prop_of(j, "prop")?;
            if let Some(v) = num("min") { add(lin(&a, p, Cmp::Ge, None, v)); }
            if let Some(v) = num("max") { add(lin(&a, p, Cmp::Le, None, v)); }
        }
        "attach" => add(RelSpec::Attach {
            a: s_of(j, "a")?, a_at: at_of(j, "a_at", (0.5, 0.5))?,
            b: s_of(j, "b")?, b_at: at_of(j, "b_at", (0.5, 0.5))?,
            offset: at_of(j, "offset", (0.0, 0.0))?,
        }),
        "inside" => add(RelSpec::Inside { a: s_of(j, "a")?, b: s_of(j, "b")?, margin: num("margin").unwrap_or(0.0) }),
        "center_in" => {
            let (a, b) = (s_of(j, "a")?, s_of(j, "b")?);
            let axis = j.get("axis").and_then(|x| x.str()).unwrap_or("xy");
            if axis.contains('x') { add(lin(&a, Prop::Cx, Cmp::Eq, Some((&b, Prop::Cx)), 0.0)); }
            if axis.contains('y') { add(lin(&a, Prop::Cy, Cmp::Eq, Some((&b, Prop::Cy)), 0.0)); }
        }
        "aspect" => add(RelSpec::Aspect { a: s_of(j, "a")?, ratio: num("ratio").ok_or_else(|| perr("aspect 缺 ratio"))? }),
        "distribute" => add(RelSpec::Distribute {
            items: items_of(j)?,
            axis: if j.get("axis").and_then(|x| x.str()) == Some("y") { Axis::Y } else { Axis::X },
            gap: num("gap"),
        }),
        "front" => add(RelSpec::Front { a: s_of(j, "a")?, b: s_of(j, "b")? }),
        "true_scale" => add(RelSpec::TrueScale { items: items_of(j)? }),
        other => return Err(perr(format!(
            "未知关系 {}（可用 on/left_of/right_of/above/below/align/same/ratio/set/range/attach/inside/center_in/aspect/distribute/front/true_scale）", other))),
    }
    Ok(())
}

fn norm_pts(j: &J) -> Result<Vec<(f64, f64)>, ContractError> {
    j.arr().ok_or_else(|| perr("points 应为点数组"))?.iter().map(|p| pt(p).map_err(perr)).collect()
}

/// 把 path/poly/line 模板按自身包围盒归一化到 0..1：部件盒 = 实测包围盒，复核时两者一致。
fn normalize_template(shape: PartShape) -> (PartShape, (bool, bool)) {
    let pts: Vec<(f64, f64)> = match &shape {
        PartShape::Path { d, .. } => ink_core::cubic_path_points(d),
        PartShape::Poly { points, .. } => points.clone(),
        PartShape::Line { from, to } => vec![*from, *to],
        _ => return (shape, (false, false)),
    };
    if pts.is_empty() { return (shape, (false, false)); }
    let (mut u0, mut v0, mut u1, mut v1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for &(u, v) in &pts { u0 = u0.min(u); v0 = v0.min(v); u1 = u1.max(u); v1 = v1.max(v); }
    let (flat_x, flat_y) = (u1 - u0 < 1e-9, v1 - v0 < 1e-9);
    let n = |p: (f64, f64)| (
        if flat_x { 0.0 } else { (p.0 - u0) / (u1 - u0) },
        if flat_y { 0.0 } else { (p.1 - v0) / (v1 - v0) },
    );
    let shape = match shape {
        PartShape::Path { d, closed } => PartShape::Path { d: ink_core::map_path_d(&d, |u, v| n((u, v))), closed },
        PartShape::Poly { points, closed } => PartShape::Poly { points: points.into_iter().map(n).collect(), closed },
        PartShape::Line { from, to } => PartShape::Line { from: n(from), to: n(to) },
        s => s,
    };
    (shape, (flat_x, flat_y))
}

fn parse_part(j: &J) -> Result<ComposePart, ContractError> {
    let name = j.get("name").and_then(|x| x.str()).filter(|s| !s.is_empty())
        .ok_or_else(|| perr("compose 部件缺 name"))?.to_string();
    let shape_name = j.get("shape").and_then(|x| x.str()).unwrap_or("rect");
    let shape = match shape_name {
        "rect" => PartShape::Rect,
        "ellipse" => PartShape::Ellipse,
        "motif" => {
            let label = j.get("label").and_then(|x| x.str()).unwrap_or(&name).to_string();
            let params: Vec<String> = j.get("params").and_then(|x| x.obj()).unwrap_or(&[]).iter()
                .map(|(k, v)| format!("{}={}", k, v.str().map(String::from).unwrap_or_else(|| v.dump()))).collect();
            PartShape::Motif(if params.is_empty() || label.contains(['(', '（']) { label } else { format!("{}({})", label, params.join(", ")) })
        }
        "text" => PartShape::Text(j.get("content").and_then(|x| x.str()).unwrap_or("").to_string()),
        "path" => PartShape::Path {
            d: j.get("d").and_then(|x| x.str()).ok_or_else(|| perr(format!("部件 {} 缺 d", name)))?.to_string(),
            closed: j.get("closed").and_then(|x| x.bool()).unwrap_or(false),
        },
        "poly" => PartShape::Poly {
            points: norm_pts(j.get("points").ok_or_else(|| perr(format!("部件 {} 缺 points", name)))?)?,
            closed: j.get("closed").and_then(|x| x.bool()).unwrap_or(false),
        },
        "line" => PartShape::Line { from: at_of(j, "from", (0.0, 0.5))?, to: at_of(j, "to", (1.0, 0.5))? },
        s => return Err(perr(format!("未知部件 shape {}（可用 rect/ellipse/motif/text/path/poly/line）", s))),
    };
    let (shape, flat) = normalize_template(shape);
    let hint = match j.get("hint").and_then(|x| x.arr()) {
        Some(a) if a.len() == 4 => {
            let v: Vec<f64> = a.iter().filter_map(|x| x.num()).collect();
            if v.len() != 4 { return Err(perr("hint 应为 [x0,y0,x1,y1]")); }
            Some([v[0], v[1], v[2], v[3]])
        }
        Some(_) => return Err(perr("hint 应为 [x0,y0,x1,y1]")),
        None => None,
    };
    let paint = match j.get("paint") {
        Some(p) if !matches!(p, J::Null) => Some(parse_paint(p).map_err(perr)?),
        _ => None,
    };
    Ok(ComposePart {
        name, shape, hint, flat,
        w: j.get("w").and_then(|x| x.num()),
        h: j.get("h").and_then(|x| x.num()),
        aspect: j.get("aspect").and_then(|x| x.num()),
        layer: j.get("layer").and_then(|x| x.str()).map(|s| s.to_string()),
        paint,
        z_order: j.get("z_order").and_then(|x| x.num()).unwrap_or(0.0) as i32,
        locked: j.get("locked").and_then(|x| x.bool()),
        explanation: j.get("explanation").and_then(|x| x.str()).map(|s| s.to_string()),
    })
}

fn jobj(pairs: Vec<(&str, J)>) -> J { J::Obj(pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect()) }
fn jset(name: &str, prop: &str, v: f64) -> J {
    jobj(vec![("rel", J::Str("set".into())), ("a", J::Str(name.into())), ("prop", J::Str(prop.into())), ("value", J::Num(v))])
}

/// 解析关系数组：返回求解用关系与可持久化记录（front 只影响遮挡顺序，不持久化）。
fn parse_relations(j: &J) -> Result<(Vec<NamedRel>, Vec<(String, String)>), ContractError> {
    let (mut relations, mut records) = (Vec::new(), Vec::new());
    if let Some(rs) = j.get("relations").and_then(|x| x.arr()) {
        for (i, r) in rs.iter().enumerate() {
            let tag = rel_tag(r, i);
            parse_relation(r, &tag, &mut relations)?;
            if r.get("rel").and_then(|x| x.str()) != Some("front") { records.push((tag, r.dump())); }
        }
    }
    Ok((relations, records))
}

pub fn parse(j: &J) -> Result<ComposeSpec, ContractError> {
    let parts: Vec<ComposePart> = j.get("parts").and_then(|x| x.arr()).ok_or_else(|| perr("compose 缺 parts"))?
        .iter().map(parse_part).collect::<Result<_, _>>()?;
    if parts.is_empty() { return Err(perr("compose parts 为空")); }
    let region = j.get("region").and_then(|x| x.str()).map(|s| s.to_string());
    let (relations, rel_records) = parse_relations(j)?;
    let mut records = Vec::new();
    for p in &parts {
        if let Some(w) = p.w { records.push((format!("{}.w", p.name), jset(&p.name, "w", w).dump())); }
        if let Some(h) = p.h { records.push((format!("{}.h", p.name), jset(&p.name, "h", h).dump())); }
        if let Some(r) = p.aspect {
            records.push((format!("{}.aspect", p.name), jobj(vec![("rel", J::Str("aspect".into())),
                ("a", J::Str(p.name.clone())), ("ratio", J::Num(r))]).dump()));
        }
        if let Some(rn) = &region {
            records.push((format!("{} inside {}", p.name, rn), jobj(vec![("rel", J::Str("inside".into())),
                ("a", J::Str(p.name.clone())), ("b", J::Str(rn.clone()))]).dump()));
        }
    }
    records.extend(rel_records);
    Ok(ComposeSpec {
        layer: j.get("layer").and_then(|x| x.str()).unwrap_or("default").into(),
        region,
        origin: match j.get("origin").and_then(|x| x.str()).unwrap_or("geometric") {
            "model_guess" => Origin::ModelGuess, "user_specified" => Origin::UserSpecified,
            _ => Origin::Geometric,
        },
        confidence: j.get("confidence").and_then(|x| x.num()).unwrap_or(1.0) as f32,
        locked: j.get("locked").and_then(|x| x.bool()).unwrap_or(false),
        explanation: j.get("explanation").and_then(|x| x.str()).unwrap_or("").into(),
        parts,
        relations,
        records,
    })
}

// ---------- 求解与落地 ----------

fn bbox_arr(b: &BBox) -> [f64; 4] { [b.min_x, b.min_y, b.max_x, b.max_y] }
fn arr_bbox(b: [f64; 4]) -> BBox { BBox { min_x: b[0], min_y: b[1], max_x: b[2], max_y: b[3] } }

fn unit_content(label: &str) -> [f64; 4] {
    let c = motifs::content_bbox(label, &motifs::Frame { x0: 0.0, y0: 0.0, x1: 1.0, y1: 1.0 })
        .unwrap_or([0.0, 0.0, 1.0, 1.0]);
    if c[2] - c[0] < 1e-9 || c[3] - c[1] < 1e-9 { [0.0, 0.0, 1.0, 1.0] } else { c }
}

/// 关系作用的是「画出来的样子」：语义模板取实际内容范围，其余图元取几何包围盒。
pub fn visual_bbox(e: &Element) -> BBox {
    if let Element::SemanticInstance { label, bbox, .. } = e {
        let f = motifs::Frame { x0: bbox.min_x, y0: bbox.min_y, x1: bbox.max_x, y1: bbox.max_y };
        if let Some(c) = motifs::content_bbox(label, &f) { return arr_bbox(c); }
    }
    crate::element_bbox(e)
}

/// 由求解出的内容范围反推模板锚框：等比模板取正方形锚框（与 motifs 的 contain 绘制一致），拉伸模板按内容占比放大。
fn motif_frame(label: &str, b: [f64; 4]) -> BBox {
    let [u0, v0, u1, v1] = unit_content(label);
    let (fw, fh) = if motifs::is_contain_label(label) {
        let s = (b[3] - b[1]) / (v1 - v0);
        (s, s)
    } else {
        ((b[2] - b[0]) / (u1 - u0), (b[3] - b[1]) / (v1 - v0))
    };
    let (x0, y0) = (b[0] - u0 * fw, b[1] - v0 * fh);
    BBox { min_x: x0, min_y: y0, max_x: x0 + fw, max_y: y0 + fh }
}

/// 部件名或 `label#id`（状态摘要 objects=[id:label] 里的无名对象，如 `兔子#5`）→ 对象 id。
pub fn object_ref(doc: &Document, name: &str) -> Option<ink_core::Id> {
    doc.object_by_name(name).or_else(|| {
        let (_, id) = name.rsplit_once('#')?;
        let id: ink_core::Id = id.trim().parse().ok()?;
        doc.objects.contains_key(&id).then_some(id)
    })
}

fn object_label(e: &Element) -> String {
    match e { Element::SemanticInstance { label, .. } => motifs::split_label(label).0.to_string(), e => e.kind().to_string() }
}

/// 部件表：本批新部件在前，被引用的已有对象 / 区域 / canvas 作为只读参照追加在后。
struct Table { names: Vec<String>, parts: Vec<layout::Part>, labels: Vec<Option<String>> }

fn motif_label(e: &Element) -> Option<String> {
    match e { Element::SemanticInstance { label, .. } => Some(label.clone()), _ => None }
}

impl Table {
    fn index(&mut self, doc: &Document, name: &str) -> Result<usize, ContractError> {
        if let Some(i) = self.names.iter().position(|n| n == name) { return Ok(i); }
        let mut label = None;
        let fixed = if let Some(id) = object_ref(doc, name) {
            label = motif_label(&doc.objects[&id].element);
            bbox_arr(&visual_bbox(&doc.objects[&id].element))
        } else if let Some(r) = doc.regions.get(name) {
            bbox_arr(r)
        } else if name == "canvas" {
            bbox_arr(doc.viewport.as_ref().ok_or_else(|| perr("引用 canvas 前须先设置 viewport：在同一批次最前面加 {\"op\":\"viewport\",\"bbox\":[0,0,960,640]}，或改为引用区域名"))?)
        } else {
            let mut known: Vec<&str> = self.names.iter().map(|s| s.as_str()).collect();
            known.extend(doc.names.keys().map(|s| s.as_str()).filter(|n| !self.names.iter().any(|x| x == n)));
            known.extend(doc.regions.keys().map(|s| s.as_str()));
            if doc.viewport.is_some() { known.push("canvas"); }
            let named: std::collections::HashSet<ink_core::Id> = doc.names.values().copied().collect();
            let unnamed: Vec<String> = doc.objects.values().filter(|o| !named.contains(&o.id))
                .map(|o| format!("{}#{}", object_label(&o.element), o.id)).collect();
            known.extend(unnamed.iter().map(|s| s.as_str()));
            let mut seen = std::collections::HashSet::new();
            known.retain(|n| seen.insert(*n));
            known.truncate(20);
            return Err(perr(format!("compose 引用了未知部件 {}（可引用部件名、区域名、canvas，或无名对象 label#id；可引用：{}）",
                name, if known.is_empty() { "无".to_string() } else { known.join("、") })));
        };
        self.names.push(name.to_string());
        self.parts.push(layout::Part { name: name.to_string(), hint: fixed, fixed: true });
        self.labels.push(label);
        Ok(self.names.len() - 1)
    }
}

/// 名字 → 求解器关系；front 不属于几何关系，返回空。
fn resolve(t: &mut Table, doc: &Document, rel: &RelSpec) -> Result<Vec<Relation>, ContractError> {
    if let RelSpec::On { a, b } = rel {
        let container = (b == "canvas" || doc.regions.contains_key(b)) && object_ref(doc, b).is_none();
        let (ai, bi) = (t.index(doc, a)?, t.index(doc, b)?);
        let l = |pa: Prop, cmp: Cmp, pb: Prop| Relation::Linear { a: ai, pa, cmp, k: 1.0, b: Some((bi, pb)), c: 0.0 };
        return Ok(if container {
            vec![l(Prop::Y1, Cmp::Eq, Prop::Y1), l(Prop::X0, Cmp::Ge, Prop::X0), l(Prop::X1, Cmp::Le, Prop::X1)]
        } else {
            vec![l(Prop::Y1, Cmp::Eq, Prop::Y0), l(Prop::Cx, Cmp::Ge, Prop::X0), l(Prop::Cx, Cmp::Le, Prop::X1)]
        });
    }
    if let RelSpec::TrueScale { items } = rel {
        let mut idx = Vec::new();
        for n in items {
            let i = t.index(doc, n)?;
            let h = t.labels[i].as_deref().and_then(motifs::height_of).ok_or_else(|| perr(format!(
                "true_scale：{} 没有标称身高（只支持语义模板；模板加 \"height\":米，或 label 写成 {}(身高=1.7)）", n,
                t.labels[i].as_deref().map(|l| motifs::split_label(l).0).unwrap_or(n))))?;
            idx.push((i, h));
        }
        let (b, hb) = idx[0];
        return Ok(idx[1..].iter().map(|&(a, ha)| Relation::Linear { a, pa: Prop::H, cmp: Cmp::Eq, k: ha / hb, b: Some((b, Prop::H)), c: 0.0 }).collect());
    }
    Ok(vec![match rel {
        RelSpec::Linear { a, pa, cmp, k, b, c } => {
            let bi = match b { Some((n, p)) => Some((t.index(doc, n)?, *p)), None => None };
            Relation::Linear { a: t.index(doc, a)?, pa: *pa, cmp: *cmp, k: *k, b: bi, c: *c }
        }
        RelSpec::Attach { a, a_at, b, b_at, offset } => Relation::Attach {
            a: t.index(doc, a)?, a_at: *a_at, b: t.index(doc, b)?, b_at: *b_at, offset: *offset,
        },
        RelSpec::Inside { a, b, margin } => Relation::Inside { a: t.index(doc, a)?, b: t.index(doc, b)?, margin: *margin },
        RelSpec::Aspect { a, ratio } => Relation::Aspect { a: t.index(doc, a)?, ratio: *ratio },
        RelSpec::Distribute { items, axis, gap } => Relation::Distribute {
            items: items.iter().map(|n| t.index(doc, n)).collect::<Result<_, _>>()?, axis: *axis, gap: *gap,
        },
        RelSpec::Front { .. } => return Ok(Vec::new()),
        RelSpec::On { .. } | RelSpec::TrueScale { .. } => unreachable!(),
    }])
}

/// true_scale 只定相对比例；组里没有任何部件被 w/h 定住时，绝对大小只剩 hint，
/// 模型常写一个很小的 hint 且下一轮也不会补 h。此时给组里最高者一个高度：
/// 取它所在区域（`on` 区域 → compose region → 画布）高度的 75% 以内、仍能满足全部关系的最大值。
/// 返回 (部件下标, 高度, 框名)；组已定尺寸、含已有对象或无可行高度时返回 None。
fn true_scale_default(t: &Table, doc: &Document, spec: &ComposeSpec, rels: &[Tagged],
                      existing: &[Option<ink_core::Id>], frame: BBox) -> Option<(usize, f64, String)> {
    let n_new = spec.parts.len();
    let group: Vec<usize> = spec.relations.iter().find_map(|nr| match &nr.rel {
        RelSpec::TrueScale { items } => Some(items.iter().filter_map(|n| t.names.iter().position(|x| x == n)).collect()),
        _ => None,
    })?;
    if group.len() < 2 || group.iter().any(|&i| i >= n_new || existing[i].is_some()) { return None; }
    let sized = |i: usize, p: Prop| group.contains(&i) && matches!(p, Prop::H | Prop::W);
    let anchored = rels.iter().any(|r| match &r.rel {
        Relation::Linear { a, pa, b, .. } => match b {
            None => sized(*a, *pa),
            Some((bi, pb)) => (sized(*a, *pa) && !group.contains(bi)) || (sized(*bi, *pb) && !group.contains(a)),
        },
        _ => false,
    });
    if anchored { return None; }
    let tallest = *group.iter().max_by(|&&a, &&b| {
        let h = |i: usize| t.labels[i].as_deref().and_then(motifs::height_of).unwrap_or(0.0);
        h(a).total_cmp(&h(b))
    })?;
    let region = spec.relations.iter().find_map(|nr| match &nr.rel {
        RelSpec::On { a, b } if a == &t.names[tallest] && doc.regions.contains_key(b) => Some(b.clone()),
        _ => None,
    }).or_else(|| spec.region.clone());
    let (box_, name) = match &region {
        Some(r) => (doc.regions[r], format!("区域 {}", r)),
        None => (frame, "画布".to_string()),
    };
    let fh = box_.max_y - box_.min_y;
    let set = |h: f64| Tagged { rel: Relation::Linear { a: tallest, pa: Prop::H, cmp: Cmp::Eq, k: 0.0, b: None, c: h }, tag: String::new() };
    let fits = |h: f64| {
        let mut all = rels.to_vec();
        all.push(set(h));
        layout::solve(&t.parts, &all).ok()
    };
    let (mut lo, mut hi) = (0.15 * fh, 0.75 * fh);
    if fits(hi) { return Some((tallest, hi, name)); }
    if !fits(lo) { return None; }
    for _ in 0..12 {
        let mid = (lo + hi) / 2.0;
        if fits(mid) { lo = mid } else { hi = mid }
    }
    Some((tallest, lo.floor(), name))
}

/// 文字与等比模板的宽高比由内容决定，求解时必须随部件一起约束。
fn intrinsic_aspect(e: &Element, i: usize, name: &str) -> Option<Tagged> {
    match e {
        Element::Text { content, .. } => Some(Tagged {
            rel: Relation::Aspect { a: i, ratio: ink_core::text_width(content, 1.0) }, tag: format!("{}.字宽", name) }),
        Element::SemanticInstance { label, .. } if motifs::is_contain_label(label) => {
            let [u0, v0, u1, v1] = unit_content(label);
            Some(Tagged { rel: Relation::Aspect { a: i, ratio: (u1 - u0) / (v1 - v0) },
                          tag: format!("{}.模板固有比例(等比模板勿指定 aspect)", name) })
        }
        _ => None,
    }
}

const CHECK_TOL: f64 = 0.05;

fn record_specs(rec: &RelationRecord) -> Result<Vec<NamedRel>, ContractError> {
    let j = json::parse(&rec.json).map_err(perr)?;
    let mut out = Vec::new();
    parse_relation(&j, &rec.tag, &mut out)?;
    Ok(out)
}

/// 批次结束时复核全部持久关系：引用对象已删除的关系自动失效（dropped），其余不成立的即 broken。
pub fn check_relations(doc: &mut Document) -> Result<(Vec<String>, Vec<String>), ContractError> {
    let mut t = Table { names: Vec::new(), parts: Vec::new(), labels: Vec::new() };
    let (mut rels, mut keep, mut dropped) = (Vec::new(), Vec::new(), Vec::new());
    for rec in doc.relations.clone() {
        let resolved: Result<Vec<Vec<Relation>>, ContractError> = record_specs(&rec)?.iter()
            .map(|nr| resolve(&mut t, doc, &nr.rel)).collect();
        match resolved.map(|v| v.concat()) {
            Ok(rs) => {
                rels.extend(rs.into_iter().map(|rel| Tagged { rel, tag: rec.tag.clone() }));
                keep.push(rec);
            }
            Err(_) => dropped.push(rec.tag),
        }
    }
    doc.relations = keep;
    Ok((layout::check(&t.parts, &rels, CHECK_TOL), dropped))
}

/// 关系原文是否引用了某部件（a / b / items）
pub fn mentions(rec: &RelationRecord, name: &str) -> bool {
    let Ok(j) = json::parse(&rec.json) else { return false };
    let hit = |k: &str| j.get(k).and_then(|x| x.str()) == Some(name);
    hit("a") || hit("b") || j.get("items").and_then(|x| x.arr())
        .map(|a| a.iter().any(|x| x.str() == Some(name))).unwrap_or(false)
}

/// 关系的“同一件事”键：关系族（left_of/right_of 同为横向次序、above/below 同为纵向次序）
/// + 属性/边/轴 + 涉及对象的无序集合。新写的关系与旧关系同键时，新的取代旧的。
fn rel_key(json_text: &str) -> Option<String> {
    let j = json::parse(json_text).ok()?;
    let rel = j.get("rel")?.str()?;
    let family = match rel { "left_of" | "right_of" => "x序", "above" | "below" => "y序", r => r };
    let field = |k: &str| j.get(k).and_then(|x| x.str()).unwrap_or("").to_string();
    let mut names: Vec<String> = ["a", "b"].iter().filter_map(|k| j.get(k).and_then(|x| x.str()).map(String::from)).collect();
    if let Some(a) = j.get("items").and_then(|x| x.arr()) { names.extend(a.iter().filter_map(|x| x.str().map(String::from))); }
    names.sort();
    names.dedup();
    Some(format!("{}|{}|{}|{}|{}", family, field("prop"), field("edge"), field("axis"), names.join(",")))
}

fn same_thing(rec: &RelationRecord, new_records: &[(String, String)]) -> bool {
    rel_key(&rec.json).is_some_and(|k| new_records.iter().any(|(_, j)| rel_key(j).as_deref() == Some(k.as_str())))
}

pub fn parse_relayout(j: &J) -> Result<RelayoutSpec, ContractError> {
    let parts: Vec<String> = j.get("parts").and_then(|x| x.arr()).ok_or_else(|| perr("relayout 缺 parts"))?
        .iter().filter_map(|x| x.str().map(|s| s.to_string())).collect();
    if parts.is_empty() { return Err(perr("relayout parts 为空")); }
    let (relations, records) = parse_relations(j)?;
    if relations.iter().any(|r| matches!(r.rel, RelSpec::Front { .. })) {
        return Err(perr("relayout 不支持 front（遮挡顺序在 compose 时确定）"));
    }
    Ok(RelayoutSpec { parts, relations, records })
}

/// 已有部件按「全部持久关系 + 新关系」重新求解：列出的部件可动，其余只读；求解后按新盒重画。
pub fn relayout(doc: &mut Document, spec: &RelayoutSpec) -> Result<String, ContractError> {
    let mut t = Table { names: Vec::new(), parts: Vec::new(), labels: Vec::new() };
    let mut rels: Vec<Tagged> = Vec::new();
    let mut ids = Vec::new();
    for (i, name) in spec.parts.iter().enumerate() {
        if t.names.contains(name) { return Err(perr(format!("relayout 部件重复：{}", name))); }
        let id = object_ref(doc, name).ok_or_else(|| perr(format!("relayout 未知部件 {}（部件名或无名对象 label#id）", name)))?;
        let o = &doc.objects[&id];
        if o.locked { return Err(ContractError::ObjectLocked(id)); }
        let hint = bbox_arr(&visual_bbox(&o.element));
        if let Some(r) = intrinsic_aspect(&o.element, i, name) { rels.push(r); }
        let set = |pa: Prop| Relation::Linear { a: i, pa, cmp: Cmp::Eq, k: 0.0, b: None, c: 0.0 };
        if hint[2] - hint[0] < 1e-9 { rels.push(Tagged { rel: set(Prop::W), tag: format!("{}.无宽度", name) }); }
        if hint[3] - hint[1] < 1e-9 { rels.push(Tagged { rel: set(Prop::H), tag: format!("{}.无高度", name) }); }
        t.names.push(name.clone());
        t.parts.push(layout::Part { name: name.clone(), hint, fixed: false });
        t.labels.push(motif_label(&o.element));
        ids.push(id);
    }
    let mut superseded = Vec::new();
    for rec in doc.relations.clone() {
        if same_thing(&rec, &spec.records) { superseded.push(rec.tag.clone()); continue; }
        for nr in record_specs(&rec)? {
            if let Ok(rs) = resolve(&mut t, doc, &nr.rel) { rels.extend(rs.into_iter().map(|rel| Tagged { rel, tag: rec.tag.clone() })); }
        }
    }
    for nr in &spec.relations {
        rels.extend(resolve(&mut t, doc, &nr.rel)?.into_iter().map(|rel| Tagged { rel, tag: nr.tag.clone() }));
    }
    let rep = layout::solve(&t.parts, &rels);
    if !rep.ok() { return Err(ContractError::Unsatisfiable(rep.conflicts.join("; "))); }
    doc.relations.retain(|r| !superseded.contains(&r.tag));
    for (i, id) in ids.iter().enumerate() {
        let old = bbox_arr(&visual_bbox(&doc.objects[id].element));
        let o = doc.objects.get_mut(id).unwrap();
        o.element = refit(&o.element, old, rep.boxes[i]);
    }
    let rev = doc.revision;
    for (tag, json) in &spec.records {
        doc.relations.push(RelationRecord { tag: format!("{}@{}", tag, rev), json: json.clone() });
    }
    let mut note = if rep.free.is_empty() {
        format!("relayout: {} 部件全约束", ids.len())
    } else {
        format!("relayout: {} 部件，未完全约束（保持原位）：{}", ids.len(), rep.free.join(","))
    };
    if !superseded.is_empty() { note.push_str(&format!("；新关系取代同类旧关系 {}", superseded.join("、"))); }
    Ok(note)
}

/// 把图元从旧可视盒映射到新可视盒（语义模板重算锚框，其余逐轴仿射）。
fn refit(e: &Element, old: [f64; 4], new: [f64; 4]) -> Element {
    let ax = |o0: f64, o1: f64, n0: f64, n1: f64| {
        let s = if (o1 - o0).abs() < 1e-12 { 1.0 } else { (n1 - n0) / (o1 - o0) };
        move |v: f64| n0 + (v - o0) * s
    };
    let (fx, fy) = (ax(old[0], old[2], new[0], new[2]), ax(old[1], old[3], new[1], new[3]));
    let (sx, sy) = (fx(1.0) - fx(0.0), fy(1.0) - fy(0.0));
    let m = |p: (f64, f64)| (fx(p.0), fy(p.1));
    match e {
        Element::SemanticInstance { label, locked, .. } =>
            Element::SemanticInstance { label: label.clone(), bbox: motif_frame(label, new), locked: *locked },
        Element::Line { from, to } => Element::Line { from: m(*from), to: m(*to) },
        Element::Rect { corners } => Element::Rect { corners: corners.map(m) },
        Element::Triangle { vertices } => Element::Triangle { vertices: vertices.map(m) },
        Element::Polyline { points } => Element::Polyline { points: points.iter().map(|&p| m(p)).collect() },
        Element::CubicPath { d, closed } => Element::CubicPath { d: ink_core::map_path_d(d, |x, y| m((x, y))), closed: *closed },
        Element::Ellipse { center, semi_major, semi_minor, rotation } => Element::Ellipse {
            center: m(*center), semi_major: semi_major * sx.abs(), semi_minor: semi_minor * sy.abs(), rotation: *rotation },
        Element::Text { content, x, y, size } => Element::Text { content: content.clone(), x: fx(*x), y: fy(*y), size: size * sy.abs() },
    }
}

fn shape_element(shape: &PartShape, b: [f64; 4], locked: bool) -> Element {
    let [x0, y0, x1, y1] = b;
    let (w, h) = (x1 - x0, y1 - y0);
    let map = |(u, v): (f64, f64)| (x0 + u * w, y0 + v * h);
    match shape {
        PartShape::Rect => Element::Rect { corners: [(x0, y0), (x1, y0), (x1, y1), (x0, y1)] },
        PartShape::Ellipse => Element::Ellipse {
            center: ((x0 + x1) / 2.0, (y0 + y1) / 2.0), semi_major: w / 2.0, semi_minor: h / 2.0, rotation: 0.0,
        },
        PartShape::Motif(label) => Element::SemanticInstance {
            label: label.clone(), bbox: motif_frame(label, b), locked,
        },
        PartShape::Text(content) => Element::Text { content: content.clone(), x: x0, y: y1, size: h },
        PartShape::Path { d, closed } => Element::CubicPath {
            d: ink_core::map_path_d(d, |u, v| map((u, v))), closed: *closed,
        },
        PartShape::Poly { points, closed } => {
            if *closed {
                let mut d = String::new();
                for (i, &p) in points.iter().enumerate() {
                    let (x, y) = map(p);
                    d.push_str(&format!("{}{:.4} {:.4} ", if i == 0 { "M " } else { "L " }, x, y));
                }
                d.push('Z');
                Element::CubicPath { d, closed: true }
            } else {
                Element::Polyline { points: points.iter().map(|&p| map(p)).collect() }
            }
        }
        PartShape::Line { from, to } => Element::Line { from: map(*from), to: map(*to) },
    }
}

pub fn lower(doc: &Document, spec: &ComposeSpec) -> Result<Lowered, ContractError> {
    let frame = spec.region.as_ref().and_then(|r| doc.regions.get(r)).copied()
        .or(doc.viewport)
        .unwrap_or(BBox { min_x: 0.0, min_y: 0.0, max_x: 960.0, max_y: 640.0 });
    let (fcx, fcy) = ((frame.min_x + frame.max_x) / 2.0, (frame.min_y + frame.max_y) / 2.0);

    let mut t = Table { names: Vec::new(), parts: Vec::new(), labels: Vec::new() };
    let mut rels: Vec<Tagged> = Vec::new();
    let mut existing: Vec<Option<ink_core::Id>> = Vec::new();
    for p in &spec.parts {
        if p.name == "canvas" || doc.regions.contains_key(&p.name) {
            return Err(perr(format!("部件名 {} 与 canvas/区域名冲突", p.name)));
        }
        if t.names.contains(&p.name) { return Err(perr(format!("compose 部件名重复：{}", p.name))); }
        let mut prev_box = None;
        if let Some(id) = doc.object_by_name(&p.name) {
            // 同名且同一模板 = 重新摆放这个部件（模型常在下一轮重新声明它），换了模板才算冲突
            let o = &doc.objects[&id];
            let same = match (&o.element, &p.shape) {
                (Element::SemanticInstance { label, .. }, PartShape::Motif(l)) => motifs::split_label(label).0 == motifs::split_label(l).0,
                (e, s) => e.kind() == shape_element(s, [0.0, 0.0, 1.0, 1.0], false).kind() && !matches!(s, PartShape::Motif(_)),
            };
            if !same { return Err(ContractError::AlreadyExists(p.name.clone())); }
            if o.locked { return Err(ContractError::ObjectLocked(id)); }
            prev_box = Some(bbox_arr(&visual_bbox(&o.element)));
            existing.push(Some(id));
        } else {
            existing.push(None);
        }
        let hint = p.hint.or(prev_box).unwrap_or_else(|| {
            let (w, h) = (p.w.unwrap_or(100.0), p.h.unwrap_or(100.0));
            [fcx - w / 2.0, fcy - h / 2.0, fcx + w / 2.0, fcy + h / 2.0]
        });
        t.names.push(p.name.clone());
        t.parts.push(layout::Part { name: p.name.clone(), hint, fixed: false });
        t.labels.push(match &p.shape { PartShape::Motif(l) => Some(l.clone()), _ => None });
    }
    let set = |a: usize, pa: Prop, c: f64| Relation::Linear { a, pa, cmp: Cmp::Eq, k: 0.0, b: None, c };
    for (i, p) in spec.parts.iter().enumerate() {
        if let Some(w) = p.w { rels.push(Tagged { rel: set(i, Prop::W, w), tag: format!("{}.w", p.name) }); }
        if let Some(h) = p.h { rels.push(Tagged { rel: set(i, Prop::H, h), tag: format!("{}.h", p.name) }); }
        if let Some(r) = p.aspect { rels.push(Tagged { rel: Relation::Aspect { a: i, ratio: r }, tag: format!("{}.aspect", p.name) }); }
        if p.flat.0 { rels.push(Tagged { rel: set(i, Prop::W, 0.0), tag: format!("{}.模板无宽度", p.name) }); }
        if p.flat.1 { rels.push(Tagged { rel: set(i, Prop::H, 0.0), tag: format!("{}.模板无高度", p.name) }); }
        let intrinsic = match &p.shape {
            PartShape::Text(content) => Some(Element::Text { content: content.clone(), x: 0.0, y: 0.0, size: 1.0 }),
            PartShape::Motif(label) => Some(Element::SemanticInstance {
                label: label.clone(), bbox: BBox::default(), locked: false }),
            _ => None,
        };
        if let Some(r) = intrinsic.as_ref().and_then(|e| intrinsic_aspect(e, i, &p.name)) { rels.push(r); }
    }
    if let Some(rn) = &spec.region {
        if !doc.regions.contains_key(rn) { return Err(ContractError::UnknownRegion(rn.clone())); }
        let r = t.index(doc, rn)?;
        for i in 0..spec.parts.len() {
            rels.push(Tagged { rel: Relation::Inside { a: i, b: r, margin: 0.0 }, tag: format!("{} inside {}", spec.parts[i].name, rn) });
        }
    }
    let mut fronts: Vec<(usize, usize, String)> = Vec::new();
    for nr in &spec.relations {
        if let RelSpec::Front { a, b } = &nr.rel {
            fronts.push((t.index(doc, a)?, t.index(doc, b)?, nr.tag.clone()));
            continue;
        }
        rels.extend(resolve(&mut t, doc, &nr.rel)?.into_iter().map(|rel| Tagged { rel, tag: nr.tag.clone() }));
    }
    // 重新声明的已有部件：以它为主语（a）的旧关系被本次声明取代；别的部件依赖它的关系照常守住
    let mut superseded: Vec<String> = doc.relations.iter().filter(|r| same_thing(r, &spec.records)).map(|r| r.tag.clone()).collect();
    if !existing.iter().all(|e| e.is_none()) {
        for rec in doc.relations.clone() {
            if superseded.contains(&rec.tag) { continue; }
            let redeclared: Vec<&str> = existing.iter().zip(&spec.parts).filter(|(e, _)| e.is_some()).map(|(_, p)| p.name.as_str()).collect();
            if !redeclared.iter().any(|n| mentions(&rec, n)) { continue; }
            let subject = json::parse(&rec.json).ok().and_then(|j| j.get("a").and_then(|x| x.str()).map(|s| s.to_string()));
            if subject.as_deref().is_some_and(|a| redeclared.contains(&a)) { superseded.push(rec.tag.clone()); continue; }
            for nr in record_specs(&rec)? {
                if let Ok(rs) = resolve(&mut t, doc, &nr.rel) { rels.extend(rs.into_iter().map(|rel| Tagged { rel, tag: rec.tag.clone() })); }
            }
        }
    }

    let default_h = true_scale_default(&t, doc, spec, &rels, &existing, frame);
    if let Some((i, h, _)) = &default_h {
        rels.push(Tagged { rel: set(*i, Prop::H, *h), tag: format!("{}.h(true_scale 默认)", t.names[*i]) });
    }
    let rep = layout::solve(&t.parts, &rels);
    if !rep.ok() {
        return Err(ContractError::Unsatisfiable(rep.conflicts.join("; ")));
    }

    let n_new = spec.parts.len();
    let mut z: Vec<i32> = spec.parts.iter().map(|p| p.z_order).collect();
    let z_of = |i: usize, z: &Vec<i32>| -> i32 {
        if i < n_new { z[i] } else { doc.object_by_name(&t.names[i]).map(|id| doc.objects[&id].z_order).unwrap_or(0) }
    };
    for _ in 0..=fronts.len() + 1 {
        let mut changed = false;
        for (a, b, _) in &fronts {
            let (za, zb) = (z_of(*a, &z), z_of(*b, &z));
            if za > zb { continue; }
            if *a < n_new { z[*a] = zb + 1; changed = true; }
            else if *b < n_new { z[*b] = za - 1; changed = true; }
        }
        if !changed { break; }
    }
    if let Some((_, _, tag)) = fronts.iter().find(|(a, b, _)| z_of(*a, &z) <= z_of(*b, &z)) {
        return Err(ContractError::Unsatisfiable(format!("前后遮挡关系成环或作用于两个已有对象：{}", tag)));
    }

    let placed = spec.parts.iter().enumerate().map(|(i, p)| {
        let locked = p.locked.unwrap_or(spec.locked);
        let base = if spec.explanation.is_empty() { "关系构图".to_string() } else { spec.explanation.clone() };
        Placed {
            name: p.name.clone(),
            existing: existing[i],
            element: shape_element(&p.shape, rep.boxes[i], locked),
            visual: arr_bbox(rep.boxes[i]),
            layer: p.layer.clone().unwrap_or_else(|| spec.layer.clone()),
            paint: p.paint.clone(),
            z_order: z[i],
            locked,
            explanation: match &p.explanation {
                Some(e) => format!("{}：{}", base, e),
                None => format!("{}：{}", base, p.name),
            },
        }
    }).collect();
    let mut note = if rep.free.is_empty() {
        format!("compose: {} 部件全约束（迭代 {}）", n_new, rep.iterations)
    } else {
        format!("compose: {} 部件，未完全约束（按 hint 落点）：{}", n_new, rep.free.join(","))
    };
    if let Some((i, h, frame_name)) = &default_h {
        note.push_str(&format!("；true_scale 组没给 h：{} 取 {} 内可容纳的最大高度 h={:.0}（要别的大小就给组里任一部件写 h）",
            t.names[*i], frame_name, h));
    }
    Ok(Lowered { placed, note, superseded })
}
