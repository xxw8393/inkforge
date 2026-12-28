//! ink-core: 唯一真源与唯一产物。
//! 纯标准库、纯逻辑，无 UI、无 GPU、无模型。

pub mod json;

use std::collections::HashMap;

pub type Id = u64;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
    pub t: u64,        // 时间戳 ms，强信号，不丢
    pub pressure: f32, // 压感，做笔锋与抖动判定
}

impl Point {
    pub fn new(x: f64, y: f64, t: u64, pressure: f32) -> Self {
        Self { x, y, t, pressure }
    }
    pub fn dist(&self, o: &Point) -> f64 {
        ((self.x - o.x).powi(2) + (self.y - o.y).powi(2)).sqrt()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool { Pen, Finger, Eraser }

#[derive(Clone, Debug)]
pub struct Stroke {
    pub id: Id,
    pub points: Vec<Point>,
    pub tool: Tool,
}

impl Stroke {
    pub fn is_empty(&self) -> bool { self.points.len() < 2 }
    pub fn bbox(&self) -> BBox { BBox::from_points(&self.points) }
    pub fn path_len(&self) -> f64 {
        self.points.windows(2).map(|w| w[0].dist(&w[1])).sum()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BBox { pub min_x: f64, pub min_y: f64, pub max_x: f64, pub max_y: f64 }

impl BBox {
    pub fn from_points(pts: &[Point]) -> Self {
        if pts.is_empty() { return Self::default(); }
        let mut b = BBox { min_x: pts[0].x, min_y: pts[0].y, max_x: pts[0].x, max_y: pts[0].y };
        for p in pts {
            b.min_x = b.min_x.min(p.x); b.min_y = b.min_y.min(p.y);
            b.max_x = b.max_x.max(p.x); b.max_y = b.max_y.max(p.y);
        }
        b
    }
    pub fn union(&self, o: &BBox) -> Self {
        BBox {
            min_x: self.min_x.min(o.min_x), min_y: self.min_y.min(o.min_y),
            max_x: self.max_x.max(o.max_x), max_y: self.max_y.max(o.max_y),
        }
    }
    pub fn width(&self) -> f64 { self.max_x - self.min_x }
    pub fn height(&self) -> f64 { self.max_y - self.min_y }
    pub fn diag(&self) -> f64 { (self.width().powi(2) + self.height().powi(2)).sqrt() }
    pub fn center(&self) -> (f64, f64) {
        ((self.min_x + self.max_x) / 2.0, (self.min_y + self.max_y) / 2.0)
    }
}

/// 来源标记：可证明性的关键，绝不把猜的伪装成算出来的。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin { Geometric, ModelGuess, UserSpecified }

/// 图层语义角色：决定在 Draft/Diagnostic/Delivery 三个视图里的可见性与排序。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayerRole {
    Seed,       // 手绘规整种子 / 空间锚（永不进交付画面）
    Background, // 局部生成背景 / 底衬
    Foreground, // 主体结构 / 角色 / 语义图元
    Annotation, // 标注 / 引线 / 公式 / 标题（置顶）
    Guide,      // 辅助线 / 区域蒙版框（永不进交付画面）
}

impl LayerRole {
    pub fn z_base(self) -> i32 {
        match self {
            LayerRole::Seed => -100,
            LayerRole::Background => 0,
            LayerRole::Foreground => 100,
            LayerRole::Annotation => 200,
            LayerRole::Guide => 300,
        }
    }
    pub fn from_name(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "seed" => Some(LayerRole::Seed),
            "background" | "bg" => Some(LayerRole::Background),
            "foreground" | "fg" | "main" => Some(LayerRole::Foreground),
            "annotation" | "annot" => Some(LayerRole::Annotation),
            "guide" => Some(LayerRole::Guide),
            _ => None,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            LayerRole::Seed => "Seed",
            LayerRole::Background => "Background",
            LayerRole::Foreground => "Foreground",
            LayerRole::Annotation => "Annotation",
            LayerRole::Guide => "Guide",
        }
    }
}

/// 渲染目标：单一过滤入口按用途裁剪图元。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenderPurpose {
    Draft,      // 编辑态：可见层含 Seed 半透明
    Diagnostic, // 审计态：可见层全显（用来源色）
    Delivery,   // 成品态：剔除隐藏层、Seed、Guide 与被 supersede 的旧对象
}

/// 渐变色标
#[derive(Clone, Debug, PartialEq)]
pub struct ColorStop { pub offset: f64, pub color: String }

/// 渐变定义（用户逻辑坐标）
#[derive(Clone, Debug, PartialEq)]
pub enum Gradient {
    Linear { from: (f64, f64), to: (f64, f64), stops: Vec<ColorStop> },
    Radial { center: (f64, f64), radius: f64, stops: Vec<ColorStop> },
}

/// 矢量重复图案
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PatternKind { Hatch, Dots }

impl PatternKind {
    pub fn from_name(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "hatch" => Some(PatternKind::Hatch),
            "dots" => Some(PatternKind::Dots),
            _ => None,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self { PatternKind::Hatch => "hatch", PatternKind::Dots => "dots" }
    }
}

/// 合成混合模式
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlendMode { SourceOver, Multiply, Screen, Overlay }

impl BlendMode {
    pub fn from_name(s: &str) -> Self {
        match s.to_ascii_lowercase().as_str() {
            "multiply" => BlendMode::Multiply,
            "screen" => BlendMode::Screen,
            "overlay" => BlendMode::Overlay,
            _ => BlendMode::SourceOver,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            BlendMode::SourceOver => "source-over",
            BlendMode::Multiply => "multiply",
            BlendMode::Screen => "screen",
            BlendMode::Overlay => "overlay",
        }
    }
}

/// 完整绘制样式通道（填色 / 渐变 / 图案 / 描边 / 虚线 / 合成 / 阴影 / 裁剪）。
#[derive(Clone, Debug, PartialEq)]
pub struct Paint {
    pub fill: Option<String>,
    pub fill_opacity: f32,
    pub gradient: Option<Gradient>,
    pub pattern: Option<PatternKind>,
    pub stroke: Option<String>,
    pub stroke_width: f64,
    pub stroke_dash: Vec<f64>,
    pub composite: BlendMode,
    pub shadow: f32,
    pub clip: Option<BBox>,
}

impl Default for Paint {
    fn default() -> Self {
        Paint {
            fill: None, fill_opacity: 1.0, gradient: None, pattern: None,
            stroke: None, stroke_width: 1.5, stroke_dash: Vec::new(),
            composite: BlendMode::SourceOver, shadow: 0.0, clip: None,
        }
    }
}

/// 解析 `#rgb` / `#rrggbb` / `#rrggbbaa` / `rgb(...)` / `rgba(...)` 为 RGBA8。
pub fn parse_css_color(s: &str) -> Option<[u8; 4]> {
    let s = s.trim();
    if let Some(h) = s.strip_prefix('#') {
        return match h.len() {
            3 => {
                let d = |i| u8::from_str_radix(&h[i..i+1], 16).ok().map(|v| v * 17);
                Some([d(0)?, d(1)?, d(2)?, 255])
            }
            6 => {
                let d = |i| u8::from_str_radix(&h[i..i+2], 16).ok();
                Some([d(0)?, d(2)?, d(4)?, 255])
            }
            8 => {
                let d = |i| u8::from_str_radix(&h[i..i+2], 16).ok();
                Some([d(0)?, d(2)?, d(4)?, d(6)?])
            }
            _ => None,
        };
    }
    if let Some(inner) = s.strip_prefix("rgba(").and_then(|r| r.strip_suffix(')')) {
        let p: Vec<f64> = inner.split(',').filter_map(|x| x.trim().parse().ok()).collect();
        if p.len() == 4 {
            return Some([
                p[0].clamp(0.0, 255.0).round() as u8,
                p[1].clamp(0.0, 255.0).round() as u8,
                p[2].clamp(0.0, 255.0).round() as u8,
                (p[3].clamp(0.0, 1.0) * 255.0).round() as u8,
            ]);
        }
    }
    if let Some(inner) = s.strip_prefix("rgb(").and_then(|r| r.strip_suffix(')')) {
        let p: Vec<f64> = inner.split(',').filter_map(|x| x.trim().parse().ok()).collect();
        if p.len() == 3 {
            return Some([
                p[0].clamp(0.0, 255.0).round() as u8,
                p[1].clamp(0.0, 255.0).round() as u8,
                p[2].clamp(0.0, 255.0).round() as u8,
                255,
            ]);
        }
    }
    None
}

/// 把 `[u8; 4]` 转为 SVG 兼容 `#rrggbb` 与 `[0.0, 1.0]` alpha。
pub fn color_to_hex_alpha(s: &str) -> (String, f32) {
    match parse_css_color(s) {
        Some([r, g, b, a]) => (format!("#{:02x}{:02x}{:02x}", r, g, b), a as f32 / 255.0),
        None => ("#334155".into(), 1.0),
    }
}

/// SVG 子集路径指令（零依赖解析，全后端共用）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PathCmd {
    Move(f64, f64),
    Line(f64, f64),
    Cubic(f64, f64, f64, f64, f64, f64),
    Close,
}

