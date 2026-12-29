//! 人物互动关系：把「骑上 / 坐在 / 靠着 / 进入 / 拥抱 / 递 / 追 …」落成姿态、朝向和骨架锚点之间的约束。

use super::*;
use motifs::tether::{act_kind, hull_box, port, room_box, slot_box};

#[derive(Clone, Debug, PartialEq)]
pub struct ActSpec {
    pub kind: &'static str,
    pub a: String,
    pub b: String,
    /// b 在 a 的哪一侧
    pub dir: Option<f64>,
    pub gap: Option<f64>,
    pub at: Option<(f64, f64)>,
    pub item: Option<String>,
    pub ground: bool,
    pub scale: Option<String>,
    pub hand: Option<String>,
    pub b_hand: Option<String>,
    /// 有间距的互动沿用原有站位，只保证左右、不收拢
    pub keep_gap: bool,
}

pub(super) fn parse(kind: &str, j: &J) -> Result<Option<ActSpec>, ContractError> {
    let Some(kind) = act_kind(kind) else { return Ok(None) };
    let txt = |k: &str| j.get(k).and_then(|x| x.str()).filter(|s| !s.is_empty()).map(String::from);
    Ok(Some(ActSpec {
        kind, a: s_of(j, "a")?, b: s_of(j, "b")?,
        dir: match txt("side").as_deref() { Some("right") => Some(1.0), Some("left") => Some(-1.0), _ => None },
        gap: j.get("gap").and_then(|x| x.num()).filter(|g| g.is_finite()),
        at: if j.get("at").is_some() { Some(at_of(j, "at", (0.5, 0.5))?) } else { None },
        item: txt("item").or_else(|| txt("obj")),
        ground: j.get("ground").and_then(|x| x.bool()).unwrap_or(false),
        scale: txt("auto_scale"), hand: txt("hand"), b_hand: txt("b_hand"),
        keep_gap: j.get("keep_gap").and_then(|x| x.bool()).unwrap_or(false),
    }))
}

// ---------- 口令 ----------

const GESTURES: [&str; 7] = ["hold", "lead", "hold_l", "lead_l", "look_back", "tilt", "point"];
const KEEP_BODY: [&str; 6] = ["sit", "ride", "kneel", "lie", "crouch", "lean"];

fn with(l: &str, k: &str, v: &str) -> String { motifs::with_params(l, &[(k, v.to_string())]) }

/// 换成某个全身动作；手里的握持手势保留，自动解出的臂角落回默认。
pub(super) fn pose(l: &str, p: &str) -> String {
    let mut ps = vec![p.to_string()];
    ps.extend(poses_of(l).into_iter().filter(|q| matches!(q.as_str(), "hold" | "lead" | "hold_l" | "lead_l") && p != "hug"));
    motifs::with_params(l, &[("pose", ps.join("+")), ("arm_r", String::new()), ("elbow_r", String::new())])
}

pub(super) fn add_pose(l: &str, p: &str) -> String {
    let root = |s: &str| s.ends_with("_l");
    let mut ps: Vec<String> = poses_of(l).into_iter()
        .filter(|q| q != p && !(GESTURES.contains(&q.as_str()) && (q.contains("hold") || q.contains("lead")) && root(q) == root(p))).collect();
    ps.push(p.into());
    with(l, "pose", &ps.join("+"))
}

pub(super) fn turn(l: &str, dir: f64) -> String {
    let want = if dir > 0.0 { "right" } else { "left" };
    for f in [want, if dir > 0.0 { "left" } else { "right" }] {
        let n = with(l, "facing", f);
        if motifs::facing_dir(&n) == dir { return n; }
    }
    l.to_string()
}

pub(super) fn empty_hand(l: &str, hand: &str, who: &str, notes: &mut Vec<String>) -> String {
    let held = motifs::carried(l, hand);
    if held.is_empty() { return l.to_string(); }
    let mut hide = motifs::split_label(l).1.hide;
    hide.extend(held.iter().cloned());
    notes.push(format!("{} 收起 {} 腾出手", who, held.join("、")));
    with(l, "hide", &hide.join("+"))
}

/// 朝向改了以后保持原来的身体动作，只把视线转过去。
fn attend(l: &str, view: &str, gesture: Option<&str>) -> String {
    let ps = poses_of(l);
    let seated = ps.iter().any(|p| KEEP_BODY.contains(&p.as_str()));
    let mut n = if seated { l.to_string() } else if ps.iter().all(|p| GESTURES.contains(&p.as_str()) && p != "point") { with(l, "view", view) }
        else { with(&pose(l, "stand"), "view", view) };
    if !motifs::is_rigged(&n) { n = with(&n, "view", "three_quarter"); }
    match gesture { Some(g) => add_pose(&n, g), None => n }
}

// ---------- 尺寸 ----------

/// 哪些部件的尺寸已定、哪些之间已有比例。
pub(super) struct Sizing {
    fixed_h: Vec<(String, Option<f64>)>,
    links: Vec<(String, String, Option<f64>)>,
}

