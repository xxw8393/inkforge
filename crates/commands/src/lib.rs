//! commands: 命令词汇表 + 契约校验 + 原子批次执行。
//! 一个批次全有或全无；一个批次 = 一个撤销条目；带 revision 与幂等 requestId。
//! 纯标准库，零模型、零 FFI、零网络。

pub mod compose;
pub use ink_core::json;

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
    /// 语义实例的槽位相对微调（rotate/scale/sx/sy/dx/dy/mirror），写进 label 口令，如 `头部.rotate=5`
    TweakSlot { slot: String, kv: Vec<(String, String)> },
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
    /// 关系构图：声明部件与关系，由约束求解器算坐标，整组作为本批次的一部分落地
    Compose(Box<compose::ComposeSpec>),
    /// 解除持久关系：按部件名（涉及它的全部关系）或按 tag
    Relation { part: Option<String>, tag: Option<String> },
    /// 按全部持久关系（可追加新关系）重新求解列出的已有部件
    Relayout(Box<compose::RelayoutSpec>),
    /// 定义（或同名替换）语义模板：新模板，或用 base 派生、只替换某些槽位
    DefineMotif { def: Box<motifs::MotifDef>, allow_override: bool },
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
            Command::Compose(_) => "compose",
            Command::Relation { .. } => "relation",
            Command::Relayout(_) => "relayout",
            Command::DefineMotif { .. } => "define_motif",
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
    pub notes: Vec<String>, // 给程序作者的诊断（如 compose 欠约束分量）
}

#[derive(Clone, Debug, PartialEq)]
pub enum ContractError {
    EmptyBatch, TooManyCommands, DuplicateRequest, StaleRevision { expected: u64, got: u64 },
    UnknownLayer(String), UnknownObject(Id), ObjectLocked(Id),
    BadRange { name: String, v: f64 }, NonFinite, Parse(String), AlreadyExists(String),
    UnknownRegion(String), OutsideRegion { region: String, object: String },
    /// 关系构图无解：列出无法同时满足的关系
    Unsatisfiable(String),
    /// 批次结束时持久关系被破坏：列出被破坏关系的 tag（须先 relation delete 或用 relayout）
    RelationBroken(String),
}

impl std::fmt::Display for ContractError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", self)?;
        if let ContractError::AlreadyExists(_) = self {
            write!(f, "：名字已被占用且是不同的图形；同名同模板重新声明会原地重新摆放，换图形请换个名字或先 delete 旧对象")?;
        }
        if let ContractError::ObjectLocked(_) = self {
            write!(f, "：该对象已锁定（用户原有内容），不能删改移动；只改本次意图新建的对象，原有对象可以当作 on 的承托面")?;
        }
        Ok(())
    }
}
impl std::error::Error for ContractError {}

// ---------- JSON → Command ----------

