//! 模板即数据：`MotifDef` JSON ⇄ 部件表，运行时注册表与参数（朝向 / 姿态 / 细节）。
//!
//! 来源按优先级：文档或模型现场定义（`define_motif`）与用户库目录 > 内置 `assets/*.json`。
//! 派生模板用 `base` + `replace` / `add` / `remove` 只改某些槽位；姿态是同结构的增量。

#[path = "rig.rs"]
mod rig;
pub use rig::action_names;

use crate::{Ink, Palette, Part, Shape, Style};
use ink_core::json::{parse, quote, J};
use std::collections::HashMap;
use std::sync::{Arc, OnceLock, RwLock};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit { Contain, Stretch }

/// 语义类别：评估器据此判断主体（character）、免接地（floating）等。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class { Character, Floating, Prop, Terrain, Diagram }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Facing { Right, Left, Front }

#[derive(Clone, Debug, PartialEq)]
pub struct PartDef {
    pub part: Part,
    /// 0 = 剪影主体，1 = 明暗叠层，2 = 细节线；按请求的细节程度过滤
    pub detail: u8,
    /// 增量插入位置：插到首个带该槽位的部件之前（如把近侧腿画在身体之前）
    pub before: Option<String>,
    /// 附属于某槽位的细节（眼睛属于 head）：随该槽位一起变换、替换、删除；override_slot 不作用于它
    pub of: Option<String>,
}

impl PartDef {
    /// 部件是否属于槽位集合（自身槽位或附属槽位）
    fn belongs(&self, slots: &[&str]) -> bool {
        self.part.slot.as_deref().is_some_and(|s| slots.contains(&s)) || self.of.as_deref().is_some_and(|s| slots.contains(&s))
    }
}

/// 支点：单位坐标，或模板 `joints` 里的关节名。
#[derive(Clone, Debug, PartialEq)]
pub enum Pivot { At([f64; 2]), Joint(String) }

/// 相似变换（单位坐标）：绕支点先镜像、再等比缩放、再旋转（度，屏幕顺时针为正），最后平移。
/// 对三次贝塞尔控制点与椭圆都是精确的。
#[derive(Clone, Debug, PartialEq)]
pub struct Xform { pub rotate: f64, pub scale: f64, pub sx: f64, pub sy: f64, pub dx: f64, pub dy: f64, pub mirror: bool, pub pivot: Option<Pivot> }

impl Default for Xform { fn default() -> Self { Xform { rotate: 0.0, scale: 1.0, sx: 1.0, sy: 1.0, dx: 0.0, dy: 0.0, mirror: false, pivot: None } } }

impl Xform {
    pub fn is_identity(&self) -> bool {
        self.rotate == 0.0 && self.scale == 1.0 && self.sx == 1.0 && self.sy == 1.0 && self.dx == 0.0 && self.dy == 0.0 && !self.mirror
    }
}

/// 规格卡：某槽位轮廓须经过的命名关键点（单位坐标），自检报告每个点到轮廓的偏差。
#[derive(Clone, Debug, PartialEq)]
pub struct Spec { pub tol: f64, pub points: Vec<(String, String, [f64; 2])> }

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Delta {
    pub replace: Vec<(String, Vec<PartDef>)>,
    pub add: Vec<PartDef>,
    pub remove: Vec<String>,
    /// 槽位（`head`、组合 `head+mane`、整体 `*`）→ 变换；在 replace / add / remove 之后应用
    pub transform: Vec<(String, Xform)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MotifDef {
    pub name: String,
    /// 关键词：label 含任一关键词即命中（按注册顺序，先到先得）
    pub keywords: Vec<String>,
    pub base: Option<String>,
    pub fit: Option<Fit>,
    pub class: Option<Class>,
    pub faces: Option<Facing>,
    pub palette: Vec<(String, String)>,
    pub parts: Vec<PartDef>,
    pub delta: Delta,
    pub poses: Vec<(String, Delta)>,
    /// 关节（单位坐标）：槽位变换的默认支点，如毛驴 `head` 在脖颈连接处
    pub joints: Vec<(String, [f64; 2])>,
    /// 标称高度（米）：画出内容从顶到底的真实高度，供 true_scale 统一比例尺
    pub height: Option<f64>,
    pub spec: Option<Spec>,
    /// 本模板自己画的填充部件若没有明暗叠层，解析时自动补暗部与高光
    pub auto_shade: bool,
    /// 装配端口（单位坐标）：`name, [x, y], angle_deg`，供 compose `snap` 对齐
    pub ports: Vec<(String, [f64; 2], f64)>,
    /// 人物默认的骨架参数（表情、发型、服装、体型……）
    pub figure: Vec<(String, String)>,
    /// 是否按人体骨架驱动；None 时按槽位自动判断
    pub rig: Option<bool>,
}

/// 解析后的完整模板（已合并 base 链）。
#[derive(Clone, Debug)]
pub struct Resolved {
    pub name: String,
    pub fit: Fit,
    pub class: Class,
    pub faces: Facing,
    pub palette: Palette,
    pub parts: Vec<PartDef>,
    pub poses: Vec<(String, Delta)>,
    pub joints: Vec<(String, [f64; 2])>,
    pub height: Option<f64>,
    pub ports: Vec<(String, [f64; 2], f64)>,
    pub figure: Vec<(String, String)>,
    pub rig: Option<bool>,
}

/// 规格卡单点核对结果：`dev` = 关键点到槽位轮廓的最近距离（单位坐标），槽位不存在时为 None。
#[derive(Clone, Debug, PartialEq)]
pub struct SpecRow { pub slot: String, pub name: String, pub at: [f64; 2], pub dev: Option<f64> }

/// label 上的实例参数：`毛驴(facing=left, pose=walk+head_down, detail=1, rotate=10, scale=0.8, primary=#8b5a2b, head.rotate=30)`。
/// 中文同义：朝向 / 姿态 / 细节 / 旋转 / 缩放 / 颜色(主色) 辅色 点缀色 肤色 毛发色 金属色 深色 线色；槽位键 `头部槽位.旋转`。
#[derive(Clone, Debug, PartialEq)]
pub struct Params {
    pub facing: Option<Facing>,
    /// 姿态名，`+` 连接多个依次叠加
    pub pose: Option<String>,
    pub detail: u8,
    /// 整体旋转（度，顺时针为正）：绕内容中心转，非 floating 模板转完重新落地
    pub rotate: f64,
    /// 整体缩放：以内容底边中点为支点
    pub scale: f64,
    /// 整体水平镜像（与 facing 叠加：facing 定朝向，mirror 再翻一次）
    pub mirror: bool,
    /// 整体非等比拉伸（胖瘦 sx / 高矮 sy），以底边中点为支点
    pub sx: f64,
    pub sy: f64,
    /// 覆盖标称高度（米），如人物 `身高=1.9`
    pub height: Option<f64>,
    /// 隐藏的槽位（连同附属部件），如 `hide=beard+turban`
    pub hide: Vec<String>,
    /// 调色板角色覆盖（role → #hex）
    pub colors: Vec<(String, String)>,
    /// 槽位微调（`head` / `head+mane` → 变换），支点取模板关节
    pub slots: Vec<(String, Xform)>,
    /// 解析时无法识别的键值，供执行器回报
    pub unknown: Vec<String>,
    /// 齿轮齿数
    pub teeth: Option<u32>,
    /// 法兰孔数
    pub holes: Option<u32>,
    /// 孔径（单位直径）
    pub bore: Option<f64>,
    /// 螺栓规格，如 M12
    pub grade: Option<String>,
    /// 人物骨架参数
    pub figure: Vec<(String, String)>,
}

impl Default for Params {
    fn default() -> Self {
        Params { facing: None, pose: None, detail: 2, rotate: 0.0, scale: 1.0, mirror: false, sx: 1.0, sy: 1.0, height: None, hide: Vec::new(), colors: Vec::new(), slots: Vec::new(), unknown: Vec::new(), teeth: None, holes: None, bore: None, grade: None, figure: Vec::new() }
    }
}

const ROLES: [&str; 8] = ["primary", "secondary", "skin", "hair", "accent", "metal", "dark", "line"];

fn role_key(k: &str) -> Option<&'static str> {
    Some(match k {
        "primary" | "color" | "颜色" | "主色" => "primary", "secondary" | "辅色" => "secondary", "accent" | "点缀色" => "accent",
        "skin" | "肤色" => "skin", "hair" | "毛发色" | "发色" => "hair", "metal" | "金属色" => "metal",
        "dark" | "深色" => "dark", "line" | "线色" => "line",
        _ => return None,
    })
}

/// 颜色值：`#rgb` / `#rrggbb`，或常用中文色名。
pub fn color_value(v: &str) -> Option<String> {
    if hex_ok(v) { return Some(v.to_string()); }
    Some(match v {
        "红" => "#c0392b", "橙" => "#e67e22", "黄" => "#e0b23a", "金" => "#d4a63a", "绿" => "#4a8c3a", "青" => "#2a9d8f",
        "蓝" => "#2f6ea8", "紫" => "#7d4e9f", "粉" => "#e8a0b0", "棕" => "#8b5a2b", "褐" => "#6b4a2f", "黑" => "#2a2420",
        "白" => "#f4f1ea", "灰" => "#8a8f98", "银" => "#c0c4cc",
        _ => return None,
    }.to_string())
}

fn truthy(v: &str) -> bool { matches!(v, "" | "1" | "true" | "yes" | "是") }

pub fn split_label(label: &str) -> (&str, Params) {
    let mut p = Params::default();
    let open = label.find('(').map(|i| (i, 1)).or_else(|| label.find('（').map(|i| (i, '（'.len_utf8())));
    let Some((i, w)) = open else { return (label.trim(), p) };
    let inner = label[i + w..].trim_end().trim_end_matches(')').trim_end_matches('）');
    for kv in inner.split([',', '，', ';']) {
        if kv.trim().is_empty() { continue; }
        let mut it = kv.splitn(2, ['=', ':', '：']);
        let (k, v) = (it.next().unwrap_or("").trim(), it.next().unwrap_or("").trim());
        let num = || v.parse::<f64>().ok().filter(|n| n.is_finite());
        let ok = match k {
            "facing" | "朝向" => { p.facing = match v { "left" | "左" => Some(Facing::Left), "right" | "右" => Some(Facing::Right), _ => None }; p.facing.is_some() }
            "pose" | "姿态" if !v.is_empty() => {
                p.pose = Some(if !v.is_ascii() && slot_set(v).iter().any(|n| rig::action_alias(n) != *n) {
                    slot_set(v).into_iter().map(rig::action_alias).collect::<Vec<_>>().join("+")
                } else { v.to_string() });
                true
            }
            "detail" | "细节" => { p.detail = v.parse::<u8>().unwrap_or(2).min(2); true }
            "rotate" | "旋转" => num().map(|n| p.rotate = n.clamp(-360.0, 360.0)).is_some(),
            "scale" | "缩放" => num().map(|n| p.scale = n.clamp(0.1, 5.0)).is_some(),
            "mirror" | "镜像" | "翻转" => { p.mirror = truthy(v); true }
            "sx" | "胖瘦" => num().map(|n| p.sx = n.clamp(0.2, 5.0)).is_some(),
            "sy" | "高矮" => num().map(|n| p.sy = n.clamp(0.2, 5.0)).is_some(),
            "height" | "身高" | "高度" => num().filter(|n| *n > 0.0).map(|n| p.height = Some(n.min(10000.0))).is_some(),
            "hide" | "隐藏" | "去掉" if !v.is_empty() => { p.hide.extend(slot_set(v).into_iter().map(String::from)); true }
            "齿数" | "teeth" => v.parse::<u32>().ok().filter(|n| (6..=48).contains(n)).map(|n| p.teeth = Some(n)).is_some(),
            "孔数" | "holes" => v.parse::<u32>().ok().filter(|n| (3..=24).contains(n)).map(|n| p.holes = Some(n)).is_some(),
            "孔径" | "bore" => num().filter(|n| *n > 0.0).map(|n| p.bore = Some(n.clamp(0.04, 0.8))).is_some(),
            "规格" | "grade" if !v.is_empty() => { p.grade = Some(v.to_string()); true }
            _ if rig::param(k, v).is_some() => { rig::merge(&mut p.figure, &[rig::param(k, v).unwrap()]); true }
            _ => match (role_key(k), k.split_once('.')) {
                (Some(role), _) => match color_value(v) {
                    Some(c) => { p.colors.retain(|(r, _)| r != role); p.colors.push((role.to_string(), c)); true }
                    None => false,
                },
                (None, Some((slot, attr))) if !slot.is_empty() => {
                    let slot = slot.trim().to_string();
                    let idx = match p.slots.iter().position(|(s, _)| *s == slot) {
                        Some(i) => i,
                        None => { p.slots.push((slot, Xform::default())); p.slots.len() - 1 }
                    };
                    let x = &mut p.slots[idx].1;
                    match attr.trim() {
                        "rotate" | "旋转" => num().map(|n| x.rotate = n.clamp(-360.0, 360.0)).is_some(),
                        "scale" | "缩放" => num().map(|n| x.scale = n.clamp(0.1, 5.0)).is_some(),
                        "sx" => num().map(|n| x.sx = n.clamp(0.2, 5.0)).is_some(),
                        "sy" => num().map(|n| x.sy = n.clamp(0.2, 5.0)).is_some(),
                        "dx" => num().map(|n| x.dx = n.clamp(-1.0, 1.0)).is_some(),
                        "dy" => num().map(|n| x.dy = n.clamp(-1.0, 1.0)).is_some(),
                        "mirror" | "镜像" | "翻转" => { x.mirror = truthy(v); true }
                        _ => false,
                    }
                }
                _ => false,
            },
        };
        if !ok { p.unknown.push(kv.trim().to_string()); }
    }
    p.slots.retain(|(_, x)| !x.is_identity());
    (label[..i].trim(), p)
}

// ---------- JSON ----------

fn ink_name(i: Ink) -> &'static str {
    match i {
        Ink::Primary => "primary", Ink::Secondary => "secondary", Ink::Skin => "skin", Ink::Hair => "hair",
        Ink::Accent => "accent", Ink::Metal => "metal", Ink::Dark => "dark", Ink::Line => "line",
        Ink::Shade => "shade", Ink::Light => "light", Ink::Shadow => "shadow", Ink::Glow => "glow", Ink::Spec => "spec",
    }
}
fn ink_of(s: &str) -> Result<Ink, String> {
    Ok(match s {
        "primary" => Ink::Primary, "secondary" => Ink::Secondary, "skin" => Ink::Skin, "hair" => Ink::Hair,
        "accent" => Ink::Accent, "metal" => Ink::Metal, "dark" => Ink::Dark, "line" => Ink::Line,
        "shade" => Ink::Shade, "light" => Ink::Light, "shadow" => Ink::Shadow, "glow" => Ink::Glow, "spec" => Ink::Spec,
        o => return Err(format!("未知色调角色 {}（primary/secondary/skin/hair/accent/metal/dark/line/shade/light/shadow/glow/spec）", o)),
    })
}
const OVERLAY: [Ink; 4] = [Ink::Shade, Ink::Light, Ink::Glow, Ink::Spec];

fn default_detail(s: &Style) -> u8 {
    match s {
        Style::Fill { ink, .. } if OVERLAY.contains(ink) => 1,
        Style::Stroke { .. } => 2,
        _ => 0,
    }
}

fn num(v: &J) -> Result<f64, String> {
    let n = v.num().ok_or("坐标须为数字")?;
    if !n.is_finite() || !(-0.5..=1.5).contains(&n) { return Err(format!("坐标 {} 超出归一化范围 [-0.5, 1.5]", n)); }
    Ok(n)
}
fn pt(v: &J) -> Result<[f64; 2], String> {
    match v.arr() { Some([x, y]) => Ok([num(x)?, num(y)?]), _ => Err("点须为 [x, y]".into()) }
}
fn pts(v: &J) -> Result<Vec<[f64; 2]>, String> {
    let a = v.arr().ok_or("点列须为数组")?;
    if a.len() < 2 { return Err("点列至少 2 个点".into()); }
    a.iter().map(pt).collect()
}

/// 路径规范化：只接受绝对坐标 M / L / C / Z，逗号与紧贴写法都拆开，坐标须落在归一化范围内。
pub fn normalize_d(d: &str) -> Result<String, String> {
    let mut toks: Vec<String> = Vec::new();
    let mut cur = String::new();
    let flush = |cur: &mut String, toks: &mut Vec<String>| if !cur.is_empty() { toks.push(std::mem::take(cur)); };
    for ch in d.chars() {
        match ch {
            'M' | 'L' | 'C' | 'Z' => { flush(&mut cur, &mut toks); toks.push(ch.to_string()); }
            'm' | 'l' | 'c' | 'z' | 'H' | 'h' | 'V' | 'v' | 'Q' | 'q' | 'S' | 's' | 'A' | 'a' | 'T' | 't' =>
                return Err(format!("路径只支持绝对坐标 M/L/C/Z，不支持 {}", ch)),
            ',' | ' ' | '\n' | '\t' => flush(&mut cur, &mut toks),
            '-' if !cur.is_empty() && !cur.ends_with('e') => { flush(&mut cur, &mut toks); cur.push(ch); }
            c => cur.push(c),
        }
    }
    flush(&mut cur, &mut toks);
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    let mut started = false;
    while i < toks.len() {
        let c = toks[i].as_str();
        let n = match c { "M" | "L" => 2, "C" => 6, "Z" => 0, t => return Err(format!("路径里多余的数值 {}", t)) };
        if !started && c != "M" { return Err("路径须以 M 开头".into()); }
        started = true;
        let mut seg = vec![c.to_string()];
        for k in 0..n {
            let t = toks.get(i + 1 + k).ok_or_else(|| format!("{} 缺坐标", c))?;
            let v: f64 = t.parse().map_err(|_| format!("路径坐标 {} 不是数字", t))?;
            if !v.is_finite() || !(-0.5..=1.5).contains(&v) { return Err(format!("路径坐标 {} 超出归一化范围 [-0.5, 1.5]", v)); }
            seg.push(t.clone());
        }
        out.push(seg.join(" "));
        i += 1 + n;
    }
    if out.len() < 2 { return Err("路径至少需要 M 和一段 L/C".into()); }
    Ok(out.join(" "))
}

/// 关键点轮廓 → 平滑三次贝塞尔（Catmull-Rom）：模型只给按顺序经过的点，控制点由引擎算。
/// 点写 `[x, y]`，可带名字 `[x, y, "峰顶"]`；末尾带 0 表示尖角 `[x, y, "鞍凹", 0]`。
fn through_d(t: &[J], closed: bool) -> Result<String, String> {
    let mut p: Vec<([f64; 2], bool)> = Vec::new();
    for (i, q) in t.iter().enumerate() {
        let a = q.arr().ok_or_else(|| format!("through 第 {} 个点须为 [x, y] 或 [x, y, \"名字\"]", i))?;
        let nums: Vec<f64> = a.iter().filter_map(|v| v.num()).collect();
        if nums.len() < 2 { return Err(format!("through 第 {} 个点缺坐标", i)); }
        for v in &nums[..2] { if !v.is_finite() || !(-0.5..=1.5).contains(v) { return Err(format!("through 坐标 {} 超出归一化范围 [-0.5, 1.5]", v)); } }
        p.push(([nums[0], nums[1]], nums.get(2) == Some(&0.0)));
    }
    if p.len() < if closed { 3 } else { 2 } { return Err("through 至少需要 3 个点（不闭合 2 个）".into()); }
    let n = p.len();
    let at = |i: isize| -> [f64; 2] {
        if closed { p[i.rem_euclid(n as isize) as usize].0 } else { p[i.clamp(0, n as isize - 1) as usize].0 }
    };
    let tangent = |i: usize| -> [f64; 2] {
        if p[i].1 { return [0.0, 0.0]; }
        let (a, b) = (at(i as isize - 1), at(i as isize + 1));
        [(b[0] - a[0]) / 6.0, (b[1] - a[1]) / 6.0]
    };
    let c = |v: f64| fmt_num(v.clamp(-0.5, 1.5));
    let mut d = format!("M {} {}", c(p[0].0[0]), c(p[0].0[1]));
    for i in 0..if closed { n } else { n - 1 } {
        let j = (i + 1) % n;
        let (a, b, ta, tb) = (p[i].0, p[j].0, tangent(i), tangent(j));
        d.push_str(&format!(" C {} {} {} {} {} {}", c(a[0] + ta[0]), c(a[1] + ta[1]), c(b[0] - tb[0]), c(b[1] - tb[1]), c(b[0]), c(b[1])));
    }
    if closed { d.push_str(" Z"); }
    normalize_d(&d)
}