impl Sizing {
    pub(super) fn new(t: &Table, rels: &[NamedRel], records: &[(String, String)], stored: &[NamedRel]) -> Sizing {
        let mut s = Sizing { fixed_h: Vec::new(), links: Vec::new() };
        for (tag, text) in records {
            if let (true, Ok(j)) = (tag.ends_with(".h") || tag.ends_with(".w"), json::parse(text)) {
                let mut v = Vec::new();
                if parse_relation(&j, tag, &mut v).is_ok() { for r in &v { s.read(t, r); } }
            }
        }
        for r in rels.iter().chain(stored) { s.read(t, r); }
        s
    }
    fn read(&mut self, t: &Table, r: &NamedRel) {
        match &r.rel {
            RelSpec::Linear { a, pa: pa @ (Prop::H | Prop::W), cmp: Cmp::Eq, b: None, c, .. } => {
                let h = if *pa == Prop::H { Some(*c) } else {
                    t.names.iter().position(|n| n == a).and_then(|i| t.labels[i].as_deref()).filter(|l| motifs::is_contain_label(l)).map(|l| c / aspect(l))
                };
                self.fixed_h.retain(|e| e.0 != *a || h.is_none());
                self.fixed_h.push((a.clone(), h));
            }
            RelSpec::Linear { a, pa: Prop::H | Prop::W, cmp, k, b: Some((b, Prop::H | Prop::W)), .. } =>
                self.links.push((a.clone(), b.clone(), (*cmp == Cmp::Eq).then_some(*k))),
            RelSpec::Linear { a, pa: Prop::H | Prop::W, .. } | RelSpec::Aspect { a, .. } => self.links.push((a.clone(), String::new(), None)),
            RelSpec::TrueScale { items } => for i in &items[1..] { self.links.push((i.clone(), items[0].clone(), None)); },
            RelSpec::Grip(g) => link(&mut self.links, &g.a, &g.b, g.scale.as_deref()),
            RelSpec::Act(g) => link(&mut self.links, &g.a, &g.b, g.scale.as_deref()),
            _ => {}
        }
    }
    pub(super) fn remember(&mut self, scale: Option<&str>, t: &Table, a: usize, b: usize) { link(&mut self.links, &t.names[a], &t.names[b], scale); }
    fn group(&self, n: &str) -> Vec<String> {
        let mut g = vec![n.to_string()];
        let mut i = 0;
        while i < g.len() {
            for (a, b, _) in &self.links {
                if b.is_empty() { continue; }
                let o = if *a == g[i] { b } else if *b == g[i] { a } else { continue };
                if !g.contains(o) { g.push(o.clone()); }
            }
            i += 1;
        }
        g
    }
    fn px(&self, t: &Table, i: usize) -> Option<f64> {
        let b = t.parts[i].hint;
        if t.parts[i].fixed { return Some(b[3] - b[1]); }
        self.fixed_h.iter().find(|e| e.0 == t.names[i]).and_then(|e| e.1)
    }
    fn sized(&self, t: &Table, n: &str) -> bool {
        self.group(n).iter().any(|m| self.fixed_h.iter().any(|e| e.0 == *m) || self.links.iter().any(|l| l.0 == *m && l.1.is_empty())
            || t.names.iter().position(|x| x == m).is_none_or(|i| t.parts[i].fixed))
    }
    /// 决定让哪一方跟随真实比例；`a_first` 表示两边都没定时让 a 跟随。
    pub(super) fn pick(&mut self, t: &Table, a: usize, b: usize, a_first: bool) -> Option<String> {
        let (la, lb) = (t.labels[a].as_deref()?, t.labels[b].as_deref()?);
        motifs::posed_height(la)?; motifs::posed_height(lb)?;
        if self.group(&t.names[a]).contains(&t.names[b]) { return None; }
        let s = match (self.sized(t, &t.names[a]), self.sized(t, &t.names[b])) {
            (true, true) => return None,
            (true, false) => "b",
            (false, true) => "a",
            _ => if a_first { "a" } else { "b" },
        };
        // 拉伸模板只改高度会变形
        if !motifs::is_contain_label(if s == "a" { la } else { lb }) { return None; }
        self.remember(Some(s), t, a, b);
        Some(s.into())
    }
    fn true_ratio(t: &Table, a: usize, b: usize) -> Option<f64> {
        Some(motifs::posed_height(t.labels[b].as_deref()?)? / motifs::posed_height(t.labels[a].as_deref()?)?)
    }
    /// b 高 / a 高
    pub(super) fn ratio(&self, t: &Table, a: usize, b: usize) -> Option<f64> {
        let (na, nb) = (&t.names[a], &t.names[b]);
        if let (Some(x), Some(y)) = (self.px(t, a), self.px(t, b)) { return Some(y / x); }
        if !self.group(na).contains(nb) { return None; }
        for (x, y, k) in &self.links {
            let Some(k) = k else { continue };
            if x == nb && y == na { return Some(*k); }
            if x == na && y == nb { return Some(1.0 / k); }
        }
        Self::true_ratio(t, a, b)
    }
    fn by_true(&self, t: &Table, a: usize, b: usize) -> bool {
        let (na, nb) = (&t.names[a], &t.names[b]);
        !(self.px(t, a).is_some() && self.px(t, b).is_some())
            && !self.links.iter().any(|(x, y, k)| k.is_some() && ((x == na && y == nb) || (x == nb && y == na)))
    }
}

fn link(links: &mut Vec<(String, String, Option<f64>)>, a: &str, b: &str, s: Option<&str>) {
    if s.is_some() { links.push((a.into(), b.into(), None)); }
}

pub(super) fn scale_rel(t: &Table, a: usize, b: usize, s: Option<&str>) -> Vec<Relation> {
    let Some(k) = s.and(Sizing::true_ratio(t, a, b)) else { return Vec::new() };
    let r = |x, y, k| vec![Relation::Linear { a: x, pa: Prop::H, cmp: Cmp::Eq, k, b: Some((y, Prop::H)), c: 0.0 }];
    if s == Some("a") { r(a, b, 1.0 / k) } else { r(b, a, k) }
}

fn aspect(l: &str) -> f64 { let c = unit_content(l); (c[2] - c[0]) / (c[3] - c[1]) }