fn fmt_num(v: f64) -> String { format!("{:.4}", v) }

/// Catmull-Rom → SVG 三次贝塞尔路径字符串 `M ... C ... [Z]`（与 canvas.rs `smooth()` 数学完全同构）。
pub fn catmull_rom_to_cubic_d(pts: &[(f64, f64)], tension: f64, closed: bool) -> String {
    if pts.is_empty() { return String::new(); }
    let mut s = format!("M {} {}", fmt_num(pts[0].0), fmt_num(pts[0].1));
    if pts.len() == 1 { return s; }
    if pts.len() == 2 {
        s.push_str(&format!(" L {} {}", fmt_num(pts[1].0), fmt_num(pts[1].1)));
        if closed { s.push_str(" Z"); }
        return s;
    }
    let t3 = tension / 3.0;
    for i in 0..pts.len() - 1 {
        let p0 = pts[i.saturating_sub(1)];
        let p1 = pts[i];
        let p2 = pts[i + 1];
        let p3 = pts[(i + 2).min(pts.len() - 1)];
        let c1x = p1.0 + (p2.0 - p0.0) * t3;
        let c1y = p1.1 + (p2.1 - p0.1) * t3;
        let c2x = p2.0 - (p3.0 - p1.0) * t3;
        let c2y = p2.1 - (p3.1 - p1.1) * t3;
        s.push_str(&format!(" C {} {} {} {} {} {}",
            fmt_num(c1x), fmt_num(c1y), fmt_num(c2x), fmt_num(c2y), fmt_num(p2.0), fmt_num(p2.1)));
    }
    if closed { s.push_str(" Z"); }
    s
}