fn part_of(j: &J) -> Result<PartDef, String> {
    let (shape, closed_geom) = if let Some(d) = j.get("d").and_then(|v| v.str()) {
        let d = normalize_d(d)?;
        let closed = j.get("closed").and_then(|v| v.bool()).unwrap_or(d.ends_with('Z'));
        (Shape::Cubic { d, closed }, closed)
    } else if let Some(t) = j.get("through").and_then(|v| v.arr()) {
        let closed = j.get("closed").and_then(|v| v.bool()).unwrap_or(true);
        (Shape::Cubic { d: through_d(t, closed)?, closed }, closed)
    } else if let Some(e) = j.get("ellipse").and_then(|v| v.arr()) {
        if e.len() < 4 { return Err("ellipse 须为 [cx, cy, rx, ry(, rot)]".into()); }
        let rot = e.get(4).and_then(|v| v.num()).unwrap_or(0.0);
        (Shape::Ellipse { cx: num(&e[0])?, cy: num(&e[1])?, rx: num(&e[2])?.abs(), ry: num(&e[3])?.abs(), rot }, true)
    } else if let Some(l) = j.get("line").and_then(|v| v.arr()) {
        match l { [a, b] => (Shape::Line(pt(a)?, pt(b)?), false), _ => return Err("line 须为 [[x,y],[x,y]]".into()) }
    } else if let Some(p) = j.get("poly") {
        (Shape::Poly(pts(p)?), false)
    } else if let Some(p) = j.get("polygon") {
        (Shape::Polygon(pts(p)?), true)
    } else {
        return Err("部件缺几何：d / through / ellipse / line / poly / polygon 之一".into());
    };
    let ink = j.get("ink").and_then(|v| v.str()).map(ink_of).transpose()?;
    let style_name = j.get("style").and_then(|v| v.str()).unwrap_or(if closed_geom { "fill" } else { "stroke" });
    let style = match style_name {
        "fill" => Style::Fill { ink: ink.unwrap_or(Ink::Primary), line: j.get("line").and_then(|v| v.bool()).unwrap_or(true) },
        "stroke" => Style::Stroke { ink: ink.unwrap_or(Ink::Line), w: j.get("w").and_then(|v| v.num()).unwrap_or(1.0).clamp(0.1, 8.0) as f32 },
        "outline" => Style::Outline,
        "dashed" => Style::Dashed,
        "softfill" => Style::SoftFill,
        o => return Err(format!("未知 style {}（fill/stroke/outline/dashed/softfill）", o)),
    };
    if matches!(style, Style::Fill { .. } | Style::SoftFill) && !closed_geom {
        return Err("开放几何（line / poly / 不闭合路径）不能填色，用 style=stroke".into());
    }
    let slot = j.get("slot").and_then(|v| v.str()).map(|s| s.to_string());
    let detail = j.get("detail").and_then(|v| v.num()).map(|n| n.clamp(0.0, 2.0) as u8).unwrap_or_else(|| default_detail(&style));
    let before = j.get("before").and_then(|v| v.str()).map(|s| s.to_string());
    let of = j.get("of").and_then(|v| v.str()).map(|s| s.to_string());
    Ok(PartDef { part: Part { shape, style, slot }, detail, before, of })
}

fn parts_of(v: Option<&J>) -> Result<Vec<PartDef>, String> {
    match v {
        None => Ok(Vec::new()),
        Some(J::Arr(a)) => a.iter().enumerate().map(|(i, p)| part_of(p).map_err(|e| format!("部件 {}：{}", i, e))).collect(),
        Some(_) => Err("parts 须为数组".into()),
    }
}

fn xform_of(j: &J) -> Result<Xform, String> {
    let mut x = Xform::default();
    let n = |k: &str, lo: f64, hi: f64| -> Result<Option<f64>, String> {
        match j.get(k) {
            None => Ok(None),
            Some(v) => {
                let v = v.num().filter(|v| v.is_finite()).ok_or_else(|| format!("{} 须为数字", k))?;
                if !(lo..=hi).contains(&v) { return Err(format!("{} = {} 超出范围 [{}, {}]", k, v, lo, hi)); }
                Ok(Some(v))
            }
        }
    };
    if let Some(v) = n("rotate", -360.0, 360.0)? { x.rotate = v; }
    if let Some(v) = n("scale", 0.1, 5.0)? { x.scale = v; }
    if let Some(m) = j.get("stretch") {
        let [a, b] = m.arr().ok_or("stretch 须为 [sx, sy]")? else { return Err("stretch 须为 [sx, sy]".into()) };
        let (a, b) = (a.num().unwrap_or(f64::NAN), b.num().unwrap_or(f64::NAN));
        if !((0.2..=5.0).contains(&a) && (0.2..=5.0).contains(&b)) { return Err("stretch 分量须在 [0.2, 5]".into()); }
        x.sx = a; x.sy = b;
    }
    if let Some(m) = j.get("move") {
        let [a, b] = m.arr().ok_or("move 须为 [dx, dy]")? else { return Err("move 须为 [dx, dy]".into()) };
        let (a, b) = (a.num().unwrap_or(f64::NAN), b.num().unwrap_or(f64::NAN));
        if !(a.abs() <= 1.0 && b.abs() <= 1.0) { return Err("move 分量须在 [-1, 1]".into()); }
        x.dx = a; x.dy = b;
    }
    if let Some(m) = j.get("mirror") { x.mirror = m.bool().ok_or("mirror 须为 true/false")?; }
    x.pivot = match j.get("pivot") {
        None => None,
        Some(J::Str(s)) => Some(Pivot::Joint(s.clone())),
        Some(v) => Some(Pivot::At(pt(v).map_err(|e| format!("pivot：{}", e))?)),
    };
    Ok(x)
}

/// `"spec":{"tol":0.03,"points":{"body":[[0.37,0.18,"峰1顶"],...]}}`
fn spec_of(j: &J) -> Result<Spec, String> {
    let tol = j.get("tol").and_then(|v| v.num()).unwrap_or(0.03);
    if !(0.001..=0.5).contains(&tol) { return Err("spec.tol 须在 [0.001, 0.5]".into()); }
    let ps = j.get("points").and_then(|v| v.obj()).ok_or("spec 须为 {\"tol\":…,\"points\":{\"槽位\":[[x,y,\"名字\"],…]}}")?;
    let mut points = Vec::new();
    for (slot, arr) in ps {
        for (i, q) in arr.arr().ok_or_else(|| format!("spec.points.{} 须为点数组", slot))?.iter().enumerate() {
            let a = q.arr().ok_or_else(|| format!("spec.points.{} 第 {} 点须为 [x, y, \"名字\"]", slot, i))?;
            let nums: Vec<f64> = a.iter().filter_map(|v| v.num()).collect();
            if nums.len() < 2 { return Err(format!("spec.points.{} 第 {} 点缺坐标", slot, i)); }
            let name = a.iter().find_map(|v| v.str()).map(String::from).unwrap_or_else(|| format!("点{}", i + 1));
            points.push((slot.clone(), name, [nums[0], nums[1]]));
        }
    }
    if points.is_empty() { return Err("spec 没有关键点".into()); }
    Ok(Spec { tol, points })
}

fn delta_of(j: &J) -> Result<Delta, String> {
    let mut d = Delta::default();
    if let Some(t) = j.get("transform") {
        let t = t.obj().ok_or("transform 须为对象：{\"槽位\": {rotate, scale, move, mirror, pivot}}")?;
        for (k, v) in t { d.transform.push((k.clone(), xform_of(v).map_err(|e| format!("transform.{}：{}", k, e))?)); }
    }
    if let Some(r) = j.get("replace").and_then(|v| v.obj()) {
        for (slot, ps) in r { d.replace.push((slot.clone(), parts_of(Some(ps)).map_err(|e| format!("replace.{}：{}", slot, e))?)); }
    }
    d.add = parts_of(j.get("add")).map_err(|e| format!("add：{}", e))?;
    if let Some(r) = j.get("remove").and_then(|v| v.arr()) {
        d.remove = r.iter().filter_map(|s| s.str().map(|s| s.to_string())).collect();
    }
    Ok(d)
}

fn hex_ok(c: &str) -> bool {
    c.starts_with('#') && matches!(c.len(), 4 | 7 | 9) && c[1..].chars().all(|h| h.is_ascii_hexdigit())
}

impl MotifDef {
    pub fn from_json(text: &str) -> Result<MotifDef, String> { Self::from_j(&parse(text)?) }

    pub fn from_j(j: &J) -> Result<MotifDef, String> {
        let name = j.get("name").and_then(|v| v.str()).map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
            .ok_or("模板缺 name")?;
        if name.contains(['(', '（']) { return Err("模板名不能含括号（括号留给实例参数）".into()); }
        let keywords = j.get("match").and_then(|v| v.arr()).map(|a| a.iter().filter_map(|s| s.str().map(String::from))
            .filter(|s| !s.is_empty()).collect()).unwrap_or_default();
        let base = j.get("base").and_then(|v| v.str()).map(|s| s.to_string());
        if base.as_deref() == Some(name.as_str()) { return Err("模板不能以自己为 base".into()); }
        let fit = match j.get("fit").and_then(|v| v.str()) {
            None => None, Some("contain") => Some(Fit::Contain), Some("stretch") => Some(Fit::Stretch),
            Some(o) => return Err(format!("未知 fit {}（contain/stretch）", o)),
        };
        let class = j.get("class").and_then(|v| v.str()).map(Class::parse).transpose()?;
        let faces = j.get("faces").and_then(|v| v.str()).map(Facing::parse).transpose()?;
        let mut palette = Vec::new();
        if let Some(p) = j.get("palette").and_then(|v| v.obj()) {
            for (k, v) in p {
                let c = v.str().ok_or_else(|| format!("palette.{} 须为颜色字符串", k))?;
                if !hex_ok(c) { return Err(format!("palette.{} 颜色 {} 须为 #rgb / #rrggbb", k, c)); }
                if !ROLES.contains(&k.as_str()) {
                    return Err(format!("palette 未知键 {}", k));
                }
                palette.push((k.clone(), c.to_string()));
            }
        }
        let parts = parts_of(j.get("parts"))?;
        let delta = delta_of(j)?;
        if parts.len() + delta.add.len() > 600 { return Err("部件过多（上限 600）".into()); }
        let mut poses = Vec::new();
        if let Some(ps) = j.get("poses").and_then(|v| v.obj()) {
            for (k, v) in ps { poses.push((k.clone(), delta_of(v).map_err(|e| format!("poses.{}：{}", k, e))?)); }
        }
        let mut joints = Vec::new();
        if let Some(js) = j.get("joints").and_then(|v| v.obj()) {
            for (k, v) in js { joints.push((k.clone(), pt(v).map_err(|e| format!("joints.{}：{}", k, e))?)); }
        }
        if base.is_none() && parts.is_empty() { return Err("模板需要 parts，或用 base 派生自已有模板".into()); }
        let height = match j.get("height") {
            None => None,
            Some(v) => Some(v.num().filter(|h| h.is_finite() && *h > 0.0 && *h <= 10000.0).ok_or("height 须为 (0, 10000] 米")?),
        };
        let spec = match j.get("spec") { None => None, Some(v) => Some(spec_of(v)?) };
        let auto_shade = j.get("auto_shade").and_then(|v| v.bool()).unwrap_or(false);
        let mut ports = Vec::new();
        if let Some(ps) = j.get("ports") {
            if let Some(obj) = ps.obj() {
                for (k, v) in obj {
                    let a = v.arr().ok_or_else(|| format!("ports.{} 须为 [x,y] 或 [x,y,angle]", k))?;
                    if a.len() < 2 || a.len() > 3 { return Err(format!("ports.{} 须为 [x,y] 或 [x,y,angle]", k)); }
                    let x = a[0].num().ok_or_else(|| format!("ports.{} x 须为数字", k))?;
                    let y = a[1].num().ok_or_else(|| format!("ports.{} y 须为数字", k))?;
                    let ang = if a.len() == 3 { a[2].num().ok_or_else(|| format!("ports.{} angle 须为数字", k))? } else { 0.0 };
                    if !x.is_finite() || !y.is_finite() || !ang.is_finite() { return Err(format!("ports.{} 坐标无效", k)); }
                    ports.push((k.clone(), [x, y], ang));
                }
            } else {
                return Err("ports 须为对象：{\"端口名\":[x,y,angle?]}".into());
            }
        }
        let mut figure = Vec::new();
        if let Some(fig) = j.get("figure") {
            for (k, v) in fig.obj().ok_or("figure 须为对象")? {
                let v = v.str().map(String::from).unwrap_or_else(|| v.dump());
                let kv = rig::param(k, &v).ok_or_else(|| format!("figure.{} = {} 无效（可用 {}）", k, v, rig::vocab()))?;
                rig::merge(&mut figure, &[kv]);
            }
        }
        let rig = match j.get("rig").and_then(|v| v.str()) {
            None => None, Some("human") => Some(true), Some("none") => Some(false),
            Some(o) => return Err(format!("未知 rig {}（human/none）", o)),
        };
        Ok(MotifDef { name, keywords, base, fit, class, faces, palette, parts, delta, poses, joints, height, spec, auto_shade, ports, figure, rig })
    }

    pub fn to_json(&self) -> String {
        let mut o: Vec<String> = vec![format!("\"name\":{}", quote(&self.name))];
        if !self.keywords.is_empty() {
            o.push(format!("\"match\":[{}]", self.keywords.iter().map(|k| quote(k)).collect::<Vec<_>>().join(",")));
        }
        if let Some(b) = &self.base { o.push(format!("\"base\":{}", quote(b))); }
        if let Some(f) = self.fit { o.push(format!("\"fit\":\"{}\"", if f == Fit::Contain { "contain" } else { "stretch" })); }
        if let Some(c) = self.class { o.push(format!("\"class\":\"{}\"", class_name(c))); }
        if let Some(f) = self.faces {
            o.push(format!("\"faces\":\"{}\"", match f { Facing::Right => "right", Facing::Left => "left", Facing::Front => "front" }));
        }
        if !self.palette.is_empty() {
            o.push(format!("\"palette\":{{{}}}", self.palette.iter().map(|(k, v)| format!("{}:{}", quote(k), quote(v))).collect::<Vec<_>>().join(",")));
        }
        if let Some(h) = self.height { o.push(format!("\"height\":{}", f(h))); }
        if self.auto_shade { o.push("\"auto_shade\":true".into()); }
        if let Some(sp) = &self.spec {
            let mut slots: Vec<&str> = Vec::new();
            for (sl, _, _) in &sp.points { if !slots.contains(&sl.as_str()) { slots.push(sl); } }
            let body: Vec<String> = slots.iter().map(|sl| format!("{}:[{}]", quote(sl), sp.points.iter().filter(|(s, _, _)| s == sl)
                .map(|(_, n, p)| format!("[{},{},{}]", f(p[0]), f(p[1]), quote(n))).collect::<Vec<_>>().join(","))).collect();
            o.push(format!("\"spec\":{{\"tol\":{},\"points\":{{{}}}}}", f(sp.tol), body.join(",")));
        }
        if !self.joints.is_empty() {
            o.push(format!("\"joints\":{{{}}}", self.joints.iter().map(|(k, p)| format!("{}:{}", quote(k), ptj(p))).collect::<Vec<_>>().join(",")));
        }
        if !self.ports.is_empty() {
            o.push(format!("\"ports\":{{{}}}", self.ports.iter().map(|(k, p, a)| {
                if a.abs() < 1e-9 { format!("{}:[{},{}]", quote(k), f(p[0]), f(p[1])) }
                else { format!("{}:[{},{},{}]", quote(k), f(p[0]), f(p[1]), f(*a)) }
            }).collect::<Vec<_>>().join(",")));
        }
        if let Some(r) = self.rig { o.push(format!("\"rig\":\"{}\"", if r { "human" } else { "none" })); }
        if !self.figure.is_empty() { o.push(format!("\"figure\":{{{}}}", self.figure.iter().map(|(k, v)| format!("{}:{}", quote(k), quote(v))).collect::<Vec<_>>().join(","))); }
        if !self.parts.is_empty() { o.push(format!("\"parts\":{}", parts_json(&self.parts, "\n  "))); }
        delta_json(&self.delta, &mut o);
        if !self.poses.is_empty() {
            let ps: Vec<String> = self.poses.iter().map(|(k, d)| {
                let mut inner = Vec::new();
                delta_json(d, &mut inner);
                format!("{}:{{{}}}", quote(k), inner.join(","))
            }).collect();
            o.push(format!("\"poses\":{{{}}}", ps.join(",\n ")));
        }
        format!("{{{}}}\n", o.join(",\n "))
    }
}

impl Class {
    pub fn parse(s: &str) -> Result<Class, String> {
        match s {
            "character" => Ok(Class::Character), "floating" => Ok(Class::Floating), "prop" => Ok(Class::Prop),
            "terrain" => Ok(Class::Terrain), "diagram" => Ok(Class::Diagram),
            o => Err(format!("未知 class {}（character/floating/prop/terrain/diagram）", o)),
        }
    }
}

impl Facing {
    pub fn parse(s: &str) -> Result<Facing, String> {
        match s {
            "right" => Ok(Facing::Right), "left" => Ok(Facing::Left), "front" => Ok(Facing::Front),
            o => Err(format!("未知 faces {}（right/left/front）", o)),
        }
    }
}

pub fn class_name(c: Class) -> &'static str {
    match c { Class::Character => "character", Class::Floating => "floating", Class::Prop => "prop", Class::Terrain => "terrain", Class::Diagram => "diagram" }
}

fn delta_json(d: &Delta, o: &mut Vec<String>) {
    if !d.replace.is_empty() {
        o.push(format!("\"replace\":{{{}}}", d.replace.iter().map(|(k, ps)| format!("{}:{}", quote(k), parts_json(ps, "\n   "))).collect::<Vec<_>>().join(",")));
    }
    if !d.add.is_empty() { o.push(format!("\"add\":{}", parts_json(&d.add, "\n   "))); }
    if !d.remove.is_empty() {
        o.push(format!("\"remove\":[{}]", d.remove.iter().map(|s| quote(s)).collect::<Vec<_>>().join(",")));
    }
    if !d.transform.is_empty() {
        o.push(format!("\"transform\":{{{}}}", d.transform.iter().map(|(k, x)| format!("{}:{}", quote(k), xform_json(x))).collect::<Vec<_>>().join(",")));
    }
}

fn xform_json(x: &Xform) -> String {
    let mut o = Vec::new();
    if x.rotate != 0.0 { o.push(format!("\"rotate\":{}", f(x.rotate))); }
    if x.scale != 1.0 { o.push(format!("\"scale\":{}", f(x.scale))); }
    if x.sx != 1.0 || x.sy != 1.0 { o.push(format!("\"stretch\":[{},{}]", f(x.sx), f(x.sy))); }
    if x.dx != 0.0 || x.dy != 0.0 { o.push(format!("\"move\":[{},{}]", f(x.dx), f(x.dy))); }
    if x.mirror { o.push("\"mirror\":true".into()); }
    match &x.pivot {
        Some(Pivot::At(p)) => o.push(format!("\"pivot\":{}", ptj(p))),
        Some(Pivot::Joint(n)) => o.push(format!("\"pivot\":{}", quote(n))),
        None => {}
    }
    format!("{{{}}}", o.join(","))
}

