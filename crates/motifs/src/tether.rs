//! 握持关系（compose 的 `lead` / `hold`）在绘制期的解读：锚点由实例当前几何现算，
//! 缰绳由两端锚点生成，所以对象移动、改姿态后仍然连着。

use crate::{content_bbox, grip_anchor, map_unit, tether_anchor, Frame};
use ink_core::json::{parse, J};
use ink_core::{BBox, Document, Element, Id};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Occlusion {
    /// b 在持有者身后，缰绳压在袖口之上、拳心之下
    Behind,
    /// b 在持有者身体之前，拳心再盖住 b 与缰绳
    Grip,
    /// b 整个盖在持有者之前
    Front,
}

impl Occlusion {
    pub fn parse(s: &str) -> Option<Occlusion> {
        match s { "behind" => Some(Occlusion::Behind), "grip" => Some(Occlusion::Grip), "front" => Some(Occlusion::Front), _ => None }
    }
    pub fn name(self) -> &'static str { match self { Occlusion::Behind => "behind", Occlusion::Grip => "grip", Occlusion::Front => "front" } }
    pub fn default_for(lead: bool) -> Occlusion { if lead { Occlusion::Behind } else { Occlusion::Grip } }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tether {
    pub lead: bool,
    /// 手拉手：两手相握，不画缰绳
    pub joined: bool,
    pub holder: Id,
    pub target: Id,
    pub hand: String,
    /// 单位：画布坐标
    pub from: (f64, f64),
    pub to: (f64, f64),
    /// 持有者画出来的高度，缰绳粗细与下垂量按它缩放
    pub size: f64,
    pub occlusion: Occlusion,
}

fn frame(b: &BBox) -> Frame { Frame { x0: b.min_x, y0: b.min_y, x1: b.max_x, y1: b.max_y } }

fn lookup(doc: &Document, name: &str) -> Option<Id> {
    doc.object_by_name(name).or_else(|| {
        let id: Id = name.rsplit_once('#')?.1.trim().parse().ok()?;
        doc.objects.contains_key(&id).then_some(id)
    })
}

fn bbox(e: &Element) -> BBox {
    let pts: Vec<(f64, f64)> = match e {
        Element::SemanticInstance { label, bbox, .. } => return match content_bbox(label, &frame(bbox)) {
            Some(c) => BBox { min_x: c[0], min_y: c[1], max_x: c[2], max_y: c[3] },
            None => *bbox,
        },
        Element::CubicPath { d, .. } => return ink_core::cubic_path_bbox(d),
        Element::Line { from, to } => vec![*from, *to],
        Element::Rect { corners } => corners.to_vec(),
        Element::Triangle { vertices } => vertices.to_vec(),
        Element::Polyline { points } => points.clone(),
        Element::Ellipse { center, semi_major, semi_minor, .. } =>
            return BBox { min_x: center.0 - semi_major, min_y: center.1 - semi_minor, max_x: center.0 + semi_major, max_y: center.1 + semi_minor },
        Element::Text { content, x, y, size } => vec![(*x, *y), (*x + ink_core::text_width(content, *size), *y - size)],
    };
    let mut b = BBox { min_x: f64::MAX, min_y: f64::MAX, max_x: f64::MIN, max_y: f64::MIN };
    for (x, y) in pts { b.min_x = b.min_x.min(x); b.min_y = b.min_y.min(y); b.max_x = b.max_x.max(x); b.max_y = b.max_y.max(y); }
    b
}

fn read(doc: &Document, j: &J) -> Option<Tether> {
    read_as(doc, j, None)
}

fn read_as(doc: &Document, j: &J, ride: Option<bool>) -> Option<Tether> {
    let s = |k: &str| j.get(k).and_then(|v| v.str());
    let lead = match (ride, s("rel")?) { (Some(_), _) | (_, "lead") => true, (_, "hold") => false, _ => return None };
    let (holder, target) = (lookup(doc, s("a")?)?, lookup(doc, s("b")?)?);
    let he = &doc.objects.get(&holder)?.element;
    let te = &doc.objects.get(&target)?.element;
    let Element::SemanticInstance { label, bbox: fb, .. } = he else { return None };
    let (hand, at) = grip_anchor(label, s("hand")).or_else(|| grip_anchor(label, None))?;
    let from = map_unit(label, &frame(fb), at[0], at[1]);
    let explicit = j.get("at").and_then(|v| v.arr()).and_then(|a| Some((a.first()?.num()?, a.get(1)?.num()?)));
    let joined = lead && j.get("b_hand").is_some();
    let derived = match te {
        Element::SemanticInstance { label, bbox, .. } if joined => grip_anchor(label, s("b_hand")).map(|(_, p)| map_unit(label, &frame(bbox), p[0], p[1])),
        Element::SemanticInstance { label, bbox, .. } if lead && explicit.is_none() =>
            tether_anchor(label).map(|p| map_unit(label, &frame(bbox), p[0], p[1])),
        _ => None,
    };
    if ride.is_some() && !matches!(te, Element::SemanticInstance { label, .. } if slot_box(label, &["rein_ring"]).is_some()) { return None; }
    let to = derived.unwrap_or_else(|| {
        let (b, (u, v)) = (bbox(te), explicit.unwrap_or((0.5, 0.5)));
        (b.min_x + u * (b.max_x - b.min_x), b.min_y + v * (b.max_y - b.min_y))
    });
    let size = bbox(he);
    Some(Tether { lead, joined, holder, target, hand, from, to, size: size.max_y - size.min_y,
        occlusion: s("occlusion").and_then(Occlusion::parse).unwrap_or(Occlusion::default_for(lead)) })
}

/// 文档里全部有效的握持关系。
pub fn tethers(doc: &Document) -> Vec<Tether> {
    doc.relations.iter().filter(|r| r.tag.starts_with("lead") || r.tag.starts_with("hold"))
        .filter_map(|r| read(doc, &parse(&r.json).ok()?))
        .chain(doc.relations.iter().filter(|r| r.tag.split('(').next().and_then(act_kind) == Some("ride")).filter_map(|r| read_as(doc, &parse(&r.json).ok()?, Some(true))))
        .collect()
}

impl Tether {
    pub fn rope(&self) -> bool { self.lead && !self.joined }
    /// 缰绳：从目标到拳心自然下垂的一段，加拳下垂出的一小截绳头。
    pub fn rein(&self) -> (String, String) {
        let ((hx, hy), (tx, ty)) = (self.from, self.to);
        let (dx, dy) = (hx - tx, hy - ty);
        let sag = (0.22 * dx.hypot(dy)).min(0.12 * self.size);
        let main = format!("M {:.3} {:.3} C {:.3} {:.3} {:.3} {:.3} {:.3} {:.3}", tx, ty,
            tx + dx * 0.3, ty + dy * 0.45 + sag, tx + dx * 0.72, ty + dy * 0.9 + sag, hx, hy);
        let dir = if dx >= 0.0 { 1.0 } else { -1.0 };
        let l = 0.1 * self.size;
        let tail = format!("M {:.3} {:.3} C {:.3} {:.3} {:.3} {:.3} {:.3} {:.3}", hx, hy,
            hx + dir * 0.1 * l, hy + 0.4 * l, hx + dir * 0.3 * l, hy + 0.7 * l, hx + dir * 0.2 * l, hy + l);
        (main, tail)
    }