/// 解析 `M/L/C/Z`（大小写兼容，忽略多余逗号）为 `Vec<PathCmd>`。
pub fn parse_cubic_path(d: &str) -> Vec<PathCmd> {
    let mut tokens: Vec<String> = Vec::new();
    let mut cur = String::new();
    for ch in d.chars() {
        if matches!(ch, 'M' | 'm' | 'L' | 'l' | 'C' | 'c' | 'Z' | 'z') {
            if !cur.is_empty() { tokens.push(std::mem::take(&mut cur)); }
            tokens.push(ch.to_string());
        } else if ch.is_ascii_whitespace() || ch == ',' {
            if !cur.is_empty() { tokens.push(std::mem::take(&mut cur)); }
        } else {
            cur.push(ch);
        }
    }
    if !cur.is_empty() { tokens.push(cur); }

    let mut out = Vec::new();
    let mut i = 0;
    let mut cmd = ' ';
    let mut last = (0.0f64, 0.0f64);
    let mut start = (0.0f64, 0.0f64);
    let num = |toks: &[String], idx: usize| -> Option<f64> { toks.get(idx)?.parse().ok() };
    while i < tokens.len() {
        let t = &tokens[i];
        if t.len() == 1 && matches!(t.as_bytes()[0], b'M'|b'm'|b'L'|b'l'|b'C'|b'c'|b'Z'|b'z') {
            cmd = t.as_bytes()[0] as char;
            i += 1;
            if cmd == 'Z' || cmd == 'z' {
                out.push(PathCmd::Close);
                last = start;
                continue;
            }
        }
        match cmd {
            'M' | 'm' => {
                if let (Some(x), Some(y)) = (num(&tokens, i), num(&tokens, i + 1)) {
                    let p = if cmd == 'm' { (last.0 + x, last.1 + y) } else { (x, y) };
                    out.push(PathCmd::Move(p.0, p.1));
                    last = p; start = p; i += 2;
                    cmd = if cmd == 'm' { 'l' } else { 'L' };
                } else { i += 1; }
            }
            'L' | 'l' => {
                if let (Some(x), Some(y)) = (num(&tokens, i), num(&tokens, i + 1)) {
                    let p = if cmd == 'l' { (last.0 + x, last.1 + y) } else { (x, y) };
                    out.push(PathCmd::Line(p.0, p.1));
                    last = p; i += 2;
                } else { i += 1; }
            }
            'C' | 'c' => {
                if let (Some(x1), Some(y1), Some(x2), Some(y2), Some(x), Some(y)) = (
                    num(&tokens, i), num(&tokens, i + 1), num(&tokens, i + 2),
                    num(&tokens, i + 3), num(&tokens, i + 4), num(&tokens, i + 5),
                ) {
                    let (a, b, c) = if cmd == 'c' {
                        ((last.0 + x1, last.1 + y1), (last.0 + x2, last.1 + y2), (last.0 + x, last.1 + y))
                    } else { ((x1, y1), (x2, y2), (x, y)) };
                    out.push(PathCmd::Cubic(a.0, a.1, b.0, b.1, c.0, c.1));
                    last = c; i += 6;
                } else { i += 1; }
            }
            _ => { i += 1; }
        }
    }
    out
}

