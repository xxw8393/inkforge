//! compose：关系构图命令。模型声明部件与关系（接地、贴合、同尺度、对齐、包含、前后），
//! 由 `kernels::layout` 解出坐标，再落成普通图元；冲突整批拒绝，欠约束分量回报给模型。

use crate::json::{self, J};
use crate::{parse_paint, pt, ContractError};
use ink_core::{BBox, Document, Element, Origin, Paint, RelationRecord};
use kernels::layout::{self, Axis, Cmp, Prop, Relation, Tagged};
use motifs::tether::Occlusion;

#[path = "act.rs"]
mod act;
pub use act::ActSpec;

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
    /// 原样几何（草图规整结果）：按部件盒重新映射，易变形的锁住固有比例
    Geometry(Element),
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
    pub source_strokes: Vec<ink_core::Id>,
    pub supersedes: Vec<ink_core::Id>,
    pub origin: Option<Origin>,
    pub confidence: Option<f32>,
    /// 钉在 hint 上不动，只给别的部件当参照
    pub fixed: bool,
}

fn ids(j: &J, k: &str) -> Vec<ink_core::Id> {
    j.get(k).and_then(|x| x.arr()).unwrap_or(&[]).iter().filter_map(|v| v.num().map(|n| n as ink_core::Id)).collect()
}

