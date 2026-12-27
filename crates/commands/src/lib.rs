//! commands: 命令词汇表 + 契约校验 + 原子批次执行。
//! 一个批次全有或全无；一个批次 = 一个撤销条目；带 revision 与幂等 requestId。
//! 纯标准库，零模型、零 FFI、零网络。

pub mod json;

use ink_core::{
    BlendMode, ColorStop, Document, Element, Gradient, Id, LayerRole, Origin, Paint, PatternKind,
    SceneObject,
};
use json::J;
use std::collections::HashMap;

pub const MAX_COMMANDS: usize = 256;

#[derive(Clone, Debug, PartialEq)]
pub enum ObjectAction {
    Transform { dx: f64, dy: f64, scale: f64 },
    Update { patch: Box<Element> },
    Duplicate { dx: f64, dy: f64 },
    Delete,
    Lock { locked: bool },
    Rename { label: String },
    /// 替换语义模板命名槽位（如 hull.sheer_curve），而非叠加新折线
    OverrideSlot { slot: String, patch: Box<Element> },
    /// 更新对象显式绘制通道
    SetPaint { paint: Option<Paint> },
}

#[derive(Clone, Debug, PartialEq)]
pub enum LayerAction {
    Add { name: String, role: Option<LayerRole> },
    Rename { from: String, to: String },
    Delete { name: String },
    Hide { name: String, hidden: bool },  // 参考层：保留为空间锚，退出最终画面
}

#[derive(Clone, Debug, PartialEq)]
pub enum RegionAction { Add, Delete }

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// 追加结构化对象（几何确定 / 用户指定 / 模型推测）
    AddObject {
        element: Element,
        layer: String,
        region: Option<String>,   // 局部细化：包围盒必须落在该蒙版内
        origin: Origin,
        confidence: f32,
        explanation: String,
        locked: bool,
        paint: Option<Paint>,
        z_order: i32,
        supersedes: Vec<Id>,
    },
    /// 区域蒙版注册/注销
    Region { action: RegionAction, name: String, bbox: ink_core::BBox },
    /// 显式逻辑视口（如 IR 声明的 900×560）
    Viewport { bbox: ink_core::BBox },
    /// 按 id 定向编辑已有对象
    Object { id: Id, action: ObjectAction },
    /// 参数表：带单位、范围、表达式值的入口
    Param { name: String, value: f64, min: f64, max: f64, unit: String },
    /// 图层
    Layer { action: LayerAction },
    /// 局部生成幂等替换：先清掉该层上一次程序化生成的图元，再插入本批次新图元。
    /// 同一个原子批次、一个 undo 步，杜绝山/树重复叠加。
    ReplaceRegion { region: String, layer: String },
}