fn parts_json(ps: &[PartDef], sep: &str) -> String {
    format!("[{}{}]", sep, ps.iter().map(part_json).collect::<Vec<_>>().join(&format!(",{}", sep)))
}

fn f(v: f64) -> String { J::Num(v).dump() }
fn ptj(p: &[f64; 2]) -> String { format!("[{},{}]", f(p[0]), f(p[1])) }

fn part_json(p: &PartDef) -> String {
    let mut o: Vec<String> = Vec::new();
    let closed_geom = match &p.part.shape {
        Shape::Cubic { d, closed } => {
            o.push(format!("\"d\":{}", quote(d)));
            if *closed != d.ends_with('Z') { o.push(format!("\"closed\":{}", closed)); }
            *closed
        }
        Shape::Ellipse { cx, cy, rx, ry, rot } => {
            let r = if *rot != 0.0 { format!(",{}", f(*rot)) } else { String::new() };
            o.push(format!("\"ellipse\":[{},{},{},{}{}]", f(*cx), f(*cy), f(*rx), f(*ry), r));
            true
        }
        Shape::Line(a, b) => { o.push(format!("\"line\":[{},{}]", ptj(a), ptj(b))); false }
        Shape::Poly(v) => { o.push(format!("\"poly\":[{}]", v.iter().map(ptj).collect::<Vec<_>>().join(","))); false }
        Shape::Polygon(v) => { o.push(format!("\"polygon\":[{}]", v.iter().map(ptj).collect::<Vec<_>>().join(","))); true }
    };
    match p.part.style {
        Style::Fill { ink, line } => {
            if !closed_geom { o.push("\"style\":\"fill\"".into()); }
            o.push(format!("\"ink\":\"{}\"", ink_name(ink)));
            if !line { o.push("\"line\":false".into()); }
        }
        Style::Stroke { ink, w } => {
            if closed_geom { o.push("\"style\":\"stroke\"".into()); }
            o.push(format!("\"ink\":\"{}\"", ink_name(ink)));
            if w != 1.0 { o.push(format!("\"w\":{}", f(w as f64))); }
        }
        Style::Outline => o.push("\"style\":\"outline\"".into()),
        Style::Dashed => o.push("\"style\":\"dashed\"".into()),
        Style::SoftFill => o.push("\"style\":\"softfill\"".into()),
    }
    if let Some(s) = &p.part.slot { o.push(format!("\"slot\":{}", quote(s))); }
    if p.detail != default_detail(&p.part.style) { o.push(format!("\"detail\":{}", p.detail)); }
    if let Some(b) = &p.before { o.push(format!("\"before\":{}", quote(b))); }
    if let Some(b) = &p.of { o.push(format!("\"of\":{}", quote(b))); }
    format!("{{{}}}", o.join(","))
}

// ---------- 解析与增量 ----------

/// 单位坐标点变换：绕支点镜像 → 缩放 → 旋转 → 平移。
fn xf_point(q: [f64; 2], x: &Xform, pv: [f64; 2]) -> [f64; 2] {
    let (c, s) = (x.rotate.to_radians().cos(), x.rotate.to_radians().sin());
    let mut v = [q[0] - pv[0], q[1] - pv[1]];
    if x.mirror { v[0] = -v[0]; }
    v = [v[0] * x.sx * x.scale, v[1] * x.sy * x.scale];
    [pv[0] + v[0] * c - v[1] * s + x.dx, pv[1] + v[0] * s + v[1] * c + x.dy]
}

fn fmt_num(v: f64) -> String {
    let s = format!("{:.4}", v);
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" || s.is_empty() { "0".into() } else { s.to_string() }
}

/// 对规范化路径 `M x y L x y C … Z` 的每个坐标对做映射。
fn map_d(d: &str, f: &dyn Fn([f64; 2]) -> [f64; 2]) -> String {
    let toks: Vec<&str> = d.split_whitespace().collect();
    let mut out: Vec<String> = Vec::with_capacity(toks.len());
    let mut i = 0;
    while i < toks.len() {
        if toks[i].parse::<f64>().is_ok() && i + 1 < toks.len() {
            if let (Ok(a), Ok(b)) = (toks[i].parse::<f64>(), toks[i + 1].parse::<f64>()) {
                let q = f([a, b]);
                out.push(fmt_num(q[0])); out.push(fmt_num(q[1]));
                i += 2;
                continue;
            }
        }
        out.push(toks[i].to_string());
        i += 1;
    }
    out.join(" ")
}

pub fn xform_shape(sh: &Shape, x: &Xform, pv: [f64; 2]) -> Shape {
    let m = |q: [f64; 2]| xf_point(q, x, pv);
    match sh {
        Shape::Line(a, b) => Shape::Line(m(*a), m(*b)),
        Shape::Poly(v) => Shape::Poly(v.iter().map(|q| m(*q)).collect()),
        Shape::Polygon(v) => Shape::Polygon(v.iter().map(|q| m(*q)).collect()),
        Shape::Ellipse { cx, cy, rx, ry, rot } => {
            let c = m([*cx, *cy]);
            let r = if x.mirror { -rot } else { *rot };
            let axis_aligned = (r / std::f64::consts::FRAC_PI_2).fract().abs() < 1e-9;
            if x.sx == x.sy {
                Shape::Ellipse { cx: c[0], cy: c[1], rx: rx * x.scale * x.sx, ry: ry * x.scale * x.sx, rot: r + x.rotate.to_radians() }
            } else if axis_aligned {
                // 主轴与坐标轴平行（0 / ±90°）：拉伸仍是椭圆
                let swap = ((r / std::f64::consts::FRAC_PI_2).round() as i64).rem_euclid(2) == 1;
                let (fx, fy) = if swap { (x.sy, x.sx) } else { (x.sx, x.sy) };
                Shape::Ellipse { cx: c[0], cy: c[1], rx: rx * x.scale * fx, ry: ry * x.scale * fy, rot: r + x.rotate.to_radians() }
            } else {
                // 斜椭圆非等比拉伸：转成 4 段三次贝塞尔再逐点映射（仿射下精确）
                Shape::Cubic { d: map_d(&ellipse_d(*cx, *cy, *rx, *ry, *rot), &m), closed: true }
            }
        }
        Shape::Cubic { d, closed } => Shape::Cubic { d: map_d(d, &m), closed: *closed },
    }
}

/// 椭圆 → 4 段三次贝塞尔（k = 0.5523，误差 < 0.03%）
fn ellipse_d(cx: f64, cy: f64, rx: f64, ry: f64, rot: f64) -> String {
    const K: f64 = 0.552_284_749_8;
    let (c, s) = (rot.cos(), rot.sin());
    let p = |u: f64, v: f64| [cx + u * rx * c - v * ry * s, cy + u * rx * s + v * ry * c];
    let q = [p(1.0, 0.0), p(1.0, K), p(K, 1.0), p(0.0, 1.0), p(-K, 1.0), p(-1.0, K), p(-1.0, 0.0),
             p(-1.0, -K), p(-K, -1.0), p(0.0, -1.0), p(K, -1.0), p(1.0, -K)];
    let n = |a: [f64; 2]| format!("{} {}", fmt_num(a[0]), fmt_num(a[1]));
    format!("M {} C {} {} {} C {} {} {} C {} {} {} C {} {} {} Z", n(q[0]), n(q[1]), n(q[2]), n(q[3]), n(q[4]), n(q[5]), n(q[6]),
        n(q[7]), n(q[8]), n(q[9]), n(q[10]), n(q[11]), n(q[0]))
}

fn bbox_of<'a>(ps: impl Iterator<Item = &'a Part>) -> Option<[f64; 4]> {
    ps.map(|p| unit_bbox(&p.shape)).reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])])
}

fn slot_set(key: &str) -> Vec<&str> { key.split('+').map(|s| s.trim()).filter(|s| !s.is_empty()).collect() }

fn joint<'a>(joints: &'a [(String, [f64; 2])], name: &str) -> Option<[f64; 2]> {
    joints.iter().find(|(k, _)| k == name).map(|(_, p)| *p)
}

/// 对一组槽位（`*` = 全部）应用变换；支点：显式 pivot > 关节（组合键或首个槽位）> 选中部件外接框中心。
fn apply_xform(parts: &mut [PartDef], key: &str, x: &Xform, joints: &mut [(String, [f64; 2])]) {
    let all = key.trim() == "*";
    let slots = slot_set(key);
    let sel = |p: &PartDef| all || p.belongs(&slots);
    let center = |parts: &[PartDef]| bbox_of(parts.iter().filter(|p| sel(p)).map(|p| &p.part)).map(|b| [(b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0]);
    let pv = match &x.pivot {
        Some(Pivot::At(p)) => Some(*p),
        Some(Pivot::Joint(n)) => joint(joints, n).or_else(|| center(parts)),
        None if all => center(parts),
        None => joint(joints, key).or_else(|| slots.first().and_then(|s| joint(joints, s))).or_else(|| center(parts)),
    };
    let Some(pv) = pv else { return };
    // 关节随所属槽位移动（含经 of 挂在被选槽位上的子槽位，如 head 带着 ears），后续变换以新位置为支点
    let moved: Vec<String> = parts.iter().filter(|p| sel(p)).filter_map(|p| p.part.slot.clone()).collect();
    for p in parts.iter_mut().filter(|p| sel(p)) { p.part.shape = xform_shape(&p.part.shape, x, pv); }
    for (n, q) in joints.iter_mut() {
        if all || slots.contains(&n.as_str()) || moved.iter().any(|m| m == n) { *q = xf_point(*q, x, pv); }
    }
}

fn apply_delta(parts: &mut Vec<PartDef>, d: &Delta, joints: &mut [(String, [f64; 2])]) {
    for s in &d.remove { parts.retain(|p| !p.belongs(&[s.as_str()])); }
    for (slot, new) in &d.replace {
        let new: Vec<PartDef> = new.iter().cloned().map(|mut p| { if p.of.is_none() { p.part.slot.get_or_insert_with(|| slot.clone()); } p }).collect();
        match parts.iter().position(|p| p.belongs(&[slot.as_str()])) {
            Some(i) => {
                parts.retain(|p| !p.belongs(&[slot.as_str()]));
                let at = i.min(parts.len());
                parts.splice(at..at, new);
            }
            None => parts.extend(new),
        }
    }
    for p in &d.add {
        let at = p.before.as_deref().and_then(|b| parts.iter().position(|q| q.part.slot.as_deref() == Some(b)));
        match at { Some(i) => parts.insert(i, p.clone()), None => parts.push(p.clone()) }
    }
    for (k, x) in &d.transform { apply_xform(parts, k, x, joints); }
}

pub fn default_palette() -> Palette {
    Palette::new("#64748b", "#e2e8f0", "#c0392b", "#334155")
}

pub(crate) fn merge_palette(p: &mut Palette, kv: &[(String, String)]) {
    for (k, v) in kv {
        let slot = match k.as_str() {
            "primary" => &mut p.primary, "secondary" => &mut p.secondary, "skin" => &mut p.skin, "hair" => &mut p.hair,
            "accent" => &mut p.accent, "metal" => &mut p.metal, "dark" => &mut p.dark, _ => &mut p.line,
        };
        *slot = v.clone();
    }
}

// ---------- 注册表 ----------

#[derive(Default)]
struct Registry {
    /// 用户库 / 文档定义：同名覆盖，查找优先
    user: Vec<Arc<MotifDef>>,
    builtin: Vec<Arc<MotifDef>>,
    cache: HashMap<String, Option<Arc<Resolved>>>,
}

fn registry() -> &'static RwLock<Registry> {
    static R: OnceLock<RwLock<Registry>> = OnceLock::new();
    R.get_or_init(|| {
        let builtin = crate::assets::BUILTIN.iter().map(|(file, text)| {
            Arc::new(MotifDef::from_json(text).unwrap_or_else(|e| panic!("内置模板 {} 无效：{}", file, e)))
        }).collect();
        RwLock::new(Registry { builtin, ..Default::default() })
    })
}

/// 注册（或同名替换）一个模板；base 不存在或成环时拒绝。
pub fn register(def: MotifDef) -> Result<(), String> {
    if let Some(b) = &def.base {
        if find(b).is_none() { return Err(format!("base 模板 {} 不存在", b)); }
    }
    let mut r = registry().write().unwrap();
    let name = def.name.clone();
    let prev = r.user.iter().position(|d| d.name == name);
    let arc = Arc::new(def);
    match prev { Some(i) => r.user[i] = arc, None => r.user.push(arc) }
    r.cache.clear();
    drop(r);
    if resolve(&name).is_none() {
        let mut r = registry().write().unwrap();
        r.user.retain(|d| d.name != name);
        r.cache.clear();
        return Err(format!("模板 {} 的 base 链成环或过深", name));
    }
    Ok(())
}

/// 用户层（库 / 文档定义）里的同名模板，用于批次失败时回滚注册表。
pub fn user_def(name: &str) -> Option<MotifDef> {
    registry().read().unwrap().user.iter().find(|d| d.name == name).map(|d| (**d).clone())
}

/// 把用户层的某个名字恢复成给定状态（None = 移除）。
pub fn restore_user(name: &str, def: Option<MotifDef>) {
    let mut r = registry().write().unwrap();
    r.user.retain(|d| d.name != name);
    if let Some(d) = def { r.user.push(Arc::new(d)); }
    r.cache.clear();
}

pub fn is_builtin(name: &str) -> bool { registry().read().unwrap().builtin.iter().any(|d| d.name == name) }

/// 按 label 查模板定义：先精确名（用户 > 内置），再关键词（用户 > 内置，注册顺序先到先得）。
pub fn find(label: &str) -> Option<Arc<MotifDef>> {
    let (base, _) = split_label(label);
    let r = registry().read().unwrap();
    let all = || r.user.iter().chain(r.builtin.iter());
    all().find(|d| d.name == base)
        .or_else(|| all().find(|d| d.keywords.iter().any(|k| base.contains(k.as_str()))))
        .cloned()
}

/// 自由文本里点名了哪些模板（名字或关键词），按出现顺序去重；被更长命中覆盖的短词不算（「山洞」不再算「山」）。
pub fn mentioned(text: &str) -> Vec<String> {
    let r = registry().read().unwrap();
    let mut hits: Vec<(usize, usize, String)> = Vec::new();
    for d in r.user.iter().chain(r.builtin.iter()) {
        for k in std::iter::once(&d.name).chain(d.keywords.iter()).filter(|k| !k.is_empty()) {
            hits.extend(text.match_indices(k.as_str()).map(|(i, _)| (i, i + k.len(), d.name.clone())));
        }
    }
    hits.sort_by(|a, b| (b.1 - b.0).cmp(&(a.1 - a.0)));
    let mut taken: Vec<(usize, usize, String)> = Vec::new();
    for h in hits { if !taken.iter().any(|t| h.0 < t.1 && t.0 < h.1) { taken.push(h); } }
    taken.sort_by_key(|t| t.0);
    let mut out: Vec<String> = Vec::new();
    for (_, _, n) in taken { if !out.contains(&n) { out.push(n); } }
    out
}

pub fn resolve(label: &str) -> Option<Arc<Resolved>> {
    let (base, _) = split_label(label);
    if let Some(c) = registry().read().unwrap().cache.get(base) { return c.clone(); }
    let out = resolve_depth(base, 0).map(Arc::new);
    registry().write().unwrap().cache.insert(base.to_string(), out.clone());
    out
}

/// 成品：把模板（含 base 链、派生变换、自动明暗）展开成不依赖任何 base 的独立定义。
/// 姿态仍是相对槽位的增量，关节一并写出，所以展开后姿态照常可用；规格卡是作画坐标，不随成品带出。
pub fn flatten(name: &str) -> Option<MotifDef> {
    let d = find(name)?;
    let r = resolve(name)?;
    let p = &r.palette;
    let palette = [("primary", &p.primary), ("secondary", &p.secondary), ("skin", &p.skin), ("hair", &p.hair),
        ("accent", &p.accent), ("metal", &p.metal), ("dark", &p.dark), ("line", &p.line)]
        .iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    Some(MotifDef {
        name: r.name.clone(), keywords: d.keywords.clone(), base: None, fit: Some(r.fit), class: Some(r.class), faces: Some(r.faces),
        palette, parts: r.parts.clone(), delta: Delta::default(), poses: r.poses.clone(), joints: r.joints.clone(),
        height: r.height, spec: None, auto_shade: false, ports: r.ports.clone(), figure: r.figure.clone(), rig: r.rig,
    })
}

fn metric_size(grade: &str) -> Option<f64> {
    let t = grade.trim().trim_start_matches(['M', 'm']);
    t.parse::<f64>().ok().filter(|n| n.is_finite() && *n > 0.0)
}

fn map_x(s: &Shape, k: f64) -> Shape {
    let m = |p: [f64; 2]| [0.5 + (p[0] - 0.5) * k, p[1]];
    match s {
        Shape::Line(a, b) => Shape::Line(m(*a), m(*b)),
        Shape::Poly(v) => Shape::Poly(v.iter().copied().map(m).collect()),
        Shape::Polygon(v) => Shape::Polygon(v.iter().copied().map(m).collect()),
        Shape::Ellipse { cx, cy, rx, ry, rot } => Shape::Ellipse { cx: 0.5 + (cx - 0.5) * k, cy: *cy, rx: rx * k, ry: *ry, rot: *rot },
        Shape::Cubic { d, closed } => Shape::Cubic { d: crate::scale_cubic(d, 0.5 * (1.0 - k), 0.0, k, 1.0), closed: *closed },
    }
}

fn gear_poly(teeth: u32) -> Vec<[f64; 2]> {
    let n = teeth as usize;
    let (cx, cy, ro, ri) = (0.5, 0.5, 0.46, 0.36);
    let tau = std::f64::consts::TAU;
    let mut v = Vec::with_capacity(n * 4);
    for i in 0..n {
        let a = -std::f64::consts::FRAC_PI_2 + i as f64 * tau / n as f64;
        let da = tau / n as f64;
        let pt = |r: f64, ang: f64| [cx + r * ang.cos(), cy + r * ang.sin()];
        v.push(pt(ri, a));
        v.push(pt(ro, a + da * 0.25));
        v.push(pt(ro, a + da * 0.55));
        v.push(pt(ri, a + da * 0.80));
    }
    v
}

fn apply_cad(name: &str, p: &Params, parts: &mut Vec<PartDef>) {
    match name {
        "齿轮" => {
            if let Some(n) = p.teeth {
                for q in parts.iter_mut() {
                    if q.part.slot.as_deref() == Some("teeth") { q.part.shape = Shape::Polygon(gear_poly(n)); }
                }
            }
            if let Some(d) = p.bore {
                for q in parts.iter_mut() {
                    if q.part.slot.as_deref() == Some("bore") {
                        if let Shape::Ellipse { rx, ry, .. } = &mut q.part.shape { *rx = d / 2.0; *ry = d / 2.0; }
                    }
                }
            }
        }
        "法兰盘" => {
            if let Some(n) = p.holes {
                parts.retain(|q| !matches!(q.part.shape, Shape::Ellipse { rx, ry, .. } if rx < 0.08 && ry < 0.08));
                let r = 0.32;
                for i in 0..n {
                    let a = i as f64 * std::f64::consts::TAU / n as f64;
                    parts.push(PartDef {
                        part: Part { shape: Shape::Ellipse { cx: 0.5 + r * a.cos(), cy: 0.5 + r * a.sin(), rx: 0.045, ry: 0.045, rot: 0.0 }, style: Style::Outline, slot: None },
                        detail: 0, before: None, of: None,
                    });
                }
            }
            if let Some(d) = p.bore {
                for q in parts.iter_mut() {
                    if q.part.slot.as_deref() == Some("bore") {
                        if let Shape::Ellipse { rx, ry, .. } = &mut q.part.shape { *rx = d / 2.0; *ry = d / 2.0; }
                    }
                }
            }
        }
        "六角螺栓" => {
            if let Some(k) = p.grade.as_deref().and_then(metric_size).map(|m| (m / 8.0).clamp(0.5, 2.0)) {
                for q in parts.iter_mut() { q.part.shape = map_x(&q.part.shape, k); }
            }
        }
        _ => {}
    }
}