/// 已有人物换了全身动作：存下的高度按姿态折算，人不会因为坐下而变大。
pub(super) fn rescale_stored(doc: &mut Document, name: &str, id: ink_core::Id, next: &str, on: bool) {
    let Some(old) = motif_label(&doc.objects[&id].element) else { return };
    if !on || old == next { return; }
    let (Some(h0), Some(h1)) = (motifs::posed_height(&old), motifs::posed_height(next)) else { return };
    let k = h1 / h0;
    if (k - 1.0).abs() < 1e-6 { return; }
    for rec in doc.relations.iter_mut() {
        let Ok(mut j) = json::parse(&rec.json) else { continue };
        let s = |n: &str| j.get(n).and_then(|x| x.str()).map(String::from).unwrap_or_default();
        if s("rel") == "set" && s("a") == name && s("prop") == "h" {
            if let Some(v) = j.get("value").and_then(|x| x.num()) { jset_field(&mut j, "value", J::Num(v * k)); rec.json = j.dump(); }
        }
    }
}

// ---------- 两手相接 ----------

fn hand_frac(l: &str, h: &str) -> Option<(f64, f64)> { motifs::grip_anchor(l, Some(h)).map(|(_, p)| anchor_frac(l, p)) }

pub(super) fn join_rels(t: &Table, a: usize, ha: (f64, f64), b: usize, bh: &str, ground: bool) -> Result<Vec<Relation>, ContractError> {
    let hb = t.labels[b].as_deref().and_then(|l| hand_frac(l, bh)).ok_or_else(|| perr(format!("{} 没有手 {}", t.names[b], bh)))?;
    if !ground { return Ok(vec![Relation::Attach { a: b, a_at: hb, b: a, b_at: ha, offset: (0.0, 0.0) }]); }
    Ok(vec![
        Relation::Reach { a, ax: ha.0, b, bx: hb.0, dir: 1.0, lo: 0.0, hi: 0.0, c: 0.0 },
        Relation::Linear { a: b, pa: Prop::Y1, cmp: Cmp::Eq, k: 1.0, b: Some((a, Prop::Y1)), c: 0.0 },
    ])
}

struct Arm { label: String, hand: String, key: Option<String> }

impl Arm {
    fn new(l: &str, hand: &str, free: bool) -> Arm {
        let key = hand.strip_prefix("hand_").filter(|_| free && motifs::is_rigged(l) && !poses_of(l).iter().any(|p| p == "lie")).map(|s| format!("arm_{}", s));
        let label = match hand.strip_prefix("hand_") { Some(s) if key.is_some() => with(l, &format!("elbow_{}", s), "8"), _ => l.to_string() };
        Arm { label, hand: hand.into(), key }
    }
    fn at(&self, deg: f64) -> String { match &self.key { Some(k) => with(&self.label, k, &format!("{:.2}", deg)), None => self.label.clone() } }
}

/// 调两人手臂角度，使站在同一地面上时两手等高。做不到时返回 false。
#[allow(clippy::too_many_arguments)]
pub(super) fn meet(t: &mut Table, s: &Sizing, a: usize, ha: &str, b: usize, hb: &str, range: (f64, f64), pref: f64) -> bool {
    let Some(k) = s.ratio(t, a, b) else { return false };
    let (Some(la), Some(lb)) = (t.labels[a].clone(), t.labels[b].clone()) else { return false };
    let (x, y) = (Arm::new(&la, ha, !t.parts[a].fixed), Arm::new(&lb, hb, !t.parts[b].fixed));
    let truth = s.by_true(t, a, b);
    let (lo, hi) = range;
    // 统一到 a 的身高单位；真实比例下单位取米
    let hgt = |arm: &Arm, deg: f64, f: f64| -> f64 {
        let l = arm.at(deg);
        let scale = if truth { motifs::posed_height(&l).unwrap_or(1.0) } else { f };
        scale * (1.0 - hand_frac(&l, &arm.hand).map(|p| p.1).unwrap_or(0.5))
    };
    let span = |arm: &Arm, f: f64| if arm.key.is_some() { (hgt(arm, lo, f), hgt(arm, hi, f)) } else { let v = hgt(arm, 0.0, f); (v, v) };
    let (sx, sy) = (span(&x, 1.0), span(&y, k));
    let (from, to) = (sx.0.max(sy.0), sx.1.min(sy.1));
    if from > to && (from - to) > 1e-6 * to.max(1e-9) { return false; }
    let taller = if sx.1 >= sy.1 { hgt(&x, pref, 1.0) } else { hgt(&y, pref, k) };
    let target = taller.clamp(from, to.max(from));
    let solve = |arm: &Arm, f: f64| -> (String, f64) {
        if arm.key.is_none() { return (arm.label.clone(), hgt(arm, 0.0, f)); }
        let (mut p, mut q) = (lo, hi);
        for _ in 0..14 { let m = (p + q) / 2.0; if hgt(arm, m, f) < target { p = m } else { q = m } }
        let m = ((p + q) * 50.0).round() / 100.0;
        (arm.at(m), hgt(arm, m, f))
    };
    let (nx, vx) = solve(&x, 1.0);
    let (ny, vy) = solve(&y, k);
    let whole = if truth { motifs::posed_height(&nx).unwrap_or(1.0) } else { 1.0 };
    if (vx - vy).abs() > 0.002 * whole { return false; }
    t.labels[a] = Some(nx);
    t.labels[b] = Some(ny);
    true
}

// ---------- 约束 ----------

/// (锚在 a 身上还是包围盒边上, lo, 首选, hi)，单位为 a 的身高
fn spacing(kind: &str) -> Option<(bool, f64, f64, f64)> {
    Some(match kind {
        "face" => (false, 0.05, 0.3, 3.0),
        "look_at" => (false, 0.05, 0.5, 8.0),
        "point_at" => (false, 0.08, 0.45, 8.0),
        "confront" => (false, 0.03, 0.18, 3.0),
        "chase" => (false, 0.05, 0.3, 5.0),
        "give" => (false, 0.03, 0.08, 1.0),
        "hug" => (true, 0.34, 0.34, 0.34),
        _ => return None,
    })
}