    pub fn rein_segments(&self) -> Vec<((f64, f64), (f64, f64))> {
        if !self.rope() { return Vec::new(); }
        let (m, t) = self.rein();
        let mut out = crate::flatten_cubic_str(&m, 16);
        out.extend(crate::flatten_cubic_str(&t, 8));
        out
    }
}

/// 意图里说「X 牵着 Y」时返回 (X, Y) 两个模板名；被动态「Y 被 X 牵着」同样认得。
pub fn lead_intent(intent: &str) -> Option<(String, String)> {
    let (i, verb) = ["牵着", "牵引", "牵马", "牵牛", "牵驴", "牵狗", "牵羊", "牵骆驼", "牵了", "牵过", "牵住", "牵一"]
        .iter().filter_map(|v| intent.find(v).map(|i| (i, *v))).min()?;
    let split = |c: char| "，,。；;！!？?：:\n".contains(c);
    let head = intent[..i].rsplit(split).next().unwrap_or("");
    let after = &intent[i + if verb.ends_with(['着', '引', '了', '过', '住', '一']) { verb.len() } else { '牵'.len_utf8() }..];
    let tail = after.split(split).next().unwrap_or("");
    let before = crate::mentioned(head);
    let human = |n: &String| crate::grip_anchor(n, None).is_some();
    let animal = |n: &String| crate::class(n) == Some(crate::Class::Character);
    if let Some((obj, subj)) = head.split_once('被') {
        let (b, a) = (crate::mentioned(obj).pop()?, crate::mentioned(subj).into_iter().find(human)?);
        return (a != b && animal(&b)).then_some((a, b));
    }
    let a = before.into_iter().rev().find(human)?;
    let b = crate::mentioned(tail).into_iter().next().filter(|b| *b != a && animal(b))?;
    Some((a, b))
}

/// 人物互动关系的规范名。
pub fn act_kind(s: &str) -> Option<&'static str> {
    Some(match s {
        "ride" | "骑" | "骑乘" => "ride",
        "sit_on" | "sit" | "坐" => "sit_on",
        "lean_on" | "lean" | "靠" => "lean_on",
        "in" | "enter" => "in",
        "face" | "面对" => "face",
        "look_at" | "look" | "看" => "look_at",
        "point_at" | "point" | "指向" => "point_at",
        "give" | "递给" => "give",
        "hug" | "拥抱" => "hug",
        "chase" | "追" => "chase",
        "confront" | "对峙" => "confront",
        _ => return None,
    })
}