fn cad_ports(name: &str, p: &Params, mut ports: Vec<(String, [f64; 2], f64)>) -> Vec<(String, [f64; 2], f64)> {
    if name == "法兰盘" {
        if let Some(n) = p.holes {
            ports.retain(|(k, _, _)| !k.starts_with("bolt_"));
            let r = 0.32;
            for i in 0..n {
                let a = i as f64 * std::f64::consts::TAU / n as f64;
                ports.push((format!("bolt_{}", i), [0.5 + r * a.cos(), 0.5 + r * a.sin()], 0.0));
            }
        }
    }
    if name == "六角螺栓" {
        if let Some(k) = p.grade.as_deref().and_then(metric_size).map(|m| (m / 8.0).clamp(0.5, 2.0)) {
            for (_, pt, _) in ports.iter_mut() { pt[0] = 0.5 + (pt[0] - 0.5) * k; }
        }
    }
    ports
}

/// 模板装配端口（单位坐标）；无模板或未声明时为空。CAD 参数会改孔数与端口位置。
pub fn ports_of(label: &str) -> Vec<(String, [f64; 2], f64)> {
    let Some(r) = resolve(label) else { return Vec::new() };
    let p = split_label(label).1;
    let mut ports = cad_ports(&r.name, &p, r.ports.clone());
    // 手持道具的握点跟随实例变换；CAD 装配端口保持原约定
    let flips = matches!((r.faces, p.facing), (Facing::Right, Some(Facing::Left)) | (Facing::Left, Some(Facing::Right))) != p.mirror;
    if ports.iter().any(|e| e.0 == "grip") && (flips || p.scale != 1.0 || p.rotate != 0.0 || p.sx != 1.0 || p.sy != 1.0 || !p.slots.is_empty()) {
        let marks: Vec<(String, [f64; 2])> = ports.iter().map(|e| (e.0.clone(), e.1)).collect();
        let moved: Vec<[f64; 2]> = stage(&r, &p, marks).1.into_iter().map(|e| e.1).collect();
        for (e, m) in ports.iter_mut().zip(moved) { e.1 = m; if flips { e.2 = 180.0 - e.2; } }
    }
    ports
}

pub fn is_riggable(label: &str) -> bool { resolve(label).is_some_and(|r| rig::human(&r)) }

fn figure_of(r: &Resolved, p: &Params) -> (Vec<(String, String)>, bool) {
    if (r.figure.is_empty() && p.figure.is_empty() && p.pose.is_none()) || !rig::human(r) { return (Vec::new(), false); }
    let mut kv = r.figure.clone();
    rig::merge(&mut kv, &p.figure);
    let on = rig::rebuilds(r, &kv, &slot_set(p.pose.as_deref().unwrap_or("")));
    (kv, on)
}

pub fn is_rigged(label: &str) -> bool { resolve(label).is_some_and(|r| figure_of(&r, &split_label(label).1).1) }


/// 实例的标称高度（米）：label 参数 `身高=` 优先，其次模板（含 base 链）的 height。
pub fn height_of(label: &str) -> Option<f64> {
    split_label(label).1.height.or_else(|| resolve(label).and_then(|r| r.height))
}

/// 当前姿态下画出内容的真实高度：骨架动作按站立时的同一比例换算（坐下变矮）。
pub fn posed_height(label: &str) -> Option<f64> {
    let h = height_of(label)?;
    let Some(r) = resolve(label) else { return Some(h) };
    let p = split_label(label).1;
    if !figure_of(&r, &p).1 { return Some(h); }
    let span = |ps: Vec<Part>| crate::to_segments(&ps).iter().flat_map(|(a, b)| [a.1, b.1])
        .fold((f64::MAX, f64::MIN), |m, y| (m.0.min(y), m.1.max(y)));
    let (now, rest) = (span(unit_parts(label)?.1), span(r.parts.iter().filter(|q| q.detail <= p.detail).map(|q| q.part.clone()).collect()));
    let rest = (rest.1 - rest.0) * p.scale * p.sy;
    Some(if rest > 0.0 { h * (now.1 - now.0) / rest } else { h })
}

/// 继承来的姿态按 base 坐标画（如毛驴 walk 换上的腿）；派生层的 transform 也要作用到这些替换 / 新增部件上，
/// 否则马走路时腿会变回毛驴的短腿。支点按 base 全身部件计算，与派生层变换 base 部件时一致。
fn follow_transform(pose: &mut Delta, transform: &[(String, Xform)], base: &[PartDef], joints: &[(String, [f64; 2])]) {
    let mut lists: Vec<Vec<PartDef>> = pose.replace.iter().map(|(slot, list)| list.iter().cloned().map(|mut p| {
        if p.of.is_none() { p.part.slot.get_or_insert_with(|| slot.clone()); }
        p
    }).collect()).collect();
    lists.push(pose.add.clone());
    for list in lists.iter_mut() {
        let mut all: Vec<PartDef> = base.iter().cloned().chain(list.drain(..)).collect();
        let mut j = joints.to_vec();
        for (k, x) in transform { apply_xform(&mut all, k, x, &mut j); }
        list.extend(all.drain(base.len()..));
    }
    pose.add = lists.pop().unwrap_or_default();
    for ((_, list), new) in pose.replace.iter_mut().zip(lists) { *list = new; }
}

fn resolve_depth(label: &str, depth: usize) -> Option<Resolved> {
    if depth > 8 { return None; }
    let d = find(label)?;
    let mut r = match &d.base {
        Some(b) => {
            if find(b).map(|x| x.name == d.name).unwrap_or(true) { return None; }
            resolve_depth(b, depth + 1)?
        }
        None => Resolved {
            name: d.name.clone(), fit: Fit::Stretch, class: Class::Prop, faces: Facing::Front,
            palette: default_palette(), parts: Vec::new(), poses: Vec::new(), joints: Vec::new(), height: None,
            ports: Vec::new(), figure: Vec::new(), rig: None,
        },
    };
    rig::merge(&mut r.figure, &d.figure);
    if d.rig.is_some() { r.rig = d.rig; }
    if d.height.is_some() { r.height = d.height; }
    r.name = d.name.clone();
    if let Some(f) = d.fit { r.fit = f; }
    if let Some(c) = d.class { r.class = c; }
    if let Some(f) = d.faces { r.faces = f; }
    merge_palette(&mut r.palette, &d.palette);
    for (k, p) in &d.joints {
        match r.joints.iter_mut().find(|(n, _)| n == k) { Some(j) => j.1 = *p, None => r.joints.push((k.clone(), *p)) }
    }
    for (k, p, a) in &d.ports {
        match r.ports.iter_mut().find(|(n, _, _)| n == k) {
            Some(slot) => { slot.1 = *p; slot.2 = *a; }
            None => r.ports.push((k.clone(), *p, *a)),
        }
    }
    // 派生层把手臂转开（指路人）或换了头形时，按 base 坐标画的握持 / 笼头不再贴合，放弃继承
    r.poses.retain(|(name, pose)| {
        let own: Vec<&str> = pose.replace.iter().map(|(k, _)| k.as_str()).collect();
        if is_grip_pose(name) {
            !own.iter().any(|k| d.delta.remove.iter().any(|x| x == k))
                && !d.delta.transform.iter().any(|(key, x)| (key.trim() == "*" || slot_set(key).iter().any(|k| own.contains(k))) && (x.rotate != 0.0 || x.mirror))
        } else if name == "bridle" && d.base.is_some() {
            !d.delta.remove.iter().any(|x| x == "head") && !d.delta.replace.iter().any(|(k, _)| k == "head")
        } else { true }
    });
    if !d.delta.transform.is_empty() {
        let (base, j0) = (r.parts.clone(), r.joints.clone());
        for (_, pose) in r.poses.iter_mut() { follow_transform(pose, &d.delta.transform, &base, &j0); }
    }
    if d.auto_shade {
        let mut delta = d.delta.clone();
        for (slot, list) in delta.replace.iter_mut() { *list = auto_shade(list, Some(slot.as_str())); }
        delta.add = auto_shade(&delta.add, None);
        apply_delta(&mut r.parts, &delta, &mut r.joints);
        r.parts.extend(auto_shade(&d.parts, None));
    } else {
        apply_delta(&mut r.parts, &d.delta, &mut r.joints);
        r.parts.extend(d.parts.iter().cloned());
    }
    for (k, v) in &d.poses {
        match r.poses.iter_mut().find(|(n, _)| n == k) { Some(slot) => slot.1 = v.clone(), None => r.poses.push((k.clone(), v.clone())) }
    }
    Some(r)
}

fn mirror_x(s: Shape) -> Shape {
    let m = |p: [f64; 2]| [1.0 - p[0], p[1]];
    match s {
        Shape::Line(a, b) => Shape::Line(m(a), m(b)),
        Shape::Poly(v) => Shape::Poly(v.into_iter().map(m).collect()),
        Shape::Polygon(v) => Shape::Polygon(v.into_iter().map(m).collect()),
        Shape::Ellipse { cx, cy, rx, ry, rot } => Shape::Ellipse { cx: 1.0 - cx, cy, rx, ry, rot: -rot },
        Shape::Cubic { d, closed } => Shape::Cubic { d: crate::scale_cubic(&d, 1.0, 0.0, -1.0, 1.0), closed },
    }
}

/// 握持姿态：`hold` 持物、`lead` 牵绳。手势有方向，叠加时最后应用。
pub fn is_grip_pose(name: &str) -> bool { matches!(name, "hold" | "lead") }

/// 实例上生效的握持姿态。
pub fn grip_pose(label: &str) -> Option<String> {
    let pose = split_label(label).1.pose?;
    if !slot_set(&pose).into_iter().any(is_grip_pose) { return None; }
    let r = resolve(label)?;
    slot_set(&pose).into_iter().rev().find(|n| is_grip_pose(n) && knows(&r, n)).map(String::from)
}

fn knows(r: &Resolved, name: &str) -> bool { r.poses.iter().any(|(k, _)| k == name) || (rig::is_action(name) && rig::human(r)) }

pub fn has_pose(label: &str, name: &str) -> bool { resolve(label).is_some_and(|r| knows(&r, name)) }

/// 模板数据里自带的姿态（不含通用骨架动作）。
pub fn has_data_pose(label: &str, name: &str) -> bool { resolve(label).is_some_and(|r| r.poses.iter().any(|(k, _)| k == name)) }

/// 某只手自己的握持姿态名。
pub fn grip_pose_for(label: &str, hand: &str, pose: &str) -> Option<String> {
    let r = resolve(label)?;
    let name = if hand == "hand_l" && rig::human(&r) { format!("{}_l", pose) } else { pose.to_string() };
    knows(&r, &name).then_some(name)
}

/// 改写 label 里的部分实例参数，其余原样保留；`facing` / `pose` 的中文别名一并替换。
pub fn with_params(label: &str, kv: &[(&str, String)]) -> String {
    let (base, _) = split_label(label);
    let inner = label.find(['(', '（']).map(|i| {
        label[i..].trim_start_matches(['(', '（']).trim_end().trim_end_matches([')', '）'])
    }).unwrap_or("");
    let canon = |k: &str| match k { "朝向" => "facing".to_string(), "姿态" => "pose".to_string(), "隐藏" | "去掉" => "hide".to_string(), "hair" => k.to_string(), o => rig::key(o).unwrap_or(o).to_string() };
    let mut out: Vec<String> = inner.split([',', '，', ';']).map(str::trim).filter(|e| !e.is_empty())
        .filter(|e| { let k = canon(e.split(['=', ':', '：']).next().unwrap_or("").trim()); !kv.iter().any(|(n, _)| canon(n) == k) })
        .map(String::from).collect();
    out.extend(kv.iter().filter(|(_, v)| !v.is_empty()).map(|(k, v)| format!("{}={}", k, v)));
    if out.is_empty() { base.to_string() } else { format!("{}({})", base, out.join(", ")) }
}

pub fn is_hand(slot: &str) -> bool { slot == "hand" || slot.starts_with("hand_") }