fn spaced(k: &str) -> bool { matches!(k, "face" | "look_at" | "point_at" | "chase" | "confront") }

pub(super) fn preferred(tag: &str, lo: f64, hi: f64) -> Option<f64> {
    let kind = act_kind(tag.split('(').next()?)?;
    if lo == hi { return Some(lo); }
    match spacing(kind) { Some((_, l, p, h)) if l == lo && h == hi => Some(p), _ => Some(0.0) }
}

fn frac_box(l: &str, b: [f64; 4]) -> [f64; 4] {
    let (p, q) = (anchor_frac(l, [b[0], b[1]]), anchor_frac(l, [b[2], b[3]]));
    [p.0, p.1, q.0, q.1]
}
fn body(l: &str, name: &str, fallback: (f64, f64)) -> (f64, f64) { motifs::rig_point(l, name).map(|p| anchor_frac(l, p)).unwrap_or(fallback) }

fn seat_of(kind: &str, lb: Option<&str>) -> (f64, f64) {
    let Some(l) = lb else { return (0.5, if kind == "ride" { 0.25 } else { 0.04 }) };
    if let Some(p) = port(l, "seat").or_else(|| port(l, "saddle")) { return anchor_frac(l, p); }
    let names: &[&str] = match kind { "ride" => &["saddle", "body", "torso", "shell", "trunk"], "in" => &["hull", "hull_body", "cart", "basket"], _ => &["seat", "top", "seat_top"] };
    match (kind, slot_box(l, names).map(|b| frac_box(l, b))) {
        ("ride", Some(b)) => {
            let back = if slot_box(l, &["saddle"]).is_some() { 0.5 } else if motifs::facing_dir(l) < 0.0 { 0.55 } else { 0.45 };
            (b[0] + back * (b[2] - b[0]), b[1] + 0.12 * (b[3] - b[1]))
        }
        ("ride", None) => (0.5 - 0.05 * motifs::facing_dir(l), 0.42),
        ("in", Some(b)) => ((b[0] + b[2]) / 2.0, b[1] + 0.75 * (b[3] - b[1])),
        (_, Some(b)) => ((b[0] + b[2]) / 2.0, b[1] + 0.05 * (b[3] - b[1])),
        _ => (0.5, if motifs::is_contain_label(l) { 0.02 } else { 0.1 }),
    }
}

fn in_vessel(t: &Table, b: usize) -> bool { t.labels[b].as_deref().is_none_or(|l| hull_box(l).is_some()) }

pub(super) fn resolve(t: &mut Table, doc: &Document, s: &ActSpec) -> Result<Vec<Relation>, ContractError> {
    let (a, b) = (t.index(doc, &s.a)?, t.index(doc, &s.b)?);
    if a == b { return Err(perr(format!("{}：a 和 b 不能是同一个部件", s.kind))); }
    for i in [a, b] { if b_is_frame(t, doc, i) { return Err(perr(format!("{}：{} 须是对象，不是区域或画布", s.kind, t.names[i]))); } }
    let la = match t.labels[a].clone() { Some(l) if motifs::is_riggable(&l) => l,
        _ => return Err(perr(format!("{}：{} 须是人物模板（有 head / hand_l / hand_r，或模板写 \"rig\":\"human\"）", s.kind, s.a))) };
    let lb = t.labels[b].clone();
    let dir = s.dir.unwrap_or(1.0);
    let l = |x: usize, pa: Prop, cmp: Cmp, k: f64, y: usize, pb: Prop| Relation::Linear { a: x, pa, cmp, k, b: Some((y, pb)), c: 0.0 };
    let mut out = scale_rel(t, a, b, s.scale.as_deref());
    let floor = l(b, Prop::Y1, Cmp::Eq, 1.0, a, Prop::Y1);
    match s.kind {
        "ride" | "sit_on" => {
            let mine = if s.kind == "ride" { body(&la, "saddle", (0.5, 0.6)) } else { body(&la, "seat", (0.5, 0.65)) };
            out.push(Relation::Attach { a, a_at: mine, b, b_at: s.at.unwrap_or_else(|| seat_of(s.kind, lb.as_deref())), offset: (0.0, 0.0) });
        }
        "in" if in_vessel(t, b) => {
            let hip = body(&la, "hip", (0.5, 0.6));
            out.push(Relation::Attach { a, a_at: (hip.0, 1.0), b, b_at: s.at.unwrap_or_else(|| seat_of("in", lb.as_deref())), offset: (0.0, 0.0) });
        }
        "in" => {
            let room = lb.as_deref().and_then(|l| room_box(l).map(|r| frac_box(l, r))).unwrap_or([0.0, 0.0, 1.0, 1.0]);
            let at = s.at.unwrap_or(((room[0] + room[2]) / 2.0, room[3].min(1.0)));
            out.push(Relation::Attach { a, a_at: (0.5, 1.0), b, b_at: at, offset: (0.0, 0.0) });
            out.push(Relation::Inside { a, b, margin: 0.0 });
            if s.scale.as_deref() == Some("fit") { out.push(l(a, Prop::H, Cmp::Le, 0.9 * (room[3] - room[1]), b, Prop::H)); }
        }
        "lean_on" => {
            let back = body(&la, "back", (if dir > 0.0 { 1.0 } else { 0.0 }, 0.3));
            let post = lb.as_deref().and_then(|x| slot_box(x, &["trunk"]).map(|r| frac_box(x, r))).unwrap_or([0.0, 0.0, 1.0, 1.0]);
            let inset = (0.25f64).min(0.02 / (post[2] - post[0]).max(0.01)) * (post[2] - post[0]);
            let edge = s.at.map(|p| p.0).unwrap_or(if dir > 0.0 { post[0] + inset } else { post[2] - inset });
            let edge = if s.at.is_none() && lb.as_deref().and_then(|x| slot_box(x, &["trunk"])).is_none() && lb.is_some() { if dir > 0.0 { 0.1 } else { 0.9 } } else { edge };
            out.push(Relation::Reach { a, ax: back.0, b, bx: edge, dir, lo: 0.0, hi: 0.0, c: 0.0 });
            if s.ground { out.push(floor); }
        }
        "give" if s.hand.is_some() && s.b_hand.is_some() => {
            let h = s.hand.as_deref().unwrap_or("hand_r");
            let ha = hand_frac(&la, h).ok_or_else(|| perr(format!("give：{} 没有手", s.a)))?;
            out.extend(join_rels(t, a, ha, b, s.b_hand.as_deref().unwrap_or("hand_r"), s.ground)?);
        }
        k if s.keep_gap && s.gap.is_none() && spaced(k) => {
            out.push(l(b, Prop::Cx, if dir > 0.0 { Cmp::Ge } else { Cmp::Le }, 1.0, a, Prop::Cx));
            if s.ground { out.push(floor); }
        }
        k => {
            let (close, mut lo, _, mut hi) = spacing(k).unwrap_or((false, 0.0, 0.2, 1.0));
            let (ax, bx) = if close { (body(&la, "hip", (0.5, 0.4)).0, lb.as_deref().map(|x| body(x, "hip", (0.5, 0.4)).0).unwrap_or(0.5)) }
                else if dir > 0.0 { (1.0, 0.0) } else { (0.0, 1.0) };
            let c = s.gap.unwrap_or(0.0);
            if s.gap.is_some() { (lo, hi) = if close { (0.0, 0.0) } else { (-0.02, 0.02) }; }
            out.push(Relation::Reach { a, ax, b, bx, dir, lo, hi, c });
            if s.ground { out.push(floor); }
        }
    }
    Ok(out)
}