pub fn cubic_path_points(d: &str) -> Vec<(f64, f64)> {
    let mut pts = Vec::new();
    for c in parse_cubic_path(d) {
        match c {
            PathCmd::Move(x, y) | PathCmd::Line(x, y) => pts.push((x, y)),
            PathCmd::Cubic(x1, y1, x2, y2, x, y) => {
                pts.push((x1, y1)); pts.push((x2, y2)); pts.push((x, y));
            }
            PathCmd::Close => {}
        }
    }
    pts
}

pub fn cubic_path_bbox(d: &str) -> BBox {
    let pts = cubic_path_points(d);
    if pts.is_empty() { return BBox::default(); }
    let mut b = BBox { min_x: pts[0].0, min_y: pts[0].1, max_x: pts[0].0, max_y: pts[0].1 };
    for (x, y) in pts {
        b.min_x = b.min_x.min(x); b.min_y = b.min_y.min(y);
        b.max_x = b.max_x.max(x); b.max_y = b.max_y.max(y);
    }
    b
}

pub fn transform_path_d(d: &str, dx: f64, dy: f64, scale: f64) -> String {
    map_path_d(d, |x, y| (x * scale + dx, y * scale + dy))
}

/// 逐点映射路径（支持非等比，如归一化 0..1 模板 → 部件包围盒）。
pub fn map_path_d(d: &str, f: impl Fn(f64, f64) -> (f64, f64)) -> String {
    let mut s = Vec::new();
    for c in parse_cubic_path(d) {
        match c {
            PathCmd::Move(x, y) => { let p = f(x, y); s.push(format!("M {} {}", fmt_num(p.0), fmt_num(p.1))) }
            PathCmd::Line(x, y) => { let p = f(x, y); s.push(format!("L {} {}", fmt_num(p.0), fmt_num(p.1))) }
            PathCmd::Cubic(x1, y1, x2, y2, x, y) => {
                let (a, b, c) = (f(x1, y1), f(x2, y2), f(x, y));
                s.push(format!("C {} {} {} {} {} {}",
                    fmt_num(a.0), fmt_num(a.1), fmt_num(b.0), fmt_num(b.1), fmt_num(c.0), fmt_num(c.1)));
            }
            PathCmd::Close => s.push("Z".into()),
        }
    }
    s.join(" ")
}