impl Command {
    pub fn op(&self) -> &'static str {
        match self {
            Command::AddObject { .. } => "add_object",
            Command::Region { .. } => "region",
            Command::Viewport { .. } => "viewport",
            Command::Object { .. } => "object",
            Command::Param { .. } => "param",
            Command::Layer { .. } => "layer",
            Command::ReplaceRegion { .. } => "replace_region",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Batch {
    pub request_id: String,
    pub revision: u64,
    pub commands: Vec<Command>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BatchReport {
    pub revision: u64,
    pub changed_objects: Vec<Id>,
    pub explanation: Vec<String>,
    pub escalated: bool, // 是否含模型推测来源
}

#[derive(Clone, Debug, PartialEq)]
pub enum ContractError {
    EmptyBatch, TooManyCommands, DuplicateRequest, StaleRevision { expected: u64, got: u64 },
    UnknownLayer(String), UnknownObject(Id), ObjectLocked(Id),
    BadRange { name: String, v: f64 }, NonFinite, Parse(String), AlreadyExists(String),
    UnknownRegion(String), OutsideRegion { region: String, object: String },
}

impl std::fmt::Display for ContractError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", self)
    }
}
impl std::error::Error for ContractError {}

// ---------- JSON → Command ----------

fn pt(j: &J) -> Result<(f64, f64), String> {
    let a = j.arr().ok_or("点应为 [x,y]")?;
    if a.len() != 2 { return Err("点应为 [x,y]".into()); }
    Ok((a[0].num().ok_or("x 非数字")?, a[1].num().ok_or("y 非数字")?))
}
fn pts(j: &J) -> Result<Vec<(f64, f64)>, String> {
    j.arr().ok_or("应为点数组")?.iter().map(pt).collect()
}
fn parse_stops(j: &J) -> Result<Vec<ColorStop>, String> {
    let arr = j.arr().ok_or("gradient stops 应为数组")?;
    let mut out = Vec::with_capacity(arr.len());
    for st in arr {
        let a = st.arr().ok_or("stop 应为 [offset, color]")?;
        if a.len() < 2 { return Err("stop 需 2 元素".into()); }
        let offset = a[0].num().ok_or("stop offset 非数字")?;
        let color = a[1].str().ok_or("stop color 非字符串")?.to_string();
        out.push(ColorStop { offset, color });
    }
    Ok(out)
}

fn parse_gradient(j: &J) -> Result<Option<Gradient>, String> {
    if matches!(j, J::Null) { return Ok(None); }
    let ty = j.get("type").and_then(|x| x.str()).unwrap_or("linear");
    let stops = match j.get("stops") { Some(s) => parse_stops(s)?, None => return Ok(None) };
    if stops.is_empty() { return Ok(None); }
    match ty {
        "linear" => Ok(Some(Gradient::Linear {
            from: pt(j.get("from").ok_or("linear 缺 from")?)?,
            to: pt(j.get("to").ok_or("linear 缺 to")?)?,
            stops,
        })),
        "radial" => Ok(Some(Gradient::Radial {
            center: pt(j.get("c").or_else(|| j.get("center")).ok_or("radial 缺 c/center")?)?,
            radius: j.get("r").or_else(|| j.get("radius")).and_then(|x| x.num()).ok_or("radial 缺 r/radius")?,
            stops,
        })),
        other => Err(format!("未知渐变类型 {}", other)),
    }
}

fn parse_bbox_opt(j: &J) -> Option<ink_core::BBox> {
    if let Some(a) = j.arr() {
        if a.len() >= 4 {
            return Some(ink_core::BBox {
                min_x: a[0].num()?, min_y: a[1].num()?, max_x: a[2].num()?, max_y: a[3].num()?,
            });
        }
    }
    if j.obj().is_some() {
        return Some(ink_core::BBox {
            min_x: j.get("min_x")?.num()?, min_y: j.get("min_y")?.num()?,
            max_x: j.get("max_x")?.num()?, max_y: j.get("max_y")?.num()?,
        });
    }
    None
}

fn parse_paint(j: &J) -> Result<Paint, String> {
    let mut p = Paint::default();
    if let Some(v) = j.get("fill") {
        p.fill = v.str().map(|s| s.to_string());
    }
    if let Some(v) = j.get("fill_opacity").and_then(|x| x.num()) {
        p.fill_opacity = v.clamp(0.0, 1.0) as f32;
    }
    if let Some(g) = j.get("gradient") {
        p.gradient = parse_gradient(g)?;
    }
    if let Some(v) = j.get("pattern") {
        p.pattern = v.str().and_then(PatternKind::from_name);
    }
    if let Some(v) = j.get("stroke") {
        p.stroke = v.str().map(|s| s.to_string());
    }
    if let Some(v) = j.get("stroke_width").or_else(|| j.get("width")).and_then(|x| x.num()) {
        p.stroke_width = v;
    }
    if let Some(v) = j.get("stroke_dash").or_else(|| j.get("dash")).and_then(|x| x.arr()) {
        p.stroke_dash = v.iter().filter_map(|x| x.num()).collect();
    }
    if let Some(v) = j.get("composite").and_then(|x| x.str()) {
        p.composite = BlendMode::from_name(v);
    }
    if let Some(v) = j.get("shadow").and_then(|x| x.num()) {
        p.shadow = v.max(0.0) as f32;
    }
    if let Some(v) = j.get("clip") {
        p.clip = parse_bbox_opt(v);
    }
    Ok(p)
}

fn element(j: &J) -> Result<Element, String> {
    let shape = j.get("shape").and_then(|x| x.str()).ok_or("缺 shape")?;
    match shape {
        "line" => Ok(Element::Line { from: pt(j.get("from").ok_or("缺 from")?)?,
                                      to: pt(j.get("to").ok_or("缺 to")?)? }),
        "rect" => {
            let c = pts(j.get("corners").ok_or("缺 corners")?)?;
            if c.len() != 4 { return Err("rect 需 4 角".into()); }
            Ok(Element::Rect { corners: [c[0], c[1], c[2], c[3]] })
        }
        "ellipse" => Ok(Element::Ellipse {
            center: pt(j.get("center").ok_or("缺 center")?)?,
            semi_major: j.get("semi_major").and_then(|x| x.num()).ok_or("缺 semi_major")?,
            semi_minor: j.get("semi_minor").and_then(|x| x.num()).ok_or("缺 semi_minor")?,
            rotation: j.get("rotation").and_then(|x| x.num()).unwrap_or(0.0),
        }),
        "triangle" => {
            let v = pts(j.get("vertices").ok_or("缺 vertices")?)?;
            if v.len() != 3 { return Err("triangle 需 3 顶点".into()); }
            Ok(Element::Triangle { vertices: [v[0], v[1], v[2]] })
        }
        "polyline" => Ok(Element::Polyline { points: pts(j.get("points").ok_or("缺 points")?)? }),
        "cubic_path" => {
            let d = j.get("d").and_then(|x| x.str()).ok_or("cubic_path 缺 d")?.to_string();
            let closed = j.get("closed").and_then(|x| x.bool()).unwrap_or(false);
            Ok(Element::CubicPath { d, closed })
        }
        "text" => Ok(Element::Text {
            content: j.get("content").and_then(|x| x.str()).unwrap_or("").into(),
            x: j.get("x").and_then(|x| x.num()).unwrap_or(0.0),
            y: j.get("y").and_then(|x| x.num()).unwrap_or(0.0),
            size: j.get("size").and_then(|x| x.num()).unwrap_or(20.0),
        }),
        "semantic_instance" => {
            let b = j.get("bbox").ok_or("缺 bbox")?;
            let bb = ink_core::BBox {
                min_x: b.get("min_x").and_then(|x| x.num()).unwrap_or(0.0),
                min_y: b.get("min_y").and_then(|x| x.num()).unwrap_or(0.0),
                max_x: b.get("max_x").and_then(|x| x.num()).unwrap_or(0.0),
                max_y: b.get("max_y").and_then(|x| x.num()).unwrap_or(0.0),
            };
            Ok(Element::SemanticInstance {
                label: j.get("label").and_then(|x| x.str()).unwrap_or("object").into(),
                bbox: bb, locked: j.get("locked").and_then(|x| x.bool()).unwrap_or(false),
            })
        }
        s => Err(format!("未知 shape {}", s)),
    }
}

fn command(j: &J) -> Result<Command, ContractError> {
    let op = j.get("op").and_then(|x| x.str()).ok_or_else(|| ContractError::Parse("缺 op".into()))?;
    let n = |k: &str| -> Result<f64, ContractError> {
        j.get(k).and_then(|x| x.num()).ok_or_else(|| ContractError::Parse(format!("缺 {}", k)))
    };
    match op {
        "add_object" => {
            let mut paint = match j.get("paint") {
                Some(pj) if !matches!(pj, J::Null) => Some(parse_paint(pj).map_err(ContractError::Parse)?),
                _ => None,
            };
            // 支持顶层 clip: [x0,y0,x1,y1] 语法糖
            if let Some(cj) = j.get("clip").and_then(parse_bbox_opt) {
                let mut p = paint.unwrap_or_default();
                p.clip = Some(cj);
                paint = Some(p);
            }
            let supersedes = j.get("supersedes").and_then(|x| x.arr())
                .map(|a| a.iter().filter_map(|v| v.num().map(|n| n as Id)).collect())
                .unwrap_or_default();
            Ok(Command::AddObject {
                element: element(j).map_err(ContractError::Parse)?,
                layer: j.get("layer").and_then(|x| x.str()).unwrap_or("default").into(),
                origin: match j.get("origin").and_then(|x| x.str()).unwrap_or("geometric") {
                    "model_guess" => Origin::ModelGuess, "user_specified" => Origin::UserSpecified,
                    _ => Origin::Geometric,
                },
                confidence: j.get("confidence").and_then(|x| x.num()).unwrap_or(1.0) as f32,
                explanation: j.get("explanation").and_then(|x| x.str()).unwrap_or("").into(),
                locked: j.get("locked").and_then(|x| x.bool()).unwrap_or(false),
                region: j.get("region").and_then(|x| x.str()).map(|s| s.to_string()),
                paint,
                z_order: j.get("z_order").and_then(|x| x.num()).unwrap_or(0.0) as i32,
                supersedes,
            })
        }
        "viewport" => {
            let b = j.get("bbox").and_then(parse_bbox_opt)
                .ok_or_else(|| ContractError::Parse("viewport 缺 bbox".into()))?;
            Ok(Command::Viewport { bbox: b })
        }
        "region" => {
            let b = j.get("bbox").ok_or_else(|| ContractError::Parse("缺 bbox".into()))?;
            let g = |k: &str| b.get(k).and_then(|x| x.num()).unwrap_or(0.0);
            Ok(Command::Region {
                action: if j.get("action").and_then(|x| x.str()) == Some("delete") {
                    RegionAction::Delete
                } else { RegionAction::Add },
                name: j.get("name").and_then(|x| x.str()).unwrap_or("region").into(),
                bbox: ink_core::BBox { min_x: g("min_x"), min_y: g("min_y"),
                                       max_x: g("max_x"), max_y: g("max_y") },
            })
        }
        "object" => {
            let id = n("id")? as Id;
            let act = j.get("action").and_then(|x| x.str()).unwrap_or("lock");
            let action = match act {
                "transform" => ObjectAction::Transform { dx: n("dx").unwrap_or(0.0), dy: n("dy").unwrap_or(0.0), scale: n("scale").unwrap_or(1.0) },
                "update" => ObjectAction::Update { patch: Box::new(element(j.get("patch").ok_or_else(|| ContractError::Parse("缺 patch".into()))?).map_err(ContractError::Parse)?) },
                "duplicate" => ObjectAction::Duplicate { dx: n("dx").unwrap_or(0.0), dy: n("dy").unwrap_or(0.0) },
                "delete" => ObjectAction::Delete,
                "lock" => ObjectAction::Lock { locked: j.get("locked").and_then(|x| x.bool()).unwrap_or(true) },
                "rename" => ObjectAction::Rename { label: j.get("label").and_then(|x| x.str()).unwrap_or("object").into() },
                "override_slot" => ObjectAction::OverrideSlot {
                    slot: j.get("slot").and_then(|x| x.str()).ok_or_else(|| ContractError::Parse("缺 slot".into()))?.into(),
                    patch: Box::new(element(j.get("patch").ok_or_else(|| ContractError::Parse("缺 patch".into()))?).map_err(ContractError::Parse)?),
                },
                "set_paint" => ObjectAction::SetPaint {
                    paint: match j.get("paint") {
                        Some(pj) if !matches!(pj, J::Null) => Some(parse_paint(pj).map_err(ContractError::Parse)?),
                        _ => None,
                    },
                },
                a => return Err(ContractError::Parse(format!("未知 action {}", a))),
            };
            Ok(Command::Object { id, action })
        }
        "param" => Ok(Command::Param {
            name: j.get("name").and_then(|x| x.str()).unwrap_or("p").into(),
            value: n("value")?,
            min: j.get("min").and_then(|x| x.num()).unwrap_or(f64::MIN),
            max: j.get("max").and_then(|x| x.num()).unwrap_or(f64::MAX),
            unit: j.get("unit").and_then(|x| x.str()).unwrap_or("mm").into(),
        }),
        "layer" => {
            let a = j.get("action").and_then(|x| x.str()).unwrap_or("add");
            let s = |k: &str| j.get(k).and_then(|x| x.str()).unwrap_or("").to_string();
            let action = match a {
                "add" => LayerAction::Add {
                    name: s("name"),
                    role: j.get("role").and_then(|x| x.str()).and_then(LayerRole::from_name),
                },
                "rename" => LayerAction::Rename { from: s("from"), to: s("to") },
                "delete" => LayerAction::Delete { name: s("name") },
                "hide" | "show" => LayerAction::Hide {
                    name: s("name"), hidden: a == "hide" },
                x => return Err(ContractError::Parse(format!("未知 layer action {}", x))),
            };
            Ok(Command::Layer { action })
        }
        "replace_region" => Ok(Command::ReplaceRegion {
            region: j.get("region").and_then(|x| x.str()).unwrap_or("").into(),
            layer: j.get("layer").and_then(|x| x.str()).unwrap_or("").into(),
        }),
        o => Err(ContractError::Parse(format!("未知 op {}", o))),
    }
}

impl Batch {
    /// Provider / 用户输出的 JSON 命令批次 → 结构化批次
    pub fn from_json(s: &str) -> Result<Batch, ContractError> {
        let j = json::parse(s).map_err(ContractError::Parse)?;
        let request_id = j.get("request_id").and_then(|x| x.str()).unwrap_or("").into();
        let revision = j.get("revision").and_then(|x| x.num()).unwrap_or(0.0) as u64;
        let cs = j.get("commands").and_then(|x| x.arr()).ok_or_else(|| ContractError::Parse("缺 commands".into()))?;
        let commands: Vec<Command> = cs.iter().map(command).collect::<Result<_, _>>()?;
        Ok(Batch { request_id, revision, commands })
    }
}

// ---------- 契约校验 + 原子执行 ----------

pub struct Executor { pub actor: String }

impl Executor {
    /// 执行前拦截：全部检查通过才允许动状态。
    pub fn validate(&self, doc: &Document, b: &Batch) -> Result<(), ContractError> {
        if b.request_id.is_empty() { return Err(ContractError::Parse("request_id 为空".into())); }
        if doc.audit.iter().any(|a| a.request_id == b.request_id) { return Err(ContractError::DuplicateRequest); }
        if b.commands.is_empty() { return Err(ContractError::EmptyBatch); }
        if b.commands.len() > MAX_COMMANDS { return Err(ContractError::TooManyCommands); }
        if b.revision != doc.revision {
            return Err(ContractError::StaleRevision { expected: doc.revision, got: b.revision });
        }
        // 在临时副本上跑一遍静态+执行校验，绝不污染真状态
        let mut tmp = doc.clone();
        self.run(&mut tmp, b, true)
    }