/// (在前, 在后)
pub(super) fn fronts(doc: &Document, t: &Table, rels: &[NamedRel]) -> Vec<(String, String)> {
    rels.iter().filter_map(|r| match &r.rel { RelSpec::Act(s) => Some(s), _ => None }).filter_map(|s| match s.kind {
        "in" => {
            let lb = match t.names.iter().position(|n| *n == s.b) {
                Some(i) => t.labels[i].clone(),
                None => object_ref(doc, &s.b).and_then(|id| motif_label(&doc.objects[&id].element)),
            };
            Some(if lb.is_none_or(|l| hull_box(&l).is_some()) { (s.b.clone(), s.a.clone()) } else { (s.a.clone(), s.b.clone()) })
        }
        "ride" | "sit_on" | "lean_on" | "hug" => Some((s.a.clone(), s.b.clone())),
        "give" if s.hand.is_some() => Some((s.a.clone(), s.b.clone())),
        _ => None,
    }).collect()
}

// ---------- 准备 ----------

fn pair_is(x: &str, y: &str, s: &ActSpec) -> bool { (x == s.a && y == s.b) || (x == s.b && y == s.a) }

/// 社交互动里两人间的让位程度：贴身的取代间距，远远看着的保留间距。
fn hugs_space(s: &ActSpec) -> bool { !matches!(s.kind, "look_at" | "point_at") }