pub const ACT_KINDS: &str = "ride/sit_on/lean_on/in/face/look_at/point_at/give/hug/chase/confront";

#[derive(Clone, Debug, PartialEq)]
pub struct Act { pub kind: &'static str, pub a: Id, pub b: Id }

impl Act {
    /// a 是否被 b 托着（不必落地）
    pub fn carries(&self) -> bool { matches!(self.kind, "ride" | "sit_on" | "in") }
    /// a 的这些肢体画到 b 的身后
    pub fn tucks(&self, slot: &str) -> bool {
        let arm = matches!(slot, "arm_l" | "forearm_l" | "hand_l");
        match self.kind { "ride" => arm || matches!(slot, "thigh_l" | "shin_l" | "foot_l"), "hug" => arm, _ => false }
    }
    /// b 的这些肢体盖到 a 的身前（拥抱时互相搂住）
    pub fn wraps(&self, slot: &str) -> bool { self.kind == "hug" && matches!(slot, "arm_r" | "forearm_r" | "hand_r") }
}

/// 实例上第一个存在的槽位的包围盒（单位坐标）。
pub fn slot_box(label: &str, slots: &[&str]) -> Option<[f64; 4]> {
    let (_, parts) = crate::unit_parts(label)?;
    slots.iter().find_map(|s| {
        let own: Vec<crate::Part> = parts.iter().filter(|p| p.slot.as_deref() == Some(*s)).cloned().collect();
        let mut it = crate::to_segments(&own).into_iter().flat_map(|(a, b)| [a, b]);
        let (x, y) = it.next()?;
        Some(it.fold([x, y, x, y], |b, (x, y)| [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)]))
    })
}

pub fn port(label: &str, name: &str) -> Option<[f64; 2]> { crate::ports_of(label).into_iter().find(|p| p.0 == name).map(|p| p.1) }