/// 将解析后的路径展平为折线段（供 DXF / evidence 软件光栅化使用，不改变 IR 真源）。
pub fn flatten_path_cmds(cmds: &[PathCmd], segs_per_curve: usize) -> Vec<((f64, f64), (f64, f64))> {
    let mut out = Vec::new();
    let mut cur = (0.0f64, 0.0f64);
    let mut start = (0.0f64, 0.0f64);
    let n = segs_per_curve.max(1);
    for &c in cmds {
        match c {
            PathCmd::Move(x, y) => { cur = (x, y); start = (x, y); }
            PathCmd::Line(x, y) => { out.push((cur, (x, y))); cur = (x, y); }
            PathCmd::Cubic(x1, y1, x2, y2, x, y) => {
                let p0 = cur;
                let mut prev = p0;
                for i in 1..=n {
                    let t = i as f64 / n as f64;
                    let mt = 1.0 - t;
                    let px = mt*mt*mt*p0.0 + 3.0*mt*mt*t*x1 + 3.0*mt*t*t*x2 + t*t*t*x;
                    let py = mt*mt*mt*p0.1 + 3.0*mt*mt*t*y1 + 3.0*mt*t*t*y2 + t*t*t*y;
                    out.push((prev, (px, py)));
                    prev = (px, py);
                }
                cur = (x, y);
            }
            PathCmd::Close => {
                if (cur.0 - start.0).abs() > 1e-9 || (cur.1 - start.1).abs() > 1e-9 {
                    out.push((cur, start));
                }
                cur = start;
            }
        }
    }
    out
}

/// 规整后的结构化图元。全部是精确坐标，不是像素。
/// 统一文本度量（零依赖）：CJK 全角 1.0em，大写/数字/符号 0.62em，其余 0.48em。
/// 所有 bbox / 视口 / 布局 / 避让共用，杜绝四处各写各的。
pub fn text_width(content: &str, size: f64) -> f64 {
    let em: f64 = content.chars().map(|c| {
        if (c as u32) >= 0x3000 { 1.0 }
        else if c.is_ascii_uppercase() || c.is_ascii_digit() { 0.62 }
        else if c.is_ascii() && !c.is_whitespace() { 0.48 }
        else if c.is_whitespace() { 0.28 }
        else { 0.85 }
    }).sum();
    (em * size).max(size * 2.0)
}

#[derive(Clone, Debug, PartialEq)]
pub enum Element {
    Line { from: (f64, f64), to: (f64, f64) },
    Rect { corners: [(f64, f64); 4] },
    Ellipse { center: (f64, f64), semi_major: f64, semi_minor: f64, rotation: f64 },
    Triangle { vertices: [(f64, f64); 3] },
    Polyline { points: Vec<(f64, f64)> },
    CubicPath { d: String, closed: bool },
    Text { content: String, x: f64, y: f64, size: f64 },
    SemanticInstance { label: String, bbox: BBox, locked: bool },
}