/// 非等比缩放会破坏形状的几何
fn rigid_aspect(e: &Element) -> Option<f64> {
    let b = bbox_arr(&visual_bbox(e));
    let (w, h) = (b[2] - b[0], b[3] - b[1]);
    if w < 1e-6 || h < 1e-6 { return None; }
    let rigid = match e {
        Element::Rect { corners } => (0..4).any(|i| { let (p, q) = (corners[i], corners[(i + 1) % 4]); (p.0 - q.0).abs() > 1e-6 && (p.1 - q.1).abs() > 1e-6 }),
        Element::Ellipse { rotation, semi_major, semi_minor, .. } => rotation.abs() > 1e-9 || (semi_major - semi_minor).abs() < 1e-6,
        Element::CubicPath { d, .. } => d.contains('C'),
        Element::Triangle { .. } => true,
        _ => false,
    };
    rigid.then_some(w / h)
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
    /// 几何求解器关系：圆心 / 半径，在盒布局之后再投影
    Concentric { a: String, b: String },
    CenterDistance { a: String, b: String, dist: f64 },
    EqualRadius { a: String, b: String },
    Tangent { a: String, b: String },
    CenterH { a: String, b: String },
    CenterV { a: String, b: String },
    Symmetric { a: String, b: String, axis: f64 },
    /// 把 b 的端口吸附到 a 的端口
    Snap { a: String, a_port: String, b: String, b_port: String },
    /// a 牵着（lead）或拿着（hold）b
    Grip(Grip),
    /// 人物互动：骑、坐、拥抱、递物…
    Act(ActSpec),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Grip {
    pub lead: bool,
    pub a: String,
    pub b: String,
    pub hand: Option<String>,
    /// b 上的附着点（可视盒归一化坐标）
    pub at: Option<(f64, f64)>,
    /// b 在 a 的哪一侧：1 右，-1 左
    pub dir: Option<f64>,
    pub gap: Option<f64>,
    pub occlusion: Option<Occlusion>,
    pub ground: bool,
    /// 人牵人时 b 伸出的手
    pub b_hand: Option<String>,
    /// 哪一方按真实比例跟随另一方（"a" / "b"）
    pub scale: Option<String>,
    /// 由 give 关系展开的握持：姿态已由 give 定好
    pub given: bool,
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
    /// 已有对象也要更新 z_order（握持关系）
    pub restack: bool,
    pub locked: bool,
    pub explanation: String,
}

pub struct Lowered {
    pub placed: Vec<Placed>,
    pub note: String,
    /// 被重新声明取代的旧持久关系 tag（落地时移除）
    pub superseded: Vec<String>,
    /// 实际持久化的关系：握持关系补全了手、左右与遮挡
    pub records: Vec<(String, String)>,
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
    let kind = motifs::tether::act_kind(kind).unwrap_or(kind);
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
        "concentric" => add(RelSpec::Concentric { a: s_of(j, "a")?, b: s_of(j, "b")? }),
        "center_distance" => add(RelSpec::CenterDistance {
            a: s_of(j, "a")?, b: s_of(j, "b")?,
            dist: num("dist").ok_or_else(|| perr("center_distance 缺 dist"))?,
        }),
        "equal_radius" => add(RelSpec::EqualRadius { a: s_of(j, "a")?, b: s_of(j, "b")? }),
        "tangent" => add(RelSpec::Tangent { a: s_of(j, "a")?, b: s_of(j, "b")? }),
        "center_h" => add(RelSpec::CenterH { a: s_of(j, "a")?, b: s_of(j, "b")? }),
        "center_v" => add(RelSpec::CenterV { a: s_of(j, "a")?, b: s_of(j, "b")? }),
        "symmetric" => add(RelSpec::Symmetric { a: s_of(j, "a")?, b: s_of(j, "b")?, axis: num("axis").unwrap_or(0.0) }),
        "snap" => add(RelSpec::Snap {
            a: s_of(j, "a")?, a_port: s_of(j, "a_port")?,
            b: s_of(j, "b")?, b_port: s_of(j, "b_port")?,
        }),
        "lead" | "hold" => {
            let txt = |k: &str| j.get(k).and_then(|x| x.str()).map(String::from);
            let occlusion = match txt("occlusion") {
                Some(o) => Some(Occlusion::parse(&o).ok_or_else(|| perr(format!("{} 未知 occlusion {}（可用 behind/grip/front）", kind, o)))?),
                None => None,
            };
            let hand = txt("hand").map(|h| match h.as_str() { "left" | "左" => "hand_l".into(), "right" | "右" => "hand_r".into(), _ => h });
            add(RelSpec::Grip(Grip {
                lead: kind == "lead", a: s_of(j, "a")?, b: s_of(j, "b")?, hand,
                at: if j.get("at").is_some() { Some(at_of(j, "at", (0.5, 0.5))?) } else { None },
                dir: match txt("side").as_deref() { Some("right") => Some(1.0), Some("left") => Some(-1.0), _ => None },
                gap: num("gap").filter(|g| g.is_finite()),
                occlusion,
                ground: j.get("ground").and_then(|x| x.bool()).unwrap_or(false),
                b_hand: txt("b_hand"),
                scale: txt("auto_scale"),
                given: false,
            }));
        }
        other => match act::parse(other, j)? {
            Some(a) => add(RelSpec::Act(a)),
            None => return Err(perr(format!(
                "未知关系 {}（可用 on/left_of/right_of/above/below/align/same/ratio/set/range/attach/inside/center_in/aspect/distribute/front/lead/hold/{}/true_scale/concentric/center_distance/equal_radius/tangent/center_h/center_v/symmetric/snap）", other, motifs::tether::ACT_KINDS))),
        },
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
        "geometry" => {
            let e = crate::element(j.get("geometry").ok_or_else(|| perr(format!("部件 {} 缺 geometry", name)))?).map_err(perr)?;
            if matches!(e, Element::SemanticInstance { .. } | Element::Text { .. }) { return Err(perr("geometry 只接受几何图元")); }
            crate::check_finite(&e)?;
            PartShape::Geometry(e)
        }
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
    let (shape, mut flat) = normalize_template(shape);
    let mut aspect = j.get("aspect").and_then(|x| x.num());
    let mut own_box = None;
    if let PartShape::Geometry(e) = &shape {
        let b = visual_bbox(e);
        flat = (b.width() < 1e-9, b.height() < 1e-9);
        if j.get("fixed").and_then(|x| x.bool()) != Some(true) { aspect = aspect.or_else(|| rigid_aspect(e)); }
        own_box = Some(bbox_arr(&b));
    }
    let hint = match j.get("hint").and_then(|x| x.arr()) {
        Some(a) if a.len() == 4 => {
            let v: Vec<f64> = a.iter().filter_map(|x| x.num()).collect();
            if v.len() != 4 { return Err(perr("hint 应为 [x0,y0,x1,y1]")); }
            Some([v[0], v[1], v[2], v[3]])
        }
        Some(_) => return Err(perr("hint 应为 [x0,y0,x1,y1]")),
        None => own_box,
    };
    let paint = match j.get("paint") {
        Some(p) if !matches!(p, J::Null) => Some(parse_paint(p).map_err(perr)?),
        _ => None,
    };
    Ok(ComposePart {
        name, shape, hint, flat,
        w: j.get("w").and_then(|x| x.num()),
        h: j.get("h").and_then(|x| x.num()),
        aspect,
        source_strokes: ids(j, "source_strokes"),
        supersedes: ids(j, "supersedes"),
        origin: j.get("origin").and_then(|x| x.str()).map(|o| match o {
            "model_guess" => Origin::ModelGuess, "user_specified" => Origin::UserSpecified, _ => Origin::Geometric }),
        confidence: j.get("confidence").and_then(|x| x.num()).map(|c| c as f32),
        fixed: j.get("fixed").and_then(|x| x.bool()).unwrap_or(false),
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
    if let Element::Ellipse { center: (x, y), semi_major: a, semi_minor: b, rotation } = e {
        if *rotation != 0.0 {
            let (s, c) = rotation.sin_cos();
            let (w, h) = ((a * c).hypot(b * s), (a * s).hypot(b * c));
            return BBox { min_x: x - w, min_y: y - h, max_x: x + w, max_y: y + h };
        }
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
// ---------- 握持：lead（牵）/ hold（拿） ----------

/// 缰绳水平跨度，以持有者身高为单位：求解时先取 PREF，冲突再放宽到区间；复核也按区间。
const REIN_MIN: f64 = 0.06;
const REIN_PREF: f64 = 0.24;
const REIN_MAX: f64 = 0.6;

fn anchor_frac(label: &str, p: [f64; 2]) -> (f64, f64) {
    let c = unit_content(label);
    ((p[0] - c[0]) / (c[2] - c[0]), (p[1] - c[1]) / (c[3] - c[1]))
}

fn kind_of(g: &Grip) -> &'static str { if g.lead { "lead" } else { "hold" } }

fn grip_rels(t: &mut Table, doc: &Document, g: &Grip) -> Result<Vec<Relation>, ContractError> {
    let kind = kind_of(g);
    let (ai, bi) = (t.index(doc, &g.a)?, t.index(doc, &g.b)?);
    if ai == bi { return Err(perr(format!("{}：a 和 b 不能是同一个部件", kind))); }
    if b_is_frame(t, doc, bi) { return Err(perr(format!("{}：b={} 须是对象，不是区域或画布", kind, g.b))); }
    let la = t.labels[ai].clone();
    let hand = la.as_deref().and_then(|l| motifs::grip_anchor(l, g.hand.as_deref()));
    let (Some(la), Some((_, hp))) = (la, hand) else {
        return Err(perr(format!("{}：{} 没有手{}（a 须是有 hand_l / hand_r 槽位的人物模板）", kind, g.a,
            g.hand.as_deref().map(|h| format!(" {}", h)).unwrap_or_default())));
    };
    let ha = anchor_frac(&la, hp);
    if let Some(bh) = &g.b_hand {
        let mut out = act::join_rels(t, ai, ha, bi, bh, g.ground)?;
        out.extend(act::scale_rel(t, ai, bi, g.scale.as_deref()));
        return Ok(out);
    }
    let ta = g.at.or_else(|| if g.lead { t.labels[bi].as_deref().and_then(|l| motifs::tether_anchor(l).map(|p| anchor_frac(l, p))) } else { None })
        .unwrap_or((0.5, 0.5));
    if !g.lead {
        let mut out = vec![Relation::Attach { a: bi, a_at: ta, b: ai, b_at: ha, offset: (0.0, 0.0) }];
        out.extend(act::scale_rel(t, ai, bi, g.scale.as_deref()));
        return Ok(out);
    }
    let dir = g.dir.unwrap_or(if box_center(t.parts[bi].hint).0 >= box_center(t.parts[ai].hint).0 { 1.0 } else { -1.0 });
    let (lo, hi, c) = match g.gap {
        Some(gap) => (-0.05, 0.05, gap.max(0.0)),
        None => (REIN_MIN, REIN_MAX, 0.0),
    };
    let mut out = vec![Relation::Reach { a: ai, ax: ha.0, b: bi, bx: ta.0, dir, lo, hi, c }];
    if g.ground { out.push(Relation::Linear { a: bi, pa: Prop::Y1, cmp: Cmp::Eq, k: 1.0, b: Some((ai, Prop::Y1)), c: 0.0 }); }
    Ok(out)
}

fn b_is_frame(t: &Table, doc: &Document, i: usize) -> bool {
    let n = &t.names[i];
    // 钉住的新部件仍是对象
    t.parts[i].fixed && object_ref(doc, n).is_none() && (n == "canvas" || doc.regions.contains_key(n))
}

/// 求解优先用定长缰绳，与别的关系冲突时才退回区间。
fn prefer_rein(t: &Table, rels: &[Tagged]) -> Vec<Tagged> {
    let mut strict = rels.to_vec();
    let mut any = false;
    for r in strict.iter_mut() {
        if let Relation::Reach { lo, hi, .. } = &mut r.rel {
            if let Some(k) = act::preferred(&r.tag, *lo, *hi) { *lo = k; *hi = k; any = true; continue; }
            let k = if *lo == REIN_MIN { REIN_PREF } else { 0.0 };
            *lo = k; *hi = k; any = true;
        }
    }
    if any && layout::solve(&t.parts, &strict).ok() { strict } else { rels.to_vec() }
}

fn needs_prep(rels: &[NamedRel]) -> bool { rels.iter().any(|r| matches!(r.rel, RelSpec::Grip(_) | RelSpec::Act(_))) }
fn any_act(rels: &[NamedRel]) -> bool { rels.iter().any(|r| matches!(r.rel, RelSpec::Act(_))) }

/// 持有者的姿态被微调后，手里的东西跟着手走。
pub fn follow_grips(doc: &mut Document, id: ink_core::Id) {
    let mut parts: Vec<String> = Vec::new();
    for th in motifs::tether::tethers(doc) {
        if th.holder == id && !th.lead && !doc.objects[&th.target].locked {
            if let Some((n, _)) = doc.names.iter().find(|(_, v)| **v == th.target) { parts.push(n.clone()); }
        }
    }
    for a in motifs::tether::acts(doc) {
        if (a.a == id || a.b == id) && (a.carries() || matches!(a.kind, "hug" | "give" | "lean_on")) && !doc.objects[&a.a].locked {
            if let Some((n, _)) = doc.names.iter().find(|(_, v)| **v == a.a) { if !parts.contains(n) { parts.insert(0, n.clone()); } }
        }
    }
    if parts.is_empty() { return; }
    parts.sort(); parts.dedup();
    let mut next = doc.clone();
    if relayout(&mut next, &RelayoutSpec { parts, relations: Vec::new(), records: Vec::new() }).is_ok() { *doc = next; }
}

fn grips<'a>(rels: &'a [NamedRel]) -> Vec<&'a Grip> {
    rels.iter().filter_map(|r| match &r.rel { RelSpec::Grip(g) => Some(g), _ => None }).collect()
}

/// 同一对人马之间的 left_of / right_of：只用来定左右，间距交给缰绳。
fn order_between(rel: &RelSpec, a: &str, b: &str) -> Option<f64> {
    let RelSpec::Linear { a: x, pa, b: Some((y, pb)), .. } = rel else { return None };
    let x_right = match (pa, pb) { (Prop::X0, Prop::X1) => 1.0, (Prop::X1, Prop::X0) => -1.0, _ => return None };
    if x == b && y == a { Some(x_right) } else if x == a && y == b { Some(-x_right) } else { None }
}

fn record_between(rec_json: &str, g: &Grip) -> bool {
    rel_key(rec_json).is_some_and(|k| k.starts_with("x序|")) && {
        let mut v: Vec<NamedRel> = Vec::new();
        json::parse(rec_json).ok().is_some_and(|j| parse_relation(&j, "", &mut v).is_ok())
            && v.iter().any(|r| order_between(&r.rel, &g.a, &g.b).is_some())
    }
}

fn poses_of(label: &str) -> Vec<String> {
    motifs::split_label(label).1.pose.map(|p| p.split('+').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()).unwrap_or_default()
}

fn face_toward(label: &str, dir: f64, anchor: &dyn Fn(&str) -> Option<[f64; 2]>) -> String {
    let side = |l: &str| anchor(l).map(|p| (anchor_frac(l, p).0 - 0.5) * dir).unwrap_or(0.0);
    if side(label) > -0.04 { return label.to_string(); }
    let first = if dir > 0.0 { "right" } else { "left" };
    for f in [first, if first == "right" { "left" } else { "right" }] {
        let l = motifs::with_params(label, &[("facing", f.to_string())]);
        if side(&l) > 0.04 { return l; }
    }
    label.to_string()
}

fn jset_field(j: &mut J, k: &str, v: J) {
    if let J::Obj(kv) = j {
        match kv.iter_mut().find(|(n, _)| n == k) { Some(e) => e.1 = v, None => kv.push((k.to_string(), v)) }
    }
}

/// 把握持关系落实到实例参数：持有者摆出姿态并朝向目标，目标戴上笼头并面向持有者。
/// `place` 是决定左右时参考的位置。返回整理过的关系与记录。
fn prepare_grips(t: &mut Table, doc: &Document, rels: &[NamedRel], records: &[(String, String)],
                 place: &[(String, f64)], notes: &mut Vec<String>, dropped: &mut Vec<String>)
                 -> Result<(Vec<NamedRel>, Vec<(String, String)>), ContractError> {
    let stored: Vec<NamedRel> = doc.relations.iter().filter_map(|r| record_specs(r).ok()).flatten().collect();
    let mut out_rels = rels.to_vec();
    let mut out_recs = records.to_vec();
    let mut used: Vec<(String, String)> = Vec::new();
    let mut sizing = act::Sizing::new(t, rels, records, &stored);
    act::prepare(t, doc, rels, &stored, &mut out_rels, &mut out_recs, place, &mut used, &mut sizing, notes, dropped)?;
    let ground_of = |n: &str| rels.iter().chain(stored.iter()).find_map(|r| match &r.rel {
        RelSpec::On { a, b } if a == n => Some(b.clone()),
        RelSpec::Linear { a, pa: Prop::Y0 | Prop::Y1 | Prop::Cy, b, .. } if a == n => Some(format!("{:?}", b)),
        _ => None,
    });
    for nr in out_rels.iter_mut() {
        let RelSpec::Grip(g) = &mut nr.rel else { continue };
        let kind = kind_of(g);
        let (ai, bi) = (t.index(doc, &g.a)?, t.index(doc, &g.b)?);
        if ai == bi { return Err(perr(format!("{}：a 和 b 不能是同一个部件", kind))); }
        if b_is_frame(t, doc, bi) { return Err(perr(format!("{}：b={} 须是对象，不是区域或画布", kind, g.b))); }
        if b_is_frame(t, doc, ai) { continue; }
        if g.given {
            sizing.remember(g.scale.as_deref(), t, ai, bi);
            continue;
        }
        let Some(la) = t.labels[ai].clone() else { continue };
        let Some((main_hand, _)) = motifs::grip_anchor(&la, None) else {
            continue;
        };
        let at_x = |t: &Table, i: usize| place.iter().find(|(n, _)| *n == t.names[i]).map(|p| p.1);
        let joins = g.lead && g.at.is_none() && motifs::is_riggable(&la)
            && t.labels[bi].as_deref().is_some_and(|l| motifs::is_riggable(l) && motifs::grip_anchor(l, None).is_some());
        let taken = used.iter().any(|(a, _)| *a == g.a);
        let wanted = if g.lead { "lead" } else { "hold" };
        let mut label = la.clone();
        let prior = used.clone();
        let busy = |n: &str, h: &str| prior.iter().any(|(a, u)| a == n && u == h);
        let free_a = !t.parts[ai].fixed;
        let keeps = poses_of(&la).iter().any(|p| matches!(p.as_str(), "look_back_lead" | "ride" | "carry" | "shoulder" | "hug"));
        let off = if taken {
            g.hand.clone().or_else(|| ["hand_l", "hand_r"].into_iter().find(|h| !busy(&g.a, h)).map(String::from))
        } else { g.hand.clone().filter(|h| *h != main_hand && motifs::is_riggable(&la)) };
        if joins {
            if free_a && !taken { label = act::pose(&la, "reach"); }
        } else if let Some(h) = off.as_deref().filter(|h| motifs::is_riggable(&la) && motifs::grip_pose_for(&la, h, wanted).is_some()) {
            if free_a { label = act::add_pose(&la, &motifs::grip_pose_for(&la, h, wanted).unwrap()); }
        } else if free_a && !taken && !keeps && motifs::has_pose(&la, wanted) {
            let mut ps: Vec<String> = poses_of(&la).into_iter().filter(|p| !motifs::is_grip_pose(p) && p != "raise").collect();
            ps.push(wanted.into());
            label = motifs::with_params(&la, &[("pose", ps.join("+"))]);
        }
        let main_hand = motifs::grip_anchor(&label, None).map(|h| h.0).unwrap_or(main_hand);
        let hand = match &g.hand {
            Some(h) => h.clone(),
            None if taken => ["hand_l", "hand_r"].into_iter().find(|h| !used.iter().any(|(a, u)| *a == g.a && u == h)
                && motifs::grip_anchor(&label, Some(h)).is_some()).map(String::from)
                .ok_or_else(|| perr(format!("{}：{} 的两只手都占满了", kind, g.a)))?,
            None => main_hand.clone(),
        };
        g.hand = Some(hand.clone());
        // 腾出手来：收起这只手自带的刀、矛
        let held = motifs::carried(&label, &hand);
        if !held.is_empty() && !t.parts[ai].fixed {
            let mut hide = motifs::split_label(&label).1.hide;
            hide.extend(held.iter().cloned());
            label = motifs::with_params(&label, &[("hide", hide.join("+"))]);
            notes.push(format!("{} 收起 {} 腾出手", g.a, held.join("、")));
        }
        used.push((g.a.clone(), hand.clone()));

        if g.lead {
            let ordered = rels.iter().chain(stored.iter()).find_map(|r| order_between(&r.rel, &g.a, &g.b));
            let placed = match (at_x(t, ai).or(t.parts[ai].fixed.then(|| box_center(t.parts[ai].hint).0)),
                                at_x(t, bi).or(t.parts[bi].fixed.then(|| box_center(t.parts[bi].hint).0))) {
                (Some(x), Some(y)) if (y - x).abs() > 1.0 => Some((y - x).signum()),
                _ => None,
            };
            let natural = motifs::grip_anchor(&label, Some(&hand)).map(|(_, p)| if anchor_frac(&label, p).0 >= 0.5 { 1.0 } else { -1.0 }).unwrap_or(1.0);
            let dir = g.dir.or(if taken { None } else { ordered.or(placed) }).unwrap_or(natural);
            g.dir = Some(dir);
            if joins {
                if free_a && !taken { label = act::turn(&label, dir); }
                let lb = t.labels[bi].clone().unwrap();
                let b_taken = used.iter().any(|(a, _)| *a == g.b);
                let mut lb2 = lb.clone();
                if !t.parts[bi].fixed && !b_taken { lb2 = act::turn(&act::pose(&lb, "reach"), -dir); }
                let bh = ["hand_r", "hand_l"].into_iter().find(|h| !busy(&g.b, h) && motifs::grip_anchor(&lb2, Some(h)).is_some())
                    .ok_or_else(|| perr(format!("lead：{} 的两只手都占满了", g.b)))?.to_string();
                if !t.parts[bi].fixed { lb2 = act::empty_hand(&lb2, &bh, &g.b, notes); }
                used.push((g.b.clone(), bh.clone()));
                let (ga, gb) = (ground_of(&g.a), ground_of(&g.b));
                let same = ga.is_none() || gb.is_none() || ga == gb;
                                g.scale = sizing.pick(t, ai, bi, true);
                t.labels[ai] = Some(label.clone());
                t.labels[bi] = Some(lb2);
                g.ground = same && act::meet(t, &sizing, ai, &hand, bi, &bh, (28.0, 115.0), 40.0);
                label = t.labels[ai].clone().unwrap();
                g.b_hand = Some(bh);
            } else {
            if !t.parts[ai].fixed && hand == main_hand {
                label = face_toward(&label, dir, &|l| motifs::grip_anchor(l, Some(&hand)).map(|h| h.1));
            }
            if let (false, Some(lb)) = (t.parts[bi].fixed, t.labels[bi].clone()) {
                let mut ps = poses_of(&lb);
                let mut lb2 = lb.clone();
                if motifs::has_pose(&lb, "bridle") && !ps.iter().any(|p| p == "bridle") {
                    ps.insert(0, "bridle".into());
                    lb2 = motifs::with_params(&lb, &[("pose", ps.join("+"))]);
                }
                if g.at.is_none() { lb2 = face_toward(&lb2, -dir, &motifs::tether_anchor); }
                t.labels[bi] = Some(lb2);
            }
            if g.at.is_none() && t.labels[bi].as_deref().and_then(motifs::tether_anchor).is_none() {
                g.at = Some((if dir > 0.0 { 0.0 } else { 1.0 }, 0.5));
            }
            let (ga, gb) = (ground_of(&g.a), ground_of(&g.b));
            let walker = t.labels[bi].as_deref().and_then(motifs::class) == Some(motifs::Class::Character);
            g.ground = walker && (ga.is_none() || gb.is_none() || ga == gb);
            }
            let pair: Vec<NamedRel> = rels.iter().filter(|r| order_between(&r.rel, &g.a, &g.b).is_some()).cloned().collect();
            for r in &pair { notes.push(format!("{} 的间距由缰绳决定，只取左右", r.tag)); }
            for rec in &doc.relations { if record_between(&rec.json, g) { dropped.push(rec.tag.clone()); } }
        } else {
            if !t.parts[ai].fixed && hand == main_hand {
                if let Some(dir) = g.dir { label = face_toward(&label, dir, &|l| motifs::grip_anchor(l, Some(&hand)).map(|h| h.1)); }
            }
            if let (None, Some(lb)) = (g.at, t.labels[bi].clone().filter(|l| motifs::tether::port(l, "grip").is_some())) {
                let mut lb2 = lb.clone();
                if !t.parts[bi].fixed {
                    let face = motifs::facing_dir(&label);
                    let right = if face != 0.0 && motifs::is_rigged(&label) { face > 0.0 }
                        else { motifs::grip_anchor(&label, Some(&hand)).is_none_or(|(_, p)| anchor_frac(&label, p).0 >= 0.5) };
                    lb2 = act::turn(&lb, if right { 1.0 } else { -1.0 });
                }
                t.labels[bi] = Some(lb2.clone());
                t.labels[ai] = Some(label.clone());
                g.scale = sizing.pick(t, ai, bi, false).or(g.scale.take());
                let mut at = anchor_frac(&lb2, motifs::tether::port(&lb2, "grip").unwrap());
                // 长杖类道具：握点顺杆移到手的高度，杖尾不插进地里
                if let (Some(k), Some((_, hp))) = (sizing.ratio(t, ai, bi), motifs::grip_anchor(&label, Some(&hand))) {
                    let c = unit_content(&lb2);
                    let lift = (1.0 - anchor_frac(&label, hp).1) / k;
                    if (c[2] - c[0]) / (c[3] - c[1]) < 0.3 && 1.0 - at.1 > lift && (0.05..1.0).contains(&(1.0 - lift)) { at.1 = 1.0 - lift; }
                }
                g.at = Some(at);
            }
            if g.at.is_none() {
                let b = t.parts[bi].hint;
                let ratio = t.labels[bi].as_deref().map(|l| { let c = unit_content(l); (c[2] - c[0]) / (c[3] - c[1]) })
                    .unwrap_or((b[2] - b[0]) / (b[3] - b[1]).max(1e-6));
                let right = motifs::grip_anchor(&label, Some(&hand)).is_none_or(|(_, p)| anchor_frac(&label, p).0 >= 0.5);
                // 长杆握中段，宽物握靠近身体的一侧
                g.at = Some(if ratio < 0.4 { (0.5, 0.6) } else { (if right { 0.15 } else { 0.85 }, 0.3) });
            }
            g.dir = None;
        }
        let occ = rels.iter().find_map(|r| match &r.rel {
            RelSpec::Front { a, b } if *a == g.a && *b == g.b => Some(Occlusion::Behind),
            RelSpec::Front { a, b } if *a == g.b && *b == g.a => Some(g.occlusion.filter(|o| *o != Occlusion::Behind)
                .unwrap_or(if g.lead { Occlusion::Front } else { Occlusion::Grip })),
            _ => None,
        }).or(g.occlusion).unwrap_or(Occlusion::default_for(g.lead));
        g.occlusion = Some(occ);
        t.labels[ai] = Some(label);
        if let Some((_, text)) = out_recs.iter_mut().find(|(tag, _)| *tag == nr.tag) {
            let mut j = json::parse(text).map_err(perr)?;
            jset_field(&mut j, "hand", J::Str(hand));
            jset_field(&mut j, "occlusion", J::Str(occ.name().into()));
            if let Some(d) = g.dir { jset_field(&mut j, "side", J::Str(if d > 0.0 { "right" } else { "left" }.into())); }
            else if let J::Obj(kv) = &mut j { kv.retain(|(k, _)| k != "side"); }
            if let Some((u, v)) = g.at { jset_field(&mut j, "at", J::Arr(vec![J::Num(u), J::Num(v)])); }
            if g.lead { jset_field(&mut j, "ground", J::Bool(g.ground)); }
            if let Some(h) = &g.b_hand { jset_field(&mut j, "b_hand", J::Str(h.clone())); }
            if let Some(s) = &g.scale { jset_field(&mut j, "auto_scale", J::Str(s.clone())); }
            *text = j.dump();
        }
    }
    let leads: Vec<Grip> = grips(&out_rels).into_iter().filter(|g| g.lead).cloned().collect();
    out_rels.retain(|r| !leads.iter().any(|g| order_between(&r.rel, &g.a, &g.b).is_some()));
    for nr in out_rels.iter_mut() {
        if let RelSpec::Distribute { items, axis: Axis::X, .. } = &mut nr.rel {
            for g in &leads {
                if items.contains(&g.a) && items.contains(&g.b) {
                    items.retain(|i| *i != g.b);
                    notes.push(format!("{} 由 {} 牵着，不再参与 distribute", g.b, g.a));
                }
            }
        }
    }
    // 分布里去掉被牵者后剩下不足两项的，整条作废；否则改写记录
    let mut gone = Vec::new();
    out_rels.retain(|r| match &r.rel {
        RelSpec::Distribute { items, .. } if items.len() < 2 => { gone.push(r.tag.clone()); false }
        _ => true,
    });
    out_recs.retain(|(tag, text)| !gone.contains(tag) && !leads.iter().any(|g| record_between(text, g)));
    for nr in &out_rels {
        if let (RelSpec::Distribute { items, .. }, false) = (&nr.rel, leads.is_empty()) {
            if let Some((_, text)) = out_recs.iter_mut().find(|(tag, _)| *tag == nr.tag) {
                let mut j = json::parse(text).map_err(perr)?;
                jset_field(&mut j, "items", J::Arr(items.iter().cloned().map(J::Str).collect()));
                *text = j.dump();
            }
        }
    }
    for rec in &doc.relations {
        if !leads.is_empty() && rec.tag.starts_with("distribute") && leads.iter().any(|g| mentions(rec, &g.a) && mentions(rec, &g.b)) {
            dropped.push(rec.tag.clone());
        }
    }
    Ok((out_rels, out_recs))
}

/// 已有 lead 关系的同一对对象上再写 left_of / right_of：间距仍由缰绳决定。
fn drop_orders_on_stored_leads(doc: &Document, rels: &mut Vec<NamedRel>, recs: &mut Vec<(String, String)>, notes: &mut Vec<String>) {
    let stored: Vec<Grip> = doc.relations.iter().filter(|r| r.tag.starts_with("lead"))
        .filter_map(|r| record_specs(r).ok()).flatten().filter_map(|r| match r.rel { RelSpec::Grip(g) => Some(g), _ => None }).collect();
    if stored.is_empty() { return; }
    rels.retain(|r| {
        let hit = stored.iter().any(|g| order_between(&r.rel, &g.a, &g.b).is_some());
        if hit { notes.push(format!("{} 忽略：两者由缰绳相连", r.tag)); }
        !hit
    });
    recs.retain(|(_, text)| !stored.iter().any(|g| record_between(text, g)));
}

fn resolve(t: &mut Table, doc: &Document, rel: &RelSpec) -> Result<Vec<Relation>, ContractError> {
    if let RelSpec::Grip(g) = rel { return grip_rels(t, doc, g); }
    if let RelSpec::Act(a) = rel { return act::resolve(t, doc, a); }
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
            let h = t.labels[i].as_deref().and_then(motifs::posed_height).ok_or_else(|| perr(format!(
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
        RelSpec::On { .. } | RelSpec::TrueScale { .. } | RelSpec::Grip(_) | RelSpec::Act(_) => unreachable!(),
        RelSpec::Concentric { a, b } | RelSpec::CenterDistance { a, b, .. } | RelSpec::EqualRadius { a, b }
        | RelSpec::Tangent { a, b } | RelSpec::CenterH { a, b } | RelSpec::CenterV { a, b }
        | RelSpec::Symmetric { a, b, .. } | RelSpec::Snap { a, b, .. } => {
            let _ = (t.index(doc, a)?, t.index(doc, b)?);
            return Ok(Vec::new());
        }
    }])
}

fn is_geom(rel: &RelSpec) -> bool {
    matches!(rel, RelSpec::Concentric { .. } | RelSpec::CenterDistance { .. } | RelSpec::EqualRadius { .. }
        | RelSpec::Tangent { .. } | RelSpec::CenterH { .. } | RelSpec::CenterV { .. }
        | RelSpec::Symmetric { .. } | RelSpec::Snap { .. })
}

fn box_center(b: [f64; 4]) -> (f64, f64) { ((b[0] + b[2]) * 0.5, (b[1] + b[3]) * 0.5) }
fn box_radius(b: [f64; 4]) -> f64 { ((b[2] - b[0]).min(b[3] - b[1]) * 0.5).max(0.0) }

fn shift_box(b: [f64; 4], cx: f64, cy: f64) -> [f64; 4] {
    let (ox, oy) = box_center(b);
    let (dx, dy) = (cx - ox, cy - oy);
    [b[0] + dx, b[1] + dy, b[2] + dx, b[3] + dy]
}

fn scale_box_radius(b: [f64; 4], r: f64) -> [f64; 4] {
    let old = box_radius(b);
    if old < 1e-9 { return b; }
    let (cx, cy) = box_center(b);
    let k = r / old;
    let (hw, hh) = ((b[2] - b[0]) * 0.5 * k, (b[3] - b[1]) * 0.5 * k);
    [cx - hw, cy - hh, cx + hw, cy + hh]
}

fn motif_ports_world(label: &str, visual: [f64; 4]) -> Vec<(String, f64, f64, f64)> {
    let frame = motif_frame(label, visual);
    let f = motifs::Frame { x0: frame.min_x, y0: frame.min_y, x1: frame.max_x, y1: frame.max_y };
    motifs::ports_of(label).into_iter().map(|(n, p, a)| {
        let (x, y) = motifs::map_unit(label, &f, p[0], p[1]);
        (n, x, y, a)
    }).collect()
}

/// 实例端口的世界坐标；部件名或无名对象均可。
pub fn port_world(doc: &Document, name: &str, port: &str) -> Option<(f64, f64)> {
    let id = object_ref(doc, name)?;
    let Element::SemanticInstance { label, bbox, .. } = &doc.objects[&id].element else { return None };
    let visual = bbox_arr(&visual_bbox(&doc.objects[&id].element));
    let _ = bbox;
    motif_ports_world(label, visual).into_iter().find(|(n, _, _, _)| n == port).map(|(_, x, y, _)| (x, y))
}

fn assembly_part(id: &str, label: &str, visual: [f64; 4]) -> exporters::assembly::Part {
    let frame = motif_frame(label, visual);
    let ports = motif_ports_world(label, visual).into_iter().map(|(name, x, y, angle_deg)| {
        exporters::assembly::Port { name, x: x - frame.min_x, y: y - frame.min_y, angle_deg }
    }).collect();
    exporters::assembly::Part { id: id.into(), x: frame.min_x, y: frame.min_y, angle_deg: 0.0, ports }
}

/// 盒布局之后：几何约束投影 + 端口吸附。返回更新后的盒。
fn refine_geom(t: &Table, boxes: &mut [[f64; 4]], rels: &[NamedRel], labels: &[Option<String>]) -> Result<(), ContractError> {
    let geom: Vec<&NamedRel> = rels.iter().filter(|r| is_geom(&r.rel) && !matches!(r.rel, RelSpec::Snap { .. })).collect();
    if !geom.is_empty() {
        let mut g = exporters::solver::ConstraintGraph::new();
        for (i, name) in t.names.iter().enumerate() {
            let (cx, cy) = box_center(boxes[i]);
            let mut n = exporters::solver::Node2D::circle(cx, cy, box_radius(boxes[i]));
            if t.parts[i].fixed { n = n.fixed(); }
            g.add_node(name.clone(), n);
        }
        for nr in &geom {
            use exporters::solver::Constraint::*;
            let c = match &nr.rel {
                RelSpec::Concentric { a, b } => Concentric(a.clone(), b.clone()),
                RelSpec::CenterDistance { a, b, dist } => Distance(a.clone(), b.clone(), *dist),
                RelSpec::EqualRadius { a, b } => EqualRadius(a.clone(), b.clone()),
                RelSpec::Tangent { a, b } => TangentExternal(a.clone(), b.clone()),
                RelSpec::CenterH { a, b } => Horizontal(a.clone(), b.clone()),
                RelSpec::CenterV { a, b } => Vertical(a.clone(), b.clone()),
                RelSpec::Symmetric { a, b, axis } => SymmetricX(a.clone(), b.clone(), *axis),
                _ => continue,
            };
            g.add_constraint(c);
        }
        let rep = g.solve(64, 1e-3);
        if !rep.converged {
            return Err(ContractError::Unsatisfiable(format!("几何约束未收敛 residual={:.4}", rep.max_residual)));
        }
        for (i, name) in t.names.iter().enumerate() {
            if t.parts[i].fixed { continue; }
            if let Some(n) = g.nodes.get(name) {
                boxes[i] = scale_box_radius(boxes[i], n.r.max(0.0));
                boxes[i] = shift_box(boxes[i], n.x, n.y);
            }
        }
    }
    for nr in rels.iter().filter(|r| matches!(r.rel, RelSpec::Snap { .. })) {
        let RelSpec::Snap { a, a_port, b, b_port } = &nr.rel else { continue };
        let ia = t.names.iter().position(|n| n == a).ok_or_else(|| perr(format!("snap 未知部件 {}", a)))?;
        let ib = t.names.iter().position(|n| n == b).ok_or_else(|| perr(format!("snap 未知部件 {}", b)))?;
        let la = labels.get(ia).and_then(|x| x.as_deref()).ok_or_else(|| perr(format!("snap 只支持语义模板：{}", a)))?;
        let lb = labels.get(ib).and_then(|x| x.as_deref()).ok_or_else(|| perr(format!("snap 只支持语义模板：{}", b)))?;
        if motifs::ports_of(la).iter().all(|(n, _, _)| n != a_port) {
            return Err(perr(format!("snap：{} 没有端口 {}（可用：{}）", a, a_port,
                motifs::ports_of(la).iter().map(|(n, _, _)| n.as_str()).collect::<Vec<_>>().join("、"))));
        }
        if motifs::ports_of(lb).iter().all(|(n, _, _)| n != b_port) {
            return Err(perr(format!("snap：{} 没有端口 {}（可用：{}）", b, b_port,
                motifs::ports_of(lb).iter().map(|(n, _, _)| n.as_str()).collect::<Vec<_>>().join("、"))));
        }
        let parent = assembly_part(a, la, boxes[ia]);
        let mut child = assembly_part(b, lb, boxes[ib]);
        if !exporters::assembly::snap_part_to_port(&parent, a_port, &mut child, b_port) {
            return Err(perr(format!("snap 失败：{}:{} → {}:{}", a, a_port, b, b_port)));
        }
        let old = motif_frame(lb, boxes[ib]);
        let dx = child.x - old.min_x;
        let dy = child.y - old.min_y;
        boxes[ib] = [boxes[ib][0] + dx, boxes[ib][1] + dy, boxes[ib][2] + dx, boxes[ib][3] + dy];
        let _ = child.angle_deg;
    }
    Ok(())
}

fn geom_broken(doc: &Document, rec: &RelationRecord) -> Option<String> {
    let specs = record_specs(rec).ok()?;
    for nr in specs {
        match &nr.rel {
            RelSpec::Concentric { a, b } => {
                let ca = box_center(bbox_arr(&visual_bbox(&doc.objects[&object_ref(doc, a)?].element)));
                let cb = box_center(bbox_arr(&visual_bbox(&doc.objects[&object_ref(doc, b)?].element)));
                if (ca.0 - cb.0).hypot(ca.1 - cb.1) > 0.6 { return Some(rec.tag.clone()); }
            }
            RelSpec::Snap { a, a_port, b, b_port } => {
                let pa = port_world(doc, a, a_port)?;
                let pb = port_world(doc, b, b_port)?;
                if (pa.0 - pb.0).hypot(pa.1 - pb.1) > 0.8 { return Some(rec.tag.clone()); }
            }
            RelSpec::CenterDistance { a, b, dist } => {
                let ca = box_center(bbox_arr(&visual_bbox(&doc.objects[&object_ref(doc, a)?].element)));
                let cb = box_center(bbox_arr(&visual_bbox(&doc.objects[&object_ref(doc, b)?].element)));
                if ((ca.0 - cb.0).hypot(ca.1 - cb.1) - dist).abs() > 0.8 { return Some(rec.tag.clone()); }
            }
            RelSpec::EqualRadius { a, b } => {
                let ra = box_radius(bbox_arr(&visual_bbox(&doc.objects[&object_ref(doc, a)?].element)));
                let rb = box_radius(bbox_arr(&visual_bbox(&doc.objects[&object_ref(doc, b)?].element)));
                if (ra - rb).abs() > 0.8 { return Some(rec.tag.clone()); }
            }
            RelSpec::Tangent { a, b } => {
                let ba = bbox_arr(&visual_bbox(&doc.objects[&object_ref(doc, a)?].element));
                let bb = bbox_arr(&visual_bbox(&doc.objects[&object_ref(doc, b)?].element));
                let ca = box_center(ba); let cb = box_center(bb);
                let want = box_radius(ba) + box_radius(bb);
                if ((ca.0 - cb.0).hypot(ca.1 - cb.1) - want).abs() > 0.8 { return Some(rec.tag.clone()); }
            }
            RelSpec::CenterH { a, b } => {
                let ca = box_center(bbox_arr(&visual_bbox(&doc.objects[&object_ref(doc, a)?].element)));
                let cb = box_center(bbox_arr(&visual_bbox(&doc.objects[&object_ref(doc, b)?].element)));
                if (ca.1 - cb.1).abs() > 0.6 { return Some(rec.tag.clone()); }
            }
            RelSpec::CenterV { a, b } => {
                let ca = box_center(bbox_arr(&visual_bbox(&doc.objects[&object_ref(doc, a)?].element)));
                let cb = box_center(bbox_arr(&visual_bbox(&doc.objects[&object_ref(doc, b)?].element)));
                if (ca.0 - cb.0).abs() > 0.6 { return Some(rec.tag.clone()); }
            }
            RelSpec::Symmetric { a, b, axis } => {
                let ca = box_center(bbox_arr(&visual_bbox(&doc.objects[&object_ref(doc, a)?].element)));
                let cb = box_center(bbox_arr(&visual_bbox(&doc.objects[&object_ref(doc, b)?].element)));
                if ((ca.0 + cb.0) * 0.5 - axis).abs() > 0.6 || (ca.1 - cb.1).abs() > 0.6 { return Some(rec.tag.clone()); }
            }
            _ => {}
        }
    }
    None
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
        let h = |i: usize| t.labels[i].as_deref().and_then(motifs::posed_height).unwrap_or(0.0);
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
    let mut broken = layout::check(&t.parts, &rels, CHECK_TOL);
    for rec in &doc.relations {
        if let Some(tag) = geom_broken(doc, rec) { broken.push(tag); }
    }
    Ok((broken, dropped))
}

/// 关系原文是否引用了某部件（a / b / items）
pub fn mentions(rec: &RelationRecord, name: &str) -> bool {
    let Ok(j) = json::parse(&rec.json) else { return false };
    let hit = |k: &str| j.get(k).and_then(|x| x.str()) == Some(name);
    hit("a") || hit("b") || hit("item") || j.get("items").and_then(|x| x.arr())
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

fn ids_free(spec: &RelayoutSpec, doc: &Document, id: ink_core::Id) -> bool {
    spec.parts.iter().any(|n| object_ref(doc, n) == Some(id)) && !doc.objects[&id].locked
}

/// 已有部件按「全部持久关系 + 新关系」重新求解：列出的部件可动，其余只读；求解后按新盒重画。
pub fn relayout(doc: &mut Document, spec: &RelayoutSpec) -> Result<String, ContractError> {
    let mut t = Table { names: Vec::new(), parts: Vec::new(), labels: Vec::new() };
    let mut rels: Vec<Tagged> = Vec::new();
    let mut ids = Vec::new();
    let mut prep = spec.clone();
    let (mut grip_notes, mut superseded) = (Vec::new(), Vec::new());
    {
        let mut pre = Table { names: Vec::new(), parts: Vec::new(), labels: Vec::new() };
        let mut place = Vec::new();
        for name in &spec.parts {
            let i = pre.index(doc, name).ok();
            let Some(i) = i else { continue };
            if object_ref(doc, name).is_none() { continue; }
            pre.parts[i].fixed = false;
            place.push((name.clone(), box_center(pre.parts[i].hint).0));
        }
        if needs_prep(&spec.relations) {
            (prep.relations, prep.records) = prepare_grips(&mut pre, doc, &spec.relations, &spec.records, &place, &mut grip_notes, &mut superseded)?;
            for (name, l) in pre.names.iter().zip(&pre.labels) {
                let (Some(id), Some(l)) = (object_ref(doc, name), l) else { continue };
                act::rescale_stored(doc, name, id, l, any_act(&spec.relations));
                if let Element::SemanticInstance { label, .. } = &mut doc.objects.get_mut(&id).unwrap().element { *label = l.clone(); }
            }
        }
        drop_orders_on_stored_leads(doc, &mut prep.relations, &mut prep.records, &mut grip_notes);
        let mut order: Vec<(Option<ink_core::Id>, Option<ink_core::Id>)> = act::fronts(doc, &Table { names: Vec::new(), parts: Vec::new(), labels: Vec::new() }, &prep.relations)
            .into_iter().map(|(f, b)| (object_ref(doc, &f), object_ref(doc, &b))).collect();
        order.extend(grips(&prep.relations).into_iter().map(|g| {
            let (a, b) = (object_ref(doc, &g.a), object_ref(doc, &g.b));
            if g.occlusion == Some(Occlusion::Behind) { (a, b) } else { (b, a) }
        }));
        for (front, back) in order {
            let (Some(front), Some(back)) = (front, back) else { continue };
            let (zf, zb) = (doc.objects[&front].z_order, doc.objects[&back].z_order);
            if zf < zb || (zf == zb && front < back) {
                if ids_free(spec, doc, front) { doc.objects.get_mut(&front).unwrap().z_order = zb + 1; }
                else if ids_free(spec, doc, back) { doc.objects.get_mut(&back).unwrap().z_order = zf - 1; }
            }
        }
    }
    let spec = &prep;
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
    for rec in doc.relations.clone() {
        if superseded.contains(&rec.tag) { continue; }
        if same_thing(&rec, &spec.records) { superseded.push(rec.tag.clone()); continue; }
        for nr in record_specs(&rec)? {
            if let Ok(rs) = resolve(&mut t, doc, &nr.rel) { rels.extend(rs.into_iter().map(|rel| Tagged { rel, tag: rec.tag.clone() })); }
        }
    }
    for nr in &spec.relations {
        rels.extend(resolve(&mut t, doc, &nr.rel)?.into_iter().map(|rel| Tagged { rel, tag: nr.tag.clone() }));
    }
    let rels = prefer_rein(&t, &rels);
    let rep = layout::solve(&t.parts, &rels);
    if !rep.ok() { return Err(ContractError::Unsatisfiable(rep.conflicts.join("; "))); }
    let mut boxes = rep.boxes.clone();
    let mut named: Vec<NamedRel> = spec.relations.clone();
    for rec in &doc.relations {
        if superseded.contains(&rec.tag) { continue; }
        named.extend(record_specs(rec)?);
    }
    refine_geom(&t, &mut boxes, &named, &t.labels)?;
    doc.relations.retain(|r| !superseded.contains(&r.tag));
    for (i, id) in ids.iter().enumerate() {
        let old = bbox_arr(&visual_bbox(&doc.objects[id].element));
        let o = doc.objects.get_mut(id).unwrap();
        o.element = refit(&o.element, old, boxes[i]);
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
    for n in &grip_notes { note.push_str(&format!("；{}", n)); }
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
        PartShape::Geometry(e) => {
            let old = bbox_arr(&visual_bbox(e));
            if old.iter().zip(&b).all(|(x, y)| (x - y).abs() < 1e-6) { e.clone() } else { refit(e, old, b) }
        }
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
        t.parts.push(layout::Part { name: p.name.clone(), hint, fixed: p.fixed });
        t.labels.push(match &p.shape { PartShape::Motif(l) => Some(l.clone()), _ => None });
    }
    let (mut grip_notes, mut superseded) = (Vec::new(), Vec::<String>::new());
    let mut prep = spec.clone();
    if needs_prep(&spec.relations) {
        let place: Vec<(String, f64)> = (0..spec.parts.len()).filter(|&i| spec.parts[i].hint.is_some() || existing[i].is_some())
            .map(|i| (t.names[i].clone(), box_center(t.parts[i].hint).0)).collect();
        let n = t.names.len();
        (prep.relations, prep.records) = prepare_grips(&mut t, doc, &spec.relations, &spec.records, &place, &mut grip_notes, &mut superseded)?;
        t.names.truncate(n); t.parts.truncate(n); t.labels.truncate(n);
        // 沿用站位的互动：换成新姿态的宽度后仍居中在原处
        for nr in &prep.relations {
            if let RelSpec::Act(s) = &nr.rel {
                if !s.keep_gap { continue; }
                for name in [&s.a, &s.b] {
                    let Some(i) = t.names.iter().position(|x| x == name) else { continue };
                    let Some(l) = t.labels[i].as_deref().filter(|l| motifs::is_contain_label(l)) else { continue };
                    if t.parts[i].fixed { continue; }
                    let (c, b) = (unit_content(l), t.parts[i].hint);
                    let (cx, hw) = ((b[0] + b[2]) / 2.0, (b[3] - b[1]) * (c[2] - c[0]) / (c[3] - c[1]) / 2.0);
                    t.parts[i].hint = [cx - hw, b[1], cx + hw, b[3]];
                }
            }
        }
    }
    // 只重摆被牵的一方时，旧的握持关系仍在，笼头朝向要补回来
    let mut kept: Vec<Grip> = Vec::new();
    for rec in doc.relations.iter().filter(|r| r.tag.starts_with("lead") || r.tag.starts_with("hold")) {
        let Some(RelSpec::Grip(mut g)) = record_specs(rec)?.into_iter().next().map(|r| r.rel) else { continue };
        let Some(bi) = t.names.iter().position(|n| *n == g.b) else { continue };
        if t.names.contains(&g.a) { continue; }
        if let (Some(_), Some(lb), Some(dir)) = (&g.b_hand, t.labels[bi].clone(), g.dir) {
            if motifs::is_riggable(&lb) { t.labels[bi] = Some(act::turn(&act::pose(&lb, "reach"), -dir)); }
        } else if let (true, Some(lb), Some(dir)) = (g.lead, t.labels[bi].clone(), g.dir.take()) {
            let mut ps = poses_of(&lb);
            let mut lb2 = lb.clone();
            if motifs::has_pose(&lb, "bridle") && !ps.iter().any(|p| p == "bridle") {
                ps.insert(0, "bridle".into());
                lb2 = motifs::with_params(&lb, &[("pose", ps.join("+"))]);
            }
            t.labels[bi] = Some(if g.at.is_none() { face_toward(&lb2, -dir, &motifs::tether_anchor) } else { lb2 });
        }
        kept.push(g);
    }
    drop_orders_on_stored_leads(doc, &mut prep.relations, &mut prep.records, &mut grip_notes);
    let any_grip = needs_prep(&prep.relations) || !kept.is_empty();
    for (p, l) in prep.parts.iter_mut().zip(&t.labels) { if let Some(l) = l { p.shape = PartShape::Motif(l.clone()); } }
    let spec = &prep;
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
    for (f, b) in act::fronts(doc, &t, &spec.relations) {
        if spec.relations.iter().any(|r| matches!(&r.rel, RelSpec::Front { a, b: c } if (*a == f && *c == b) || (*a == b && *c == f))) { continue; }
        let (fi, bi) = (t.index(doc, &f)?, t.index(doc, &b)?);
        if fi < spec.parts.len() || bi < spec.parts.len() { fronts.push((fi, bi, format!("{} 在 {} 前", f, b))); }
    }
    for g in grips(&spec.relations) {
        let (ai, bi) = (t.index(doc, &g.a)?, t.index(doc, &g.b)?);
        if ai == bi { continue; }
        let (f, b) = if g.occlusion == Some(Occlusion::Behind) { (ai, bi) } else { (bi, ai) };
        if !spec.relations.iter().any(|r| matches!(&r.rel, RelSpec::Front { a, b } if (*a == g.a && *b == g.b) || (*a == g.b && *b == g.a)))
            && (f < spec.parts.len() || b < spec.parts.len()) {
            fronts.push((f, b, format!("{}({},{})", kind_of(g), g.a, g.b)));
        }
    }
    for nr in &spec.relations {
        if let RelSpec::Front { a, b } = &nr.rel {
            fronts.push((t.index(doc, a)?, t.index(doc, b)?, nr.tag.clone()));
            continue;
        }
        rels.extend(resolve(&mut t, doc, &nr.rel)?.into_iter().map(|rel| Tagged { rel, tag: nr.tag.clone() }));
    }
    // 重新声明的已有部件：以它为主语（a）的旧关系被本次声明取代；别的部件依赖它的关系照常守住
    for r in doc.relations.iter().filter(|r| same_thing(r, &spec.records)) { if !superseded.contains(&r.tag) { superseded.push(r.tag.clone()); } }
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

    let mut rels = prefer_rein(&t, &rels);
    let default_h = true_scale_default(&t, doc, spec, &rels, &existing, frame);
    if let Some((i, h, _)) = &default_h {
        rels.push(Tagged { rel: set(*i, Prop::H, *h), tag: format!("{}.h(true_scale 默认)", t.names[*i]) });
    }
    let rep = layout::solve(&t.parts, &rels);
    if !rep.ok() {
        return Err(ContractError::Unsatisfiable(rep.conflicts.join("; ")));
    }
    let mut boxes = rep.boxes.clone();
    let mut named = spec.relations.clone();
    for rec in &doc.relations {
        if superseded.contains(&rec.tag) { continue; }
        named.extend(record_specs(rec)?);
    }
    refine_geom(&t, &mut boxes, &named, &t.labels)?;

    let n_new = spec.parts.len();
    let mut z: Vec<i32> = spec.parts.iter().zip(&existing).map(|(p, e)| match e {
        Some(id) if any_grip => doc.objects[id].z_order,
        _ => p.z_order,
    }).collect();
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
            element: shape_element(&p.shape, boxes[i], locked),
            visual: arr_bbox(boxes[i]),
            layer: p.layer.clone().unwrap_or_else(|| spec.layer.clone()),
            paint: p.paint.clone(),
            z_order: z[i],
            restack: any_grip,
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
    for n in &grip_notes { note.push_str(&format!("；{}", n)); }
    Ok(Lowered { placed, note, superseded, records: spec.records.clone() })
}