pub(crate) fn pt(j: &J) -> Result<(f64, f64), String> {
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

pub(crate) fn parse_paint(j: &J) -> Result<Paint, String> {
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

pub(crate) fn element(j: &J) -> Result<Element, String> {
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
                "override_slot" => {
                    let slot: String = j.get("slot").and_then(|x| x.str()).ok_or_else(|| ContractError::Parse("缺 slot".into()))?.into();
                    let patch = j.get("patch").ok_or_else(|| ContractError::Parse("缺 patch".into()))?;
                    match tweak_kv(patch) {
                        Some(kv) if patch.get("shape").is_none() => ObjectAction::TweakSlot { slot, kv },
                        _ => ObjectAction::OverrideSlot { slot, patch: Box::new(element(patch).map_err(|e| ContractError::Parse(format!(
                            "override_slot：{}（patch 要么是含 shape 的完整图形，要么是相对量 {{rotate,scale,sx,sy,dx,dy,move,mirror}}）", e)))?) },
                    }
                }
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
        "compose" => Ok(Command::Compose(Box::new(compose::parse(j)?))),
        "relation" => {
            let a = j.get("action").and_then(|x| x.str()).unwrap_or("delete");
            if a != "delete" { return Err(ContractError::Parse(format!("未知 relation action {}", a))); }
            let s = |k: &str| j.get(k).and_then(|x| x.str()).map(|s| s.to_string());
            let (part, tag) = (s("part"), s("tag"));
            if part.is_none() && tag.is_none() { return Err(ContractError::Parse("relation delete 需 part 或 tag".into())); }
            Ok(Command::Relation { part, tag })
        }
        "relayout" => Ok(Command::Relayout(Box::new(compose::parse_relayout(j)?))),
        "define_motif" => {
            let body = j.get("motif").unwrap_or(j);
            let def = motifs::MotifDef::from_j(body).map_err(|e| ContractError::Parse(format!("define_motif：{}", e)))?;
            Ok(Command::DefineMotif { def: Box::new(def), allow_override: j.get("override").and_then(|x| x.bool()).unwrap_or(false) })
        }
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
        self.run(&mut tmp, b, true).map(|_| ())
    }

    /// 原子提交：失败则完整回滚，revision 与审计都不变。
    pub fn apply(&self, doc: &mut Document, b: &Batch) -> Result<BatchReport, ContractError> {
        self.validate(doc, b)?;
        let before = doc.snapshot();
        let mut changed = Vec::new();
        let mut explanation = Vec::new();
        // 已经验证过，这里再跑一次（确定性，结果相同）
        let notes = match self.run(doc, b, false) {
            Ok(n) => n,
            Err(e) => { doc.restore(&before); return Err(e); }
        };
        for c in &b.commands {
            explanation.push(c.op().to_string());
            if let Command::AddObject { origin: Origin::ModelGuess, .. } = c { /* 来源标记保留在对象上 */ }
        }
        for id in doc.objects.keys() { if !before.objects.contains_key(id) { changed.push(*id); } }
        changed.sort_unstable();
        let escalated = doc.objects.values().any(|o| o.origin == Origin::ModelGuess);
        let action = format!("{} commands", b.commands.len());
        doc.commit(before, &b.request_id, &action, &self.actor);
        Ok(BatchReport { revision: doc.revision, changed_objects: changed, explanation, escalated, notes })
    }

    fn run(&self, doc: &mut Document, b: &Batch, dry: bool) -> Result<Vec<String>, ContractError> {
        // 模板注册表是进程级资产：预演（dry）或批次失败都要把本批次的注册撤回
        let mut guard = MotifGuard { saved: Vec::new(), keep: false };
        let out = self.run_inner(doc, b, &mut guard);
        guard.keep = out.is_ok() && !dry;
        out
    }

    fn run_inner(&self, doc: &mut Document, b: &Batch, guard: &mut MotifGuard) -> Result<Vec<String>, ContractError> {
        let mut notes = Vec::new();
        let existing: std::collections::HashSet<Id> = doc.objects.keys().copied().collect();
        for c in &b.commands {
            match c {
                Command::AddObject { element, layer, region, origin, confidence, explanation, locked, paint, z_order, supersedes } => {
                    add_object(doc, NewObject {
                        element: element.clone(), layer, region: region.as_deref(), region_box: None, origin: *origin,
                        confidence: *confidence, explanation: explanation.clone(), locked: *locked,
                        paint: paint.clone(), z_order: *z_order, supersedes: supersedes.clone(),
                    })?;
                }
                Command::Compose(spec) => {
                    let lowered = compose::lower(doc, spec)?;
                    if !lowered.superseded.is_empty() {
                        doc.relations.retain(|r| !lowered.superseded.contains(&r.tag));
                        notes.push(format!("compose：重新声明或同类新关系取代旧关系 {}", lowered.superseded.join("、")));
                    }
                    for p in lowered.placed {
                        if let Some(id) = p.existing {
                            if let Some(rn) = spec.region.as_deref() {
                                let r = doc.regions.get(rn).ok_or_else(|| ContractError::UnknownRegion(rn.to_string()))?;
                                let b = p.visual;
                                if outside(&b, r) {
                                    return Err(ContractError::OutsideRegion { region: rn.to_string(),
                                        object: format!("{}@({:.1},{:.1})", p.element.kind(), b.min_x, b.min_y) });
                                }
                            }
                            check_finite(&p.element)?;
                            let o = doc.objects.get_mut(&id).unwrap();
                            o.element = p.element;
                            if p.restack { o.z_order = p.z_order; }
                            if p.paint.is_some() { o.paint = p.paint; }
                            notes.push(format!("compose：{} 已存在且是同一模板，按新关系重新摆放（不新建）", p.name));
                            continue;
                        }
                        let src = spec.parts.iter().find(|q| q.name == p.name);
                        let id = add_object(doc, NewObject {
                            element: p.element, layer: &p.layer, region: spec.region.as_deref(), region_box: Some(p.visual),
                            origin: src.and_then(|q| q.origin).unwrap_or(spec.origin),
                            confidence: src.and_then(|q| q.confidence).unwrap_or(spec.confidence),
                            explanation: p.explanation, locked: p.locked, paint: p.paint, z_order: p.z_order,
                            supersedes: src.map(|q| q.supersedes.clone()).unwrap_or_default(),
                        })?;
                        if let (Some(q), Some(o)) = (src, doc.objects.get_mut(&id)) { o.source_strokes = q.source_strokes.clone(); }
                        doc.names.insert(p.name, id);
                    }
                    let rev = doc.revision;
                    for (tag, json) in &lowered.records {
                        doc.relations.push(ink_core::RelationRecord { tag: format!("{}@{}", tag, rev), json: json.clone() });
                    }
                    notes.push(lowered.note);
                }
                Command::Relation { part, tag } => {
                    let before = doc.relations.len();
                    // tag 可省略落地时追加的 @revision 后缀
                    let tag_hit = |r: &ink_core::RelationRecord, t: &str| r.tag == t || r.tag.strip_prefix(t).is_some_and(|rest| rest.starts_with('@'));
                    doc.relations.retain(|r| {
                        let hit = part.as_deref().map(|p| compose::mentions(r, p)).unwrap_or(true)
                            && tag.as_deref().map(|t| tag_hit(r, t)).unwrap_or(true);
                        !hit
                    });
                    if doc.relations.len() == before {
                        let have: Vec<&str> = doc.relations.iter().map(|r| r.tag.as_str()).take(12).collect();
                        return Err(ContractError::Parse(format!("无匹配关系（现有持久关系：{}；被拒批次里的关系从未保存，不用删除）",
                            if have.is_empty() { "无".to_string() } else { have.join("、") })));
                    }
                    notes.push(format!("relation: 解除 {} 条", before - doc.relations.len()));
                }
                Command::Relayout(spec) => notes.push(compose::relayout(doc, spec)?),
                Command::DefineMotif { def, allow_override } => {
                    let name = def.name.clone();
                    if motifs::is_builtin(&name) && !allow_override {
                        return Err(ContractError::Parse(format!("define_motif：{} 与内置模板同名；要改某个部位请用 base 派生新名字，确需覆盖加 \"override\":true", name)));
                    }
                    if !guard.saved.iter().any(|(n, _)| n == &name) { guard.saved.push((name.clone(), motifs::user_def(&name))); }
                    let mut def = (**def).clone();
                    let new_fill = def.parts.len() + def.delta.add.len() + def.delta.replace.iter().map(|(_, l)| l.len()).sum::<usize>() > 0;
                    if new_fill && !def.auto_shade && !motifs::has_overlays(&def) {
                        def.auto_shade = true;
                        notes.push(format!("define_motif：{} 没画明暗叠层，已自动补暗部与高光（\"auto_shade\":true；自己画 shade/light 叠层即关闭）", name));
                    }
                    let def = &def;
                    motifs::register(def.clone()).map_err(|e| ContractError::Parse(format!("define_motif：{}", e)))?;
                    let bad = motifs::unknown_transform_slots(&name);
                    if !bad.is_empty() { return Err(ContractError::Parse(format!("define_motif：{}", bad))); }
                    doc.motif_defs.retain(|(n, _)| n != &name);
                    doc.motif_defs.push((name.clone(), def.to_json()));
                    let r = motifs::resolve(&name).expect("刚注册的模板可解析");
                    let mut slots: Vec<&str> = Vec::new();
                    for p in &r.parts { if let Some(s) = p.part.slot.as_deref() { if !slots.contains(&s) { slots.push(s); } } }
                    notes.push(format!("define_motif：{}（{} 部件，槽位 [{}]，姿态 [{}]）", name, r.parts.len(), slots.join(","),
                        r.poses.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>().join(",")));
                    for w in motifs::lint(&name) { notes.push(format!("模板自检：{}", w)); }
                    if let Some(sp) = &def.spec {
                        if let Some(rows) = motifs::check_spec(&name, sp) { notes.push(format!("规格卡：{}", motifs::spec_report(&name, sp.tol, &rows))); }
                    }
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
                        ObjectAction::TweakSlot { slot, kv } => {
                            let o = doc.objects.get_mut(id).unwrap();
                            let Element::SemanticInstance { label, .. } = &mut o.element else {
                                return Err(ContractError::Parse(format!("override_slot 相对微调只适用于语义模板实例（对象 {} 不是）", id)));
                            };
                            let kv: Vec<(String, String)> = kv.iter().map(|(k, v)| (format!("{}.{}", slot, k), v.clone())).collect();
                            let next = set_label_params(label, &kv);
                            let bad = motifs::check_params(&next);
                            if !bad.is_empty() { return Err(ContractError::Parse(format!("override_slot：{}", bad.join("；")))); }
                            notes.push(format!("override_slot：对象 {} 槽位微调写进口令 → {}", id, next));
                            *label = next;
                            compose::follow_grips(doc, *id);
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
        let mut missing: Vec<String> = doc.objects.values()
            .filter(|o| !existing.contains(&o.id))
            .filter_map(|o| match &o.element { Element::SemanticInstance { label, .. } if motifs::is_placeholder(label) => Some(label.clone()), _ => None })
            .collect();
        missing.sort();
        missing.dedup();
        if !missing.is_empty() {
            notes.push(format!("无模板（画成虚线占位）：{}；用 define_motif 画出模板（或 base 派生已有模板）后自动替换", missing.join("、")));
        }
        let mut param_notes: Vec<String> = doc.objects.values()
            .filter(|o| !existing.contains(&o.id))
            .filter_map(|o| match &o.element { Element::SemanticInstance { label, .. } => Some(motifs::check_params(label)), _ => None })
            .flatten().collect();
        param_notes.sort();
        param_notes.dedup();
        notes.extend(param_notes.into_iter().map(|n| format!("模板参数：{}", n)));
        if !doc.relations.is_empty() {
            let (broken, dropped) = compose::check_relations(doc)?;
            if !broken.is_empty() { return Err(ContractError::RelationBroken(broken.join("; "))); }
            if !dropped.is_empty() { notes.push(format!("关系随对象删除失效：{}", dropped.join(","))); }
        }
        Ok(notes)
    }
}

struct MotifGuard { saved: Vec<(String, Option<motifs::MotifDef>)>, keep: bool }

impl Drop for MotifGuard {
    fn drop(&mut self) {
        if self.keep { return; }
        for (name, prev) in self.saved.drain(..).rev() { motifs::restore_user(&name, prev); }
    }
}

struct NewObject<'a> {
    element: Element,
    layer: &'a str,
    region: Option<&'a str>,
    /// 区域检查用的范围；缺省取几何包围盒
    region_box: Option<ink_core::BBox>,
    origin: Origin,
    confidence: f32,
    explanation: String,
    locked: bool,
    paint: Option<Paint>,
    z_order: i32,
    supersedes: Vec<Id>,
}

/// override_slot 的相对量 patch → 口令键值；没有任何相对量键时返回 None（按完整图形解析）。
fn tweak_kv(p: &J) -> Option<Vec<(String, String)>> {
    let mut kv = Vec::new();
    for k in ["rotate", "scale", "sx", "sy", "dx", "dy"] {
        if let Some(v) = p.get(k).and_then(|x| x.num()) { kv.push((k.to_string(), fmt_num(v))); }
    }
    if let Some(m) = p.get("move").and_then(|x| x.arr()).filter(|a| a.len() == 2) {
        for (k, v) in ["dx", "dy"].iter().zip(m) { if let Some(v) = v.num() { kv.push((k.to_string(), fmt_num(v))); } }
    }
    if let Some(b) = p.get("mirror").and_then(|x| x.bool()) { kv.push(("mirror".into(), b.to_string())); }
    (!kv.is_empty()).then_some(kv)
}

fn fmt_num(v: f64) -> String { let s = format!("{:.4}", v); s.trim_end_matches('0').trim_end_matches('.').to_string() }

/// 改写 label 口令：同名键覆盖，其余保留；`毛驴(facing=left)` + head.rotate=5 → `毛驴(facing=left, head.rotate=5)`。
fn set_label_params(label: &str, kv: &[(String, String)]) -> String {
    let open = label.find(['(', '（']);
    let (base, inner) = match open {
        Some(i) => {
            let rest = &label[i + label[i..].chars().next().unwrap().len_utf8()..];
            (&label[..i], rest.trim_end_matches([')', '）']))
        }
        None => (label, ""),
    };
    let mut items: Vec<String> = inner.split([',', '，']).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
    for (k, v) in kv {
        items.retain(|it| it.split(['=', '＝']).next().map(str::trim) != Some(k.as_str()));
        items.push(format!("{}={}", k, v));
    }
    if items.is_empty() { base.trim().to_string() } else { format!("{}({})", base.trim(), items.join(", ")) }
}

/// 区域闸：容差 0.01 像素——关系求解有 ~1e-4 的残差，贴着区域边线摆放（on 区域 / inside）不能判越界。
fn outside(b: &ink_core::BBox, r: &ink_core::BBox) -> bool {
    const EPS: f64 = 1e-2;
    b.min_x < r.min_x - EPS || b.min_y < r.min_y - EPS || b.max_x > r.max_x + EPS || b.max_y > r.max_y + EPS
}

fn add_object(doc: &mut Document, o: NewObject) -> Result<Id, ContractError> {
    if !doc.layers.iter().any(|l| l == o.layer) { return Err(ContractError::UnknownLayer(o.layer.to_string())); }
    // 参考层只读：写入必须显式 show，杜绝局部生成悄悄把山/树画进草稿层
    if doc.hidden_layers.iter().any(|l| l == o.layer) { return Err(ContractError::Parse("隐藏参考层不可写入".into())); }
    check_finite(&o.element)?;
    if !(0.0..=1.0).contains(&o.confidence) { return Err(ContractError::NonFinite); }
    if let Some(rn) = o.region {
        let r = doc.regions.get(rn).ok_or_else(|| ContractError::UnknownRegion(rn.to_string()))?;
        let b = o.region_box.unwrap_or_else(|| element_bbox(&o.element));
        if outside(&b, r) {
            return Err(ContractError::OutsideRegion { region: rn.to_string(),
                object: format!("{}@({:.1},{:.1})", o.element.kind(), b.min_x, b.min_y) });
        }
    }
    let id = doc.alloc_id();
    doc.objects.insert(id, SceneObject {
        id, element: o.element, source_strokes: Vec::new(), origin: o.origin,
        confidence: o.confidence, locked: o.locked, layer: o.layer.to_string(),
        explanation: o.explanation, paint: o.paint, z_order: o.z_order,
        supersedes: o.supersedes, slot_overrides: HashMap::new(),
    });
    Ok(id)
}

pub(crate) fn element_bbox(e: &Element) -> ink_core::BBox {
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

pub(crate) fn check_finite(e: &Element) -> Result<(), ContractError> {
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
    fn apply_json(ex: &Executor, d: &mut Document, req: &str, cmds: &str) -> Result<BatchReport, ContractError> {
        let b = Batch::from_json(&format!(r#"{{"request_id":"{}","revision":{},"commands":{}}}"#, req, d.revision, cmds)).unwrap();
        ex.apply(d, &b)
    }
    fn bbox_of(d: &Document, name: &str) -> ink_core::BBox {
        compose::visual_bbox(&d.objects[&d.object_by_name(name).expect(name)].element)
    }
    fn near(a: f64, b: f64) -> bool { (a - b).abs() < 1e-2 }

    #[test]
    fn compose_solves_grounding_scale_and_order() {
        let mut d = Document::new();
        let ex = Executor { actor: "model".into() };
        apply_json(&ex, &mut d, "c1", r#"[
            {"op":"viewport","bbox":[0,0,960,640]},
            {"op":"layer","action":"add","name":"主体","role":"foreground"},
            {"op":"compose","layer":"主体","origin":"model_guess","confidence":0.8,
             "parts":[
               {"name":"地面","shape":"line","h":0},
               {"name":"毛驴","shape":"motif","label":"毛驴","h":200},
               {"name":"阿里巴巴","shape":"motif","label":"阿里巴巴"},
               {"name":"标题","shape":"text","content":"芝麻开门","h":32}
             ],
             "relations":[
               {"rel":"inside","a":"地面","b":"canvas"},
               {"rel":"set","a":"地面","prop":"bottom","value":560},
               {"rel":"set","a":"地面","prop":"left","value":40},
               {"rel":"set","a":"地面","prop":"right","value":920},
               {"rel":"on","a":"毛驴","b":"地面"},
               {"rel":"on","a":"阿里巴巴","b":"地面"},
               {"rel":"ratio","a":"阿里巴巴","prop":"h","b":"毛驴","k":1.1},
               {"rel":"left_of","a":"阿里巴巴","b":"毛驴","gap":30},
               {"rel":"center_in","a":"毛驴","b":"canvas","axis":"x"},
               {"rel":"center_in","a":"标题","b":"canvas","axis":"x"},
               {"rel":"set","a":"标题","prop":"top","value":40},
               {"rel":"front","a":"阿里巴巴","b":"毛驴"}
             ]}
        ]"#).unwrap();
        let donkey = bbox_of(&d, "毛驴");
        let man = bbox_of(&d, "阿里巴巴");
        assert!(near(donkey.max_y, 560.0) && near(man.max_y, 560.0), "画出来的脚都接地：{:?} {:?}", donkey, man);
        assert!(near(donkey.height(), 200.0));
        assert!(near(man.height(), 220.0), "画出来的人高 = 1.1 × 画出来的驴高：{:?}", man);
        assert!(near(man.max_x + 30.0, donkey.min_x));
        assert!(near((donkey.min_x + donkey.max_x) / 2.0, 480.0));
        let title = bbox_of(&d, "标题");
        assert!(near(title.min_y, 40.0) && near(title.height(), 32.0) && near((title.min_x + title.max_x) / 2.0, 480.0));
        let z = |n: &str| d.objects[&d.object_by_name(n).unwrap()].z_order;
        assert!(z("阿里巴巴") > z("毛驴"), "front 关系决定遮挡顺序");
        assert_eq!(d.objects[&d.object_by_name("毛驴").unwrap()].origin, Origin::ModelGuess);
        assert_eq!(d.revision, 1);
        assert!(d.undo());
        assert!(d.object_by_name("毛驴").is_none() && d.names.is_empty(), "撤销同时回退部件名");
    }

    #[test]
    fn compose_conflict_rejects_whole_batch_with_tags() {
        let mut d = Document::new();
        let ex = Executor { actor: "model".into() };
        let r = apply_json(&ex, &mut d, "c1", r#"[
            {"op":"viewport","bbox":[0,0,100,100]},
            {"op":"compose","parts":[{"name":"箱","w":300}],
             "relations":[{"rel":"inside","a":"箱","b":"canvas"}]}
        ]"#);
        match r {
            Err(ContractError::Unsatisfiable(msg)) => assert!(msg.contains("箱"), "{}", msg),
            other => panic!("应拒绝：{:?}", other.map(|r| r.notes)),
        }
        assert_eq!(d.revision, 0);
        assert!(d.viewport.is_none() && d.objects.is_empty(), "整批回滚");
    }

    #[test]
    fn compose_references_existing_parts_and_reports_free_axes() {
        let mut d = Document::new();
        let ex = Executor { actor: "model".into() };
        apply_json(&ex, &mut d, "c1", r#"[
            {"op":"compose","parts":[{"name":"身","shape":"ellipse","hint":[100,100,300,200]}],
             "relations":[{"rel":"set","a":"身","prop":"left","value":100},{"rel":"set","a":"身","prop":"top","value":100},
                          {"rel":"set","a":"身","prop":"w","value":200},{"rel":"set","a":"身","prop":"h","value":100}]}
        ]"#).unwrap();
        let r = apply_json(&ex, &mut d, "c2", r#"[
            {"op":"compose","parts":[{"name":"头","shape":"ellipse","w":60,"h":50}],
             "relations":[{"rel":"attach","a":"头","a_at":[0,0.5],"b":"身","b_at":[1,0.2],"offset":[-10,0]}]},
            {"op":"compose","parts":[{"name":"尾巴","shape":"path","d":"M 1 0 C 0.6 0.2 0.3 0.7 0 1","hint":[40,90,90,160]}],
             "relations":[{"rel":"attach","a":"尾巴","a_at":[1,0],"b":"身","b_at":[0,0.3]}]}
        ]"#).unwrap();
        let head = bbox_of(&d, "头");
        assert!(near(head.min_x, 290.0) && near(head.min_y, 95.0), "{:?}", head);
        let tail = bbox_of(&d, "尾巴");
        assert!(near(tail.max_x, 100.0) && near(tail.min_y, 130.0), "{:?}", tail);
        assert!(near(tail.width(), 50.0) && near(tail.height(), 70.0), "欠约束时保持 hint 尺寸：{:?}", tail);
        assert!(r.notes.iter().any(|n| n.contains("尾巴.w")), "{:?}", r.notes);
        let dup = apply_json(&ex, &mut d, "c3", r#"[{"op":"compose","parts":[{"name":"头"}]}]"#);
        let e = dup.unwrap_err();
        assert_eq!(e, ContractError::AlreadyExists("头".into()));
        assert!(e.to_string().starts_with("AlreadyExists(\"头\")") && e.to_string().contains("不同的图形"));
        // 同名同图形重新声明 = 按新关系原地重新摆放，不新建、不报 AlreadyExists
        let n = d.objects.len();
        let r = apply_json(&ex, &mut d, "c4", r#"[{"op":"compose","parts":[{"name":"头","shape":"ellipse","w":60,"h":50}],
            "relations":[{"rel":"attach","a":"头","a_at":[1,0.5],"b":"身","b_at":[0,0.2]}]}]"#).unwrap();
        assert_eq!(d.objects.len(), n);
        let head = bbox_of(&d, "头");
        assert!(near(head.max_x, 100.0) && near(head.min_y, 95.0), "{:?}", head);
        assert!(r.notes.iter().any(|m| m.contains("重新摆放")), "{:?}", r.notes);
    }

    #[test]
    fn compose_on_region_stands_inside_and_unnamed_objects_are_referable_by_label_id() {
        let mut d = Document::new();
        let ex = Executor { actor: "model".into() };
        apply_json(&ex, &mut d, "s", r#"[{"op":"layer","action":"add","name":"背景"},
            {"op":"region","action":"add","name":"背景区","bbox":{"min_x":200,"min_y":150,"max_x":700,"max_y":500}},
            {"op":"add_object","shape":"rect","corners":[[0,0],[40,0],[40,30],[0,30]],"layer":"背景","origin":"geometric","confidence":1,"locked":false,"explanation":"无名"}]"#).unwrap();
        // 模型把区域当地面：站在区域底边并落在区域内，而不是被放到区域顶边外
        apply_json(&ex, &mut d, "c", r#"[{"op":"compose","layer":"背景","region":"背景区","parts":[{"name":"骆驼","shape":"motif","label":"毛驴","h":120}],
            "relations":[{"rel":"on","a":"骆驼","b":"背景区"}]}]"#).unwrap();
        let b = compose::visual_bbox(&d.objects[&id_of(&d, "骆驼")].element);
        assert!(near(b.max_y, 500.0) && b.min_x >= 200.0 - 1e-6 && b.max_x <= 700.0 + 1e-6, "{:?}", b);
        // 状态摘要里的无名对象用 label#id 引用（critic 也这么点名）
        let rid = *d.objects.keys().min().unwrap();
        let r = apply_json(&ex, &mut d, "m", &format!(r#"[{{"op":"relayout","parts":["rect#{}"],"relations":[{{"rel":"on","a":"rect#{}","b":"背景区"}}]}}]"#, rid, rid)).unwrap();
        assert!(near(compose::visual_bbox(&d.objects[&rid].element).max_y, 500.0), "{:?}", r.notes);
        // ratio 里重复的 prop 键：第二个当作 b_prop
        apply_json(&ex, &mut d, "v", r#"[{"op":"viewport","bbox":[0,0,960,640]}]"#).unwrap();
        // 先解除旧的 h 约束（tag 省略 @revision 后缀），再按画布宽重设高度
        apply_json(&ex, &mut d, "q", r#"[{"op":"relation","action":"delete","tag":"骆驼.h"},
            {"op":"relayout","parts":["骆驼"],"relations":[{"rel":"ratio","a":"骆驼","prop":"h","b":"canvas","prop":"w","k":0.25}]}]"#).unwrap();
        let b = compose::visual_bbox(&d.objects[&id_of(&d, "骆驼")].element);
        assert!(near(b.height(), 240.0), "h = 0.25 × canvas.w：{:?}", b);
    }

    #[test]
    fn override_slot_accepts_relative_tweaks_on_motif_instances() {
        // 真实本地模型 deliver 被拒的写法：patch 只给相对量，没有 shape
        let mut d = Document::new();
        let ex = Executor { actor: "model".into() };
        apply_json(&ex, &mut d, "a", r#"[{"op":"add_object","shape":"semantic_instance","label":"毛驴(facing=left, head.rotate=9)","bbox":{"min_x":0,"min_y":0,"max_x":100,"max_y":100},"layer":"default","origin":"model_guess","confidence":0.9,"locked":false,"explanation":"驴"}]"#).unwrap();
        let id = *d.objects.keys().max().unwrap();
        let r = apply_json(&ex, &mut d, "t", &format!(r#"[{{"op":"object","id":{},"action":"override_slot","slot":"head","patch":{{"rotate":5,"scale":1.02}}}}]"#, id)).unwrap();
        let Element::SemanticInstance { label, .. } = &d.objects[&id].element else { panic!() };
        assert_eq!(label, "毛驴(facing=left, head.rotate=5, head.scale=1.02)", "{:?}", r.notes);
        let e = apply_json(&ex, &mut d, "x", &format!(r#"[{{"op":"object","id":{},"action":"override_slot","slot":"翅膀","patch":{{"rotate":5}}}}]"#, id)).unwrap_err();
        assert!(e.to_string().contains("翅膀"), "槽位写错要报：{}", e);
        let e = Batch::from_json(&format!(r#"{{"request_id":"y","revision":{},"commands":[{{"op":"object","id":{},"action":"override_slot","slot":"head","patch":{{"color":"red"}}}}]}}"#, d.revision, id)).unwrap_err();
        assert!(e.to_string().contains("相对量"), "既不是图形也不是相对量：{}", e);
    }

    #[test]
    fn compose_on_region_edge_tolerates_solver_residual() {
        // 真实本地模型 deliver 被拒的原程序：贴着区域左边线摆放，求解残差 ~1e-4 不能判成越界
        let mut d = Document::new();
        let ex = Executor { actor: "model".into() };
        apply_json(&ex, &mut d, "s", r#"[{"op":"region","action":"add","name":"背景区","bbox":{"min_x":200,"min_y":150,"max_x":700,"max_y":500}}]"#).unwrap();
        apply_json(&ex, &mut d, "c", r#"[{"op":"compose","layer":"default","region":"背景区","parts":[
            {"name":"阿里巴巴","shape":"motif","label":"阿里巴巴","hint":[300,150,400,500]},
            {"name":"马","shape":"motif","label":"毛驴","hint":[400,150,500,500]},
            {"name":"骆驼","shape":"motif","label":"大盗","hint":[500,150,600,500]}],
            "relations":[{"rel":"on","a":"阿里巴巴","b":"背景区"},{"rel":"on","a":"马","b":"背景区"},{"rel":"on","a":"骆驼","b":"背景区"},
            {"rel":"true_scale","items":["阿里巴巴","马","骆驼"]},
            {"rel":"left_of","a":"阿里巴巴","b":"马","min_gap":10},{"rel":"left_of","a":"马","b":"骆驼","min_gap":10}]}]"#).unwrap();
        for n in ["阿里巴巴", "马", "骆驼"] {
            let b = compose::visual_bbox(&d.objects[&id_of(&d, n)].element);
            assert!(b.min_x >= 200.0 - 0.01 && b.max_x <= 700.0 + 0.01 && (b.max_y - 500.0).abs() < 0.01, "{} {:?}", n, b);
        }
    }

    #[test]
    fn compose_true_scale_sizes_by_nominal_height_and_rejects_unknown_heights() {
        let mut d = Document::new();
        let ex = Executor { actor: "model".into() };
        apply_json(&ex, &mut d, "v", r#"[{"op":"viewport","bbox":[0,0,960,640]}]"#).unwrap();
        apply_json(&ex, &mut d, "c", r#"[{"op":"compose","parts":[
            {"name":"人","shape":"motif","label":"阿里巴巴","h":185},
            {"name":"驴","shape":"motif","label":"毛驴"},
            {"name":"孩子","shape":"motif","label":"阿里巴巴(身高=1.1)"}],
            "relations":[{"rel":"true_scale","items":["人","驴","孩子"]},{"rel":"distribute","items":["人","驴","孩子"],"axis":"x"}]}]"#).unwrap();
        let h = |d: &Document, n: &str| compose::visual_bbox(&d.objects[&id_of(d, n)].element).height();
        let h0 = |n: &str| h(&d, n);
        assert!(near(h0("人"), 185.0) && near(h0("驴"), 170.0) && near(h0("孩子"), 110.0), "{} {} {}", h0("人"), h0("驴"), h0("孩子"));
        // 已有对象也可加入同一比例尺
        apply_json(&ex, &mut d, "r", r#"[{"op":"relayout","parts":["驴"],"relations":[{"rel":"true_scale","items":["孩子","驴"]}]}]"#).unwrap();
        assert!(near(h(&d, "驴"), 170.0));
        let e = apply_json(&ex, &mut d, "x", r#"[{"op":"compose","parts":[{"name":"日","shape":"motif","label":"太阳"}],
            "relations":[{"rel":"true_scale","items":["人","日"]}]}]"#).unwrap_err();
        assert!(e.to_string().contains("没有标称身高"), "{}", e);
    }

    #[test]
    fn new_relation_on_same_pair_and_axis_supersedes_the_old_one() {
        let mut d = Document::new();
        let ex = Executor { actor: "model".into() };
        apply_json(&ex, &mut d, "v", r#"[{"op":"viewport","bbox":[0,0,960,640]},
            {"op":"region","action":"add","name":"背景区","bbox":{"min_x":200,"min_y":150,"max_x":700,"max_y":500}}]"#).unwrap();
        apply_json(&ex, &mut d, "c", r#"[{"op":"compose","region":"背景区","parts":[
            {"name":"阿里巴巴","shape":"motif","label":"阿里巴巴"},{"name":"马","shape":"motif","label":"毛驴(身高=2.25)"},{"name":"骆驼","shape":"motif","label":"毛驴(身高=2.3)"}],
            "relations":[{"rel":"true_scale","items":["阿里巴巴","马","骆驼"]},
              {"rel":"on","a":"阿里巴巴","b":"背景区"},{"rel":"on","a":"马","b":"背景区"},{"rel":"on","a":"骆驼","b":"背景区"},
              {"rel":"right_of","a":"马","b":"阿里巴巴","min_gap":20},{"rel":"right_of","a":"骆驼","b":"马","min_gap":20}]}]"#).unwrap();
        // 真实模型（dv6）下一轮原样：relayout 把马换到骆驼右边，旧的 right_of(骆驼,马) 不能把整批拒掉
        let r = apply_json(&ex, &mut d, "r", r#"[{"op":"relayout","parts":["阿里巴巴","马","骆驼"],"relations":[
            {"rel":"on","a":"阿里巴巴","b":"背景区"},{"rel":"on","a":"马","b":"背景区"},{"rel":"on","a":"骆驼","b":"背景区"},
            {"rel":"true_scale","items":["阿里巴巴","马","骆驼"]},
            {"rel":"left_of","a":"阿里巴巴","b":"马","min_gap":10},{"rel":"right_of","a":"马","b":"骆驼","min_gap":15}]}]"#).unwrap();
        let x = |n: &str| compose::visual_bbox(&d.objects[&id_of(&d, n)].element);
        assert!(x("马").min_x >= x("骆驼").max_x + 15.0 - 1e-3, "马已在骆驼右边：{:?} {:?}", x("马"), x("骆驼"));
        assert!(r.notes.iter().any(|n| n.contains("新关系取代同类旧关系") && n.contains("right_of(骆驼,马)")), "{:?}", r.notes);
        assert!(!d.relations.iter().any(|rec| rec.tag.starts_with("right_of(骆驼,马)")), "旧关系已删除");
        assert_eq!(d.relations.iter().filter(|rec| rec.json.contains("true_scale")).count(), 1, "同一件事只留一条");
        // 不同方向族不算同一件事：纵向 above 不会取代 on，冲突照样拒绝
        let e = apply_json(&ex, &mut d, "r2", r#"[{"op":"relayout","parts":["阿里巴巴"],"relations":[{"rel":"above","a":"阿里巴巴","b":"马","min_gap":0}]}]"#);
        assert!(e.is_err(), "on(阿里巴巴,背景区) 仍生效");
        assert!(d.relations.iter().any(|rec| rec.tag.starts_with("left_of(阿里巴巴,马)")));
    }

    #[test]
    fn compose_true_scale_without_h_takes_largest_size_that_fits_the_region() {
        let setup = || {
            let mut d = Document::new();
            let ex = Executor { actor: "model".into() };
            apply_json(&ex, &mut d, "v", r#"[{"op":"viewport","bbox":[0,0,960,640]},
                {"op":"region","action":"add","name":"背景区","bbox":{"min_x":200,"min_y":150,"max_x":700,"max_y":500}}]"#).unwrap();
            (d, ex)
        };
        // 真实模型（dv4 rev5）原样程序：只有 hint，没有 h
        let program = |h: &str| format!(r#"[{{"op":"compose","region":"背景区","parts":[
            {{"name":"人","shape":"motif","label":"阿里巴巴","hint":[250,300,350,450]{h}}},
            {{"name":"驴","shape":"motif","label":"毛驴","hint":[350,300,450,450]}},
            {{"name":"大驴","shape":"motif","label":"毛驴(身高=2.3)","hint":[450,300,550,450]}}],
            "relations":[{{"rel":"true_scale","items":["人","驴","大驴"]}},
              {{"rel":"on","a":"人","b":"背景区"}},{{"rel":"on","a":"驴","b":"背景区"}},{{"rel":"on","a":"大驴","b":"背景区"}},
              {{"rel":"right_of","a":"驴","b":"人","min_gap":20}},{{"rel":"right_of","a":"大驴","b":"驴","min_gap":20}}]}}]"#);
        let (mut d, ex) = setup();
        let r = apply_json(&ex, &mut d, "c", &program("")).unwrap();
        let b = |d: &Document, n: &str| compose::visual_bbox(&d.objects[&id_of(d, n)].element);
        let big = b(&d, "大驴");
        assert!(big.height() > 150.0 + 5.0, "比 hint 的 150 大：{:?}", big);
        assert!(big.height() <= 0.75 * 350.0 + 1e-6);
        assert!(near(b(&d, "人").height() / big.height(), 1.85 / 2.3), "比例照旧");
        assert!(b(&d, "人").min_x >= 200.0 - 1e-2 && big.max_x <= 700.0 + 1e-2 && near(big.max_y, 500.0), "仍在区域内、站在底边：{:?}", big);
        assert!(r.notes.iter().any(|n| n.contains("true_scale 组没给 h") && n.contains("区域 背景区")), "{:?}", r.notes);
        // 再放大就塞不下：宽度是瓶颈，取的是可行最大值
        let wide = big.height() * 1.05;
        let (mut d2, _) = setup();
        let e = apply_json(&ex, &mut d2, "c", &program(&format!(r#","h":{}"#, wide * 1.85 / 2.3)));
        assert!(e.is_err(), "大 5% 应不可满足");

        // 组里任一部件写了 h，就按它来，不再补默认
        let (mut d3, _) = setup();
        let r3 = apply_json(&ex, &mut d3, "c", &program(r#","h":100"#)).unwrap();
        assert!(near(b(&d3, "人").height(), 100.0));
        assert!(!r3.notes.iter().any(|n| n.contains("true_scale 组没给 h")), "{:?}", r3.notes);
    }

    const CAMEL: &str = r##"{"op":"define_motif","name":"测试骆驼","match":["测试骆驼"],"fit":"contain","class":"character","faces":"right",
        "palette":{"primary":"#c8a165"},
        "parts":[{"ellipse":[0.5,0.978,0.4,0.02],"ink":"shadow","line":false},
                 {"d":"M 0.2 0.5 C 0.3 0.3 0.6 0.3 0.75 0.5 L 0.72 0.95 L 0.66 0.95 L 0.64 0.62 L 0.32 0.62 L 0.3 0.95 L 0.24 0.95 Z","slot":"body"},
                 {"d":"M 0.7 0.45 C 0.8 0.3 0.85 0.2 0.9 0.15 L 0.95 0.2 C 0.9 0.3 0.85 0.4 0.78 0.52 Z","slot":"neck"}]}"##;

    #[test]
    fn define_motif_then_compose_with_it_in_one_batch() {
        let mut d = Document::new();
        let ex = Executor { actor: "model".into() };
        let r = apply_json(&ex, &mut d, "m1", &format!(r#"[{},
            {{"op":"compose","parts":[{{"name":"骆驼甲","shape":"motif","label":"测试骆驼","params":{{"facing":"left"}},"h":120,"hint":[0,0,200,120]}}],
              "relations":[{{"rel":"set","a":"骆驼甲","prop":"left","value":10}},{{"rel":"set","a":"骆驼甲","prop":"top","value":10}}]}}]"#, CAMEL)).unwrap();
        assert!(r.notes.iter().any(|n| n.starts_with("define_motif：测试骆驼（6 部件，槽位 [body,neck]")), "3 部件 + 自动明暗叠层：{:?}", r.notes);
        assert!(!r.notes.iter().any(|n| n.contains("无模板")), "{:?}", r.notes);
        assert_eq!(d.motif_defs.len(), 1);
        let id = d.object_by_name("骆驼甲").unwrap();
        let Element::SemanticInstance { label, .. } = &d.objects[&id].element else { panic!() };
        assert_eq!(label, "测试骆驼(facing=left)", "compose params 并入 label");
        assert!(!motifs::is_placeholder(label));
        let b = compose::visual_bbox(&d.objects[&id].element);
        assert!((b.height() - 120.0).abs() < 1e-3 && (b.min_x - 10.0).abs() < 1e-3, "按实际画出范围求解：{:?}", b);
    }

    #[test]
    fn failed_batch_rolls_back_motif_registry() {
        let mut d = Document::new();
        let ex = Executor { actor: "model".into() };
        let def = CAMEL.replace("测试骆驼", "回滚骆驼");
        let e = apply_json(&ex, &mut d, "m1", &format!(r#"[{},
            {{"op":"add_object","shape":"semantic_instance","label":"回滚骆驼","bbox":{{"min_x":0,"min_y":0,"max_x":10,"max_y":10}},"layer":"不存在"}}]"#, def));
        assert!(e.is_err());
        assert!(motifs::is_placeholder("回滚骆驼"), "失败批次不得在模板库里留下定义");
        assert!(d.motif_defs.is_empty());
        apply_json(&ex, &mut d, "m2", &format!("[{}]", def)).unwrap();
        assert!(!motifs::is_placeholder("回滚骆驼"), "预演之后真正提交仍要注册");
    }

    #[test]
    fn define_motif_guards_builtins_and_derives_by_slot() {
        let mut d = Document::new();
        let ex = Executor { actor: "model".into() };
        let e = apply_json(&ex, &mut d, "m1", r#"[{"op":"define_motif","name":"毛驴","parts":[{"d":"M 0 0 L 1 1 L 0 1 Z"}]}]"#).unwrap_err();
        assert!(format!("{:?}", e).contains("与内置模板同名"), "{:?}", e);
        let r = apply_json(&ex, &mut d, "m2", r#"[{"op":"define_motif","name":"测试戴帽阿里巴巴","base":"阿里巴巴",
            "replace":{"turban":[{"d":"M 0.42 0.18 C 0.42 0.08 0.58 0.08 0.58 0.18 Z","ink":"accent"}]}}]"#).unwrap();
        let (base, derived) = (motifs::resolve("阿里巴巴").unwrap(), motifs::resolve("测试戴帽阿里巴巴").unwrap());
        let attached = base.parts.iter().filter(|p| p.of.as_deref() == Some("turban")).count();
        assert!(attached > 0);
        let auto = derived.parts.iter().filter(|p| p.of.as_deref() == Some("turban")).count();
        assert!(auto >= 1 && r.notes.iter().any(|n| n.contains("已自动补")), "新画的帽子没有叠层 → 自动补：{:?}", r.notes);
        assert_eq!(base.parts.len() - attached + auto, derived.parts.len(), "替换槽位连同附属细节一起换掉：{:?}", r.notes);
        let i = base.parts.iter().position(|p| p.part.slot.as_deref() == Some("turban")).unwrap();
        assert_ne!(base.parts[i], derived.parts[i]);
        assert_eq!(derived.parts[i].part.slot.as_deref(), Some("turban"));
        assert_eq!(derived.poses.len(), base.poses.len(), "派生模板继承姿态");
    }

    #[test]
    fn unknown_label_is_reported_as_missing_template() {
        let mut d = Document::new();
        let ex = Executor { actor: "model".into() };
        let r = apply_json(&ex, &mut d, "m1", r#"[{"op":"add_object","shape":"semantic_instance","label":"测试不存在的神兽",
            "bbox":{"min_x":0,"min_y":0,"max_x":10,"max_y":10},"layer":"default"}]"#).unwrap();
        assert!(r.notes.iter().any(|n| n.contains("无模板") && n.contains("测试不存在的神兽") && n.contains("define_motif")), "{:?}", r.notes);
    }

    #[test]
    fn unknown_part_error_lists_referenceable_names_once() {
        let mut d = Document::new();
        let ex = Executor { actor: "model".into() };
        let e = apply_json(&ex, &mut d, "c1", r#"[
            {"op":"layer","action":"add","name":"背景","role":"background"},
            {"op":"region","action":"add","name":"背景区","bbox":{"min_x":200,"min_y":150,"max_x":700,"max_y":500}},
            {"op":"compose","layer":"背景","region":"背景区","parts":[{"name":"新树林","shape":"motif","label":"树林"}],
             "relations":[{"rel":"right_of","a":"新树林","b":"大山","min_gap":30}]}
        ]"#).unwrap_err();
        let msg = format!("{:?}", e);
        assert!(msg.contains("未知部件 大山") && msg.contains("可引用：新树林、背景区"), "{}", msg);
        assert_eq!(msg.matches("背景区").count(), 1, "{}", msg);
    }

    #[test]
    fn compose_region_keeps_parts_inside_mask() {
        let mut d = Document::new();
        let ex = Executor { actor: "model".into() };
        apply_json(&ex, &mut d, "c1", r#"[
            {"op":"layer","action":"add","name":"背景","role":"background"},
            {"op":"region","action":"add","name":"背景区","bbox":{"min_x":200,"min_y":150,"max_x":700,"max_y":500}},
            {"op":"compose","layer":"背景","region":"背景区","parts":[
               {"name":"树林","shape":"motif","hint":[650,100,800,220]}]}
        ]"#).unwrap();
        let b = bbox_of(&d, "树林");
        assert!(b.max_x <= 700.0 + 1e-3 && b.min_y >= 150.0 - 1e-3, "被区域约束推回：{:?}", b);
    }

    #[test]
    fn compose_contain_motif_keeps_intrinsic_aspect() {
        let mut d = Document::new();
        let ex = Executor { actor: "model".into() };
        let r = apply_json(&ex, &mut d, "c1", r#"[
            {"op":"compose","parts":[{"name":"人","shape":"motif","label":"阿里巴巴","aspect":0.45,"h":200}]}
        ]"#);
        match r {
            Err(ContractError::Unsatisfiable(msg)) => assert!(msg.contains("模板固有比例"), "{}", msg),
            other => panic!("等比模板被强行指定比例应拒绝：{:?}", other.map(|r| r.notes)),
        }
        apply_json(&ex, &mut d, "c2", r#"[
            {"op":"compose","parts":[{"name":"人","shape":"motif","label":"阿里巴巴","h":200,"hint":[100,100,200,300]}]}
        ]"#).unwrap();
        let b = bbox_of(&d, "人");
        assert!(near(b.height(), 200.0), "关系约束的就是画出来的高度：{:?}", b);
    }

    fn ground_scene(ex: &Executor, d: &mut Document) {
        apply_json(ex, d, "s1", r#"[
            {"op":"viewport","bbox":[0,0,960,640]},
            {"op":"compose","parts":[
               {"name":"地面","shape":"line"},
               {"name":"毛驴","shape":"motif","label":"毛驴","h":200},
               {"name":"阿里巴巴","shape":"motif","label":"阿里巴巴"}],
             "relations":[
               {"rel":"inside","a":"地面","b":"canvas"},
               {"rel":"set","a":"地面","prop":"bottom","value":560},
               {"rel":"set","a":"地面","prop":"left","value":40},
               {"rel":"set","a":"地面","prop":"right","value":920},
               {"rel":"on","a":"毛驴","b":"地面"},
               {"rel":"on","a":"阿里巴巴","b":"地面"},
               {"rel":"ratio","a":"阿里巴巴","prop":"h","b":"毛驴","k":1.1},
               {"rel":"left_of","a":"阿里巴巴","b":"毛驴","gap":30},
               {"rel":"center_in","a":"毛驴","b":"canvas","axis":"x"}]}
        ]"#).unwrap();
    }
    fn id_of(d: &Document, name: &str) -> Id { d.object_by_name(name).expect(name) }

    #[test]
    fn relation_gate_rejects_breaking_edit_until_released() {
        let mut d = Document::new();
        let ex = Executor { actor: "model".into() };
        ground_scene(&ex, &mut d);
        assert!(!d.relations.is_empty(), "compose 的关系落地后持久化");
        let n_rel = d.relations.len();
        let lift = format!(r#"[{{"op":"object","id":{},"action":"transform","dy":-50}}]"#, id_of(&d, "毛驴"));
        match apply_json(&ex, &mut d, "e1", &lift) {
            Err(ContractError::RelationBroken(msg)) => assert!(msg.contains("on(毛驴,地面)"), "{}", msg),
            other => panic!("把驴抬离地面应被关系闸拒绝：{:?}", other),
        }
        assert_eq!(d.revision, 1);
        assert!(near(bbox_of(&d, "毛驴").max_y, 560.0));

        let none = apply_json(&ex, &mut d, "e2", r#"[{"op":"relation","action":"delete","part":"不存在"}]"#);
        let msg = none.unwrap_err().to_string();
        assert!(msg.contains("无匹配关系") && msg.contains("on(毛驴,地面)#4@0") && msg.contains("从未保存"), "{}", msg);

        let release = format!(r#"[{{"op":"relation","action":"delete","part":"毛驴"}},
            {{"op":"object","id":{},"action":"transform","dy":-50}}]"#, id_of(&d, "毛驴"));
        let r = apply_json(&ex, &mut d, "e3", &release).unwrap();
        assert!(near(bbox_of(&d, "毛驴").max_y, 510.0));
        assert!(d.relations.iter().all(|rec| !compose::mentions(rec, "毛驴")), "{:?}", d.relations);
        assert!(r.notes.iter().any(|n| n.starts_with("relation: 解除")), "{:?}", r.notes);
        assert!(d.undo());
        assert_eq!(d.relations.len(), n_rel, "撤销同时恢复关系");
    }

    #[test]
    fn relayout_moves_dependents_along_stored_relations() {
        let mut d = Document::new();
        let ex = Executor { actor: "model".into() };
        ground_scene(&ex, &mut d);
        let (donkey0, man0) = (bbox_of(&d, "毛驴"), bbox_of(&d, "阿里巴巴"));
        let lower_ground = r#"{"rel":"set","a":"地面","prop":"bottom","value":500}"#;

        let orphan = apply_json(&ex, &mut d, "l2", &format!(
            r#"[{{"op":"relayout","parts":["地面"],"relations":[{}]}}]"#, lower_ground));
        assert!(matches!(orphan, Err(ContractError::Unsatisfiable(ref m)) if m.contains("on(毛驴,地面)")),
                "依赖部件未列入时只读，接地关系不成立：{:?}", orphan);
        assert!(d.relations.iter().any(|r| r.tag == "set(地面)#1@0"), "被拒的批次不删旧关系");

        // 同一对象同一属性重新 set：新的取代旧的，不必先 relation delete
        let r = apply_json(&ex, &mut d, "l3", &format!(
            r#"[{{"op":"relayout","parts":["地面","毛驴","阿里巴巴"],"relations":[{}]}}]"#, lower_ground)).unwrap();
        assert!(r.notes.iter().any(|n| n.contains("新关系取代同类旧关系 set(地面)#1@0")), "{:?}", r.notes);
        assert!(!d.relations.iter().any(|r| r.tag == "set(地面)#1@0"));
        let (donkey, man) = (bbox_of(&d, "毛驴"), bbox_of(&d, "阿里巴巴"));
        assert!(near(bbox_of(&d, "地面").max_y, 500.0));
        assert!(near(donkey.max_y, 500.0) && near(man.max_y, 500.0), "{:?} {:?}", donkey, man);
        assert!(near(donkey.height(), donkey0.height()) && near(man.height(), man0.height()));
        assert!(near(donkey.min_x, donkey0.min_x) && near(man.min_x, man0.min_x));
        assert!(d.relations.iter().any(|r| r.tag.starts_with("set(地面)#0@")), "新关系持久化：{:?}", d.relations);

        let lift = format!(r#"[{{"op":"object","id":{},"action":"transform","dy":-10}}]"#, id_of(&d, "地面"));
        assert!(matches!(apply_json(&ex, &mut d, "l4", &lift), Err(ContractError::RelationBroken(_))),
                "relayout 写入的新关系同样受关系闸保护");
    }

    #[test]
    fn deleting_object_drops_its_relations() {
        let mut d = Document::new();
        let ex = Executor { actor: "model".into() };
        ground_scene(&ex, &mut d);
        let del = format!(r#"[{{"op":"object","id":{},"action":"delete"}}]"#, id_of(&d, "阿里巴巴"));
        let r = apply_json(&ex, &mut d, "d1", &del).unwrap();
        assert!(r.notes.iter().any(|n| n.contains("关系随对象删除失效") && n.contains("on(阿里巴巴,地面)")), "{:?}", r.notes);
        assert!(d.relations.iter().all(|rec| !compose::mentions(rec, "阿里巴巴")));
        assert!(d.relations.iter().any(|rec| compose::mentions(rec, "毛驴")));
    }

    #[test]
    fn path_and_line_parts_satisfy_their_own_relations() {
        let mut d = Document::new();
        let ex = Executor { actor: "model".into() };
        apply_json(&ex, &mut d, "p1", r#"[
            {"op":"compose","parts":[
               {"name":"弧","shape":"path","d":"M 10 50 C 20 0 80 0 90 50","w":200,"h":60},
               {"name":"斜线","shape":"poly","points":[[0,0],[2,1],[4,0]],"w":100,"h":40},
               {"name":"横线","shape":"line","from":[0,0.3],"to":[1,0.3],"w":120}],
             "relations":[
               {"rel":"set","a":"弧","prop":"left","value":100},{"rel":"set","a":"弧","prop":"top","value":100},
               {"rel":"below","a":"斜线","b":"弧","gap":10},{"rel":"below","a":"横线","b":"斜线","gap":10},
               {"rel":"align","items":["弧","斜线","横线"],"edge":"left"}]}
        ]"#).unwrap();
        let arc = bbox_of(&d, "弧");
        assert!(near(arc.min_x, 100.0) && near(arc.width(), 200.0) && near(arc.height(), 60.0), "模板按自身包围盒归一化：{:?}", arc);
        let line = bbox_of(&d, "横线");
        assert!(near(line.height(), 0.0) && near(line.min_y, 220.0), "{:?}", line);
        let bad = apply_json(&ex, &mut d, "p2", r#"[{"op":"compose","parts":[{"name":"竖线","shape":"line","from":[0.5,0],"to":[0.5,1],"w":5}]}]"#);
        assert!(matches!(bad, Err(ContractError::Unsatisfiable(ref m)) if m.contains("模板无宽度")), "{:?}", bad);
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

    #[test]
    fn define_motif_reports_spec_card_deviation_per_keypoint() {
        let mut d = Document::new();
        let ex = Executor { actor: "model".into() };
        let r = apply_json(&ex, &mut d, "s", r##"[{"op":"define_motif","name":"测试卡驼","base":"毛驴","remove":["saddle","mane"],
            "replace":{"body":[{"through":[[0.18,0.47],[0.37,0.28],[0.46,0.36,"",0],[0.56,0.20],[0.76,0.42],[0.70,0.66],[0.25,0.65]]}]},
            "spec":{"tol":0.02,"points":{"body":[[0.37,0.18,"峰1顶"],[0.56,0.20,"峰2顶"]]}}}]"##).unwrap();
        let card: Vec<&String> = r.notes.iter().filter(|n| n.starts_with("规格卡：")).collect();
        assert!(card.len() == 1 && card[0].contains("1/2 点命中") && card[0].contains("峰1顶 (0.37,0.18) 偏 0.09") && card[0].contains("✗"), "{:?}", r.notes);
        assert!(r.notes.iter().any(|n| n.starts_with("模板自检：") && n.contains("规格卡未命中 1/2")), "{:?}", r.notes);
        // 模型没画任何明暗叠层 → 自动补；存档 JSON 里显式带 auto_shade
        assert!(r.notes.iter().any(|n| n.contains("已自动补暗部与高光")), "{:?}", r.notes);
        assert!(d.motif_defs.iter().any(|(n, j)| n == "测试卡驼" && j.contains("\"auto_shade\":true")));
        let r = apply_json(&ex, &mut d, "t", r##"[{"op":"define_motif","name":"测试有影驼","base":"毛驴",
            "replace":{"body":[{"ellipse":[0.47,0.5,0.3,0.15]},{"ellipse":[0.47,0.58,0.25,0.06],"ink":"shade","line":false,"of":"body"}]}}]"##).unwrap();
        assert!(!r.notes.iter().any(|n| n.contains("自动补")), "自己画了叠层就不补：{:?}", r.notes);
    }

    #[test]
    fn define_motif_reports_structural_lint() {
        let mut d = Document::new();
        let ex = Executor { actor: "t".into() };
        let b = Batch::from_json(r##"{"request_id":"lint","revision":0,"commands":[{"op":"define_motif","motif":{"name":"测试散架骆驼","class":"character",
            "parts":[{"d":"M 0.2 0.9 C 0.2 0.8 0.3 0.8 0.3 0.9 Z","slot":"leg"},{"ellipse":[0.5,0.4,0.35,0.25],"slot":"body"}]}}]}"##).unwrap();
        let r = ex.apply(&mut d, &b).unwrap();
        let lint: Vec<&String> = r.notes.iter().filter(|n| n.starts_with("模板自检：")).collect();
        assert_eq!(lint.len(), 2, "{:?}", r.notes);
        assert!(lint[0].contains("leg(间隙") && lint[1].contains("y=0.90"), "{:?}", lint);
    }

    #[test]
    fn instance_params_are_checked_and_transform_slots_validated() {
        let mut d = Document::new();
        let ex = Executor { actor: "t".into() };
        let b = Batch::from_json(r##"{"request_id":"p","revision":0,"commands":[
            {"op":"add_object","shape":"semantic_instance","label":"毛驴(pose=head_down, head.rotate=10)","bbox":{"min_x":0,"min_y":0,"max_x":100,"max_y":100}},
            {"op":"add_object","shape":"semantic_instance","label":"毛驴(wing.rotate=10)","bbox":{"min_x":200,"min_y":0,"max_x":300,"max_y":100}}]}"##).unwrap();
        let r = ex.apply(&mut d, &b).unwrap();
        let p: Vec<&String> = r.notes.iter().filter(|n| n.starts_with("模板参数：")).collect();
        assert_eq!(p.len(), 1, "{:?}", r.notes);
        assert!(p[0].contains("wing"));
        let bad = Batch::from_json(r##"{"request_id":"q","revision":1,"commands":[{"op":"define_motif","motif":{"name":"测试错槽驴","base":"毛驴",
            "transform":{"wing":{"rotate":10}}}}]}"##).unwrap();
        let e = ex.apply(&mut d, &bad).unwrap_err().to_string();
        assert!(e.contains("wing") && e.contains("head"), "{}", e);
        assert!(motifs::user_def("测试错槽驴").is_none(), "失败批次回滚注册表");
    }

    #[test]
    fn compose_concentric_and_snap_use_the_geometric_solver_and_ports() {
        let mut d = Document::new();
        let ex = Executor { actor: "model".into() };
        apply_json(&ex, &mut d, "c", r#"[{"op":"compose","parts":[
            {"name":"外","shape":"ellipse","w":80,"h":80,"hint":[100,100,180,180]},
            {"name":"内","shape":"ellipse","w":30,"h":30,"hint":[140,90,170,120]}],
            "relations":[{"rel":"concentric","a":"内","b":"外"}]}]"#).unwrap();
        let c = |n: &str| {
            let b = compose::visual_bbox(&d.objects[&id_of(&d, n)].element);
            ((b.min_x + b.max_x) / 2.0, (b.min_y + b.max_y) / 2.0)
        };
        let (ax, ay) = c("外");
        let (bx, by) = c("内");
        assert!((ax - bx).hypot(ay - by) < 0.5, "同心：({ax},{ay}) vs ({bx},{by})");

        apply_json(&ex, &mut d, "s", r#"[{"op":"compose","parts":[
            {"name":"法兰","shape":"motif","label":"法兰盘","w":120,"h":120,"hint":[300,200,420,320]},
            {"name":"螺栓","shape":"motif","label":"六角螺栓","h":48,"hint":[10,10,34,58]}],
            "relations":[{"rel":"snap","a":"法兰","a_port":"bolt_0","b":"螺栓","b_port":"shank"}]}]"#).unwrap();
        let pa = compose::port_world(&d, "法兰", "bolt_0").expect("法兰应有 bolt_0 端口");
        let pb = compose::port_world(&d, "螺栓", "shank").expect("螺栓应有 shank 端口");
        assert!((pa.0 - pb.0).hypot(pa.1 - pb.1) < 0.8, "端口重合：{:?} vs {:?}", pa, pb);
    }

    fn hand_point(d: &Document, n: &str, slot: &str) -> (f64, f64) {
        let Element::SemanticInstance { label, bbox, .. } = &d.objects[&id_of(d, n)].element else { panic!() };
        let f = motifs::Frame { x0: bbox.min_x, y0: bbox.min_y, x1: bbox.max_x, y1: bbox.max_y };
        let parts: Vec<motifs::Part> = motifs::motif(label, &f).into_iter().filter(|p| p.slot.as_deref() == Some(slot)).collect();
        assert!(!parts.is_empty(), "{} 没有 {}", label, slot);
        let b = motifs::to_segments(&parts).iter().flat_map(|(a, b)| [*a, *b])
            .fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, (x, y)| [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)]);
        ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0)
    }
    fn draw_pos(d: &Document, n: &str) -> usize {
        let id = id_of(d, n);
        d.visible_objects(ink_core::RenderPurpose::Delivery).iter().position(|o| o.id == id).unwrap()
    }

    #[test]
    fn compose_lead_turns_both_sides_and_keeps_the_rein_within_reach() {
        for (side, rel) in [(1.0, r#"{"rel":"right_of","a":"驴","b":"人","min_gap":120}"#),
                            (-1.0, r#"{"rel":"right_of","a":"人","b":"驴","min_gap":120}"#)] {
            let mut d = Document::new();
            let ex = Executor { actor: "model".into() };
            // 模型原本把驴朝向写反、又拉开间距，且先声明人后声明驴
            let wrong = if side > 0.0 { "right" } else { "left" };
            apply_json(&ex, &mut d, "c", &format!(r#"[{{"op":"viewport","bbox":[0,0,960,640]}},
                {{"op":"compose","parts":[
                 {{"name":"人","shape":"motif","label":"阿里巴巴(pose=walk)","h":185}},
                 {{"name":"驴","shape":"motif","label":"毛驴(facing={wrong},pose=walk)"}}],
                 "relations":[{{"rel":"true_scale","items":["人","驴"]}},{rel},{{"rel":"lead","a":"人","b":"驴"}},
                   {{"rel":"set","a":"人","prop":"bottom","value":500}}]}}]"#)).unwrap();
            let vb = |d: &Document, n: &str| compose::visual_bbox(&d.objects[&id_of(d, n)].element);
            let (me, it) = (vb(&d, "人"), vb(&d, "驴"));
            let (h, r) = (hand_point(&d, "人", "hand_r"), hand_point(&d, "驴", "rein_ring"));
            assert!((h.0 - (me.min_x + me.max_x) / 2.0) * side > 0.3 * me.width(), "伸手朝向驴：{:?} {:?}", h, me);
            assert!(((it.min_x + it.max_x) / 2.0 - r.0) * side > 0.0, "驴头朝向人：{:?} {:?}", r, it);
            let span = (r.0 - h.0) * side;
            assert!(span > 0.0 && span < 0.4 * me.height(), "缰绳够得着：{}", span);
            assert!(near(me.max_y, it.max_y), "站在同一地面");
            assert!(draw_pos(&d, "人") > draw_pos(&d, "驴"), "牵的人在前");
            let Element::SemanticInstance { label, .. } = &d.objects[&id_of(&d, "人")].element else { panic!() };
            assert!(label.contains("walk") && label.contains("lead"), "{}", label);

            apply_json(&ex, &mut d, "r", &format!(r#"[{{"op":"relayout","parts":["人","驴"],"relations":[
                {{"rel":"set","a":"人","prop":"left","value":{}}}]}}]"#, me.min_x + 40.0)).unwrap();
            assert!(near(vb(&d, "驴").min_x - it.min_x, 40.0) || ((hand_point(&d, "驴", "rein_ring").0 - hand_point(&d, "人", "hand_r").0) * side - span).abs() < 1e-1,
                "重排时缰绳约束仍在");
            let far = format!(r#"[{{"op":"object","id":{},"action":"transform","dx":{}}}]"#, id_of(&d, "驴"), 200.0 * side);
            assert!(matches!(apply_json(&ex, &mut d, "f", &far), Err(ContractError::RelationBroken(_))), "不能把驴拖出缰绳范围");
        }
    }

    #[test]
    fn compose_lead_honours_explicit_front_and_rejects_handless_holder() {
        let mut d = Document::new();
        let ex = Executor { actor: "model".into() };
        apply_json(&ex, &mut d, "c", r#"[{"op":"compose","parts":[
            {"name":"人","shape":"motif","label":"阿里巴巴","h":185},{"name":"驴","shape":"motif","label":"毛驴","h":170}],
            "relations":[{"rel":"lead","a":"人","b":"驴"},{"rel":"front","a":"驴","b":"人"}]}]"#).unwrap();
        assert!(draw_pos(&d, "驴") > draw_pos(&d, "人"));
        let e = apply_json(&ex, &mut d, "x", r#"[{"op":"compose","parts":[{"name":"箱","shape":"motif","label":"宝箱"}],
            "relations":[{"rel":"lead","a":"箱","b":"驴"}]}]"#).unwrap_err().to_string();
        assert!(e.contains("没有手"), "{}", e);
    }

    #[test]
    fn compose_hold_attaches_the_prop_to_the_hand() {
        let mut d = Document::new();
        let ex = Executor { actor: "model".into() };
        apply_json(&ex, &mut d, "c", r#"[{"op":"viewport","bbox":[0,0,960,640]},{"op":"compose","parts":[
            {"name":"人","shape":"motif","label":"阿里巴巴","h":300},
            {"name":"杖","shape":"rect","w":6,"h":240,"hint":[50,50,60,300]}],
            "relations":[{"rel":"hold","a":"人","b":"杖","at":[0.5,0.6]},{"rel":"set","a":"人","prop":"cx","value":400}]}]"#).unwrap();
        let check = |d: &Document| {
            let h = hand_point(d, "人", "hand_r");
            let b = compose::visual_bbox(&d.objects[&id_of(d, "杖")].element);
            assert!(near((b.min_x + b.max_x) / 2.0, h.0) && near(b.min_y + 0.6 * b.height(), h.1), "{:?} {:?}", b, h);
        };
        check(&d);
        apply_json(&ex, &mut d, "r", r#"[{"op":"relayout","parts":["人","杖"],"relations":[{"rel":"set","a":"人","prop":"cx","value":500}]}]"#).unwrap();
        check(&d);
    }

    fn render_ops(d: &Document) -> Vec<exporters::ir::DisplayOp> {
        exporters::ir::build_display_list(d, exporters::Theme::Delivery, ink_core::RenderPurpose::Delivery, false)
    }
    /// 各遮挡物在绘制流里最后出现的位置：(目标末笔, 缰绳, 拳心)
    fn stack(d: &Document) -> (usize, Option<usize>, usize) {
        let ops = render_ops(d);
        let (me, it) = (id_of(d, "人"), id_of(d, "物"));
        let (x, y) = hand_point(d, "人", "hand_r");
        let target = ops.iter().rposition(|o| o.id == it).unwrap();
        let rein = ops.iter().rposition(|o| o.label == "缰绳");
        let fist = ops.iter().position(|o| o.id == me && matches!(o.shape, exporters::ir::IrShape::Ellipse { cx, cy, .. }
            if (cx - x).hypot(cy - y) < 1.0)).unwrap();
        (target, rein, fist)
    }

    #[test]
    fn rein_is_drawn_between_anchors_and_tucked_under_the_fist() {
        let scene = |rel: &str, occ: &str| {
            let mut d = Document::new();
            let ex = Executor { actor: "model".into() };
            apply_json(&ex, &mut d, "c", &format!(r#"[{{"op":"compose","parts":[
                {{"name":"人","shape":"motif","label":"阿里巴巴","h":200}},{{"name":"物","shape":"motif","label":"毛驴","h":180}}],
                "relations":[{{"rel":"{rel}","a":"人","b":"物"{occ}}}]}}]"#)).unwrap();
            d
        };
        let mut d = scene("lead", "");
        let ends = |d: &Document| {
            let ops = render_ops(d);
            let exporters::ir::IrShape::Cubic { d: path, .. } = &ops.iter().rfind(|o| o.label == "缰绳").expect("应画出缰绳").shape else { panic!() };
            let n: Vec<f64> = path.split_whitespace().filter_map(|t| t.parse().ok()).collect();
            let (r, h) = (hand_point(d, "物", "rein_ring"), hand_point(d, "人", "hand_r"));
            assert!((n[0] - r.0).hypot(n[1] - r.1) < 0.5 && (n[6] - h.0).hypot(n[7] - h.1) < 0.5, "{}", path);
        };
        ends(&d);
        let (t, r, f) = stack(&d);
        assert!(t < r.unwrap() && r.unwrap() < f, "驴 < 缰绳 < 拳：{:?}", (t, r, f));
        assert_eq!(id_of(&d, "物"), 2);
        apply_json(&Executor { actor: "model".into() }, &mut d, "m", &format!(r#"[{{"op":"object","id":{},"action":"transform","dx":10}}]"#, 2)).unwrap();
        ends(&d);
        let (t, r, f) = stack(&scene("lead", r#","occlusion":"grip""#));
        assert!(t < r.unwrap() && r.unwrap() < f);

        let (t, r, f) = stack(&scene("hold", ""));
        assert!(r.is_none() && t < f, "物夹在身体与拳之间");
        let (t, _, f) = stack(&scene("hold", r#","occlusion":"front""#));
        assert!(f < t, "front：物盖住手");
        let (t, _, f) = stack(&scene("hold", r#","occlusion":"behind""#));
        assert!(t < f);
        apply_json(&Executor { actor: "model".into() }, &mut d, "x", r#"[{"op":"relation","action":"delete","part":"物"}]"#).unwrap();
        assert!(stack(&d).1.is_none(), "解除关系后缰绳消失");
    }
}

#[cfg(test)]
mod act_tests {
    use super::*;
    use exporters::ir::DisplayOp;

    fn run(d: &mut Document, cmds: &str) -> BatchReport {
        let b = Batch::from_json(&format!(r#"{{"request_id":"r{}","revision":{},"commands":[{}]}}"#, d.revision, d.revision, cmds)).unwrap();
        Executor { actor: "t".into() }.apply(d, &b).unwrap_or_else(|e| panic!("{}\n{}", e, cmds))
    }
    fn scene(parts: &[(&str, &str)], rels: &str) -> Document {
        let mut d = Document::new();
        let ps: Vec<String> = parts.iter().enumerate().map(|(i, (n, l))| format!(r#"{{"name":"{}","shape":"motif","label":"{}","hint":[{},300,{},500]}}"#, n, l, 200 + i * 250, 300 + i * 250)).collect();
        run(&mut d, &format!(r#"{{"op":"viewport","bbox":[0,0,1200,800]}},{{"op":"compose","parts":[{}],"relations":[{}]}}"#, ps.join(","), rels));
        d
    }
    fn label(d: &Document, n: &str) -> String {
        let Element::SemanticInstance { label, .. } = &d.objects[&d.object_by_name(n).unwrap()].element else { panic!() };
        label.clone()
    }
    fn vb(d: &Document, n: &str) -> ink_core::BBox { compose::visual_bbox(&d.objects[&d.object_by_name(n).unwrap()].element) }
    fn ops(d: &Document) -> Vec<DisplayOp> { exporters::ir::build_display_list(d, exporters::Theme::Delivery, ink_core::RenderPurpose::Delivery, false) }
    fn pair(rel: &str, b: &str) -> Document { scene(&[("甲", "阿里巴巴"), ("乙", b)], &format!(r#"{{"rel":"{}","a":"甲","b":"乙"}},{{"rel":"set","a":"乙","prop":"cx","value":600}}"#, rel)) }
    fn cx(b: ink_core::BBox) -> f64 { (b.min_x + b.max_x) / 2.0 }

    #[test]
    fn second_hand_poses_and_props_follow_tweaks() {
        let mut d = scene(&[("甲", "阿里巴巴"), ("剑", "长剑"), ("灯", "油灯")], r#"{"rel":"hold","a":"甲","b":"剑"},{"rel":"hold","a":"甲","b":"灯"}"#);
        let check = |d: &Document| {
            let t = motifs::tether::tethers(d);
            assert_eq!(t.len(), 2);
            for x in &t {
                let n = if x.target == d.object_by_name("剑").unwrap() { "剑" } else { "灯" };
                let g = compose::port_world(d, n, "grip").unwrap();
                assert!((g.0 - x.from.0).hypot(g.1 - x.from.1) < 0.5, "{} 握点在手里", n);
            }
            t
        };
        let t = check(&d);
        let body = vb(&d, "甲");
        assert!(t.iter().all(|x| x.from.1 < body.min_y + 0.6 * body.height()), "第二只手也抬起：{}", label(&d, "甲"));
        assert!(vb(&d, "灯").height() < 0.3 * body.height(), "道具按真实大小");
        let id = d.object_by_name("甲").unwrap();
        run(&mut d, &format!(r#"{{"op":"object","id":{},"action":"override_slot","slot":"arm_r","patch":{{"rotate":-30}}}}"#, id));
        let t2 = check(&d);
        assert!((t2[0].from.0 - t[0].from.0).hypot(t2[0].from.1 - t[0].from.1) > 5.0);
    }

    #[test]
    fn people_hold_hands_even_when_posed_by_derivation() {
        motifs::register(motifs::MotifDef::from_json(r#"{"name":"测试向导","base":"阿里巴巴","transform":{"arm_r+hand_r":{"rotate":-70}}}"#).unwrap()).unwrap();
        let d = scene(&[("甲", "阿里巴巴"), ("乙", "测试向导(身高=1.3)")], r#"{"rel":"lead","a":"甲","b":"乙"}"#);
        let t = &motifs::tether::tethers(&d)[0];
        assert!((t.from.0 - t.to.0).hypot(t.from.1 - t.to.1) < 0.5 && t.rein_segments().is_empty());
        assert!((vb(&d, "甲").max_y - vb(&d, "乙").max_y).abs() < 0.1);
        assert!(label(&d, "乙").contains("reach"));
        for side in ["left", "right"] {
            let d = scene(&[("甲", "测试向导"), ("乙", "毛驴")], &format!(r#"{{"rel":"lead","a":"甲","b":"乙","side":"{}"}}"#, side));
            let t = &motifs::tether::tethers(&d)[0];
            let s = if side == "left" { -1.0 } else { 1.0 };
            assert!((t.from.0 - cx(vb(&d, "甲"))) * s > 0.0 && (t.to.0 - t.from.0) * s > 0.0, "{}", label(&d, "甲"));
        }
    }

    #[test]
    fn riding_straddles_the_mount() {
        let mut d = scene(&[("甲", "阿里巴巴"), ("乙", "毛驴")], r#"{"rel":"ride","a":"甲","b":"乙"},{"rel":"on","a":"甲","b":"乙"}"#);
        let (a, b) = (vb(&d, "甲"), vb(&d, "乙"));
        assert!(a.min_y < b.min_y && a.max_y > b.min_y + 0.3 * b.height() && a.max_y < b.max_y);
        let o = ops(&d);
        let (ia, ib) = (d.object_by_name("甲").unwrap(), d.object_by_name("乙").unwrap());
        let mid = o.iter().position(|x| x.id == ib).unwrap();
        assert!(o.iter().position(|x| x.id == ia).unwrap() < mid && o.iter().rposition(|x| x.id == ia).unwrap() > mid, "一腿在前一腿在后");
        assert!(o.iter().any(|x| x.label == "缰绳"));
        run(&mut d, r#"{"op":"relayout","parts":["甲","乙"],"relations":[{"rel":"set","a":"乙","prop":"cx","value":700}]}"#);
        assert!((cx(vb(&d, "甲")) - a.min_x - (cx(vb(&d, "乙")) - b.min_x) - (cx(a) - a.min_x) + (cx(b) - b.min_x)).abs() < 0.5);
    }

    #[test]
    fn sitting_leaning_and_entering() {
        let d = pair("sit_on", "木凳");
        let (a, b) = (vb(&d, "甲"), vb(&d, "乙"));
        assert!(label(&d, "甲").contains("sit") && a.min_y < b.min_y && a.max_y >= b.min_y && cx(b) > a.min_x && cx(b) < a.max_x);
        let d = pair("sit", "岩石");
        assert!(label(&d, "甲").contains("sit"));
        let d = pair("lean_on", "树(height=2.5)");
        let (a, b) = (vb(&d, "甲"), vb(&d, "乙"));
        assert!(label(&d, "甲").contains("lean") && a.min_x < b.max_x && b.min_x < a.max_x && (a.max_y - b.max_y).abs() < 0.1);
        let d = pair("in", "船");
        let (a, b) = (vb(&d, "甲"), vb(&d, "乙"));
        assert!(a.min_x > b.min_x && a.max_x < b.max_x && a.min_y < b.min_y && a.max_y > b.min_y && a.max_y <= b.max_y + 0.1);
        let o = ops(&d);
        assert_eq!(o.last().unwrap().id, d.object_by_name("乙").unwrap(), "船舷挡住下身");
        let d = pair("in", "山洞");
        let (a, b) = (vb(&d, "甲"), vb(&d, "乙"));
        assert!(a.min_x >= b.min_x && a.max_x <= b.max_x && a.min_y > b.min_y && a.max_y <= b.max_y + 0.1);
    }

    #[test]
    fn social_relations_pose_both_sides() {
        for (rel, pa, pb) in [("face", "view=side", ""), ("look_at", "three_quarter", ""), ("point_at", "point", ""), ("hug", "hug", "hug"),
                              ("chase", "run", "run"), ("confront", "fight", "fight"), ("give", "reach", "reach")] {
            for side in ["left", "right"] {
                let d = scene(&[("甲", "阿里巴巴"), ("乙", "大盗")], &format!(r#"{{"rel":"{}","a":"甲","b":"乙","side":"{}"}}"#, rel, side));
                let s = if side == "left" { -1.0 } else { 1.0 };
                let (a, b) = (label(&d, "甲"), label(&d, "乙"));
                assert!(a.contains(pa) && b.contains(pb), "{} {}", a, b);
                assert_eq!(motifs::facing_dir(&a), s, "{}", a);
                if !pb.is_empty() { assert_eq!(motifs::facing_dir(&b), if rel == "chase" { s } else { -s }, "{}", b); }
                if rel == "hug" { let (x, y) = (vb(&d, "甲"), vb(&d, "乙")); assert!((cx(x) - cx(y)).abs() < 0.8 * x.width()); }
                assert!((cx(vb(&d, "乙")) - cx(vb(&d, "甲"))) * s > 0.0, "{} {} {:?} {:?}", a, b, vb(&d, "甲"), vb(&d, "乙"));
            }
        }
        let d = scene(&[("甲", "阿里巴巴"), ("乙", "大盗"), ("袋", "钱袋")], r#"{"rel":"give","a":"甲","b":"乙","item":"袋"}"#);
        let t = motifs::tether::tethers(&d);
        assert!(t.len() == 2 && t.iter().all(|x| x.target == d.object_by_name("袋").unwrap() && (x.from.0 - x.to.0).hypot(x.from.1 - x.to.1) < 0.5));
        let j = ink_core::json::parse(&exporters::scene_json(&d)).unwrap();
        let rs = j.get("relations").and_then(|r| r.arr()).expect("scene.json 存关系");
        assert!(rs.iter().any(|r| r.get("rel").and_then(|x| x.get("rel")).and_then(|x| x.str()) == Some("give")));
        assert!(exporters::scene_json(&d).contains("pose=reach"));
    }
}