impl Element {
    pub fn kind(&self) -> &'static str {
        match self {
            Element::Line { .. } => "line",
            Element::Rect { .. } => "rect",
            Element::Ellipse { .. } => "ellipse",
            Element::Triangle { .. } => "triangle",
            Element::Polyline { .. } => "polyline",
            Element::CubicPath { .. } => "cubic_path",
            Element::Text { .. } => "text",
            Element::SemanticInstance { .. } => "semantic_instance",
        }
    }
}

#[derive(Clone, Debug)]
pub struct SceneObject {
    pub id: Id,
    pub element: Element,
    pub source_strokes: Vec<Id>,  // 回溯到原始笔迹
    pub origin: Origin,
    pub confidence: f32,
    pub locked: bool,             // 可控性的关键字段
    pub layer: String,
    pub explanation: String,      // 谁、按什么规则做的决定
    pub paint: Option<Paint>,     // 可选显式绘制通道（None 时走 Theme）
    pub z_order: i32,             // 层内顺序
    pub supersedes: Vec<Id>,      // 声明取代的旧对象（如 seed 草稿）
    pub slot_overrides: HashMap<String, Element>, // 语义模板槽位替换
}

#[derive(Clone, Debug)]
pub struct AuditRecord {
    pub revision: u64,
    pub request_id: String,
    pub action: String,
    pub actor: String,
    pub ok: bool,
}

#[derive(Clone, Debug, Default)]
pub struct ParameterTable {
    pub params: HashMap<String, (f64, f64, f64, String)>, // name -> (value, min, max, unit)
}

/// 持久化的构图关系：tag 供报告/解除，json 为关系原文（由 commands::compose 解释）。
#[derive(Clone, Debug, PartialEq)]
pub struct RelationRecord { pub tag: String, pub json: String }

#[derive(Clone, Debug)]
pub struct Document {
    pub ink: HashMap<Id, Stroke>,          // 原始笔迹，永不丢
    pub objects: HashMap<Id, SceneObject>,
    pub layers: Vec<String>,
    pub layer_roles: HashMap<String, LayerRole>,
    pub hidden_layers: Vec<String>,        // 参考层（手绘种子）：作为空间锚保留但不进入最终画面
    pub regions: HashMap<String, BBox>,    // 局部生成/细化的蒙版
    pub viewport: Option<BBox>,            // 显式逻辑视口（如 IR 声明的 900×560）
    pub parameters: ParameterTable,
    pub names: HashMap<String, Id>,        // 关系构图部件名 → 对象 id，供后续批次按名引用
    pub relations: Vec<RelationRecord>,    // 持久关系：每个批次结束时复核，被破坏即拒绝
    pub motif_defs: Vec<(String, String)>, // 本文档定义的语义模板（名字, MotifDef JSON），随文档回放 / 撤销
    pub revision: u64,
    pub history: Vec<DocumentSnapshot>,    // 每个原子批次一个可回退快照
    pub audit: Vec<AuditRecord>,
    pub next_id: Id,
}

#[derive(Clone, Debug)]
pub struct DocumentSnapshot {
    pub objects: HashMap<Id, SceneObject>,
    pub layers: Vec<String>,
    pub layer_roles: HashMap<String, LayerRole>,
    pub hidden_layers: Vec<String>,
    pub regions: HashMap<String, BBox>,
    pub viewport: Option<BBox>,
    pub parameters: ParameterTable,
    pub names: HashMap<String, Id>,
    pub relations: Vec<RelationRecord>,
    pub motif_defs: Vec<(String, String)>,
    pub revision: u64,
}