fn mid(b: [f64; 4]) -> [f64; 2] { [(b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0] }
fn mid_of(parts: &[PartDef], slot: &str) -> Option<[f64; 2]> {
    bbox_of(parts.iter().filter(|p| p.part.slot.as_deref() == Some(slot)).map(|p| &p.part)).map(mid)
}

/// 握持姿态里主事的那只手：姿态换掉的手，否则离身体中线较远的一只。
fn grip_slot(r: &Resolved) -> Option<String> {
    let has = |s: &str| r.parts.iter().any(|p| p.part.slot.as_deref() == Some(s));
    for (name, d) in &r.poses {
        if !is_grip_pose(name) { continue; }
        if let Some(h) = d.replace.iter().map(|(k, _)| k.as_str()).chain(d.transform.iter().flat_map(|(k, _)| slot_set(k)))
            .find(|k| is_hand(k) && has(k)) { return Some(h.to_string()); }
    }
    let c = mid(bbox_of(r.parts.iter().filter(|p| !p.part.style.is_cast_shadow()).map(|p| &p.part))?)[0];
    ["hand_r", "hand_l", "hand"].into_iter().filter_map(|s| mid_of(&r.parts, s).map(|m| (s, (m[0] - c).abs())))
        .fold(None, |best: Option<(&str, f64)>, x| match best { Some(b) if b.1 + 0.01 >= x.1 => Some(b), _ => Some(x) })
        .map(|(s, _)| s.to_string())
}

const BODY: [&str; 12] = ["robe", "sash", "body", "head", "beard", "mustache", "turban", "hair", "neck", "cape", "cloak", "belt"];

/// 手里原本拿着的槽位：非身体部位且碰到手。
fn carried_in(r: &Resolved, hb: [f64; 4]) -> Vec<String> {
    let mut carried: Vec<String> = Vec::new();
    for q in &r.parts {
        let Some(s) = q.part.slot.as_deref() else { continue };
        if q.of.is_some() || BODY.contains(&s) || ["arm", "hand", "foot", "leg", "head"].iter().any(|p| s.starts_with(p))
            || carried.iter().any(|c| c == s) { continue; }
        let hit = crate::to_segments(std::slice::from_ref(&q.part)).iter().any(|(a, b)| (0..=8).any(|i| {
            let t = i as f64 / 8.0;
            let (x, y) = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
            x >= hb[0] && x <= hb[2] && y >= hb[1] && y <= hb[3]
        })) || (matches!(q.part.style, Style::Fill { .. }) && is_inside_part(&q.part, mid(hb)));
        if hit { carried.push(s.to_string()); }
    }
    carried
}

/// 实例某只手自带的持物槽位（刀、矛）。
pub fn carried(label: &str, hand: &str) -> Vec<String> {
    let Some(r) = resolve(label) else { return Vec::new() };
    let hidden = split_label(label).1.hide;
    bbox_of(r.parts.iter().filter(|p| p.part.slot.as_deref() == Some(hand)).map(|p| &p.part))
        .map(|hb| carried_in(&r, hb).into_iter().filter(|s| !hidden.contains(s)).collect()).unwrap_or_default()
}

/// 应用一个姿态。握持姿态额外处理：手里原有的东西（刀、矛、杖）跟着手走，五官朝伸手一侧偏转。
fn apply_pose(r: &Resolved, name: &str, d: &Delta, parts: &mut Vec<PartDef>, joints: &mut [(String, [f64; 2])]) {
    let hand = if is_grip_pose(name) { grip_slot(r) } else if name.ends_with("_l") && is_grip_pose(&name[..name.len() - 2]) && !r.poses.iter().any(|(k, _)| k == name) { Some("hand_l".to_string()) } else { None };
    let rest = hand.as_deref().and_then(|h| bbox_of(r.parts.iter().filter(|p| p.part.slot.as_deref() == Some(h)).map(|p| &p.part)).map(|b| (h, b)));
    let Some((hand, hb)) = rest else { return apply_delta(parts, d, joints) };
    let carried: Vec<String> = carried_in(r, hb).into_iter().filter(|s| !d.replace.iter().any(|(k, _)| k == s)).collect();
    let before = mid_of(parts, hand).unwrap_or(mid(hb));
    apply_delta(parts, d, joints);
    let Some(now) = mid_of(parts, hand) else { return };
    let ground = bbox_of(r.parts.iter().filter(|p| !p.part.style.is_cast_shadow()).map(|p| &p.part)).map(|b| b[3]).unwrap_or(1.0);
    for s in carried {
        let Some(b) = bbox_of(parts.iter().filter(|p| p.belongs(&[s.as_str()])).map(|p| &p.part)) else { continue };
        // 拄地的长杆仍拄在地上
        let dy = if b[3] > ground - 0.05 && b[3] - b[1] > 0.5 { 0.0 } else { now[1] - before[1] };
        apply_xform(parts, &s, &Xform { dx: now[0] - before[0], dy, ..Default::default() }, joints);
    }
    if r.faces == Facing::Front {
        let Some(face) = bbox_of(parts.iter().filter(|p| p.part.slot.as_deref() == Some("head")).map(|p| &p.part)) else { return };
        let w = face[2] - face[0];
        let x = Xform { dx: if now[0] >= mid(face)[0] { 0.09 * w } else { -0.09 * w }, ..Default::default() };
        for q in parts.iter_mut() {
            let slot = q.part.slot.as_deref();
            let feature = match slot {
                Some("mustache") | Some("beard") => true,
                None if q.of.as_deref() == Some("head") => {
                    let b = unit_bbox(&q.part.shape);
                    !matches!(q.part.style, Style::Fill { ink, .. } if OVERLAY.contains(&ink))
                        && b[0] > face[0] + 0.1 * w && b[2] < face[2] - 0.1 * w && b[1] > face[1]
                }
                _ => false,
            };
            if feature { q.part.shape = xform_shape(&q.part.shape, &x, [0.0, 0.0]); }
        }
    }
}

fn is_inside_part(p: &Part, at: [f64; 2]) -> bool {
    let poly = contour_pts(std::slice::from_ref(p));
    poly.len() >= 3 && inside(&poly, at)
}

/// 归一化部件（未映射到锚框）：姿态 → 槽位微调 → 整体缩放 / 旋转 → 细节过滤 → 朝向镜像。
pub fn unit_parts(label: &str) -> Option<(Arc<Resolved>, Vec<Part>)> {
    let r = resolve(label)?;
    let (_, p) = split_label(label);
    let out = staged(label, &r, &p).0;
    Some((r, out))
}

/// 骨架关节在实例上的位置（单位坐标）：seat / saddle / back / chest / lap / shoulder / grip_l / grip_r 等。
pub fn rig_point(label: &str, name: &str) -> Option<[f64; 2]> {
    let r = resolve(label)?;
    let (_, p) = split_label(label);
    if !figure_of(&r, &p).1 { return None; }
    joint(&staged(label, &r, &p).1, name)
}

/// 实例朝向：1 右，-1 左，0 正面。
pub fn facing_dir(label: &str) -> f64 {
    let Some(r) = resolve(label) else { return 0.0 };
    match staged(label, &r, &split_label(label).1).2 { Facing::Right => 1.0, Facing::Left => -1.0, Facing::Front => 0.0 }
}

type Staged = (Vec<Part>, Vec<(String, [f64; 2])>, Facing);

/// 骨架与人群生成较贵，同一实例在构图和绘制里会被反复取用，按 label 缓存。
fn staged(label: &str, r: &Arc<Resolved>, p: &Params) -> Staged {
    if !figure_of(r, p).1 { return stage(r, p, Vec::new()); }
    static C: OnceLock<std::sync::Mutex<HashMap<String, (Arc<Resolved>, Staged)>>> = OnceLock::new();
    let cache = C.get_or_init(Default::default);
    if let Some((o, s)) = cache.lock().unwrap().get(label) { if Arc::ptr_eq(o, r) { return s.clone(); } }
    let s = stage(r, p, Vec::new());
    let mut c = cache.lock().unwrap();
    if c.len() > 256 { c.clear(); }
    c.insert(label.to_string(), (r.clone(), s.clone()));
    s
}

const MARK: &str = "@@mark:";

fn stage(r: &Arc<Resolved>, p: &Params, mut marks: Vec<(String, [f64; 2])>) -> Staged {
    let mut parts = r.parts.clone();
    apply_cad(&r.name, p, &mut parts);
    let mut joints = r.joints.clone();
    let mut faces = r.faces;
    let (kv, rigged) = figure_of(r, p);
    if rigged {
        let b = rig::build(r, &kv, &slot_set(p.pose.as_deref().unwrap_or("")));
        parts = b.parts;
        joints = b.joints.clone();
        marks = b.joints;
        faces = if b.turned { Facing::Right } else { Facing::Front };
    } else if let Some(pose) = &p.pose {
        // 笼头先戴上再随头部转；握持姿态最后定形，不被走路摆臂带偏
        let mut names = slot_set(pose);
        names.sort_by_key(|n| if *n == "bridle" { 0 } else if is_grip_pose(n) { 2 } else { 1 });
        for name in names {
            if let Some((_, d)) = r.poses.iter().find(|(n, _)| n == name) {
                apply_pose(&r, name, d, &mut parts, &mut joints);
                if r.faces == Facing::Front && is_grip_pose(name) {
                    let x = grip_slot(&r).and_then(|h| mid_of(&parts, &h)).map(|m| m[0]).unwrap_or(1.0);
                    faces = if x >= 0.5 { Facing::Right } else { Facing::Left };
                }
            } else if let Some(d) = rig::offhand(r, name) {
                apply_pose(r, name, &d, &mut parts, &mut joints);
                if faces == Facing::Front { faces = Facing::Left; }
            }
        }
    }
    if !rigged && !kv.is_empty() { rig::touch_up(r, &kv, &mut parts); }
    for h in &p.hide { parts.retain(|q| !q.belongs(&[h.as_str()])); }
    // 握着东西时转动手臂、骨架人物转动上段肢体，下段与手里的东西一起动
    let gripping = !rigged && rig::human(r) && p.pose.as_deref().is_some_and(|q| slot_set(q).iter().any(|n| is_grip_pose(n) || rig::offhand(r, n).is_some()));
    for (i, (n, m)) in marks.iter().enumerate() {
        let of = n.strip_prefix("grip_").filter(|_| rigged).map(|s| format!("hand_{}", s));
        parts.push(PartDef { part: Part { shape: Shape::Line(*m, *m), style: Style::Outline, slot: Some(format!("{}{}", MARK, i)) }, detail: 0, before: None, of });
    }
    for (k, x) in &p.slots {
        if rigged || (gripping && matches!(k.as_str(), "arm_l" | "arm_r")) {
            let mut x = x.clone();
            if x.pivot.is_none() { x.pivot = joint(&joints, k).map(Pivot::At); }
            apply_xform(&mut parts, &rig::chain(r, k), &x, &mut joints);
        } else { apply_xform(&mut parts, k, x, &mut joints); }
    }
    if p.scale != 1.0 || p.rotate != 0.0 || p.sx != 1.0 || p.sy != 1.0 {
        let is_shadow = |q: &PartDef| matches!(q.part.style, Style::Fill { ink: Ink::Shadow, .. });
        if let Some(b) = bbox_of(parts.iter().filter(|q| !is_shadow(q)).map(|q| &q.part)) {
            let bottom = [(b[0] + b[2]) / 2.0, b[3]];
            if p.scale != 1.0 || p.sx != 1.0 || p.sy != 1.0 {
                let x = Xform { scale: p.scale, sx: p.sx, sy: p.sy, ..Default::default() };
                for q in parts.iter_mut() { q.part.shape = xform_shape(&q.part.shape, &x, bottom); }
            }
            if p.rotate != 0.0 {
                let b = bbox_of(parts.iter().filter(|q| !is_shadow(q)).map(|q| &q.part)).unwrap_or(b);
                let x = Xform { rotate: p.rotate, ..Default::default() };
                let c = [(b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0];
                for q in parts.iter_mut().filter(|q| !is_shadow(q)) { q.part.shape = xform_shape(&q.part.shape, &x, c); }
                if r.class != Class::Floating {
                    if let Some(nb) = bbox_of(parts.iter().filter(|q| !is_shadow(q)).map(|q| &q.part)) {
                        let x = Xform { dy: b[3] - nb[3], ..Default::default() };
                        for q in parts.iter_mut().filter(|q| !is_shadow(q)) { q.part.shape = xform_shape(&q.part.shape, &x, [0.0, 0.0]); }
                    }
                }
            }
        }
    }
    let flip = matches!((faces, p.facing), (Facing::Right, Some(Facing::Left)) | (Facing::Left, Some(Facing::Right))) != p.mirror;
    if !marks.is_empty() {
        let from = parts.len() - marks.len();
        for (m, q) in marks.iter_mut().zip(parts.drain(from..)) {
            if let Shape::Line(a, _) = q.part.shape { m.1 = if flip { [1.0 - a[0], a[1]] } else { a }; }
        }
    }
    if flip { faces = match faces { Facing::Left => Facing::Right, Facing::Right => Facing::Left, f => f }; }
    let out = parts.into_iter().filter(|q| q.detail <= p.detail).map(|q| {
        let mut part = q.part;
        if flip { part.shape = mirror_x(part.shape); }
        part
    }).collect();
    (out, marks, faces)
}

/// 实例上的握点（单位坐标，已含姿态与镜像）：指定的手，或握持姿态主事的那只手。
pub fn grip_anchor(label: &str, hand: Option<&str>) -> Option<(String, [f64; 2])> {
    let r = resolve(label)?;
    let (parts, marks, _) = staged(label, &r, &split_label(label).1);
    let at = |s: &str| {
        if let (true, Some(side)) = (is_hand(s), s.strip_prefix("hand_")) {
            if let Some(m) = joint(&marks, &format!("grip_{}", side)) { return parts.iter().any(|p| p.slot.as_deref() == Some(s)).then(|| (s.to_string(), m)); }
        }
        bbox_of(parts.iter().filter(|p| p.slot.as_deref() == Some(s))).map(|b| (s.to_string(), mid(b)))
    };
    match hand {
        Some(h) => at(h),
        None if !marks.is_empty() && at("hand_r").is_some() => at("hand_r"),
        None => grip_slot(&r).and_then(|s| at(&s)).or_else(|| parts.iter().filter_map(|p| p.slot.as_deref()).filter(|s| is_hand(s)).find_map(at)),
    }
}

/// 实例上系绳的点（单位坐标）：笼头环 > 头的前下方 > 轮廓朝前一侧的中上部。
pub fn tether_anchor(label: &str) -> Option<[f64; 2]> {
    let (r, parts) = unit_parts(label)?;
    let of = |s: &str| bbox_of(parts.iter().filter(|p| p.slot.as_deref() == Some(s)));
    for s in ["rein_ring", "bridle", "collar"] { if let Some(b) = of(s) { return Some(mid(b)); } }
    let all = bbox_of(parts.iter().filter(|p| !p.style.is_cast_shadow()))?;
    // 人牵人：系在对方手上
    if is_rigged(label) { if let Some((_, h)) = grip_anchor(label, Some("hand_r")) { return Some(h); } }
    if let Some(h) = grip_slot(&r).and_then(|s| of(&s)) { return Some(mid(h)); }
    if let Some(h) = of("head") {
        let side = if mid(h)[0] >= mid(all)[0] { 0.7 } else { 0.3 };
        return Some([h[0] + side * (h[2] - h[0]), h[1] + 0.72 * (h[3] - h[1])]);
    }
    let (_, p) = split_label(label);
    let left = (matches!((r.faces, p.facing), (Facing::Right, Some(Facing::Left)) | (Facing::Left, Some(Facing::Right))) != p.mirror) != (r.faces == Facing::Left);
    let fx = if r.faces == Facing::Front { 0.5 } else if left { 0.3 } else { 0.7 };
    Some([all[0] + fx * (all[2] - all[0]), all[1] + 0.45 * (all[3] - all[1])])
}

/// 模板自身（含姿态）的 transform 引用了不存在的槽位时返回说明，空串表示都有效。
pub fn unknown_transform_slots(name: &str) -> String {
    let Some(d) = find(name) else { return String::new() };
    let Some(r) = resolve(name) else { return String::new() };
    let mut have: Vec<&str> = Vec::new();
    for q in &r.parts { for s in [q.part.slot.as_deref(), q.of.as_deref()].into_iter().flatten() { if !have.contains(&s) { have.push(s); } } }
    let keys = d.delta.transform.iter().chain(d.poses.iter().flat_map(|(_, p)| p.transform.iter())).map(|(k, _)| k.as_str());
    let mut bad: Vec<&str> = Vec::new();
    for k in keys { for s in slot_set(k) { if s != "*" && !have.contains(&s) && !bad.contains(&s) { bad.push(s); } } }
    if bad.is_empty() { String::new() } else { format!("transform 引用了不存在的槽位 {}（可用：{}）", bad.join("、"), have.join("、")) }
}

/// 实例参数自检：未知键、未知姿态、未知槽位；返回给模型的提示，空表示全部生效。
pub fn check_params(label: &str) -> Vec<String> {
    let Some(r) = resolve(label) else { return Vec::new() };
    let (_, p) = split_label(label);
    let mut out = Vec::new();
    if !p.unknown.is_empty() {
        out.push(format!("「{}」无法识别的参数：{}（可用 facing pose detail rotate scale sx sy mirror 身高 hide 颜色角色=#hex 槽位.rotate/scale/sx/sy/dx/dy/mirror 齿数 孔数 孔径 规格）", r.name, p.unknown.join("、")));
    }
    if p.teeth.is_some() || p.holes.is_some() || p.bore.is_some() || p.grade.is_some() {
        let ok = match r.name.as_str() {
            "齿轮" => p.holes.is_none() && p.grade.is_none(),
            "法兰盘" => p.teeth.is_none() && p.grade.is_none(),
            "六角螺栓" => p.teeth.is_none() && p.holes.is_none() && p.bore.is_none(),
            _ => false,
        };
        if !ok {
            out.push(format!("「{}」不接受这些工程参数（齿轮：齿数/孔径；法兰盘：孔数/孔径；六角螺栓：规格）", r.name));
        }
    }
    let human = rig::human(&r);
    if human && p.unknown.iter().any(|u| rig::key(u.split(['=', ':', '：']).next().unwrap_or("").trim()).is_some()) {
        out.push(format!("人物参数可用：{}", rig::vocab()));
    }
    if !human && !p.figure.is_empty() {
        out.push(format!("「{}」不是人形，不接受 {}（自定义人物可在模板里写 \"rig\":\"human\"）", r.name, p.figure.iter().map(|e| e.0.as_str()).collect::<Vec<_>>().join("、")));
    }
    let rigged = human && figure_of(&r, &p).1;
    if let Some(pose) = &p.pose {
        let bad: Vec<&str> = slot_set(pose).into_iter().filter(|n| !knows(&r, n)).collect();
        if !bad.is_empty() {
            let mut have: Vec<&str> = r.poses.iter().map(|(k, _)| k.as_str()).collect();
            if human { for a in rig::action_names() { if !have.contains(&a) { have.push(a); } } }
            out.push(format!("「{}」没有姿态 {}（可用：{}）", r.name, bad.join("、"), have.join("、")));
        }
    }
    let slots: Vec<&str> = r.parts.iter().filter_map(|q| q.part.slot.as_deref().or(q.of.as_deref())).collect();
    let bad: Vec<&str> = p.slots.iter().flat_map(|(k, _)| slot_set(k)).chain(p.hide.iter().map(|s| s.as_str()))
        .filter(|s| *s != "*" && !slots.contains(s) && !(rigged && rig::is_slot(s))).collect();
    if !bad.is_empty() {
        let mut uniq: Vec<&str> = Vec::new();
        for s in &slots { if !uniq.contains(s) { uniq.push(s); } }
        out.push(format!("「{}」没有槽位 {}（可用：{}）", r.name, bad.join("、"), uniq.join("、")));
    }
    out
}

fn unit_bbox(s: &Shape) -> [f64; 4] {
    let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    let mut add = |x: f64, y: f64| { b[0] = b[0].min(x); b[1] = b[1].min(y); b[2] = b[2].max(x); b[3] = b[3].max(y); };
    match s {
        Shape::Line(a, c) => { add(a[0], a[1]); add(c[0], c[1]); }
        Shape::Poly(v) | Shape::Polygon(v) => for q in v { add(q[0], q[1]); },
        Shape::Ellipse { cx, cy, rx, ry, rot } => {
            let (ex, ey) = if *rot == 0.0 { (*rx, *ry) } else { let r = rx.max(*ry); (r, r) };
            add(cx - ex, cy - ey); add(cx + ex, cy + ey);
        }
        Shape::Cubic { d, .. } => {
            let v: Vec<f64> = d.split_whitespace().filter_map(|t| t.parse().ok()).collect();
            for q in v.chunks_exact(2) { add(q[0], q[1]); }
        }
    }
    b
}

/// 部件在 n×n 单位网格上的覆盖格（闭合几何按奇偶规则填充，开放几何按 1 格半径描线）。
fn part_cells(part: &Part, n: usize) -> Vec<usize> {
    let segs = crate::to_segments(std::slice::from_ref(part));
    let closed = matches!(&part.shape, Shape::Polygon(_) | Shape::Ellipse { .. } | Shape::Cubic { closed: true, .. });
    let mut on = vec![false; n * n];
    let nf = n as f64;
    if closed {
        for gy in 0..n {
            let y = (gy as f64 + 0.5) / nf;
            let mut xs: Vec<f64> = segs.iter().filter(|(a, b)| (a.1 <= y) != (b.1 <= y))
                .map(|(a, b)| a.0 + (y - a.1) / (b.1 - a.1) * (b.0 - a.0)).collect();
            xs.sort_by(f64::total_cmp);
            for w in xs.chunks_exact(2) {
                for gx in 0..n {
                    let x = (gx as f64 + 0.5) / nf;
                    if x >= w[0] && x <= w[1] { on[gy * n + gx] = true; }
                }
            }
        }
    }
    for (a, b) in &segs {
        let steps = (((b.0 - a.0).abs().max((b.1 - a.1).abs())) * nf * 2.0).ceil().max(1.0) as usize;
        for k in 0..=steps {
            let t = k as f64 / steps as f64;
            let (x, y) = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
            let (gx, gy) = ((x * nf).floor() as i64, (y * nf).floor() as i64);
            if gx >= 0 && gy >= 0 && (gx as usize) < n && (gy as usize) < n { on[gy as usize * n + gx as usize] = true; }
        }
    }
    on.iter().enumerate().filter(|(_, v)| **v).map(|(i, _)| i).collect()
}

/// 模板结构自检：部件与主体断开、落不到底边（落地线 y=1）。返回给模型的修正提示，空表示通过。
pub fn lint(label: &str) -> Vec<String> {
    let Some(r) = resolve(label) else { return Vec::new() };
    let mut out = lint_parts(&r, &r.parts, "");
    if let Some(def) = find(&r.name).filter(|d| d.base.is_none() && !is_builtin(&d.name)) {
        let mut mine: Vec<&str> = def.parts.iter().filter_map(|q| q.part.slot.as_deref()).collect();
        mine.sort_unstable();
        mine.dedup();
        let reg = registry().read().unwrap();
        let near = reg.builtin.iter().filter(|b| b.base.is_none()).map(|b| {
            (b.name.clone(), mine.iter().filter(|s| b.parts.iter().any(|q| q.part.slot.as_deref() == Some(**s))).count())
        }).max_by_key(|(_, n)| *n);
        drop(reg);
        if let Some((b, n)) = near.filter(|(_, n)| *n >= 4) {
            out.push(format!("「{}」从零画了 {} 个与「{}」同名的槽位：改用 \"base\":\"{}\" 派生，只 replace 有区别的部位（腿、头等直接继承，结构和姿态都更稳）", r.name, n, b, b));
        }
    }
    if let Some(rows) = find(&r.name).and_then(|d| d.spec.clone()).and_then(|sp| check_spec(&r.name, &sp).map(|rows| (sp.tol, rows))) {
        if let Some(w) = spec_misses(&r.name, rows.0, &rows.1) { out.push(w); }
        else if let Some(sp) = find(&r.name).and_then(|d| d.spec.clone()) {
            if let Some(w) = spec_path_misses(&r.name, &sp) { out.push(w); }
        }
    }
    // 每个姿态也要结构完整（如缩放过的头在低头姿态里脱离脖子）
    for (name, d) in &r.poses {
        let (mut parts, mut joints) = (r.parts.clone(), r.joints.clone());
        apply_pose(&r, name, d, &mut parts, &mut joints);
        out.extend(lint_parts(&r, &parts, name));
    }
    out
}

/// 本层新画的实色部件里有没有任何明暗叠层（shade/light/spec/glow）：模型画的模板常常一层都没有。
pub fn has_overlays(d: &MotifDef) -> bool {
    d.parts.iter().chain(d.delta.add.iter()).chain(d.delta.replace.iter().flat_map(|(_, l)| l.iter()))
        .any(|q| matches!(q.part.style, Style::Fill { ink, .. } if OVERLAY.contains(&ink)))
}

/// 自动明暗：给缺叠层的实色部件补暗部（贴右下轮廓的月牙）与左上高光（整个落在轮廓内才加），
/// 叠层 `of` 宿主槽位，随它变换 / 替换 / 删除；detail=1，远景 detail=0 时自动省略。
fn auto_shade(list: &[PartDef], replace_slot: Option<&str>) -> Vec<PartDef> {
    let overlay = |q: &PartDef| matches!(q.part.style, Style::Fill { ink, .. } if OVERLAY.contains(&ink));
    let host = |q: &PartDef| q.part.slot.clone().or_else(|| replace_slot.map(String::from));
    let lit = |slot: &Option<String>| slot.is_some() && list.iter().any(|q| overlay(q) && (q.of == *slot || host(q) == *slot));
    let r4 = |v: f64| (v * 1e4).round() / 1e4;
    let mut out = Vec::new();
    for q in list {
        out.push(q.clone());
        let Style::Fill { ink, .. } = q.part.style else { continue };
        if OVERLAY.contains(&ink) || matches!(ink, Ink::Shadow | Ink::Line) || q.of.is_some() || lit(&host(q)) { continue; }
        let poly: Vec<[f64; 2]> = crate::to_segments(std::slice::from_ref(&q.part)).iter().map(|(a, _)| [a.0, a.1]).collect();
        if poly.len() < 3 { continue; }
        let b = unit_bbox(&q.part.shape);
        let (w, h) = (b[2] - b[0], b[3] - b[1]);
        if w.min(h) < 0.03 { continue; }
        let overlay_of = |shape: Shape, ink: Ink| PartDef {
            part: Part { shape, style: Style::Fill { ink, line: false }, slot: None },
            detail: 1, before: q.before.clone(), of: host(q),
        };
        if let Some(ring) = crescent(&poly, b) {
            out.push(overlay_of(Shape::Polygon(ring.iter().map(|p| [r4(p[0]), r4(p[1])]).collect()), Ink::Shade));
        }
        let (rx, ry) = (0.13 * w, 0.06 * h);
        let spot = [[0.33, 0.27], [0.3, 0.4], [0.4, 0.45]].iter().map(|f| [b[0] + f[0] * w, b[1] + f[1] * h]).find(|&[cx, cy]| {
            [[cx, cy], [cx - rx, cy], [cx + rx, cy], [cx, cy - ry], [cx, cy + ry]].iter().all(|p| inside(&poly, *p))
        });
        if let Some([cx, cy]) = spot {
            out.push(overlay_of(Shape::Ellipse { cx: r4(cx), cy: r4(cy), rx: r4(rx), ry: r4(ry), rot: 0.0 }, Ink::Light));
        }
    }
    out
}

/// 月牙暗部：每个轮廓点沿内法线收进 d·max(0, n·L)（L 指向右下背光侧），取原轮廓与内轮廓之间的环
/// （反向内环 + 零宽桥 = 挖洞）：朝左上的边宽度为 0，腹部、背侧最厚，凹形（驼峰鞍部）也成立；收进后出界的点退回轮廓上。
fn crescent(poly: &[[f64; 2]], b: [f64; 4]) -> Option<Vec<[f64; 2]>> {
    let n = poly.len();
    let d = 0.16 * (b[2] - b[0]).min(b[3] - b[1]);
    let area2: f64 = (0..n).map(|i| { let (a, c) = (poly[i], poly[(i + 1) % n]); a[0] * c[1] - c[0] * a[1] }).sum();
    let sign = if area2 > 0.0 { 1.0 } else { -1.0 };
    let unit = |v: [f64; 2]| { let l = v[0].hypot(v[1]); if l < 1e-12 { [0.0, 0.0] } else { [v[0] / l, v[1] / l] } };
    let edge_n: Vec<[f64; 2]> = (0..n).map(|i| { let (a, c) = (poly[i], poly[(i + 1) % n]); unit([sign * (c[1] - a[1]), -sign * (c[0] - a[0])]) }).collect();
    let vert_n: Vec<[f64; 2]> = (0..n).map(|i| {
        let mut s = [0.0, 0.0];
        for k in 0..8 { let e = edge_n[(i + n * 4 + k - 4) % n]; s[0] += e[0]; s[1] += e[1]; }
        unit(s)
    }).collect();
    let l = unit([0.45, 0.89]);
    let inner: Vec<[f64; 2]> = (0..n).map(|i| {
        let k = d * (vert_n[i][0] * l[0] + vert_n[i][1] * l[1]).max(0.0);
        let q = [poly[i][0] - vert_n[i][0] * k, poly[i][1] - vert_n[i][1] * k];
        if k > 0.0 && inside(poly, q) { q } else { poly[i] }
    }).collect();
    if inner.iter().zip(poly).all(|(a, b)| a == b) { return None; }
    let mut ring = poly.to_vec();
    ring.push(poly[0]);
    ring.push(inner[0]);
    ring.extend(inner[1..].iter().rev());
    ring.push(inner[0]);
    Some(ring)
}

fn inside(poly: &[[f64; 2]], p: [f64; 2]) -> bool {
    let mut c = false;
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
        if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < a[0] + (p[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]) { c = !c; }
    }
    c
}

/// 模板自身画出的部件（base 已解析 + 本层 remove/replace/add + 自有 parts），不含本层 transform：
/// 规格卡写的是作画坐标，派生时再整体挪动（如马拉长腿、身体上移）不算偏离。
fn drawn_parts(d: &MotifDef) -> Option<Vec<PartDef>> {
    let mut parts = match &d.base { Some(b) => resolve(b)?.parts.clone(), None => Vec::new() };
    let mut joints = Vec::new();
    let pre = Delta { transform: Vec::new(), ..d.delta.clone() };
    apply_delta(&mut parts, &pre, &mut joints);
    parts.extend(d.parts.iter().cloned());
    Some(parts)
}

/// 规格卡逐点核对：每个关键点到该槽位（slot 本身，不含 of 挂件）轮廓的最近距离。
pub fn check_spec(name: &str, spec: &Spec) -> Option<Vec<SpecRow>> {
    let d = find(name)?;
    let parts = drawn_parts(&d)?;
    Some(spec.points.iter().map(|(slot, n, at)| {
        let own: Vec<Part> = parts.iter().filter(|q| q.of.is_none() && q.part.slot.as_deref() == Some(slot.as_str())).map(|q| q.part.clone()).collect();
        let segs = crate::to_segments(&own);
        let dev = segs.iter().map(|&(a, b)| seg_dist(*at, [a.0, a.1], [b.0, b.1])).reduce(f64::min);
        SpecRow { slot: slot.clone(), name: n.clone(), at: *at, dev }
    }).collect())
}

fn seg_dist(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let (vx, vy) = (b[0] - a[0], b[1] - a[1]);
    let l2 = vx * vx + vy * vy;
    let t = if l2 < 1e-18 { 0.0 } else { (((p[0] - a[0]) * vx + (p[1] - a[1]) * vy) / l2).clamp(0.0, 1.0) };
    ((p[0] - a[0] - t * vx).powi(2) + (p[1] - a[1] - t * vy).powi(2)).sqrt()
}

/// 规格卡报告：每点「槽位.名字 (x,y) 偏 d」，命中/未命中一目了然。
pub fn spec_report(name: &str, tol: f64, rows: &[SpecRow]) -> String {
    let hit = rows.iter().filter(|r| r.dev.is_some_and(|d| d <= tol)).count();
    let max = rows.iter().filter_map(|r| r.dev).fold(0.0, f64::max);
    let each: Vec<String> = rows.iter().map(|r| match r.dev {
        Some(d) => format!("{}.{} ({},{}) 偏 {:.3}{}", r.slot, r.name, fmt_num(r.at[0]), fmt_num(r.at[1]), d, if d <= tol { "" } else { " ✗" }),
        None => format!("{}.{} 槽位不存在 ✗", r.slot, r.name),
    }).collect();
    format!("「{}」规格卡 {}/{} 点命中（容差 {}，最大偏差 {:.3}）：{}", name, hit, rows.len(), fmt_num(tol), max, each.join("；"))
}

/// 关键点都落在轮廓上之后，再查沿轮廓的顺序，以及相邻关键点之间是否鼓出两端的包围盒。
pub fn spec_path_misses(name: &str, spec: &Spec) -> Option<String> {
    let d = find(name)?;
    let parts = drawn_parts(&d)?;
    let mut notes = Vec::new();
    let mut by_slot: Vec<(String, Vec<([f64; 2], String)>)> = Vec::new();
    for (slot, n, at) in &spec.points {
        match by_slot.iter_mut().find(|(s, _)| s == slot) {
            Some((_, v)) => v.push((*at, n.clone())),
            None => by_slot.push((slot.clone(), vec![(*at, n.clone())])),
        }
    }
    for (slot, pts) in by_slot {
        if pts.len() < 2 { continue; }
        let own: Vec<Part> = parts.iter().filter(|q| q.of.is_none() && q.part.slot.as_deref() == Some(slot.as_str())).map(|q| q.part.clone()).collect();
        let poly = contour_pts(&own);
        if poly.len() < 3 { continue; }
        let closed = own.iter().any(|p| matches!(&p.shape, Shape::Polygon(_) | Shape::Ellipse { .. } | Shape::Cubic { closed: true, .. }));
        let idxs: Vec<usize> = pts.iter().map(|(at, _)| nearest_idx(&poly, *at)).collect();
        if !contour_ordered(&idxs, poly.len(), closed) {
            notes.push(format!("{}.{} 关键点沿轮廓的顺序与规格卡不一致（规格顺序：{}）", slot, pts[0].1, pts.iter().map(|(_, n)| n.as_str()).collect::<Vec<_>>().join("→")));
            continue;
        }
        let lim = (spec.tol * 2.0).max(0.04);
        for i in 0..pts.len() - 1 {
            let (a, b) = (pts[i].0, pts[i + 1].0);
            let bulge = span_overshoot(&poly, idxs[i], idxs[i + 1], closed, a, b);
            if bulge > lim {
                notes.push(format!("{}.{}→{} 之间轮廓鼓出 {:.3}（容差 {:.3}）", slot, pts[i].1, pts[i + 1].1, bulge, lim));
            }
        }
    }
    if notes.is_empty() { None } else { Some(format!("「{}」规格卡未命中：{}", name, notes.join("；"))) }
}

fn contour_pts(parts: &[Part]) -> Vec<[f64; 2]> {
    let segs = crate::to_segments(parts);
    let mut pts = Vec::new();
    for (a, b) in segs {
        if pts.is_empty() { pts.push([a.0, a.1]); }
        pts.push([b.0, b.1]);
    }
    if pts.len() >= 2 && pts[0] == *pts.last().unwrap() { pts.pop(); }
    pts
}

fn nearest_idx(poly: &[[f64; 2]], p: [f64; 2]) -> usize {
    poly.iter().enumerate().min_by(|(_, a), (_, b)| {
        let da = (a[0] - p[0]).hypot(a[1] - p[1]);
        let db = (b[0] - p[0]).hypot(b[1] - p[1]);
        da.total_cmp(&db)
    }).map(|(i, _)| i).unwrap_or(0)
}

fn contour_ordered(idxs: &[usize], _n: usize, closed: bool) -> bool {
    if idxs.windows(2).any(|w| w[0] == w[1]) { return false; }
    let wraps = idxs.windows(2).filter(|w| w[1] < w[0]).count();
    if closed { wraps <= 1 } else { wraps == 0 }
}

fn span_overshoot(poly: &[[f64; 2]], ia: usize, ib: usize, closed: bool, a: [f64; 2], b: [f64; 2]) -> f64 {
    let n = poly.len();
    if n == 0 { return 0.0; }
    let mut k = ia;
    let mut worst: f64 = 0.0;
    let minx = a[0].min(b[0]); let maxx = a[0].max(b[0]);
    let miny = a[1].min(b[1]); let maxy = a[1].max(b[1]);
    for _ in 0..=n {
        let p = poly[k];
        worst = worst.max((minx - p[0]).max(0.0)).max((p[0] - maxx).max(0.0))
            .max((miny - p[1]).max(0.0)).max((p[1] - maxy).max(0.0));
        if k == ib { break; }
        k = if closed { (k + 1) % n } else { (k + 1).min(n - 1) };
        if !closed && k == n - 1 && ib != n - 1 && k != ib { break; }
    }
    worst
}

fn spec_misses(name: &str, tol: f64, rows: &[SpecRow]) -> Option<String> {
    let bad: Vec<String> = rows.iter().filter(|r| !r.dev.is_some_and(|d| d <= tol)).map(|r| match r.dev {
        Some(d) => format!("{}.{} 应过 ({},{}) 实偏 {:.3}", r.slot, r.name, fmt_num(r.at[0]), fmt_num(r.at[1]), d),
        None => format!("{}.{} 的槽位 {} 不存在", r.slot, r.name, r.slot),
    }).collect();
    if bad.is_empty() { return None; }
    Some(format!("「{}」规格卡未命中 {}/{}（容差 {}）：{}；把这些点原样写进该槽位的 through 关键点", name, bad.len(), rows.len(), fmt_num(tol), bad.join("；")))
}

/// 从意图文本里读关键点规格卡：一行里用 → 连起来的「名字 (x,y)」（≥3 个），槽位取该行第一个英文标识符（缺省 body）。
pub fn parse_spec_card(text: &str) -> Option<Spec> {
    let mut points = Vec::new();
    for line in text.lines() {
        let chunks: Vec<&str> = line.split('→').collect();
        if chunks.len() < 3 { continue; }
        let mut pts = Vec::new();
        for c in &chunks {
            let (Some(l), Some(r)) = (c.rfind(['(', '（']), c.rfind([')', '）'])) else { continue };
            if r <= l { continue; }
            let inner = &c[l + c[l..].chars().next().unwrap().len_utf8()..r];
            let xy: Vec<f64> = inner.split([',', '，']).filter_map(|t| t.trim().parse().ok()).collect();
            if xy.len() != 2 { continue; }
            let head = c[..l].trim_end();
            let name = head.rsplit(|ch: char| ch.is_whitespace() || "：:，,。".contains(ch)).next().unwrap_or("").trim();
            pts.push((if name.is_empty() { format!("点{}", pts.len() + 1) } else { name.to_string() }, [xy[0], xy[1]]));
        }
        if pts.len() < 3 { continue; }
        let first = line.split('→').next().unwrap_or("");
        let slot = first.split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
            .find(|w| !w.is_empty() && w.chars().next().unwrap().is_ascii_alphabetic() && *w != "through")
            .unwrap_or("body").to_string();
        points.extend(pts.into_iter().map(|(n, at)| (slot.clone(), n, at)));
    }
    if points.is_empty() { None } else { Some(Spec { tol: 0.02, points }) }
}

fn lint_parts(r: &Resolved, parts: &[PartDef], pose: &str) -> Vec<String> {
    let who = if pose.is_empty() { format!("「{}」", r.name) } else { format!("「{}」姿态 {}", r.name, pose) };
    let solid: Vec<(String, &Part)> = parts.iter().enumerate().filter(|(_, q)| match &q.part.style {
        Style::Fill { ink, .. } => !OVERLAY.contains(ink) && *ink != Ink::Shadow,
        _ => true,
    }).map(|(i, q)| (q.part.slot.clone().or_else(|| q.of.clone()).unwrap_or_else(|| format!("部件{}", i + 1)), &q.part)).collect();
    let mut out = Vec::new();
    if solid.is_empty() { return out; }
    if pose.is_empty() {
        // 填充部件退化成线（如腿写成 M x y L x y2 … Z）：画出来只剩一根描边
        let thin: Vec<&str> = solid.iter().filter(|(_, p)| matches!(p.style, Style::Fill { .. }) && {
            let area = crate::to_segments(std::slice::from_ref(*p)).iter()
                .map(|(a, b)| a.0 * b.1 - b.0 * a.1).sum::<f64>().abs() / 2.0;
            let b = unit_bbox(&p.shape);
            area < 0.0004 && (b[2] - b[0]).max(b[3] - b[1]) > 0.05
        }).map(|(n, _)| n.as_str()).collect();
        if !thin.is_empty() {
            out.push(format!("{}填充部件没有面积：{}；填充形状须围出宽度（腿画成有粗细的闭合形，或改用 through 列出左右两侧关键点）", who, thin.join("、")));
        }
    }
    const N: usize = 96;
    let cells: Vec<Vec<usize>> = solid.iter().map(|(_, p)| part_cells(p, N)).collect();
    // 并集网格的 8 连通分量
    let mut comp = vec![usize::MAX; N * N];
    for c in cells.iter().flatten() { comp[*c] = usize::MAX - 1; }
    let mut sizes: Vec<usize> = Vec::new();
    for i in 0..N * N {
        if comp[i] != usize::MAX - 1 { continue; }
        let id = sizes.len();
        let (mut stack, mut size) = (vec![i], 0);
        comp[i] = id;
        while let Some(k) = stack.pop() {
            size += 1;
            let (x, y) = ((k % N) as i64, (k / N) as i64);
            for (dx, dy) in [(-1, -1), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)] {
                let (nx, ny) = (x + dx, y + dy);
                if nx < 0 || ny < 0 || nx >= N as i64 || ny >= N as i64 { continue; }
                let j = ny as usize * N + nx as usize;
                if comp[j] == usize::MAX - 1 { comp[j] = id; stack.push(j); }
            }
        }
        sizes.push(size);
    }
    let Some(main) = (0..sizes.len()).max_by_key(|&i| sizes[i]) else { return out };
    let main_cells: Vec<usize> = (0..N * N).filter(|&i| comp[i] == main).collect();
    let mut loose: Vec<String> = Vec::new();
    for (k, (name, part)) in solid.iter().enumerate() {
        if cells[k].is_empty() || cells[k].iter().any(|&c| comp[c] == main) { continue; }
        if loose.iter().any(|l| l.starts_with(&format!("{}(", name))) { continue; }
        // 落在地上的小物件（散落的金币、石子）允许独立
        let b = unit_bbox(&part.shape);
        if (b[2] - b[0]) * (b[3] - b[1]) < 0.006 && b[3] >= 0.93 { continue; }
        let d2 = cells[k].iter().flat_map(|&a| main_cells.iter().map(move |&m| {
            let (dx, dy) = ((a % N) as f64 - (m % N) as f64, (a / N) as f64 - (m / N) as f64);
            dx * dx + dy * dy
        })).fold(f64::MAX, f64::min);
        loose.push(format!("{}(间隙 {:.2})", name, (d2.sqrt() - 1.0).max(0.0) / N as f64));
    }
    if !loose.is_empty() {
        out.push(format!("{}部件与主体不相连：{}；肢体、头、尾须与躯干重叠一点，不要留缝", who, loose.join("、")));
    }
    let bboxes: Vec<[f64; 4]> = solid.iter().map(|(_, p)| unit_bbox(&p.shape)).collect();
    if matches!(r.class, Class::Character | Class::Prop | Class::Terrain) {
        let bottom = bboxes.iter().map(|b| b[3]).fold(f64::MIN, f64::max);
        if bottom < 0.93 {
            out.push(format!("{}最低点 y={:.2}，没落到底边：单位框底边 y=1 是落地线，脚/底部须画到 0.95~1", who, bottom));
        }
    }
    out
}