    /// 原子提交：失败则完整回滚，revision 与审计都不变。
    pub fn apply(&self, doc: &mut Document, b: &Batch) -> Result<BatchReport, ContractError> {
        self.validate(doc, b)?;
        let before = doc.snapshot();
        let mut changed = Vec::new();
        let mut explanation = Vec::new();
        // 已经验证过，这里再跑一次（确定性，结果相同）
        if let Err(e) = self.run(doc, b, false) {
            doc.restore(&before);
            return Err(e);
        }
        for c in &b.commands {
            explanation.push(c.op().to_string());
            if let Command::AddObject { origin: Origin::ModelGuess, .. } = c { /* 来源标记保留在对象上 */ }
        }
        for id in doc.objects.keys() { if !before.objects.contains_key(id) { changed.push(*id); } }
        let escalated = doc.objects.values().any(|o| o.origin == Origin::ModelGuess);
        let action = format!("{} commands", b.commands.len());
        doc.commit(before, &b.request_id, &action, &self.actor);
        Ok(BatchReport { revision: doc.revision, changed_objects: changed, explanation, escalated })
    }

    fn run(&self, doc: &mut Document, b: &Batch, dry: bool) -> Result<(), ContractError> {
        for c in &b.commands {
            match c {
                Command::AddObject { element, layer, region, origin, confidence, explanation, locked, paint, z_order, supersedes } => {
                    if !doc.layers.contains(layer) { return Err(ContractError::UnknownLayer(layer.clone())); }
                    // 参考层只读：写入必须显式 show，杜绝局部生成悄悄把山/树画进草稿层
                    if doc.hidden_layers.contains(layer) { return Err(ContractError::Parse("隐藏参考层不可写入".into())); }
                    check_finite(element)?;
                    if !(0.0..=1.0).contains(confidence) { return Err(ContractError::NonFinite); }
                    if let Some(rn) = region {
                        let r = doc.regions.get(rn).ok_or_else(|| ContractError::UnknownRegion(rn.clone()))?;
                        let b = element_bbox(element);
                        if b.min_x < r.min_x - 1e-6 || b.min_y < r.min_y - 1e-6
                            || b.max_x > r.max_x + 1e-6 || b.max_y > r.max_y + 1e-6 {
                            return Err(ContractError::OutsideRegion { region: rn.clone(),
                                object: format!("{}@({:.1},{:.1})", element.kind(), b.min_x, b.min_y) });
                        }
                    }
                    let id = doc.alloc_id();
                    doc.objects.insert(id, SceneObject {
                        id, element: element.clone(), source_strokes: Vec::new(), origin: *origin,
                        confidence: *confidence, locked: *locked, layer: layer.clone(),
                        explanation: explanation.clone(),
                        paint: paint.clone(), z_order: *z_order,
                        supersedes: supersedes.clone(),
                        slot_overrides: HashMap::new(),
                    });
                }
                Command::Viewport { bbox } => {
                    if !(bbox.max_x > bbox.min_x && bbox.max_y > bbox.min_y)
                        || ![bbox.min_x, bbox.min_y, bbox.max_x, bbox.max_y].iter().all(|v| v.is_finite()) {
                        return Err(ContractError::NonFinite);
                    }
                    doc.viewport = Some(*bbox);
                }
                Command::Object { id, action } => {
                    let o = doc.objects.get(id).ok_or(ContractError::UnknownObject(*id))?.clone();
                    // 锁定闸：已有对象默认不动，除显式解锁外全部拒绝
                    if o.locked && !matches!(action, ObjectAction::Lock { locked: false }) {
                        return Err(ContractError::ObjectLocked(*id));
                    }
                    match action {
                        ObjectAction::Transform { dx, dy, scale } => {
                            if !dx.is_finite() || !dy.is_finite() || !scale.is_finite() || *scale <= 0.0 { return Err(ContractError::NonFinite); }
                            let e = transform(&o.element, *dx, *dy, *scale);
                            doc.objects.get_mut(id).unwrap().element = e;
                        }
                        ObjectAction::Update { patch } => {
                            check_finite(patch)?;
                            doc.objects.get_mut(id).unwrap().element = (**patch).clone();
                        }
                        ObjectAction::Duplicate { dx, dy } => {
                            let e = transform(&o.element, *dx, *dy, 1.0);
                            let nid = doc.alloc_id();
                            let mut n = o.clone(); n.id = nid; n.element = e; n.locked = false;
                            doc.objects.insert(nid, n);
                        }
                        ObjectAction::Delete => { doc.objects.remove(id); }
                        ObjectAction::Lock { locked } => { doc.objects.get_mut(id).unwrap().locked = *locked; }
                        ObjectAction::Rename { label } => {
                            let e = &mut doc.objects.get_mut(id).unwrap().element;
                            if let Element::SemanticInstance { label: l, .. } = e { *l = label.clone(); }
                            doc.objects.get_mut(id).unwrap().explanation = format!("用户指定：{}", label);
                        }
                        ObjectAction::OverrideSlot { slot, patch } => {
                            if slot.is_empty() { return Err(ContractError::Parse("slot 名为空".into())); }
                            check_finite(patch)?;
                            doc.objects.get_mut(id).unwrap().slot_overrides.insert(slot.clone(), (**patch).clone());
                        }
                        ObjectAction::SetPaint { paint } => {
                            doc.objects.get_mut(id).unwrap().paint = paint.clone();
                        }
                    }
                }
                Command::Region { action, name, bbox } => {
                    if name.is_empty() { return Err(ContractError::Parse("区域名为空".into())); }
                    if !(bbox.max_x > bbox.min_x && bbox.max_y > bbox.min_y)
                        || ![bbox.min_x, bbox.min_y, bbox.max_x, bbox.max_y].iter().all(|v| v.is_finite()) {
                        return Err(ContractError::NonFinite);
                    }
                    match action {
                        RegionAction::Add => {
                            if doc.regions.contains_key(name) { return Err(ContractError::AlreadyExists(name.clone())); }
                            doc.regions.insert(name.clone(), *bbox);
                        }
                        RegionAction::Delete => {
                            if doc.regions.remove(name).is_none() { return Err(ContractError::UnknownRegion(name.clone())); }
                        }
                    }
                }
                Command::Param { name, value, min, max, unit } => {
                    if !value.is_finite() || min > max { return Err(ContractError::NonFinite); }
                    if *value < *min || *value > *max {
                        return Err(ContractError::BadRange { name: name.clone(), v: *value });
                    }
                    if !unit.is_empty() && unit.len() > 16 {
                        return Err(ContractError::Parse("单位过长".into()));
                    }
                    doc.parameters.params.insert(name.clone(), (*value, *min, *max, unit.clone()));
                }
                Command::ReplaceRegion { region, layer } => {
                    if !doc.regions.contains_key(region) { return Err(ContractError::UnknownRegion(region.clone())); }
                    if !doc.layers.contains(layer) { return Err(ContractError::UnknownLayer(layer.clone())); }
                    if doc.hidden_layers.contains(layer) { return Err(ContractError::Parse("隐藏参考层不可写入".into())); }
                    // 只清程序化生成物，用户/种子图元一律不动
                    doc.objects.retain(|_, o| !(o.layer == *layer
                        && o.explanation.starts_with("程序化局部生成")));
                }
                Command::Layer { action } => match action {
                    LayerAction::Add { name, role } => {
                        if name.is_empty() { return Err(ContractError::Parse("层名为空".into())); }
                        if doc.layers.contains(name) { return Err(ContractError::AlreadyExists(name.clone())); }
                        doc.layers.push(name.clone());
                        if let Some(r) = role { doc.layer_roles.insert(name.clone(), *r); }
                    }
                    LayerAction::Rename { from, to } => {
                        if !doc.layers.contains(from) { return Err(ContractError::UnknownLayer(from.clone())); }
                        if doc.layers.contains(to) { return Err(ContractError::AlreadyExists(to.clone())); }
                        for l in &mut doc.layers { if l == from { *l = to.clone(); } }
                        for l in &mut doc.hidden_layers { if l == from { *l = to.clone(); } }
                        if let Some(r) = doc.layer_roles.remove(from) { doc.layer_roles.insert(to.clone(), r); }
                        for o in doc.objects.values_mut() { if o.layer == *from { o.layer = to.clone(); } }
                    }
                    LayerAction::Delete { name } => {
                        if name == "default" || !doc.layers.contains(name) { return Err(ContractError::UnknownLayer(name.clone())); }
                        if doc.objects.values().any(|o| o.layer == *name) { return Err(ContractError::Parse("层非空".into())); }
                        doc.layers.retain(|l| l != name);
                        doc.hidden_layers.retain(|l| l != name);
                        doc.layer_roles.remove(name);
                    }
                    LayerAction::Hide { name, hidden } => {
                        if !doc.layers.contains(name) { return Err(ContractError::UnknownLayer(name.clone())); }
                        doc.hidden_layers.retain(|l| l != name);
                        if *hidden { doc.hidden_layers.push(name.clone()); }
                    }
                },
            }
        }
        if dry { /* 临时副本，调用方负责丢弃 */ }
        Ok(())
    }
}

fn element_bbox(e: &Element) -> ink_core::BBox {
    let mut b = ink_core::BBox { min_x: f64::MAX, min_y: f64::MAX, max_x: f64::MIN, max_y: f64::MIN };
    let mut add = |x: f64, y: f64| {
        b.min_x = b.min_x.min(x); b.min_y = b.min_y.min(y);
        b.max_x = b.max_x.max(x); b.max_y = b.max_y.max(y);
    };
    match e {
        Element::Line { from, to } => { add(from.0, from.1); add(to.0, to.1); }
        Element::Rect { corners } => for c in corners { add(c.0, c.1); },
        Element::Triangle { vertices } => for v in vertices { add(v.0, v.1); },
        Element::Polyline { points } => for p in points { add(p.0, p.1); },
        Element::CubicPath { d, .. } => {
            let cb = ink_core::cubic_path_bbox(d);
            add(cb.min_x, cb.min_y); add(cb.max_x, cb.max_y);
        }
        Element::Ellipse { center, semi_major, semi_minor, .. } => {
            add(center.0 - semi_major, center.1 - semi_minor);
            add(center.0 + semi_major, center.1 + semi_minor);
        }
        Element::Text { content, x, y, size, .. } => { add(*x, *y - size); add(*x + ink_core::text_width(content, *size), *y); }
        Element::SemanticInstance { bbox, .. } => {
            add(bbox.min_x, bbox.min_y); add(bbox.max_x, bbox.max_y);
        }
    }
    b
}

fn check_finite(e: &Element) -> Result<(), ContractError> {
    let ok = match e {
        Element::Line { from, to } => all_f(&[from.0, from.1, to.0, to.1]),
        Element::Rect { corners } => corners.iter().all(|c| all_f(&[c.0, c.1])),
        Element::Ellipse { center, semi_major, semi_minor, rotation } =>
            all_f(&[center.0, center.1, *semi_major, *semi_minor, *rotation]) && *semi_major > 0.0 && *semi_minor > 0.0,
        Element::Triangle { vertices } => vertices.iter().all(|v| all_f(&[v.0, v.1])),
        Element::Polyline { points } => points.iter().all(|p| all_f(&[p.0, p.1])),
        Element::CubicPath { d, .. } => {
            let pts = ink_core::cubic_path_points(d);
            !pts.is_empty() && pts.iter().all(|&(x, y)| x.is_finite() && y.is_finite())
        }
        Element::Text { x, y, size, .. } => all_f(&[*x, *y, *size]) && *size > 0.0,
        Element::SemanticInstance { bbox, .. } =>
            all_f(&[bbox.min_x, bbox.min_y, bbox.max_x, bbox.max_y]) && bbox.max_x >= bbox.min_x && bbox.max_y >= bbox.min_y,
    };
    if ok { Ok(()) } else { Err(ContractError::NonFinite) }
}
fn all_f(v: &[f64]) -> bool { v.iter().all(|x| x.is_finite()) }

fn transform(e: &Element, dx: f64, dy: f64, scale: f64) -> Element {
    let t = |p: (f64, f64)| (p.0 * scale + dx, p.1 * scale + dy);
    match e {
        Element::Line { from, to } => Element::Line { from: t(*from), to: t(*to) },
        Element::Rect { corners } => Element::Rect { corners: corners.map(t) },
        Element::Ellipse { center, semi_major, semi_minor, rotation } =>
            Element::Ellipse { center: t(*center), semi_major: semi_major * scale, semi_minor: semi_minor * scale, rotation: *rotation },
        Element::Triangle { vertices } => Element::Triangle { vertices: vertices.map(t) },
        Element::Polyline { points } => Element::Polyline { points: points.iter().map(|&p| t(p)).collect() },
        Element::CubicPath { d, closed } => Element::CubicPath {
            d: ink_core::transform_path_d(d, dx, dy, scale),
            closed: *closed,
        },
        Element::Text { content, x, y, size } =>
            Element::Text { content: content.clone(), x: x * scale + dx, y: y * scale + dy, size: size * scale },
        Element::SemanticInstance { label, bbox, locked } => Element::SemanticInstance {
            label: label.clone(),
            bbox: ink_core::BBox {
                min_x: bbox.min_x * scale + dx, min_y: bbox.min_y * scale + dy,
                max_x: bbox.max_x * scale + dx, max_y: bbox.max_y * scale + dy,
            }, locked: *locked,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn batch(cmds: &str) -> String {
        format!(r#"{{"request_id":"r1","revision":0,"commands":{}}}"#, cmds)
    }
    #[test]
    fn atomic_rollback_on_bad_range() {
        let mut d = Document::new();
        let ex = Executor { actor: "geometric".into() };
        let b = Batch::from_json(&batch(r#"[
            {"op":"add_object","shape":"line","from":[0,0],"to":[10,0],"origin":"geometric"},
            {"op":"param","name":"d","value":999,"min":0,"max":10,"unit":"mm"}
        ]"#)).unwrap();
        assert!(ex.apply(&mut d, &b).is_err());
        assert_eq!(d.revision, 0);
        assert!(d.objects.is_empty(), "批次必须全有或全无");
        assert!(d.parameters.params.is_empty());
    }
    #[test]
    fn idempotent_and_undo() {
        let mut d = Document::new();
        let ex = Executor { actor: "geometric".into() };
        let b = Batch::from_json(&batch(r#"[{"op":"add_object","shape":"line","from":[0,0],"to":[10,0]}]"#)).unwrap();
        let r = ex.apply(&mut d, &b).unwrap();
        assert_eq!(r.revision, 1);
        assert!(ex.apply(&mut d, &b).is_err(), "重复 requestId 应被拒绝");
        assert!(d.undo());
        assert_eq!(d.revision, 0);
        assert!(d.objects.is_empty());
    }
    #[test]
    fn locked_object_is_untouchable() {
        let mut d = Document::new();
        let ex = Executor { actor: "geometric".into() };
        ex.apply(&mut d, &Batch::from_json(&batch(
            r#"[{"op":"add_object","shape":"semantic_instance","label":"兔子","bbox":{"min_x":0,"min_y":0,"max_x":10,"max_y":10},"locked":true}]"#)).unwrap()).unwrap();
        let b = Batch::from_json(&format!(r#"{{"request_id":"r2","revision":1,"commands":[{{"op":"object","id":1,"action":"transform","dx":5,"dy":0}}]}}"#)).unwrap();
        assert_eq!(ex.apply(&mut d, &b), Err(ContractError::ObjectLocked(1)));
    }
    #[test]
    fn region_masks_local_refinement() {
        let mut d = Document::new();
        let ex = Executor { actor: "geometric".into() };
        ex.apply(&mut d, &Batch::from_json(&batch(
            r#"[{"op":"region","action":"add","name":"背景区","bbox":{"min_x":200,"min_y":10,"max_x":500,"max_y":300}}]"#)).unwrap()).unwrap();
        assert!(d.regions.contains_key("背景区"));
        // 落在区域内：通过
        let ok = Batch::from_json(r#"{"request_id":"r2","revision":1,"commands":[
            {"op":"add_object","shape":"semantic_instance","label":"大山","bbox":{"min_x":220,"min_y":20,"max_x":300,"max_y":120},"region":"背景区","origin":"model_guess","confidence":0.8,"locked":true}]}"#).unwrap();
        assert!(ex.apply(&mut d, &ok).is_ok());
        // 越界：整批拒绝，状态不变
        let bad = Batch::from_json(r#"{"request_id":"r3","revision":2,"commands":[
            {"op":"add_object","shape":"semantic_instance","label":"兔子","bbox":{"min_x":10,"min_y":10,"max_x":60,"max_y":60},"region":"背景区"}]}"#).unwrap();
        assert!(matches!(ex.apply(&mut d, &bad), Err(ContractError::OutsideRegion { .. })));
        assert_eq!(d.revision, 2);
    }
    #[test]
    fn stale_revision_rejected() {
        let mut d = Document::new();
        let ex = Executor { actor: "geometric".into() };
        ex.apply(&mut d, &Batch::from_json(&batch(r#"[{"op":"layer","action":"add","name":"背景"}]"#)).unwrap()).unwrap();
        let b = Batch::from_json(
            r#"{"request_id":"r2","revision":0,"commands":[{"op":"layer","action":"add","name":"前景"}]}"#
        ).unwrap();
        assert_eq!(ex.apply(&mut d, &b).unwrap_err(),
                   ContractError::StaleRevision { expected: 1, got: 0 });
    }
}