impl Document {
    pub fn new() -> Self {
        Document {
            ink: HashMap::new(), objects: HashMap::new(),
            layers: vec!["default".into()], layer_roles: HashMap::new(),
            hidden_layers: Vec::new(), regions: HashMap::new(),
            viewport: None,
            parameters: ParameterTable::default(), names: HashMap::new(), relations: Vec::new(), motif_defs: Vec::new(),
            revision: 0, history: Vec::new(), audit: Vec::new(), next_id: 1,
        }
    }
    /// 图层语义角色：优先查显式声明，其次按名称/隐藏状态稳定推断。
    pub fn role_of(&self, layer: &str) -> LayerRole {
        if let Some(&r) = self.layer_roles.get(layer) { return r; }
        if self.hidden_layers.iter().any(|h| h == layer) { return LayerRole::Seed; }
        match layer.to_ascii_lowercase().as_str() {
            "seed" => LayerRole::Seed,
            "bg" | "background" | "背景" | "背景生成" => LayerRole::Background,
            "annot" | "annotation" | "标注" => LayerRole::Annotation,
            "guide" | "辅助" => LayerRole::Guide,
            _ => LayerRole::Foreground,
        }
    }
    /// 唯一可见对象过滤入口：所有渲染/导出后端必须吃这份排序后的列表。
    pub fn visible_objects(&self, purpose: RenderPurpose) -> Vec<&SceneObject> {
        let mut superseded: std::collections::HashSet<Id> = std::collections::HashSet::new();
        if purpose == RenderPurpose::Delivery {
            for o in self.objects.values() {
                if self.hidden_layers.contains(&o.layer) { continue; }
                let role = self.role_of(&o.layer);
                if matches!(role, LayerRole::Seed | LayerRole::Guide) { continue; }
                for &sid in &o.supersedes { superseded.insert(sid); }
            }
        }
        let layer_idx = |name: &str| self.layers.iter().position(|l| l == name).unwrap_or(usize::MAX);
        let mut list: Vec<&SceneObject> = self.objects.values().filter(|o| {
            if self.hidden_layers.contains(&o.layer) { return false; }
            let role = self.role_of(&o.layer);
            if purpose == RenderPurpose::Delivery {
                if matches!(role, LayerRole::Seed | LayerRole::Guide) { return false; }
                if superseded.contains(&o.id) { return false; }
            }
            true
        }).collect();
        list.sort_by_key(|o| (self.role_of(&o.layer).z_base(), layer_idx(&o.layer), o.z_order, o.id));
        list
    }
    pub fn alloc_id(&mut self) -> Id { let id = self.next_id; self.next_id += 1; id }
    pub fn snapshot(&self) -> DocumentSnapshot {
        DocumentSnapshot {
            objects: self.objects.clone(), layers: self.layers.clone(),
            layer_roles: self.layer_roles.clone(),
            hidden_layers: self.hidden_layers.clone(),
            regions: self.regions.clone(),
            viewport: self.viewport,
            parameters: self.parameters.clone(), names: self.names.clone(), relations: self.relations.clone(),
            motif_defs: self.motif_defs.clone(),
            revision: self.revision,
        }
    }
    /// 按部件名取仍存在的对象 id（对象被删后名字自动失效）。
    pub fn object_by_name(&self, name: &str) -> Option<Id> {
        self.names.get(name).copied().filter(|id| self.objects.contains_key(id))
    }
    pub fn restore(&mut self, s: &DocumentSnapshot) {
        self.objects = s.objects.clone();
        self.layers = s.layers.clone();
        self.layer_roles = s.layer_roles.clone();
        self.hidden_layers = s.hidden_layers.clone();
        self.regions = s.regions.clone();
        self.viewport = s.viewport;
        self.parameters = s.parameters.clone();
        self.names = s.names.clone();
        self.relations = s.relations.clone();
        self.motif_defs = s.motif_defs.clone();
        self.revision = s.revision;
    }
    /// 原子提交：调用方已在临时副本上完成全部校验与执行，这里只做换入。
    pub fn commit(&mut self, before: DocumentSnapshot, request_id: &str, action: &str, actor: &str) {
        self.history.push(before);
        self.revision += 1;
        self.audit.push(AuditRecord {
            revision: self.revision, request_id: request_id.into(),
            action: action.into(), actor: actor.into(), ok: true,
        });
    }
    /// 一次撤销 = 回到上一个原子批次之前，原始笔迹永不删除。
    pub fn undo(&mut self) -> bool {
        if let Some(s) = self.history.pop() {
            self.restore(&s);
            self.audit.push(AuditRecord {
                revision: self.revision, request_id: "undo".into(),
                action: "undo".into(), actor: "user".into(), ok: true,
            });
            true
        } else { false }
    }
}