fn clashes(r: &RelSpec, s: &ActSpec) -> bool {
    let carry = matches!(s.kind, "ride" | "sit_on" | "in");
    match r {
        RelSpec::On { a, .. } => carry && *a == s.a,
        RelSpec::Inside { a, b, .. } | RelSpec::Attach { a, b, .. } => pair_is(a, b, s),
        RelSpec::Grip(g) => g.lead && carry && g.a == s.a,
        RelSpec::Act(o) => pair_is(&o.a, &o.b, s) || (carry && o.a == s.a && matches!(o.kind, "ride" | "sit_on" | "in")),
        RelSpec::Linear { a, pa, b: Some((b, pb)), .. } if carry && pa == pb && matches!(pa, Prop::Y0 | Prop::Y1 | Prop::Cy) =>
            (*a == s.a && *b == s.b && s.kind != "in") || (*a == s.b && *b == s.a),
        RelSpec::Linear { a, pa, b: Some((b, pb)), .. } if pa != pb && matches!(pa, Prop::Y0 | Prop::Y1) => carry && pair_is(a, b, s),
        _ => hugs_space(s) && order_between(r, &s.a, &s.b).is_some(),
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn prepare(t: &mut Table, doc: &Document, rels: &[NamedRel], stored: &[NamedRel], out: &mut Vec<NamedRel>,
                      recs: &mut Vec<(String, String)>, place: &[(String, f64)], used: &mut Vec<(String, String)>,
                      sizing: &mut Sizing, notes: &mut Vec<String>, dropped: &mut Vec<String>) -> Result<(), ContractError> {
    let mut acts: Vec<(String, ActSpec)> = out.iter().filter_map(|r| match &r.rel { RelSpec::Act(s) => Some((r.tag.clone(), s.clone())), _ => None }).collect();
    release(t, doc, out, recs, &acts.iter().map(|x| x.1.clone()).collect::<Vec<_>>());
    if acts.is_empty() { return Ok(()); }
    // 先安顿身体（骑、坐），再做手势
    acts.sort_by_key(|(_, s)| match s.kind { "ride" | "sit_on" | "in" | "lean_on" => 0, "look_at" | "point_at" | "face" => 2, _ => 1 });
    let mut gone: Vec<String> = Vec::new();
    let mut extra: Vec<(NamedRel, String)> = Vec::new();
    let mut moved: Vec<(String, RelSpec, String)> = Vec::new();

    for (tag, mut s) in acts {
        let (a, b) = (t.index(doc, &s.a)?, t.index(doc, &s.b)?);
        if a == b { return Err(perr(format!("{}：a 和 b 不能是同一个部件", s.kind))); }
        let Some(la) = t.labels[a].clone().filter(|l| motifs::is_riggable(l)) else { continue };
        if b_is_frame(t, doc, b) { continue; }
        let (fa, fb) = (!t.parts[a].fixed, !t.parts[b].fixed);
        let mut lb = t.labels[b].clone();
        let human_b = lb.as_deref().is_some_and(motifs::is_riggable);
        let at_x = |i: usize| place.iter().find(|(n, _)| *n == t.names[i]).map(|p| p.1).or(t.parts[i].fixed.then(|| box_center(t.parts[i].hint).0));
        let ordered = rels.iter().chain(stored).find_map(|r| order_between(&r.rel, &s.a, &s.b));
        let placed = match (at_x(a), at_x(b)) { (Some(x), Some(y)) if (y - x).abs() > 1.0 => Some((y - x).signum()), _ => None };
        let own = motifs::facing_dir(&la);
        let own = (own != 0.0 && motifs::split_label(&la).1.facing.is_some()).then_some(own);
        let dir = s.dir.or(ordered).or(placed).or(own).unwrap_or(1.0);
        s.dir = Some(dir);

        let clash_new: Vec<&NamedRel> = rels.iter().filter(|r| r.tag != tag && !matches!(r.rel, RelSpec::Act(_)) && clashes(&r.rel, &s)).collect();
        let mut support = None;
        for r in clash_new.iter().copied().chain(stored.iter().filter(|r| clashes(&r.rel, &s))) {
            if let RelSpec::On { b: g, .. } = &r.rel { if *g != s.b { support = Some(g.clone()); } }
        }
        for r in &clash_new { gone.push(r.tag.clone()); }
        if !clash_new.is_empty() { notes.push(format!("{} 的位置由 {} 决定，{} 作废", s.a, s.kind, gone.iter().filter(|g| clash_new.iter().any(|r| r.tag == **g)).cloned().collect::<Vec<_>>().join("、"))); }
        for rec in &doc.relations {
            if record_specs(rec).is_ok_and(|v| v.iter().any(|r| clashes(&r.rel, &s))) { dropped.push(rec.tag.clone()); }
        }
        let ground_of = |n: &str, gone: &[String]| rels.iter().chain(stored.iter().filter(|r| !dropped.contains(&r.tag))).filter(|r| !gone.contains(&r.tag)).find_map(|r| match &r.rel {
            RelSpec::On { a, b } if a == n => Some(b.clone()),
            RelSpec::Linear { a, pa: Prop::Y0 | Prop::Y1 | Prop::Cy, b, .. } if a == n => Some(format!("{:?}", b)),
            RelSpec::Act(o) if o.a == n && matches!(o.kind, "ride" | "sit_on" | "in") => Some(format!("@{}", o.b)),
            _ => None,
        });
        let (ga, gb) = (ground_of(&s.a, &gone), ground_of(&s.b, &gone));
        if let (Some(g), None, true) = (support, &gb, fb) {
            let j = jobj(vec![("rel", J::Str("on".into())), ("a", J::Str(s.b.clone())), ("b", J::Str(g.clone()))]);
            moved.push((rel_tag(&j, 90 + moved.len()), RelSpec::On { a: s.b.clone(), b: g }, j.dump()));
        }
        let aloft = |g: &Option<String>| g.as_deref().is_some_and(|g| g.starts_with('@'));
        let walker = lb.as_deref().and_then(motifs::class).is_none_or(|c| c != motifs::Class::Floating);
        s.ground = walker && !aloft(&ga) && !aloft(&gb) && ((ga.is_none() || gb.is_none()) || ga == gb);
        if s.keep_gap && spaced(s.kind) { s.ground &= ga.is_some() && ga == gb; }

        let mut na = la.clone();
        let busy = |used: &Vec<(String, String)>, n: &str, h: &str| used.iter().any(|(u, v)| u == n && v == h);
        match s.kind {
            "ride" => {
                if let (true, Some(l)) = (fb, lb.clone()) {
                    let mut n = l.clone();
                    let mut ps: Vec<String> = poses_of(&l).into_iter().filter(|p| p != "look_back").collect();
                    if motifs::has_data_pose(&l, "bridle") && !ps.iter().any(|p| p == "bridle") { ps.insert(0, "bridle".into()); }
                    if ps != poses_of(&l) { n = with(&l, "pose", &ps.join("+")); }
                    lb = Some(n);
                }
                let d = lb.as_deref().map(motifs::facing_dir).filter(|d| *d != 0.0).unwrap_or(own.unwrap_or(1.0));
                if fa { na = turn(&with(&pose(&la, "ride"), "view", ""), d); }
                s.hand = Some("hand_r".into());
                s.ground = false; s.dir = None;
                s.scale = sizing.pick(t, a, b, true);
            }
            "sit_on" => {
                if fa { na = turn(&with(&pose(&la, "sit"), "view", ""), own.unwrap_or(s_side(recs, &tag).unwrap_or(1.0))); }
                s.ground = false; s.dir = None;
                s.scale = sizing.pick(t, a, b, true);
            }
            "in" => {
                // 「船」这个泛称默认落到工程线稿；载人时换成插画里的木船
                if let (true, Some(l)) = (fb, lb.clone()) {
                    let base = motifs::split_label(&l).0.to_string();
                    if motifs::find(&l).is_some_and(|d| d.name == "船体" && d.keywords.iter().all(|k| k == "船" || !base.contains(k.as_str()))) {
                        lb = Some(l.replacen(&base, "木船", 1));
                        notes.push(format!("{} 载人，改用木船", s.b));
                    }
                }
                t.labels[b] = lb.clone();
                if in_vessel(t, b) {
                    let d = lb.as_deref().map(motifs::facing_dir).filter(|d| *d != 0.0).unwrap_or(own.unwrap_or(1.0));
                    let upright = poses_of(&la).iter().any(|p| p == "stand" || p == "kneel" || p == "crouch");
                    if fa { na = turn(&with(&if upright { la.clone() } else { pose(&la, "sit") }, "view", "side"), d); }
                    s.scale = sizing.pick(t, a, b, true);
                } else {
                    s.scale = sizing.pick(t, a, b, true).or_else(|| (!sizing.sized(t, &s.a)).then(|| "fit".to_string()));
                }
                s.ground = false; s.dir = None;
            }
            "lean_on" => {
                if fa { na = turn(&with(&pose(&la, "lean"), "view", ""), -dir); }
                s.ground = ga.is_none() || gb.is_none() || ga == gb;
                s.scale = sizing.pick(t, a, b, true);
            }
            "face" | "look_at" | "point_at" => {
                let a_busy = used.iter().any(|u| u.0 == s.a);
                if fa && (!aloft(&ga) || (s.kind == "point_at" && !a_busy)) {
                    na = attend(&la, if s.kind == "face" { "side" } else { "three_quarter" }, (s.kind == "point_at" && !a_busy).then_some("point"));
                    if !aloft(&ga) { na = turn(&na, dir); }
                }
                if s.kind == "face" {
                    if let (true, Some(l)) = (fb, lb.clone()) {
                        lb = Some(if human_b { turn(&attend(&l, "side", None), -dir) } else { act_face(&l, -dir) });
                    }
                }
                s.scale = if lb.as_deref().and_then(motifs::class) == Some(motifs::Class::Character) { sizing.pick(t, a, b, false) } else { None };
            }
            "chase" | "confront" | "hug" => {
                let p = match s.kind { "chase" => "run", "hug" => "hug", _ => "fight" };
                if fa && !aloft(&ga) { na = turn(&with(&pose(&la, p), "view", ""), dir); }
                if s.kind == "hug" && fa { na = empty_hand(&na, "hand_r", &s.a, notes); }
                if let (true, Some(l)) = (fb, lb.clone()) {
                    let d = if s.kind == "chase" { dir } else { -dir };
                    lb = Some(if human_b {
                        let n = turn(&with(&pose(&l, p), "view", ""), d);
                        if s.kind == "hug" { empty_hand(&n, "hand_r", &s.b, notes) } else { n }
                    } else { act_face(&if s.kind == "chase" && motifs::has_data_pose(&l, "walk") { with(&l, "pose", "walk") } else { l.clone() }, d) });
                }
                if s.kind == "hug" { used.push((s.a.clone(), "hand_r".into())); used.push((s.b.clone(), "hand_r".into())); }
                s.scale = sizing.pick(t, a, b, false);
            }
            _ => {
                if fa && !aloft(&ga) { na = turn(&pose(&la, "reach"), dir); }
                if let (true, true, Some(l)) = (fb, human_b, lb.clone()) {
                    let n = turn(&pose(&l, "reach"), -dir);
                    lb = Some(empty_hand(&n, "hand_r", &s.b, notes));
                }
                s.scale = sizing.pick(t, a, b, false);
                let (h, bh) = (s.hand.clone().unwrap_or("hand_r".into()), "hand_r".to_string());
                (s.hand, s.b_hand) = (None, None);
                if let Some(i) = s.item.clone() {
                    let ii = t.index(doc, &i)?;
                    if ii == a || ii == b || b_is_frame(t, doc, ii) { return Err(perr(format!("give：item={} 须是第三件对象", i))); }
                    if fa { na = empty_hand(&na, &h, &s.a, notes); }
                    t.labels[a] = Some(na.clone()); t.labels[b] = lb.clone();
                    let at = t.labels[ii].as_deref().and_then(|l| port(l, "grip").map(|p| anchor_frac(l, p))).unwrap_or((0.5, 0.5));
                    let sc = sizing.pick(t, a, ii, false).filter(|x| x == "b");
                    let mut holders = vec![(s.a.clone(), h.clone(), sc)];
                    if human_b { holders.push((s.b.clone(), bh.clone(), None)); }
                    for (n, (who, hand, scale)) in holders.into_iter().enumerate() {
                        let mut j = jobj(vec![("rel", J::Str("hold".into())), ("a", J::Str(who.clone())), ("b", J::Str(i.clone())),
                            ("hand", J::Str(hand.clone())), ("at", J::Arr(vec![J::Num(at.0), J::Num(at.1)])), ("occlusion", J::Str("grip".into()))]);
                        if let Some(c) = &scale { jset_field(&mut j, "auto_scale", J::Str(c.clone())); }
                        for rec in doc.relations.iter().filter(|r| r.tag.starts_with(&format!("hold({},{})", who, i))) { dropped.push(rec.tag.clone()); }
                        let g = Grip { lead: false, a: who.clone(), b: i.clone(), hand: Some(hand.clone()), at: Some(at), dir: None, gap: None,
                            occlusion: Some(Occlusion::Grip), ground: false, b_hand: None, scale, given: true };
                        extra.push((NamedRel { rel: RelSpec::Grip(g), tag: rel_tag(&j, 80 + n + extra.len()) }, j.dump()));
                        used.push((who, hand));
                    }
                } else if human_b && fa && !busy(used, &s.a, &h) {
                    na = empty_hand(&na, &h, &s.a, notes);
                    t.labels[a] = Some(na.clone()); t.labels[b] = lb.clone();
                    used.push((s.a.clone(), h.clone())); used.push((s.b.clone(), bh.clone()));
                }
                if human_b && (s.item.is_some() || (fa && busy(used, &s.a, &h))) {
                    s.ground = s.ground && meet(t, sizing, a, &h, b, &bh, (35.0, 120.0), 65.0);
                    na = t.labels[a].clone().unwrap(); lb = t.labels[b].clone();
                    (s.hand, s.b_hand) = (Some(h), Some(bh));
                }
            }
        }
        t.labels[a] = Some(na);
        t.labels[b] = lb;
        if let Some((_, text)) = recs.iter_mut().find(|(g, _)| *g == tag) {
            let mut j = json::parse(text).map_err(perr)?;
            if let J::Obj(kv) = &mut j { kv.retain(|(k, _)| !matches!(k.as_str(), "side" | "auto_scale" | "hand" | "b_hand" | "obj")); }
            jset_field(&mut j, "rel", J::Str(s.kind.into()));
            if let Some(d) = s.dir { jset_field(&mut j, "side", J::Str(if d > 0.0 { "right" } else { "left" }.into())); }
            for (k, v) in [("item", &s.item), ("hand", &s.hand), ("b_hand", &s.b_hand), ("auto_scale", &s.scale)] {
                if let Some(v) = v { jset_field(&mut j, k, J::Str(v.clone())); }
            }
            jset_field(&mut j, "ground", J::Bool(s.ground));
            *text = j.dump();
        }
        for r in out.iter_mut().filter(|r| r.tag == tag) { r.rel = RelSpec::Act(s.clone()); }
    }
    // 坐着的、骑着的、贴在一起的不再单占一格
    let hugging: Vec<ActSpec> = out.iter().filter_map(|r| match &r.rel { RelSpec::Act(s) if matches!(s.kind, "ride" | "sit_on" | "in" | "hug" | "give" | "lean_on") => Some(s.clone()), _ => None }).collect();
    for r in out.iter_mut() {
        if let RelSpec::Distribute { items, axis: Axis::X, .. } = &mut r.rel {
            let n = items.len();
            for s in &hugging { if items.contains(&s.b) { items.retain(|i| *i != s.a); } }
            if items.len() == n { continue; }
            if items.len() < 2 { gone.push(r.tag.clone()); continue; }
            if let Some((_, text)) = recs.iter_mut().find(|(g, _)| *g == r.tag) {
                let mut j = json::parse(text).map_err(perr)?;
                jset_field(&mut j, "items", J::Arr(items.iter().cloned().map(J::Str).collect()));
                *text = j.dump();
            }
        }
    }
    out.retain(|r| !gone.contains(&r.tag));
    recs.retain(|(g, _)| !gone.contains(g));
    for (tag, rel, text) in moved { recs.push((tag.clone(), text)); out.push(NamedRel { rel, tag }); }
    for (r, text) in extra { recs.push((r.tag.clone(), text)); out.push(r); }
    Ok(())
}

fn s_side(recs: &[(String, String)], tag: &str) -> Option<f64> {
    let j = json::parse(&recs.iter().find(|(g, _)| g == tag)?.1).ok()?;
    if j.get("ground").is_some() { return None; }
    match j.get("side")?.str()? { "left" => Some(-1.0), "right" => Some(1.0), _ => None }
}

fn act_face(l: &str, d: f64) -> String { face_toward(l, d, &motifs::tether_anchor) }

/// 被托着、被拿着的部件不再受同一批里对齐 / 落地 / 左右次序的摆布。
pub(super) fn release(t: &mut Table, doc: &Document, out: &mut Vec<NamedRel>, recs: &mut Vec<(String, String)>, acts: &[ActSpec]) {
    let mut loose: Vec<(String, bool)> = acts.iter().filter(|s| matches!(s.kind, "ride" | "sit_on" | "in")).map(|s| (s.a.clone(), false)).collect();
    loose.extend(acts.iter().filter(|s| s.kind == "give").filter_map(|s| s.item.clone()).map(|i| (i, true)));
    for r in out.iter() {
        if let RelSpec::Grip(g) = &r.rel {
            if !g.lead && t.index(doc, &g.b).ok().and_then(|i| t.labels[i].as_deref()).is_some_and(|l| port(l, "grip").is_some()) { loose.push((g.b.clone(), true)); }
        }
    }
    for (n, held) in loose {
        let mut gone = Vec::new();
        for (tag, text) in recs.iter_mut() {
            let Ok(mut j) = json::parse(text) else { continue };
            let s = |k: &str| j.get(k).and_then(|x| x.str()).unwrap_or("").to_string();
            match s("rel").as_str() {
                k @ ("align" | "distribute") => {
                    let vertical = k == "distribute" || matches!(s("edge").as_str(), "bottom" | "top" | "cy" | "y0" | "y1" | "center_y");
                    let mut items: Vec<String> = items_of(&j).unwrap_or_default();
                    if (!vertical && !held) || !items.contains(&n) { continue; }
                    items.retain(|i| *i != n);
                    if items.len() < 2 { gone.push(tag.clone()); continue; }
                    jset_field(&mut j, "items", J::Arr(items.into_iter().map(J::Str).collect()));
                    *text = j.dump();
                    out.retain(|r| r.tag != *tag);
                    let _ = parse_relation(&j, tag, out);
                }
                "on" | "center_in" | "inside" if held && s("a") == n => gone.push(tag.clone()),
                "left_of" | "right_of" | "above" | "below" if held && (s("a") == n || s("b") == n) => gone.push(tag.clone()),
                _ => {}
            }
        }
        out.retain(|r| !gone.contains(&r.tag));
        recs.retain(|(g, _)| !gone.contains(g));
    }
}