/// 载具（船、车）：人在里面时外壳挡住下身。
pub fn hull_box(label: &str) -> Option<[f64; 4]> { slot_box(label, &["hull", "hull_body", "cart", "basket"]) }
/// 可走进去的洞口 / 门。
pub fn room_box(label: &str) -> Option<[f64; 4]> { slot_box(label, &["opening", "door", "entrance", "doorway"]) }

/// 文档里全部互动关系。
pub fn acts(doc: &Document) -> Vec<Act> {
    doc.relations.iter().filter_map(|r| {
        let kind = act_kind(r.tag.split('(').next()?)?;
        let j = parse(&r.json).ok()?;
        let s = |k: &str| j.get(k).and_then(|v| v.str());
        Some(Act { kind, a: lookup(doc, s("a")?)?, b: lookup(doc, s("b")?)? })
    }).collect()
}

/// 意图里的人物互动 → (关系, a, b)，a、b 为模板名。
pub fn act_intents(intent: &str) -> Vec<(&'static str, String, String)> {
    use crate::{is_riggable, mentioned, Class};
    const VERBS: &[(&str, &[&str])] = &[
        ("hold", &["拿着", "手持", "手拿", "手握", "握着", "举着", "提着", "端着", "捧着", "扛着", "拄着", "挥着", "持着", "手里拿", "高举"]),
        ("ride", &["骑着", "骑在", "骑上", "骑一", "骑乘"]),
        ("sit_on", &["坐在"]),
        ("lean_on", &["靠在", "倚在", "倚着", "斜靠"]),
        ("give", &["递给", "交给", "送给"]),
        ("hug", &["拥抱", "抱住", "相拥"]),
        ("chase", &["追赶", "追着", "追逐", "追击", "追向"]),
        ("confront", &["对峙", "对打", "决斗"]),
        ("point_at", &["指着", "指向"]),
        ("look_at", &["望着", "看着", "望向", "看向", "凝视"]),
    ];
    let mut out: Vec<(&'static str, String, String)> = Vec::new();
    let mut last: Option<String> = None;
    for clause in intent.split(|c: char| "，,。；;！!？?：:\n".contains(c)) {
        for (kind, verbs) in VERBS {
            if out.iter().any(|o| o.0 == *kind) { continue; }
            let Some((i, v)) = verbs.iter().filter_map(|v| clause.find(v).map(|i| (i, *v))).min() else { continue };
            let (head, tail) = (&clause[..i], &clause[i + v.len()..]);
            let fits = |n: &String| {
                let c = crate::class(n);
                if c == Some(Class::Diagram) { return false; }
                match *kind {
                    "hold" => port(n, "grip").is_some(),
                    "ride" => c == Some(Class::Character) && !is_riggable(n),
                    "give" | "hug" | "confront" => is_riggable(n),
                    "chase" => c == Some(Class::Character),
                    "sit_on" => matches!(c, Some(Class::Prop | Class::Terrain)),
                    "lean_on" => c == Some(Class::Terrain) || c == Some(Class::Prop),
                    _ => true,
                }
            };
            let people: Vec<String> = mentioned(head).into_iter().filter(|n| is_riggable(n)).collect();
            let passive = head.split_once('被').filter(|_| *kind == "chase");
            let pair = if let Some((obj, subj)) = passive {
                mentioned(subj).into_iter().find(|n| is_riggable(n)).zip(mentioned(obj).pop())
            } else if matches!(*kind, "confront" | "hug") && people.len() >= 2 && mentioned(tail).is_empty() {
                Some((people[0].clone(), people[1].clone()))
            } else {
                let who = if *kind == "give" { people.first().cloned() } else { people.last().cloned() };
                who.or(last.clone()).and_then(|a| mentioned(tail).into_iter().find(|n| *n != a && fits(n)).map(|b| (a, b)))
            };
            if let Some((a, b)) = pair { if a != b && fits(&b) { out.push((kind, a, b)); } }
        }
        if let Some(n) = mentioned(clause).into_iter().find(|n| is_riggable(n)) { last = Some(n); }
    }
    out
}