impl Default for Document { fn default() -> Self { Self::new() } }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ink_is_never_lost_on_undo() {
        let mut d = Document::new();
        d.ink.insert(7, Stroke { id: 7, tool: Tool::Pen, points: vec![
            Point::new(0.0, 0.0, 0, 1.0), Point::new(10.0, 0.0, 10, 1.0)] });
        let before = d.snapshot();
        let id = d.alloc_id();
        d.objects.insert(id, SceneObject {
            id, element: Element::Line { from: (0.0, 0.0), to: (10.0, 0.0) },
            source_strokes: vec![7], origin: Origin::Geometric, confidence: 1.0,
            locked: false, layer: "default".into(), explanation: "test".into(),
            paint: None, z_order: 0, supersedes: Vec::new(), slot_overrides: HashMap::new(),
        });
        d.commit(before, "r1", "apply", "geometric");
        assert_eq!(d.revision, 1);
        assert!(d.undo());
        assert_eq!(d.revision, 0);
        assert!(d.objects.is_empty());
        assert!(d.ink.contains_key(&7), "原始笔迹必须还在");
    }
    #[test]
    fn cubic_roundtrip_and_color_parse() {
        let d = catmull_rom_to_cubic_d(&[(0.0, 0.0), (10.0, 10.0), (20.0, 0.0)], 0.5, true);
        assert!(d.starts_with("M ") && d.contains(" C ") && d.ends_with(" Z"));
        let cmds = parse_cubic_path(&d);
        assert_eq!(cmds.len(), 4); // M, C, C, Z
        assert_eq!(parse_css_color("#abc"), Some([0xaa, 0xbb, 0xcc, 255]));
        assert_eq!(parse_css_color("rgba(255,240,210,.55)").map(|c| (c[0], c[1], c[2])), Some((255, 240, 210)));
    }
    #[test]
    fn visible_objects_filters_seed_and_superseded() {
        let mut d = Document::new();
        d.layers.push("seed".into());
        d.layer_roles.insert("seed".into(), LayerRole::Seed);
        d.objects.insert(1, SceneObject {
            id: 1, element: Element::Line { from: (0., 0.), to: (1., 0.) },
            source_strokes: vec![], origin: Origin::Geometric, confidence: 1.0,
            locked: false, layer: "seed".into(), explanation: "".into(),
            paint: None, z_order: 0, supersedes: vec![], slot_overrides: HashMap::new(),
        });
        d.objects.insert(2, SceneObject {
            id: 2, element: Element::Line { from: (0., 0.), to: (2., 0.) },
            source_strokes: vec![], origin: Origin::UserSpecified, confidence: 1.0,
            locked: true, layer: "default".into(), explanation: "".into(),
            paint: None, z_order: 0, supersedes: vec![], slot_overrides: HashMap::new(),
        });
        d.objects.insert(3, SceneObject {
            id: 3, element: Element::Line { from: (0., 0.), to: (3., 0.) },
            source_strokes: vec![], origin: Origin::UserSpecified, confidence: 1.0,
            locked: true, layer: "default".into(), explanation: "".into(),
            paint: None, z_order: 1, supersedes: vec![2], slot_overrides: HashMap::new(),
        });
        let vis = d.visible_objects(RenderPurpose::Delivery);
        assert_eq!(vis.iter().map(|o| o.id).collect::<Vec<_>>(), vec![3]);
    }
}