/// 模板库摘要：名字、来源、类别、槽位、姿态，供模型选择 / 派生。
#[derive(Clone, Debug)]
pub struct Summary { pub name: String, pub builtin: bool, pub class: Class, pub faces: Facing, pub slots: Vec<String>, pub poses: Vec<String> }

pub fn library() -> Vec<Summary> {
    let names: Vec<(String, bool)> = {
        let r = registry().read().unwrap();
        let user: Vec<(String, bool)> = r.user.iter().map(|d| (d.name.clone(), false)).collect();
        let builtin = r.builtin.iter().filter(|d| !r.user.iter().any(|u| u.name == d.name)).map(|d| (d.name.clone(), true));
        user.into_iter().chain(builtin).collect()
    };
    names.into_iter().filter_map(|(n, builtin)| {
        let r = resolve(&n)?;
        let mut slots: Vec<String> = Vec::new();
        for p in &r.parts { if let Some(s) = &p.part.slot { if !slots.contains(s) { slots.push(s.clone()); } } }
        Some(Summary { name: n, builtin, class: r.class, faces: r.faces, slots, poses: r.poses.iter().map(|(k, _)| k.clone()).collect() })
    }).collect()
}

/// 用户库目录里的 `*.json` 全部注册；返回（成功数，失败信息）。
pub fn load_dir(dir: &std::path::Path) -> (usize, Vec<String>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return (0, Vec::new()) };
    let mut files: Vec<_> = rd.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json")).collect();
    files.sort();
    let (mut ok, mut errs) = (0, Vec::new());
    // base 可能指向同目录里的其他模板：多轮注册直到没有进展
    let mut pending: Vec<(std::path::PathBuf, MotifDef)> = Vec::new();
    for f in files {
        match std::fs::read_to_string(&f).map_err(|e| e.to_string()).and_then(|t| MotifDef::from_json(&t)) {
            Ok(d) => pending.push((f, d)),
            Err(e) => errs.push(format!("{}：{}", f.display(), e)),
        }
    }
    loop {
        let before = pending.len();
        pending.retain(|(_, d)| if register(d.clone()).is_ok() { ok += 1; false } else { true });
        if pending.is_empty() || pending.len() == before { break; }
    }
    for (f, d) in pending { errs.push(format!("{}：{}", f.display(), register(d).unwrap_err())); }
    (ok, errs)
}

/// 安全文件名：去掉路径分隔与控制字符。
pub fn file_stem(name: &str) -> String {
    name.chars().map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { '_' } else { c }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn label_params_parse_in_both_languages() {
        let (b, p) = split_label("毛驴(facing=left, pose=walk, detail=1)");
        assert_eq!((b, p.facing, p.pose.as_deref(), p.detail), ("毛驴", Some(Facing::Left), Some("walk"), 1));
        let (b, p) = split_label("阿里巴巴（朝向=右，姿态=raise）");
        assert_eq!((b, p.facing, p.pose.as_deref(), p.detail), ("阿里巴巴", Some(Facing::Right), Some("raise"), 2));
        assert_eq!(split_label("山洞/芝麻开门").0, "山洞/芝麻开门");
    }

    #[test]
    fn path_normalization_accepts_svg_style_and_rejects_relative() {
        assert_eq!(normalize_d("M0.1,0.2 C0.2,0.3 0.4,0.5 0.6,0.7Z").unwrap(), "M 0.1 0.2 C 0.2 0.3 0.4 0.5 0.6 0.7 Z");
        assert_eq!(normalize_d("M 0.1 0.2 L 0.3-0.1").unwrap(), "M 0.1 0.2 L 0.3 -0.1");
        assert!(normalize_d("M 0.1 0.2 l 0.1 0.1").unwrap_err().contains("绝对坐标"));
        assert!(normalize_d("M 0.1 0.2 L 3 0.1").unwrap_err().contains("超出"));
    }

    #[test]
    fn json_roundtrip_is_lossless() {
        let src = r##"{"name":"测试器物","match":["测试器"],"fit":"contain","class":"prop","faces":"right",
            "palette":{"primary":"#112233"},
            "parts":[{"ellipse":[0.5,0.978,0.3,0.02],"ink":"shadow","line":false},
                     {"d":"M 0.2 0.9 C 0.2 0.4 0.8 0.4 0.8 0.9 Z","slot":"body"},
                     {"d":"M 0.3 0.6 C 0.4 0.55 0.6 0.55 0.7 0.6","ink":"dark","w":1.5},
                     {"line":[[0.1,0.9],[0.9,0.9]],"style":"dashed"}],
            "poses":{"tilt":{"replace":{"body":[{"d":"M 0.25 0.9 C 0.3 0.4 0.85 0.45 0.8 0.9 Z"}]}}}}"##;
        let d = MotifDef::from_json(src).unwrap();
        let back = MotifDef::from_json(&d.to_json()).unwrap();
        assert_eq!(d, back);
        assert_eq!(d.parts[2].detail, 2, "细节线默认 detail=2");
        assert!(MotifDef::from_json(r#"{"name":"x","parts":[{"line":[[0,0],[1,1]],"style":"fill"}]}"#).unwrap_err().contains("不能填色"));
    }

    #[test]
    fn derived_template_replaces_slot_and_pose_and_facing_apply() {
        register(MotifDef::from_json(r#"{"name":"单元测试基","fit":"contain","faces":"right","parts":[
            {"d":"M 0.1 0.9 L 0.5 0.1 L 0.6 0.9 Z","slot":"body"},
            {"d":"M 0.6 0.5 L 0.9 0.5","ink":"dark","slot":"arm"}],
            "poses":{"up":{"replace":{"arm":[{"d":"M 0.6 0.5 L 0.8 0.2","ink":"dark"}]}}}}"#).unwrap()).unwrap();
        register(MotifDef::from_json(r##"{"name":"单元测试派生","base":"单元测试基","palette":{"primary":"#ff0000"},
            "replace":{"body":[{"d":"M 0.2 0.9 L 0.5 0.2 L 0.7 0.9 Z"}]},"add":[{"ellipse":[0.5,0.3,0.05,0.05],"ink":"skin","before":"body"}]}"##).unwrap()).unwrap();
        let (r, parts) = unit_parts("单元测试派生").unwrap();
        assert_eq!(r.palette.primary, "#ff0000");
        assert_eq!(r.fit, Fit::Contain);
        assert_eq!(parts.len(), 3);
        assert!(matches!(parts[0].shape, Shape::Ellipse { .. }), "add before=body 插在身体之前");
        assert_eq!(parts[1].slot.as_deref(), Some("body"), "替换件继承槽位名");
        let (_, up) = unit_parts("单元测试派生(pose=up, facing=left)").unwrap();
        let Shape::Cubic { d, .. } = &up[2].shape else { panic!() };
        assert!(d.starts_with("M 0.4000 0.5000 L 0.2000 0.2000"), "姿态替换后再镜像：{}", d);
        let (_, flat) = unit_parts("单元测试派生(detail=0)").unwrap();
        assert_eq!(flat.len(), 2, "detail=0 去掉细节线");
        assert!(register(MotifDef::from_json(r#"{"name":"孤儿","base":"不存在的模板"}"#).unwrap()).is_err());
    }

    #[test]
    fn lint_flags_detached_parts_and_floating_templates() {
        let names: Vec<String> = registry().read().unwrap().builtin.iter().map(|d| d.name.clone()).collect();
        for n in &names {
            assert!(lint(n).is_empty(), "{}：{:?}", n, lint(n));
        }
        register(MotifDef::from_json(r#"{"name":"测试断腿兽","class":"character","parts":[
            {"d":"M 0.2 0.95 L 0.3 0.95 L 0.25 0.8 Z","slot":"leg"},
            {"ellipse":[0.5,0.45,0.35,0.2],"slot":"body"},
            {"ellipse":[0.95,0.12,0.04,0.04],"slot":"head"}]}"#).unwrap()).unwrap();
        let w = lint("测试断腿兽");
        assert_eq!(w.len(), 1, "{:?}", w);
        assert!(w[0].contains("leg") && w[0].contains("head") && !w[0].contains("body"), "{:?}", w);
        // 真实本地模型画出的骆驼：头、尾与躯干外接框重叠但实际断开
        register(MotifDef::from_json(r#"{"name":"测试模型骆驼","class":"character","parts":[
            {"d":"M 0.1 0.97 C 0.1 0.7 0.2 0.6 0.3 0.6 C 0.4 0.6 0.5 0.5 0.6 0.5 C 0.7 0.5 0.8 0.6 0.8 0.97 Z","slot":"body"},
            {"d":"M 0.1 0.97 C 0.1 0.8 0.15 0.8 0.15 0.97 Z","slot":"leg_hind"},
            {"d":"M 0.8 0.6 C 0.85 0.5 0.9 0.4 0.9 0.3 C 0.9 0.2 0.85 0.15 0.8 0.15 C 0.75 0.15 0.7 0.2 0.7 0.3 C 0.7 0.4 0.75 0.5 0.8 0.6 Z","slot":"head"},
            {"d":"M 0.1 0.6 C 0.05 0.5 0.05 0.4 0.1 0.3 C 0.15 0.4 0.15 0.5 0.1 0.6 Z","slot":"tail"}]}"#).unwrap()).unwrap();
        let w = lint("测试模型骆驼");
        assert!(w.len() == 2 && w[0].contains("head(") && w[0].contains("tail(") && !w[0].contains("leg_hind"), "{:?}", w);
        assert!(w[1].contains("4 个与「毛驴」同名"), "从零画的四足兽同时提示改派生：{:?}", w);
        register(MotifDef::from_json(r#"{"name":"测试悬空罐","class":"prop","parts":[{"ellipse":[0.5,0.5,0.3,0.3],"slot":"body"}]}"#).unwrap()).unwrap();
        let w = lint("测试悬空罐");
        assert!(w.len() == 1 && w[0].contains("0.80"), "{:?}", w);
        // 基础造型完整、只有某个姿态把头甩出去也要报，并点名姿态
        register(MotifDef::from_json(r#"{"name":"测试甩头兽","class":"character","parts":[
            {"ellipse":[0.5,0.6,0.35,0.38],"slot":"body"},
            {"ellipse":[0.8,0.3,0.1,0.1],"slot":"head"}],
            "poses":{"甩头":{"transform":{"head":{"move":[0.15,-0.2]}}}}}"#).unwrap()).unwrap();
        let w = lint("测试甩头兽");
        assert!(w.len() == 1 && w[0].contains("姿态 甩头") && w[0].contains("head"), "{:?}", w);
        // 真实本地模型输出：腿写成零宽的闭合线，画出来只剩细线
        register(MotifDef::from_json(r#"{"name":"测试线腿兽","class":"character","parts":[
            {"d":"M 0.2 0.97 L 0.2 0.6 C 0.2 0.6 0.2 0.6 0.2 0.6 Z","slot":"leg_hind"},
            {"ellipse":[0.5,0.45,0.35,0.2],"slot":"body"},
            {"d":"M 0.7 0.97 L 0.68 0.6 L 0.74 0.6 L 0.76 0.97 Z","slot":"leg_fore"}]}"#).unwrap()).unwrap();
        let w = lint("测试线腿兽");
        assert!(w.len() == 1 && w[0].contains("没有面积") && w[0].contains("leg_hind") && !w[0].contains("leg_fore"), "{:?}", w);
        // 闭合边方向一致：小椭圆（放大后的耳朵）面积按真实值算，不误报
        let ear = Part { shape: Shape::Ellipse { cx: 0.41, cy: 0.17, rx: 0.0156, ry: 0.026, rot: 0.0 }, style: Style::Fill { ink: Ink::Primary, line: true }, slot: None };
        let area = crate::to_segments(std::slice::from_ref(&ear)).iter().map(|(a, b)| a.0 * b.1 - b.0 * a.1).sum::<f64>().abs() / 2.0;
        assert!((area - std::f64::consts::PI * 0.0156 * 0.026).abs() < 2e-5, "{}", area);
        // 真实本地模型输出：从零画却沿用毛驴槽位名 → 建议派生；派生的不提示
        register(MotifDef::from_json(r#"{"name":"测试零画骆驼","class":"character","parts":[
            {"d":"M 0.25 0.97 L 0.25 0.6 L 0.3 0.6 L 0.3 0.97 Z","slot":"leg_hind"},
            {"d":"M 0.65 0.97 L 0.65 0.6 L 0.7 0.6 L 0.7 0.97 Z","slot":"leg_fore"},
            {"ellipse":[0.5,0.5,0.3,0.15],"slot":"body"},
            {"ellipse":[0.82,0.32,0.08,0.06],"slot":"head"},
            {"d":"M 0.7 0.45 L 0.8 0.3 L 0.84 0.33 L 0.75 0.5 Z","slot":"neck"}]}"#).unwrap()).unwrap();
        let w = lint("测试零画骆驼");
        assert!(w.iter().any(|m| m.contains("\"base\":\"毛驴\"") && m.contains("5 个")), "{:?}", w);
        register(MotifDef::from_json(r#"{"name":"测试派生骆驼","base":"毛驴","remove":["saddle"]}"#).unwrap()).unwrap();
        assert!(lint("测试派生骆驼").is_empty(), "{:?}", lint("测试派生骆驼"));
    }

    fn slot_box(parts: &[Part], slot: &str) -> [f64; 4] {
        bbox_of(parts.iter().filter(|p| p.slot.as_deref() == Some(slot))).unwrap()
    }
    fn not_shadow(ps: &[Part]) -> [f64; 4] { bbox_of(ps.iter().filter(|p| !matches!(p.style, Style::Fill { ink: Ink::Shadow, .. }))).unwrap() }
    fn close(a: [f64; 4], b: [f64; 4]) -> bool { a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-6) }

    #[test]
    fn through_keypoints_fit_smooth_cubics_that_pass_every_point() {
        let d = MotifDef::from_json(r#"{"name":"测试关键点","class":"prop","parts":[
            {"through":[[0.2,0.9,"左下"],[0.3,0.3,"峰1"],[0.5,0.5,"鞍凹",0],[0.7,0.3,"峰2"],[0.8,0.9]],"slot":"body"},
            {"through":[[0.1,0.95],[0.9,0.95]],"closed":false}]}"#).unwrap();
        let Shape::Cubic { d: body, closed } = &d.parts[0].part.shape else { panic!() };
        assert!(*closed && body.ends_with('Z'));
        let segs: Vec<Vec<f64>> = body.split(" C ").skip(1).map(|s| s.trim_end_matches(" Z").split(' ').map(|v| v.parse().unwrap()).collect()).collect();
        assert_eq!(segs.len(), 5, "闭合 5 点 = 5 段");
        let ends: Vec<[f64; 2]> = segs.iter().map(|s| [s[4], s[5]]).collect();
        assert_eq!(ends, vec![[0.3, 0.3], [0.5, 0.5], [0.7, 0.3], [0.8, 0.9], [0.2, 0.9]], "每段终点就是关键点");
        assert_eq!([segs[0][2], segs[0][3]], [0.25, 0.3667], "进峰1 的控制点 = 峰1 − (鞍凹 − 左下)/6");
        assert_eq!([segs[1][2], segs[1][3], segs[2][0], segs[2][1]], [0.5, 0.5, 0.5, 0.5], "带 0 的鞍凹是尖角");
        assert!(matches!(&d.parts[1].part.shape, Shape::Cubic { closed: false, .. }));
        assert!(matches!(d.parts[1].part.style, Style::Stroke { .. }), "不闭合默认描线");
        assert_eq!(MotifDef::from_json(&d.to_json()).unwrap(), d, "落成 d 后往返无损");
        assert!(MotifDef::from_json(r#"{"name":"x","parts":[{"through":[[0.1,0.1],[0.2,0.2]]}]}"#).is_err(), "闭合至少 3 点");
        assert!(MotifDef::from_json(r#"{"name":"x","parts":[{"through":[[0.1,0.1],[0.2,0.2],[3,0.2]]}]}"#).is_err());
    }

    #[test]
    fn xform_is_exact_for_points_ellipses_and_paths() {
        let x = Xform { rotate: 90.0, ..Default::default() };
        let q = xf_point([1.0, 0.5], &x, [0.5, 0.5]);
        assert!((q[0] - 0.5).abs() < 1e-12 && (q[1] - 1.0).abs() < 1e-12, "屏幕顺时针 90°：{:?}", q);
        let m = Xform { mirror: true, scale: 2.0, dx: 0.1, ..Default::default() };
        let q = xf_point([0.6, 0.5], &m, [0.5, 0.5]);
        assert!((q[0] - 0.4).abs() < 1e-12 && (q[1] - 0.5).abs() < 1e-12, "镜像→缩放→平移：{:?}", q);
        let Shape::Ellipse { cx, rx, rot, .. } = xform_shape(&Shape::Ellipse { cx: 0.6, cy: 0.5, rx: 0.1, ry: 0.05, rot: 0.2 }, &m, [0.5, 0.5]) else { panic!() };
        assert!((cx - 0.4).abs() < 1e-12 && (rx - 0.2).abs() < 1e-12 && (rot + 0.2).abs() < 1e-12);
        let Shape::Cubic { d, .. } = xform_shape(&Shape::Cubic { d: "M 0.6 0.5 C 0.6 0.5 0.6 0.5 0.6 0.5 Z".into(), closed: true }, &x, [0.5, 0.5]) else { panic!() };
        assert_eq!(d, "M 0.5 0.6 C 0.5 0.6 0.5 0.6 0.5 0.6 Z");
    }

    #[test]
    fn instance_params_rotate_scale_recolor_and_slot_tweaks() {
        let (n, p) = split_label("毛驴(rotate=15, 缩放=0.8, primary=#ff0000, 线色=黑, head.rotate=-20, head+mane.dx=0.02, tail.镜像)");
        assert_eq!(n, "毛驴");
        assert_eq!((p.rotate, p.scale), (15.0, 0.8));
        assert_eq!(p.colors, vec![("primary".to_string(), "#ff0000".to_string()), ("line".to_string(), "#2a2420".to_string())]);
        assert_eq!(p.slots.len(), 3);
        assert_eq!(p.slots[0].1.rotate, -20.0);
        assert_eq!(p.slots[1].0, "head+mane");
        assert!(p.slots[2].1.mirror);
        assert!(p.unknown.is_empty());
        assert_eq!(crate::palette("毛驴(颜色=棕)").primary, "#8b5a2b");
        assert_eq!(crate::palette("毛驴").primary, "#9b9187");
        // 整体镜像与 facing 叠加：mirror 再翻一次
        let (_, base) = unit_parts("毛驴").unwrap();
        let (_, m) = unit_parts("毛驴(镜像=true)").unwrap();
        let (_, lm) = unit_parts("毛驴(facing=left, mirror)").unwrap();
        assert!(slot_box(&m, "head")[2] < 0.5 && slot_box(&base, "head")[0] > 0.5);
        assert!(close(slot_box(&lm, "head"), slot_box(&base, "head")));
        assert!(split_label("毛驴(翻转=true)").1.mirror && split_label("毛驴(翻转=true)").1.unknown.is_empty());
    }

    #[test]
    fn slot_tweak_turns_head_with_its_details_about_the_joint() {
        let (_, base) = unit_parts("毛驴").unwrap();
        let (_, turned) = unit_parts("毛驴(head.rotate=40)").unwrap();
        assert_eq!(base.len(), turned.len());
        let moved: Vec<usize> = (0..base.len()).filter(|&i| base[i] != turned[i]).collect();
        // head 本体 + 9 个附属细节（两只耳朵、口鼻、眼睛、鼻孔、嘴）一起动，其余部件不动
        assert_eq!(moved.len(), 10, "{:?}", moved);
        assert!(!close(slot_box(&base, "head"), slot_box(&turned, "head")));
        assert!(close(slot_box(&base, "body"), slot_box(&turned, "body")));
        let (_, back) = unit_parts("毛驴(pose=look_back)").unwrap();
        let (h0, h1) = (slot_box(&base, "head"), slot_box(&back, "head"));
        assert!(h1[0] < h0[0] - 0.1, "回头：头镜像到关节左侧 {:?} → {:?}", h0, h1);
    }

    #[test]
    fn whole_rotate_stays_grounded_and_scale_keeps_bottom_center() {
        let (_, base) = unit_parts("油罐").unwrap();
        let (_, tilted) = unit_parts("油罐(rotate=30)").unwrap();
        let (b0, b1) = (not_shadow(&base), not_shadow(&tilted));
        assert!((b0[3] - b1[3]).abs() < 1e-6, "转完重新落地：{} vs {}", b0[3], b1[3]);
        assert!(b1[2] - b1[0] > b0[2] - b0[0], "倾斜后更宽");
        let (_, small) = unit_parts("油罐(scale=0.5)").unwrap();
        let b2 = not_shadow(&small);
        assert!((b2[3] - b0[3]).abs() < 1e-6 && ((b2[0] + b2[2]) - (b0[0] + b0[2])).abs() < 1e-6);
        assert!(((b2[2] - b2[0]) - 0.5 * (b0[2] - b0[0])).abs() < 1e-6);
        let (_, sun) = unit_parts("太阳(rotate=30)").unwrap();
        assert!(!sun.is_empty());
    }

    #[test]
    fn stretch_hide_height_and_child_joints_vary_one_template() {
        let (_, base) = unit_parts("阿里巴巴").unwrap();
        let b0 = not_shadow(&base);
        let (_, fat) = unit_parts("阿里巴巴(胖瘦=1.3)").unwrap();
        let b1 = not_shadow(&fat);
        assert!(((b1[2] - b1[0]) - 1.3 * (b0[2] - b0[0])).abs() < 1e-6, "胖瘦只拉宽");
        assert!(((b1[3] - b1[1]) - (b0[3] - b0[1])).abs() < 1e-6 && (b1[3] - b0[3]).abs() < 1e-6, "高度与落地不变");
        let (_, tall) = unit_parts("阿里巴巴(高矮=1.2)").unwrap();
        let b2 = not_shadow(&tall);
        assert!(((b2[3] - b2[1]) - 1.2 * (b0[3] - b0[1])).abs() < 1e-6 && (b2[3] - b0[3]).abs() < 1e-6);
        let (_, bare) = unit_parts("阿里巴巴(hide=turban+beard)").unwrap();
        assert!(!bare.iter().any(|p| matches!(p.slot.as_deref(), Some("turban") | Some("beard"))), "隐藏槽位连同挂件");
        assert!(bare.len() < base.len());
        assert!(check_params("阿里巴巴(hide=尾巴)").iter().any(|n| n.contains("尾巴")), "隐藏不存在的槽位要报");
        assert!(check_params("阿里巴巴(sx=1.2,身高=1.2,hide=turban)").is_empty());

        assert_eq!(height_of("毛驴"), Some(1.7));
        assert_eq!(height_of("大盗"), Some(1.85), "身高沿 base 链继承");
        assert_eq!(height_of("阿里巴巴(身高=1.2)"), Some(1.2), "label 参数优先");
        assert_eq!(height_of("太阳"), None);

        // 椭圆非等比拉伸：轴对齐时仍是椭圆，半径按轴缩放
        let e = xform_shape(&Shape::Ellipse { cx: 0.5, cy: 0.5, rx: 0.1, ry: 0.2, rot: 0.0 }, &Xform { sx: 2.0, ..Default::default() }, [0.5, 0.5]);
        assert!(matches!(e, Shape::Ellipse { rx, ry, .. } if (rx - 0.2).abs() < 1e-9 && (ry - 0.2).abs() < 1e-9));

        // 子槽位关节随父槽位走：先转 head 再缩 ears，耳朵仍贴在头上
        let text = r##"{"name":"测试小耳驴","base":"毛驴","transform":{"neck+mane+head":{"rotate":-25,"pivot":"neck"},"ears":{"scale":0.5}}}"##;
        register(MotifDef::from_json(text).unwrap()).unwrap();
        let (_, p) = unit_parts("测试小耳驴").unwrap();
        let (ears, head) = (slot_box(&p, "ears"), slot_box(&p, "head"));
        assert!(ears[3] > head[1] - 0.01, "耳根贴着头顶：ears 底 {} vs head 顶 {}", ears[3], head[1]);
    }

    #[test]
    fn spec_card_is_data_and_lint_reports_each_keypoint_deviation() {
        let intent = "body 用 through 关键点画（闭合），按顺序经过：臀 (0.18,0.47) → 后肩 (0.27,0.35) → 峰1顶 (0.37,0.18) → 鞍凹 (0.46,0.33) → 峰2顶 (0.56,0.20)。\n主色用驼色。";
        let card = parse_spec_card(intent).unwrap();
        assert_eq!(card.points.len(), 5);
        assert_eq!(card.points[0], ("body".into(), "臀".into(), [0.18, 0.47]));
        assert_eq!(card.points[4], ("body".into(), "峰2顶".into(), [0.56, 0.20]));
        assert!(parse_spec_card("画一头骆驼，站在 (0.5,0.9)").is_none());

        // 命中：through 原样经过关键点；本层 transform（整体上移）不算偏离
        let ok = r##"{"name":"测试规格驼","base":"毛驴","remove":["saddle","mane"],
            "replace":{"body":[{"through":[[0.18,0.47,"臀"],[0.27,0.35],[0.37,0.18],[0.46,0.33,"",0],[0.56,0.20],[0.65,0.35],[0.76,0.42],[0.70,0.66],[0.25,0.65]]}]},
            "transform":{"tail+body+neck+head":{"move":[0,-0.1]}},
            "spec":{"tol":0.02,"points":{"body":[[0.18,0.47,"臀"],[0.37,0.18,"峰1顶"],[0.46,0.33,"鞍凹"],[0.56,0.20,"峰2顶"]]}}}"##;
        let d = MotifDef::from_json(ok).unwrap();
        assert_eq!(MotifDef::from_json(&d.to_json()).unwrap(), d, "spec 无损往返");
        register(d).unwrap();
        assert!(lint("测试规格驼").is_empty(), "{:?}", lint("测试规格驼"));
        let rows = check_spec("测试规格驼", &find("测试规格驼").unwrap().spec.clone().unwrap()).unwrap();
        assert!(rows.iter().all(|r| r.dev.unwrap() < 1e-3), "{:?}", rows);
        assert!(spec_report("测试规格驼", 0.02, &rows).contains("4/4 点命中"));

        // 未命中：驼峰画矮了 → 逐点报偏差，槽位写错也报
        let low = r##"{"name":"测试矮峰驼","base":"毛驴","remove":["saddle","mane"],
            "replace":{"body":[{"through":[[0.18,0.47],[0.37,0.28],[0.46,0.36,"",0],[0.56,0.30],[0.76,0.42],[0.70,0.66],[0.25,0.65]]}]},
            "spec":{"tol":0.02,"points":{"body":[[0.18,0.47,"臀"],[0.37,0.18,"峰1顶"],[0.56,0.20,"峰2顶"]],"hump":[[0.4,0.2,"峰"]]}}}"##;
        register(MotifDef::from_json(low).unwrap()).unwrap();
        let w = lint("测试矮峰驼");
        assert!(w.len() == 1 && w[0].contains("规格卡未命中 3/4") && w[0].contains("body.峰1顶 应过 (0.37,0.18) 实偏 0.09")
            && w[0].contains("槽位 hump 不存在") && !w[0].contains("body.臀"), "{:?}", w);

        // 关键点都在轮廓上，但顺序反了：旧核对会放行
        let rev = r##"{"name":"测试逆序驼","base":"毛驴","remove":["saddle","mane"],
            "replace":{"body":[{"through":[[0.18,0.47,"臀"],[0.56,0.20,"峰2顶"],[0.46,0.33,"鞍凹"],[0.37,0.18,"峰1顶"],[0.76,0.42],[0.70,0.66],[0.25,0.65]]}]},
            "spec":{"tol":0.03,"points":{"body":[[0.37,0.18,"峰1顶"],[0.46,0.33,"鞍凹"],[0.56,0.20,"峰2顶"]]}}}"##;
        register(MotifDef::from_json(rev).unwrap()).unwrap();
        let wr = lint("测试逆序驼");
        assert!(wr.iter().any(|n| n.contains("顺序")), "{:?}", wr);

        // 关键点命中，但峰与鞍凹之间鼓出轮廓
        let bulge = r##"{"name":"测试鼓包驼","base":"毛驴","remove":["saddle","mane"],
            "replace":{"body":[{"through":[[0.18,0.47],[0.37,0.18,"峰1顶"],[0.41,0.04],[0.46,0.33,"鞍凹"],[0.56,0.20],[0.76,0.42],[0.70,0.66],[0.25,0.65]]}]},
            "spec":{"tol":0.03,"points":{"body":[[0.37,0.18,"峰1顶"],[0.46,0.33,"鞍凹"],[0.56,0.20,"峰2顶"]]}}}"##;
        register(MotifDef::from_json(bulge).unwrap()).unwrap();
        let wb = lint("测试鼓包驼");
        assert!(wb.iter().any(|n| n.contains("鼓出") || n.contains("之间")), "{:?}", wb);
    }

    #[test]
    fn cad_motifs_rebuild_from_label_params_and_keep_default_icon() {
        let d_teeth = unit_parts("齿轮").unwrap().1;
        let d16 = unit_parts("齿轮(齿数=16)").unwrap().1;
        let teeth_n = |parts: &[Part]| parts.iter().find(|p| p.slot.as_deref() == Some("teeth")).map(|p| match &p.shape {
            Shape::Polygon(v) => v.len(),
            _ => 0,
        }).unwrap_or(0);
        assert_eq!(teeth_n(&d_teeth), 32, "无参数时保持现有齿廓图标");
        assert!(teeth_n(&d16) > teeth_n(&d_teeth), "16 齿应比固定齿廓点更多：{} vs {}", teeth_n(&d16), teeth_n(&d_teeth));
        let holes = |label: &str| unit_parts(label).unwrap().1.iter().filter(|p| matches!(p.shape, Shape::Ellipse { rx, .. } if rx < 0.08)).count();
        assert_eq!(holes("法兰盘"), 8);
        assert_eq!(holes("法兰盘(孔数=6)"), 6);
        assert_eq!(ports_of("法兰盘(孔数=6)").iter().filter(|(n, _, _)| n.starts_with("bolt_")).count(), 6);
        let shank_w = |label: &str| unit_parts(label).unwrap().1.iter().find(|p| p.slot.as_deref() == Some("shank")).map(|p| {
            match &p.shape {
                Shape::Polygon(v) => v.iter().map(|q| q[0]).fold(0.0, f64::max) - v.iter().map(|q| q[0]).fold(1.0, f64::min),
                _ => 0.0,
            }
        }).unwrap_or(0.0);
        assert!(shank_w("六角螺栓(规格=M12)") > shank_w("六角螺栓"), "更大规格应加粗螺杆");
        assert!(check_params("齿轮(齿数=16)").is_empty(), "{:?}", check_params("齿轮(齿数=16)"));
    }

    #[test]
    fn auto_shade_adds_crescent_shade_and_highlight_to_flat_model_parts() {
        let flat = r##"{"name":"测试平涂树","class":"prop","parts":[
            {"d":"M 0.46 0.97 L 0.47 0.6 L 0.53 0.6 L 0.54 0.97 Z","ink":"secondary","slot":"trunk"},
            {"through":[[0.5,0.08],[0.72,0.25],[0.8,0.5],[0.65,0.66],[0.35,0.66],[0.2,0.5],[0.28,0.25]],"slot":"crown"},
            {"ellipse":[0.5,0.4,0.05,0.05],"ink":"accent","slot":"fruit"},
            {"ellipse":[0.5,0.5,0.03,0.03],"ink":"shade","line":false,"of":"fruit"}],"auto_shade":true}"##;
        let d = MotifDef::from_json(flat).unwrap();
        assert!(d.auto_shade && !has_overlays(&MotifDef { auto_shade: false, parts: d.parts[..2].to_vec(), ..d.clone() }) && has_overlays(&d));
        assert_eq!(MotifDef::from_json(&d.to_json()).unwrap(), d, "auto_shade 无损往返");
        register(d).unwrap();
        let r = resolve("测试平涂树").unwrap();
        let ov = |slot: &str, ink: Ink| r.parts.iter().filter(|q| q.of.as_deref() == Some(slot) && matches!(q.part.style, Style::Fill { ink: i, line: false } if i == ink)).count();
        assert_eq!((ov("crown", Ink::Shade), ov("crown", Ink::Light)), (1, 1), "树冠补月牙暗部 + 高光");
        assert_eq!(ov("fruit", Ink::Shade), 1, "已有叠层的部件不重复补");
        let crown = r.parts.iter().find(|q| q.part.slot.as_deref() == Some("crown")).unwrap();
        let cb = unit_bbox(&crown.part.shape);
        for q in r.parts.iter().filter(|q| q.of.as_deref() == Some("crown")) {
            let b = unit_bbox(&q.part.shape);
            assert!(b[0] >= cb[0] - 1e-6 && b[1] >= cb[1] - 1e-6 && b[2] <= cb[2] + 1e-6 && b[3] <= cb[3] + 1e-6, "叠层不出宿主");
            assert_eq!(q.detail, 1, "远景 detail=0 时省略");
        }
        // 月牙：暗部在下半部，顶端（左上受光侧）不铺
        let shade = r.parts.iter().find(|q| q.of.as_deref() == Some("crown") && matches!(q.part.style, Style::Fill { ink: Ink::Shade, .. })).unwrap();
        let Shape::Polygon(v) = &shade.part.shape else { panic!("暗部是多边形") };
        let n = v.len() / 2;
        let inner = &v[n + 1..];
        let top = inner.iter().cloned().fold([0.0, 2.0], |m, p| if p[1] < m[1] { p } else { m });
        assert!((top[1] - cb[1]).abs() < 0.01, "顶部不收进：{:?}", top);
        assert!(lint("测试平涂树").is_empty(), "{:?}", lint("测试平涂树"));
    }

    #[test]
    fn transforms_in_definitions_poses_and_joints_roundtrip() {
        let text = r##"{"name":"测试低头驴","base":"毛驴","palette":{"primary":"#7a6a5a"},
            "joints":{"ear":[0.85,0.1]},
            "transform":{"neck+mane+head":{"rotate":70,"pivot":"neck"},"head":{"rotate":30,"move":[0,0.01],"mirror":false}},
            "poses":{"nod":{"transform":{"head":{"rotate":15,"pivot":[0.84,0.33]}}}}}"##;
        let d = MotifDef::from_json(text).unwrap();
        assert_eq!(MotifDef::from_json(&d.to_json()).unwrap(), d, "无损往返");
        register(d).unwrap();
        let (_, a) = unit_parts("测试低头驴").unwrap();
        let (_, b) = unit_parts("毛驴(pose=head_down)").unwrap();
        assert!((slot_box(&a, "head")[3] - slot_box(&b, "head")[3]).abs() < 0.02, "派生变换 ≈ 内置 head_down 姿态");
        let r = resolve("测试低头驴").unwrap();
        assert!(r.poses.iter().any(|(k, _)| k == "nod") && r.poses.iter().any(|(k, _)| k == "walk"));
        assert!(r.joints.iter().any(|(k, _)| k == "ear") && r.joints.iter().any(|(k, _)| k == "head"));
        assert!(MotifDef::from_json(r#"{"name":"x","base":"毛驴","transform":{"head":{"scale":9}}}"#).unwrap_err().contains("scale"));
    }

    #[test]
    fn person_walks_by_swinging_arms_and_lifting_one_heel() {
        assert!(check_params("阿里巴巴(pose=walk)").is_empty() && check_params("阿里巴巴(pose=walk+raise)").is_empty());
        let (_, still) = unit_parts("阿里巴巴").unwrap();
        let (_, walk) = unit_parts("阿里巴巴(pose=walk)").unwrap();
        let (h0, h1) = (slot_box(&still, "hand_l"), slot_box(&walk, "hand_l"));
        assert!(h1[0] < h0[0] - 0.03, "左手外摆：{:?} → {:?}", h0, h1);
        assert!(slot_box(&walk, "hand_r")[0] < slot_box(&still, "hand_r")[0] - 0.03, "右手内收");
        assert!(slot_box(&walk, "foot_r")[1] < slot_box(&still, "foot_r")[1] - 0.01, "右脚跟抬起");
        assert!((slot_box(&walk, "foot_l")[3] - slot_box(&still, "foot_l")[3]).abs() < 1e-9, "左脚仍踩地");
        assert!(lint("阿里巴巴").is_empty(), "{:?}", lint("阿里巴巴"));
        // 袍子拉宽的派生人物：抬脚支点（关节 foot_r）随鞋一起移动，脚尖仍落地
        register(MotifDef::from_json(r#"{"name":"测试胖子","base":"阿里巴巴","transform":{"robe+sash":{"stretch":[1.4,1]}}}"#).unwrap()).unwrap();
        let (_, fat) = unit_parts("测试胖子").unwrap();
        let (_, fat_walk) = unit_parts("测试胖子(pose=walk)").unwrap();
        let (a, b) = (slot_box(&fat, "foot_r"), slot_box(&fat_walk, "foot_r"));
        assert!((b[2] - a[2]).abs() < 0.02 && (b[3] - a[3]).abs() < 0.01, "脚尖不飘：{:?} → {:?}", a, b);
    }

    #[test]
    fn inherited_poses_follow_the_derived_transform() {
        // 马 / 骆驼的做法：腿拉长、躯干上移；毛驴的 walk 用 replace 换腿，换上的腿也必须跟着拉长
        register(MotifDef::from_json(r#"{"name":"测试长腿驴","base":"毛驴",
            "transform":{"leg_hind_far+leg_fore_far+leg_hind+leg_fore":{"stretch":[1,1.3],"pivot":[0.5,0.975]},
                         "tail+body+neck+mane+head+saddle":{"move":[0,-0.1]}}}"#).unwrap()).unwrap();
        let (_, donkey) = unit_parts("毛驴(pose=walk)").unwrap();
        let (_, long) = unit_parts("测试长腿驴(pose=walk)").unwrap();
        let (_, still) = unit_parts("测试长腿驴").unwrap();
        for slot in ["leg_hind", "leg_fore"] {
            let (a, b) = (slot_box(&donkey, slot), slot_box(&long, slot));
            let y = |v: f64| 0.975 + (v - 0.975) * 1.3;
            assert!((b[1] - y(a[1])).abs() < 1e-6 && (b[3] - y(a[3])).abs() < 1e-6, "{} 走路的腿也拉长：{:?} vs {:?}", slot, a, b);
            assert!((b[1] - slot_box(&still, slot)[1]).abs() < 0.03, "{} 走路时腿根仍接在上移后的躯干上", slot);
        }
        // 派生层自己写的姿态按派生坐标画，不再套一次
        register(MotifDef::from_json(r#"{"name":"测试长腿驴2","base":"测试长腿驴",
            "poses":{"walk":{"replace":{"leg_hind":[{"d":"M 0.2 0.5 L 0.3 0.5 L 0.3 0.9 L 0.2 0.9 Z"}]}}}}"#).unwrap()).unwrap();
        let (_, own) = unit_parts("测试长腿驴2(pose=walk)").unwrap();
        assert!((slot_box(&own, "leg_hind")[1] - 0.5).abs() < 1e-6);
    }

    #[test]
    fn param_check_reports_unknown_keys_poses_and_slots() {
        assert!(check_params("毛驴(pose=walk+head_down, head.rotate=10, 颜色=#333)").is_empty());
        let w = check_params("毛驴(bogus=1, pose=fly, wing.rotate=3, 颜色=不存在的色)");
        assert_eq!(w.len(), 3, "{:?}", w);
        assert!(w[0].contains("bogus=1") && w[0].contains("颜色=不存在的色"));
        assert!(w[1].contains("fly") && w[1].contains("head_down"));
        assert!(w[2].contains("wing") && w[2].contains("saddle"));
    }

    #[test]
    fn grip_poses_reach_out_toward_the_facing_side() {
        let c = |label: &str, slot: &str| {
            let (_, ps) = unit_parts(label).unwrap();
            let b = slot_box(&ps, slot);
            [(b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0]
        };
        let rest = c("阿里巴巴", "hand_r");
        for name in ["阿里巴巴", "大盗"] {
            for pose in ["hold", "lead", "lead+walk"] {
                let l = format!("{}(pose={})", name, pose);
                assert!(check_params(&l).is_empty(), "{:?}", check_params(&l));
                let h = c(&l, "hand_r");
                assert!(h[0] > rest[0] + 0.05 && h[1] < rest[1] - 0.08, "{} 手应向外抬起：{:?}", l, h);
                let m = c(&format!("{}(pose={},facing=left)", name, pose), "hand_r");
                assert!((m[0] - (1.0 - h[0])).abs() < 1e-6, "{} facing=left 应伸向左边：{:?}", l, m);
            }
        }
        assert!(c("阿里巴巴(pose=lead)", "hand_r")[0] > c("阿里巴巴(pose=hold)", "hand_r")[0], "牵绳比持物伸得更远");
        assert_eq!(unit_parts("阿里巴巴(facing=left)").unwrap().1, unit_parts("阿里巴巴").unwrap().1, "普通正面人物不受 facing 影响");
        assert!(lint("阿里巴巴").is_empty() && lint("大盗").is_empty(), "{:?} {:?}", lint("阿里巴巴"), lint("大盗"));
    }

    #[test]
    fn carried_prop_follows_the_hand_in_grip_poses() {
        let d = MotifDef::from_json(r#"{"name":"测试持杖人","base":"阿里巴巴",
            "add":[{"d":"M 0.695 0.2 L 0.711 0.2 L 0.711 0.95 L 0.695 0.95 Z","slot":"staff","ink":"dark","before":"hand_r"}]}"#).unwrap();
        register(d).unwrap();
        let touches = |l: &str| {
            let (_, ps) = unit_parts(l).unwrap();
            let (h, s) = (slot_box(&ps, "hand_r"), slot_box(&ps, "staff"));
            let (cx, cy) = ((h[0] + h[2]) / 2.0, (h[1] + h[3]) / 2.0);
            cx > 0.75 && cx >= s[0] && cx <= s[2] && cy >= s[1] && cy <= s[3]
        };
        for pose in ["hold", "lead"] {
            assert!(touches(&format!("测试持杖人(pose={})", pose)), "{} 姿态下杖应跟着手走", pose);
        }
        let mut flat = flatten("测试持杖人").unwrap();
        flat.name = "测试持杖人成品".into(); flat.keywords = vec!["测试持杖人成品".into()];
        register(flat).unwrap();
        assert_eq!(unit_parts("测试持杖人(pose=lead)").unwrap().1, unit_parts("测试持杖人成品(pose=lead)").unwrap().1);
    }
}
