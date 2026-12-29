//! 人体骨架：从正面人物模板量出比例、服装色与配饰，再按视角和关节角度重新画一个人。
//! 只在实例或模板带骨架参数时启用，原样的模板不经过这里。

use super::*;
use Ink::*;

type V = [f64; 2];
pub(super) type Kv = Vec<(String, String)>;

/// (键, 中文别名, 取值表 "规范名=别名|别名")
const CHOICES: &[(&str, &str, &str)] = &[
    ("view", "视角", "front=正面 three_quarter=3/4|四分之三|斜侧 side=侧面|侧身 back=背面|背影"),
    ("expr", "表情", "neutral=平静 happy=喜|开心|笑 angry=怒|生气 sad=悲|难过 surprised=惊|惊讶 scared=惧|害怕 sleep=睡|闭眼"),
    ("face", "脸型", "oval=鹅蛋 round=圆|圆脸 long=长|长脸 square=方|方脸"),
    ("hairstyle", "发型", "short=短|短发 long=长|长发 bun=发髻|髻 bald=光头|秃 curly=卷发 braid=辫子"),
    ("facial", "胡须", "none=无 mustache=八字胡 goatee=山羊胡 beard=络腮胡 long=长须"),
    ("hat", "帽子", "none=无 turban=头巾 cap=帽|圆帽 helmet=头盔 hood=兜帽 crown=王冠 fez=红毡帽"),
    ("outfit", "服装", "robe=长袍 tunic=短衣|短打 dress=长裙|裙 armor=盔甲|铠甲 vest=背心"),
    ("build", "体型", "normal=普通 fat=胖 thin=瘦 strong=壮 old=老|驼背|苍老 child=儿童|孩子"),
    ("gesture", "手型", "relax=放松 fist=拳|握拳 open=张开|张开手 point=指|指向"),
];
const JOINTS: &[(&str, &str)] = &[("waist", "腰"), ("hip", "胯"), ("neck", "颈"), ("arm_r", "右臂"), ("arm_l", "左臂"),
    ("elbow_r", "右肘"), ("elbow_l", "左肘"), ("leg_r", "右腿"), ("leg_l", "左腿"), ("knee_r", "右膝"), ("knee_l", "左膝"),
    ("crowd", "人群"), ("seed", "种子")];
const ACTIONS: &str = "stand=站|站立 walk=走 run=跑|奔跑 sit=坐|坐下 kneel=跪 crouch=蹲 bow=弯腰|鞠躬 lie=躺|躺下 fight=打斗|战斗 carry=搬|端|双手抱 shoulder=扛 ride=骑|骑乘 lean=靠 reach=伸手|递 point=指|指向 hug=抱|拥抱 look_back_lead=回头牵 look_back=回头 raise=举手 tilt=歪头 hold=持物 lead=牵绳 hold_l=左手持物 lead_l=左手牵绳";

fn pick(table: &str, v: &str) -> Option<&'static str> {
    let f = |t: &&str| t.split(['=', '|']).any(|a| a == v);
    std::iter::once(ACTIONS).chain(CHOICES.iter().map(|c| c.2)).find(|t| *t == table)?.split(' ').find(f)?.split('=').next()
}

/// 中文动作名 → 规范名。
pub(super) fn action_alias(v: &str) -> &str { pick(ACTIONS, v).unwrap_or(v) }
pub(super) fn is_action(v: &str) -> bool { pick(ACTIONS, v) == Some(v) }
pub fn action_names() -> Vec<&'static str> { ACTIONS.split(' ').filter_map(|e| e.split('=').next()).collect() }

pub(super) fn key(k: &str) -> Option<&'static str> {
    if k == "hair" { return Some("hairstyle"); }
    CHOICES.iter().map(|c| (c.0, c.1)).chain(JOINTS.iter().copied()).find(|(a, b)| *a == k || *b == k).map(|c| c.0)
}

/// 规范化一个骨架参数。
pub(super) fn param(k: &str, v: &str) -> Option<(String, String)> {
    if k == "hair" && color_value(v).is_some() { return None; }
    let key = key(k)?;
    if let Some(c) = CHOICES.iter().find(|c| c.0 == key) { return Some((key.into(), pick(c.2, v)?.into())); }
    let n: f64 = v.parse().ok().filter(|n: &f64| n.is_finite())?;
    let n = match key { "crowd" => n.round().clamp(1.0, 60.0), "seed" => n.round().clamp(0.0, 1e9), _ => (n.clamp(-180.0, 180.0) * 100.0).round() / 100.0 };
    Some((key.into(), n.to_string()))
}
pub(super) fn merge(into: &mut Kv, kv: &[(String, String)]) {
    for (k, v) in kv {
        match into.iter_mut().find(|e| e.0 == *k) { Some(e) => e.1 = v.clone(), None => into.push((k.clone(), v.clone())) }
    }
}
pub(super) fn vocab() -> String {
    CHOICES.iter().map(|c| format!("{}={}", c.0, c.2.split(' ').filter_map(|e| e.split('=').next()).collect::<Vec<_>>().join("|")))
        .collect::<Vec<_>>().join(" ")
}
fn get<'a>(kv: &'a [(String, String)], k: &str) -> Option<&'a str> { kv.iter().find(|e| e.0 == k).map(|e| e.1.as_str()) }
fn ang(kv: &[(String, String)], k: &str) -> Option<f64> { get(kv, k)?.parse().ok() }

/// 这组参数与姿态是否要求整身重建。只改五官或手型时保留原身。
pub(super) fn rebuilds(r: &Resolved, kv: &[(String, String)], poses: &[&str]) -> bool {
    kv.iter().any(|(k, v)| !matches!(k.as_str(), "expr" | "face" | "gesture" | "seed") && !(k == "view" && v == "front"))
        || poses.iter().any(|n| is_action(n) && offhand(r, n).is_none() && !r.poses.iter().any(|(k, _)| k == n))
}

// ---------- 几何小工具 ----------

fn add(a: V, b: V) -> V { [a[0] + b[0], a[1] + b[1]] }
fn mul(a: V, k: f64) -> V { [a[0] * k, a[1] * k] }
fn sub(a: V, b: V) -> V { [a[0] - b[0], a[1] - b[1]] }
fn lerp(a: V, b: V, t: f64) -> V { add(a, mul(sub(b, a), t)) }
fn rot(a: V, deg: f64) -> V { let (s, c) = deg.to_radians().sin_cos(); [a[0] * c - a[1] * s, a[0] * s + a[1] * c] }
/// 0° 向下，+90° 向 +x。
fn down(deg: f64) -> V { let (s, c) = deg.to_radians().sin_cos(); [s, c] }

fn pt_s(p: V) -> String { format!("{} {}", fmt_num(p[0]), fmt_num(p[1])) }
fn smooth(p: &[V], closed: bool) -> Shape {
    let n = p.len() as isize;
    let at = |i: isize| if closed { p[i.rem_euclid(n) as usize] } else { p[i.clamp(0, n - 1) as usize] };
    let t = |i: isize| mul(sub(at(i + 1), at(i - 1)), 1.0 / 6.0);
    let mut d = format!("M {}", pt_s(p[0]));
    for i in 0..if closed { n } else { n - 1 } {
        d += &format!(" C {} {} {}", pt_s(add(at(i), t(i))), pt_s(sub(at(i + 1), t(i + 1))), pt_s(at(i + 1)));
    }
    if closed { d += " Z"; }
    Shape::Cubic { d, closed }
}
/// 向形心略收的圆角多边形，点距不均也不鼓包。
fn soft(p: &[V], k: f64) -> Shape {
    let n = p.len();
    let mut d = String::new();
    for i in 0..n {
        let (a, b, c) = (p[(i + n - 1) % n], p[i], p[(i + 1) % n]);
        let (e, x) = (lerp(b, a, k), lerp(b, c, k));
        d += &format!("{}{} C {} {} {} ", if i == 0 { "M " } else { "L " }, pt_s(e), pt_s(lerp(e, b, 0.7)), pt_s(lerp(x, b, 0.7)), pt_s(x));
    }
    Shape::Cubic { d: d + "Z", closed: true }
}
fn poly(p: &[V]) -> Shape {
    Shape::Cubic { d: format!("M {} Z", p.iter().map(|q| pt_s(*q)).collect::<Vec<_>>().join(" L ")), closed: true }
}
fn r4(v: f64) -> f64 { (v * 1e4).round() / 1e4 }
fn ell(c: V, rx: f64, ry: f64, deg: f64) -> Shape {
    if deg.abs() < 1e-6 { return Shape::Ellipse { cx: r4(c[0]), cy: r4(c[1]), rx: r4(rx), ry: r4(ry), rot: 0.0 }; }
    Shape::Cubic { d: ellipse_d(c[0], c[1], rx, ry, deg.to_radians()), closed: true }
}
/// 两端圆头的肢体。
fn limb(a: V, b: V, ra: f64, rb: f64) -> Vec<V> {
    let d = sub(b, a);
    let l = d[0].hypot(d[1]).max(1e-6);
    let (u, n) = (mul(d, 1.0 / l), [-d[1] / l, d[0] / l]);
    let q = |o: V, s: f64, t: f64| add(o, add(mul(u, s), mul(n, t)));
    let m = lerp(a, b, 0.45);
    let rm = ra * 0.6 + rb * 0.45;
    vec![q(a, -ra * 0.8, 0.0), q(a, 0.0, ra), q(m, 0.0, rm), q(b, 0.0, rb), q(b, rb * 0.8, 0.0), q(b, 0.0, -rb), q(m, 0.0, -rm * 0.95), q(a, 0.0, -ra)]
}

fn def(shape: Shape, style: Style, slot: &str) -> PartDef {
    PartDef { part: Part { shape, style, slot: Some(slot.into()) }, detail: default_detail(&style), before: None, of: None }
}
fn fill(shape: Shape, ink: Ink, slot: &str) -> PartDef { def(shape, Style::Fill { ink, line: !OVERLAY.contains(&ink) && ink != Shadow }, slot) }
fn blob(shape: Shape, ink: Ink, slot: &str) -> PartDef { def(shape, Style::Fill { ink, line: false }, slot) }
fn stroke(p: &[V], ink: Ink, w: f32, slot: &str) -> PartDef { def(smooth(p, false), Style::Stroke { ink, w }, slot) }

fn map_shape(s: &Shape, f: &dyn Fn(V) -> V) -> Shape {
    match s {
        Shape::Line(a, b) => Shape::Line(f(*a), f(*b)),
        Shape::Poly(v) => Shape::Poly(v.iter().map(|q| f(*q)).collect()),
        Shape::Polygon(v) => Shape::Polygon(v.iter().map(|q| f(*q)).collect()),
        Shape::Ellipse { cx, cy, rx, ry, rot } => {
            let c = f([*cx, *cy]);
            if *rot == 0.0 {
                let (x, y) = (f([cx + rx, *cy]), f([*cx, cy + ry]));
                if (x[1] - c[1]).abs() < 1e-9 && (y[0] - c[0]).abs() < 1e-9 {
                    return Shape::Ellipse { cx: c[0], cy: c[1], rx: (x[0] - c[0]).abs(), ry: (y[1] - c[1]).abs(), rot: 0.0 };
                }
            }
            Shape::Cubic { d: map_d(&ellipse_d(*cx, *cy, *rx, *ry, *rot), f), closed: true }
        }
        Shape::Cubic { d, closed } => Shape::Cubic { d: map_d(d, f), closed: *closed },
    }
}
fn map_all(ps: &mut [PartDef], f: &dyn Fn(V) -> V) { for p in ps { p.part.shape = map_shape(&p.part.shape, f); } }

fn ink_of_part(p: &PartDef) -> Option<Ink> {
    match p.part.style { Style::Fill { ink, .. } if !OVERLAY.contains(&ink) && ink != Shadow => Some(ink), _ => None }
}
fn slot_ink(r: &Resolved, s: &str) -> Option<Ink> { r.parts.iter().filter(|p| p.part.slot.as_deref() == Some(s)).find_map(ink_of_part) }
fn sbox(ps: &[PartDef], s: &str) -> Option<[f64; 4]> { bbox_of(ps.iter().filter(|p| p.part.slot.as_deref() == Some(s) && ink_of_part(p).is_some() || (p.part.slot.as_deref() == Some(s) && matches!(p.part.style, Style::Stroke { .. }))).map(|p| &p.part)) }
fn host(p: &PartDef) -> &str { p.of.as_deref().or(p.part.slot.as_deref()).unwrap_or("") }

pub(super) fn human(r: &Resolved) -> bool {
    if let Some(on) = r.rig { return on; }
    r.class == Class::Character && r.faces == Facing::Front
        && ["head", "hand_l", "hand_r"].iter().all(|s| r.parts.iter().any(|p| p.part.slot.as_deref() == Some(s)))
}

const HATS: [&str; 9] = ["turban", "hat", "cap", "helmet", "hood", "crown", "veil", "scarf", "headwear"];
const RIG_SLOTS: [&str; 24] = ["robe", "sash", "hips", "neck", "head", "beard", "mustache", "turban", "hair", "eyes", "mouth", "brows",
    "arm_l", "arm_r", "forearm_l", "forearm_r", "hand_l", "hand_r", "thigh_l", "thigh_r", "shin_l", "shin_r", "foot_l", "foot_r"];
pub(super) fn is_slot(s: &str) -> bool { RIG_SLOTS.contains(&s) }

// ---------- 源模板读数 ----------

struct Src {
    head: [f64; 4],
    torso: [f64; 4],
    floor: f64,
    cx: f64,
    cloth: Ink, sleeve: Ink, pants: Ink, shoe: Ink, skin: Ink,
    sash: Option<Ink>, trim: Option<Ink>,
    arm: f64, arm_w: f64, hand: f64,
    hand_at: [Option<V>; 2],
    /// 派生时被抬起的手臂角度
    raised: [Option<f64>; 2],
    props: [Vec<String>; 2],
    hat: Vec<PartDef>,
    beard: Vec<PartDef>,
    extra_head: Vec<PartDef>,
    extra_body: Vec<PartDef>,
}

fn dominant(ps: &[&PartDef], inside_box: [f64; 4]) -> Option<Ink> {
    // 取在该区域内占比最大的颜色；叠放在上面的层优先
    let mut votes: Vec<(Ink, f64)> = Vec::new();
    let mut covered = 0.0;
    let area = (inside_box[2] - inside_box[0]) * (inside_box[3] - inside_box[1]);
    for p in ps.iter().rev() {
        let Some(i) = ink_of_part(p) else { continue };
        let b = unit_bbox(&p.part.shape);
        let a = ((b[2].min(inside_box[2]) - b[0].max(inside_box[0])).max(0.0)) * ((b[3].min(inside_box[3]) - b[1].max(inside_box[1])).max(0.0));
        let a = a.min(area - covered).max(0.0);
        covered += a;
        match votes.iter_mut().find(|v| v.0 == i) { Some(v) => v.1 += a, None => votes.push((i, a)) }
    }
    votes.into_iter().filter(|v| v.1 > 0.0).max_by(|a, b| a.1.total_cmp(&b.1)).map(|v| v.0)
}

fn read(r: &Resolved) -> Src {
    let ps: Vec<&PartDef> = r.parts.iter().filter(|p| !p.part.style.is_cast_shadow()).collect();
    let all = bbox_of(ps.iter().map(|p| &p.part)).unwrap_or([0.3, 0.0, 0.7, 1.0]);
    let (w, h) = (all[2] - all[0], all[3] - all[1]);
    let head_given = sbox(&r.parts, "head").or(sbox(&r.parts, "face"));
    let torso_slot = ["robe", "body", "torso", "chest", "dress", "shirt", "coat"].into_iter().find(|s| sbox(&r.parts, s).is_some());
    let guessed = head_given.is_none() || torso_slot.is_none();
    let c0 = (all[0] + all[2]) / 2.0;
    let head = head_given.unwrap_or_else(|| {
        // 无头槽位：上四分之一里大小合适的部件当头，否则按七头身估计
        ps.iter().filter(|p| ink_of_part(p).is_some()).map(|p| unit_bbox(&p.part.shape))
            .filter(|b| b[3] < all[1] + 0.4 * h && b[3] - b[1] > 0.1 * h && b[2] - b[0] > 0.08 * h && b[2] - b[0] < 0.45 * h)
            .max_by(|a, b| ((a[2] - a[0]) * (a[3] - a[1])).total_cmp(&((b[2] - b[0]) * (b[3] - b[1]))))
            .unwrap_or([c0 - 0.075 * h, all[1] + 0.03 * h, c0 + 0.075 * h, all[1] + 0.2 * h])
    });
    let cx = mid(head)[0];
    let torso = torso_slot.and_then(|s| sbox(&r.parts, s)).unwrap_or_else(|| {
        let hw = (0.16 * h).min(0.45 * w).max(0.08 * h);
        [cx - hw, head[3] + 0.01 * h, cx + hw, all[1] + 0.9 * h]
    });
    let ts = torso_slot.unwrap_or("robe");
    let cloth = slot_ink(r, ts).or_else(|| dominant(&ps, [cx - 0.1 * h, torso[1], cx + 0.1 * h, all[1] + 0.55 * h])).unwrap_or(Primary);
    let floor = bbox_of(ps.iter().filter(|p| { let s = host(p); s.starts_with("foot") || s.starts_with("leg") || guessed }).map(|p| &p.part)).unwrap_or(all)[3];
    let sleeve = slot_ink(r, "arm_r").or(slot_ink(r, "arm_l")).unwrap_or(cloth);
    let pants = slot_ink(r, "leg_r").or(slot_ink(r, "leg_l"))
        .or_else(|| ps.iter().filter(|p| p.part.slot.is_none() && host(p) == ts).find_map(|p| ink_of_part(p)))
        .or_else(|| if guessed { dominant(&ps, [cx - 0.1 * h, all[1] + 0.7 * h, cx + 0.1 * h, all[1] + 0.9 * h]) } else { None }).unwrap_or(Secondary);
    let shoe = slot_ink(r, "foot_r").or(slot_ink(r, "foot_l")).unwrap_or(Dark);
    let skin = slot_ink(r, "head").or_else(|| dominant(&ps, head)).unwrap_or(Skin);
    let hands = [sbox(&r.parts, "hand_l"), sbox(&r.parts, "hand_r")];
    let span = (floor - torso[1]).max(0.2);
    let tw = torso[2] - torso[0];
    let mut arm = 0.45 * span;
    let mut arm_w = tw * 0.19;
    let mut raised = [None, None];
    let mut props: [Vec<String>; 2] = Default::default();
    for (i, side) in ["l", "r"].iter().enumerate() {
        let Some(hb) = hands[i] else { continue };
        props[i] = carried_in(r, hb);
        let name = format!("arm_{}", side);
        let Some(ab) = sbox(&r.parts, &name) else { continue };
        let sh = joint(&r.joints, &name).unwrap_or([if i == 0 { ab[2] - 0.03 } else { ab[0] + 0.03 }, ab[1] + 0.03]);
        let d = sub(mid(hb), sh);
        let l = d[0].hypot(d[1]);
        arm = (l - (hb[3] - hb[1]) * 0.35).clamp(0.25 * span, 0.65 * span);
        let a = (d[0] * if i == 0 { -1.0 } else { 1.0 }).atan2(d[1]).to_degrees();
        if a.abs() > 35.0 { raised[i] = Some(a); } else { arm_w = ((ab[2] - ab[0]) * 0.45).clamp(0.04 * span, 0.16 * span); }
    }
    let trim = ps.iter().find_map(|p| match p.part.style { Style::Stroke { ink, .. } if host(p) == ts && !OVERLAY.contains(&ink) => Some(ink), _ => None });
    let mut s = Src { head, torso, floor, cx, cloth, sleeve, pants, shoe, skin, sash: slot_ink(r, "sash").or(slot_ink(r, "belt")), trim,
        arm, arm_w, hand: hands[1].or(hands[0]).map(|b| (b[2] - b[0]) / 2.0).unwrap_or(0.034 * h),
        hand_at: hands.map(|b| b.map(mid)), raised, props,
        hat: vec![], beard: vec![], extra_head: vec![], extra_body: vec![] };
    if guessed { return s; }
    for p in ps {
        let (hs, own) = (host(p), p.part.slot.as_deref().unwrap_or(""));
        if s.props.iter().any(|v| v.iter().any(|x| x == hs || x == own)) { continue; }
        let mut q = p.clone();
        if HATS.contains(&hs) || HATS.contains(&own) { s.hat.push(q); continue; }
        if matches!(hs, "beard" | "mustache") || matches!(own, "beard" | "mustache") { s.beard.push(q); continue; }
        if hs == ts || own == ts || matches!(hs, "sash" | "belt" | "neck") || ["arm", "hand", "foot", "leg"].iter().any(|k| hs.starts_with(k) || own.starts_with(k)) { continue; }
        let b = unit_bbox(&p.part.shape);
        if hs == "head" {
            if own == "head" || own == "face" { continue; }
            let inner = b[0] >= head[0] - 0.2 * (head[2] - head[0]) && b[2] <= head[2] + 0.2 * (head[2] - head[0]) && b[3] <= head[3] + 0.01;
            if own.is_empty() || inner { continue; }
            s.extra_head.push(q); continue;
        }
        if hs.is_empty() && mid(b)[1] < torso[1] + 0.08 && (mid(b)[0] - cx).abs() < 0.08 { continue; }
        let to_head = mid(b)[1] < head[3];
        if q.of.is_none() || q.part.slot.is_none() { q.part.slot = Some((if own.is_empty() { if to_head { "head" } else { "robe" } } else { own }).into()); }
        if to_head { s.extra_head.push(q) } else { s.extra_body.push(q) }
    }
    s
}

// ---------- 头 ----------

#[derive(Clone, Copy, PartialEq)]
enum View { Front, Quarter, Side, Back }
fn view_of(v: &str) -> View { match v { "three_quarter" => View::Quarter, "side" => View::Side, "back" => View::Back, _ => View::Front } }

/// 在单位头坐标（半径 1，y 向下，朝 +x）里作画。
struct Hd { c: V, rx: f64, ry: f64, mirror: f64, back: Vec<PartDef>, out: Vec<PartDef> }
impl Hd {
    fn p(&self, x: f64, y: f64) -> V { [self.c[0] + x * self.rx * self.mirror, self.c[1] + y * self.ry] }
    fn pts(&self, v: &[(f64, f64)]) -> Vec<V> { v.iter().map(|&(x, y)| self.p(x, y)).collect() }
    fn f(&mut self, v: &[(f64, f64)], i: Ink, s: &str) { let q = fill(smooth(&self.pts(v), true), i, s); self.out.push(q); }
    fn g(&mut self, v: &[(f64, f64)], i: Ink, s: &str) { let q = fill(poly(&self.pts(v)), i, s); self.out.push(q); }
    fn b(&mut self, v: &[(f64, f64)], i: Ink, s: &str) { let q = fill(smooth(&self.pts(v), true), i, s); self.back.push(q); }
    fn e(&mut self, x: f64, y: f64, rx: f64, ry: f64, i: Ink, line: bool, s: &str) {
        let sh = ell(self.p(x, y), rx * self.rx, ry * self.ry, 0.0);
        self.out.push(if line { fill(sh, i, s) } else { blob(sh, i, s) });
    }
    fn l(&mut self, v: &[(f64, f64)], i: Ink, w: f32, s: &str) { let q = stroke(&self.pts(v), i, w, s); self.out.push(q); }
    /// 原模板上的头部部件搬过来。
    fn keep(&self, s: &Src, ps: &[PartDef], shift: f64, kx: f64, flip: bool) -> Vec<PartDef> {
        let c = mid(s.head);
        let (srx, sry) = ((s.head[2] - s.head[0]) / 2.0, (s.head[3] - s.head[1]) / 2.0);
        let m = self.mirror * if flip { -1.0 } else { 1.0 };
        ps.iter().cloned().map(|mut p| {
            p.part.shape = map_shape(&p.part.shape, &|q| [self.c[0] + ((q[0] - c[0]) / srx * kx + shift) * self.rx * m, self.c[1] + (q[1] - c[1]) / sry * self.ry]);
            if p.part.slot.is_none() { p.part.slot = p.of.clone(); }
            p
        }).collect()
    }
}

fn features(h: &mut Hd, view: View, expr: &str) {
    // (x, 横向压缩, 外侧方向)
    let eyes: Vec<(f64, f64, f64)> = match view {
        View::Front => vec![(-0.34, 1.0, -1.0), (0.34, 1.0, 1.0)],
        View::Quarter => vec![(0.02, 1.0, -1.0), (0.62, 0.75, 1.0)],
        View::Side => vec![(0.56, 0.85, -1.0)],
        View::Back => return,
    };
    let y = -0.06;
    for &(x, k, o) in &eyes {
        let ex = |d: f64| x + d * k * o; // d>0 朝外眼角
        match expr {
            "happy" => h.l(&[(ex(-0.15), y + 0.06), (x, y - 0.1), (ex(0.15), y + 0.06)], Dark, 1.1, "eyes"),
            "sleep" => h.l(&[(ex(-0.15), y - 0.02), (x, y + 0.08), (ex(0.15), y - 0.02)], Dark, 1.0, "eyes"),
            "surprised" | "scared" => { h.e(x, y + 0.03, 0.16 * k, 0.16, Spec, true, "eyes"); h.out.last_mut().unwrap().part.style = Style::Fill { ink: Spec, line: true };
                h.out.last_mut().unwrap().detail = 0; h.e(x, y + 0.01, 0.07 * k, 0.08, Dark, false, "eyes"); }
            "angry" => h.e(x, y + 0.03, 0.13 * k, 0.09, Dark, false, "eyes"),
            _ => h.e(x, y, 0.118 * k, 0.128, Dark, false, "eyes"),
        }
        let (i_y, m_y, o_y) = match expr {
            "angry" => (-0.16, -0.27, -0.36), "sad" => (-0.31, -0.26, -0.2), "scared" => (-0.31, -0.29, -0.24),
            "surprised" => (-0.28, -0.33, -0.28), "happy" => (-0.27, -0.32, -0.26), "sleep" => (-0.22, -0.24, -0.22), _ => (-0.28, -0.32, -0.27),
        };
        let o = if view == View::Side { -o } else { o };
        let ex = |d: f64| x + d * k * o;
        h.l(&[(ex(-0.16), i_y), (x, m_y), (ex(0.22), o_y)], Hair, if expr == "angry" { 1.6 } else { 1.2 }, "brows");
        if expr == "sad" { h.e(x, y + 0.3, 0.06, 0.09, Spec, false, "eyes"); }
    }
    match view {
        View::Front => h.l(&[(0.0, 0.0), (-0.05, 0.24), (0.06, 0.31)], Line, 0.8, "head"),
        View::Quarter => h.l(&[(0.38, 0.0), (0.5, 0.25), (0.38, 0.31)], Line, 0.8, "head"),
        _ => {}
    }
}

fn mouth(h: &mut Hd, view: View, expr: &str, ink: Ink) {
    let (x, k) = match view { View::Front => (0.0, 1.0), View::Quarter => (0.36, 0.85), View::Side => (0.8, 0.6), View::Back => return };
    let y = 0.64;
    let m = |d: f64| x + d * k;
    match expr {
        "happy" => { let q = h.pts(&[(m(-0.26), y - 0.08), (x, y - 0.04), (m(0.26), y - 0.08), (x, y + 0.16)]); h.out.push(fill(smooth(&q, true), Dark, "mouth")); }
        "angry" => { h.g(&[(m(-0.22), y - 0.04), (m(0.22), y - 0.04), (m(0.24), y + 0.1), (m(-0.24), y + 0.1)], Spec, "mouth");
            h.out.last_mut().unwrap().part.style = Style::Fill { ink: Spec, line: true }; h.out.last_mut().unwrap().detail = 0; }
        "sad" => h.l(&[(m(-0.22), y + 0.1), (x, y - 0.04), (m(0.22), y + 0.1)], ink, 1.1, "mouth"),
        "surprised" => h.e(x, y + 0.02, 0.12 * k, 0.16, Dark, true, "mouth"),
        "scared" => h.f(&[(m(-0.22), y + 0.1), (x, y - 0.1), (m(0.22), y + 0.1), (x, y + 0.08)], Dark, "mouth"),
        "sleep" => h.e(x, y, 0.07, 0.06, Dark, false, "mouth"),
        _ => h.l(&[(m(-0.16), y), (x, y + 0.04), (m(0.16), y)], ink, 0.9, "mouth"),
    }
    if ink == Light {
        // 胡须里的嘴用一块底衬出来
        let under = blob(ell(h.p(x, y + 0.03), 0.3 * k * h.rx, 0.16 * h.ry, 0.0), Skin, "mouth");
        let first = h.out.iter().position(|p| p.part.slot.as_deref() == Some("mouth")).unwrap();
        h.out.insert(first, under);
        for p in &mut h.out { if let Style::Stroke { ink: Light, .. } = p.part.style { p.part.style = Style::Stroke { ink: Line, w: 1.1 }; } }
    }
}

fn face_scale(face: &str) -> (f64, f64) { match face { "round" => (1.16, 0.96), "long" => (0.86, 1.1), "square" => (1.08, 1.0), _ => (1.0, 1.0) } }

fn face_shape(h: &mut Hd, view: View, face: &str, skin: Ink) {
    let jaw = match face { "square" => 0.88, "round" => 0.62, "long" => 0.36, _ => 0.5 };
    match view {
        View::Side => {
            h.e(-0.08, -0.04, 1.0, 0.97, skin, true, "head");
            h.f(&[(0.2, -0.85), (0.78, -0.6), (0.92, -0.15), (0.97, 0.04), (1.08, 0.2), (1.05, 0.3), (0.97, 0.36), (0.97, 0.68), (0.45 + jaw * 0.4, 0.98), (0.0, 0.95), (-0.5, 0.3)], skin, "head");
            h.e(0.15, 0.1, 0.7, 0.72, skin, false, "head");
        }
        View::Back => h.e(0.0, 0.0, 1.0, 1.0, skin, true, "head"),
        _ => {
            let s = if view == View::Quarter { 0.15 } else { 0.0 };
            if matches!(face, "oval" | "round" | "long") && view == View::Front { return h.e(0.0, 0.0, 1.0, 1.0, skin, true, "head"); }
            let low = if face == "square" { 0.8 } else { 0.88 };
            let side = if face == "square" { 0.98 } else { 0.92 };
            h.f(&[(0.0, -1.0), (0.88, -0.6), (side, 0.35), (jaw + s, low), (s * 1.2, 1.0), (-jaw + s * 0.3, low), (-side, 0.35), (-0.88, -0.6)], skin, "head");
        }
    }
}

fn beard(h: &mut Hd, s: &Src, view: View, kind: Option<&str>, old: bool) -> bool {
    let o = match view { View::Front => 0.0, View::Quarter => 0.25, _ => 0.0 };
    let has = s.beard.iter().any(|p| host(p) == "beard");
    let kind = kind.unwrap_or(if old && has { "long" } else if has { "keep" } else if !s.beard.is_empty() { "mustache" } else { "none" });
    if kind == "none" { return false; }
    let keep = kind == "keep";
    let full = matches!(kind, "keep" | "beard" | "long");
    let ink = s.beard.iter().find_map(ink_of_part).unwrap_or(Hair);
    if view == View::Back {
        if full || kind == "goatee" { for d in [-1.0, 1.0] { h.f(&[(d * 0.85, 0.35), (d * 0.75, 0.8), (d * 0.4, 0.95)], ink, "beard"); } }
        return full;
    }
    let len = if kind == "long" { 2.2 } else if kind == "goatee" { 1.6 } else { 1.4 };
    if view == View::Side {
        if full { h.f(&[(0.12, 0.2), (0.5, 0.66), (0.98, 0.6), (1.02, 1.0), (0.7, len), (0.3, len - 0.15), (0.05, 0.9)], ink, "beard"); }
        else if kind == "goatee" { h.f(&[(0.6, 0.85), (0.95, 0.85), (0.85, len)], ink, "beard"); }
        if kind != "goatee" { h.f(&[(0.7, 0.52), (0.92, 0.4), (1.04, 0.47), (0.92, 0.53)], ink, "mustache"); }
        return full;
    }
    if keep && view == View::Front { let k = h.keep(s, &s.beard, 0.0, 1.0, false); h.out.extend(k); return true; }
    if full {
        let (a, b) = (if o > 0.0 { -0.6 } else { -0.9 }, 0.9 + o * 0.2);
        { let q = soft(&h.pts(&[(a, 0.15), (a - 0.02, 0.6), (a * 0.75 + o * 0.4, 1.1), (o, len), (b * 0.8, 1.1), (b + 0.03, 0.6), (b - 0.05, 0.15), (o + 0.45, 0.7), (o, 0.78), (o - 0.45, 0.7)]), 0.35); h.out.push(fill(q, ink, "beard")); }
    } else if kind == "goatee" { h.f(&[(o - 0.22, 0.82), (o + 0.22, 0.82), (o, len)], ink, "beard"); }
    if kind != "goatee" {
        h.l(&[(o - 0.42, 0.55), (o - 0.2, 0.44), (o, 0.46), (o + 0.2, 0.44), (o + 0.42, 0.55)], ink, 1.8, "mustache");
        h.out.last_mut().unwrap().detail = 0;
    }
    full
}

fn hair(h: &mut Hd, view: View, kind: &str, ink: Ink, slot: &str) {
    let drop = match kind { "long" => 2.3, "braid" => 2.6, _ => 0.0 };
    if kind == "bald" { h.e(-0.3, -0.6, 0.25, 0.12, Light, false, slot); return; }
    if kind == "bun" { let (x, y) = if view == View::Side { (-0.9, -0.85) } else { (0.0, -1.3) }; h.e(x, y, 0.45, 0.4, ink, true, slot); }
    if drop > 0.0 {
        let x0 = if view == View::Side { -0.5 } else { 0.0 };
        let w = if kind == "braid" { 0.3 } else if view == View::Side { 0.75 } else { 1.2 };
        let cx = if kind == "braid" && view != View::Side && view != View::Back { -0.95 } else { x0 };
        let pts = [(cx - w * 0.8, -0.6), (cx + w * 0.8, -0.6), (cx + w, 0.6), (cx + w * 0.9, drop), (cx, drop - 0.15), (cx - w * 0.9, drop), (cx - w, 0.6)];
        if view == View::Back || view == View::Side && kind == "long" { h.f(&pts, ink, slot) } else { h.b(&pts, ink, slot) }
        if kind == "braid" && view != View::Side { for i in 0..4 { let y = 0.8 + i as f64 * 0.42; if view == View::Back { h.l(&[(cx - 0.25, y), (cx + 0.25, y + 0.2)], Shade, 1.2, slot); } } }
    }
    if kind == "curly" {
        for i in 0..7 {
            let a = (200.0 + i as f64 * 23.3f64).to_radians();
            let (x, y) = (a.cos() * 0.95, a.sin() * 0.95);
            h.e(x, y, 0.45, 0.4, ink, true, slot);
        }
    }
    match view {
        View::Back => h.f(&[(-1.05, -0.1), (-0.6, -0.95), (0.0, -1.12), (0.6, -0.95), (1.05, -0.1), (0.8, 0.7), (0.0, 0.95), (-0.8, 0.7)], ink, slot),
        View::Side => h.f(&[(0.85, -0.55), (0.4, -1.05), (-0.4, -1.12), (-1.1, -0.55), (-1.1, 0.3), (-0.7, 0.8), (-0.35, 0.4), (-0.15, -0.25), (0.2, 0.05), (0.3, -0.5)], ink, slot),
        _ => { let o = if view == View::Quarter { 0.2 } else { 0.0 };
            h.f(&[(-1.06, 0.12), (-0.95, -0.65), (-0.4, -1.08), (0.4, -1.08), (0.95, -0.65), (1.06, 0.12), (o + 0.65, -0.42), (o, -0.55), (o - 0.65, -0.42)], ink, slot); }
    }
}

fn hat(h: &mut Hd, s: &Src, view: View, kind: Option<&str>, style: Option<&str>) {
    let o = match view { View::Quarter => 0.3, View::Side => 0.0, _ => 0.0 };
    let bottom = bbox_of(s.hat.iter().map(|p| &p.part));
    let kept_ink = s.hat.iter().find_map(ink_of_part);
    let side = view == View::Side;
    let mut kind = kind;
    if kind.is_none() {
        if style.is_some() || bottom.is_none() { return; }
        let b = bottom.unwrap();
        let lower = (b[3] - mid(s.head)[1]) / ((s.head[3] - s.head[1]) / 2.0);
        kind = if kept_ink == Some(Hair) { Some("hair") } else if lower > 1.0 { Some("veil") } else { None };
    }
    let Some(kind) = kind else {
        let (kx, sh) = if side { (1.08, -0.05) } else { (1.0, o / 6.0) };
        let mut k = h.keep(s, &s.hat, sh, kx, false);
        if view == View::Back { k.retain(|p| !matches!(p.part.shape, Shape::Ellipse { .. }) || p.of.is_none()); }
        if view == View::Quarter {
            for p in &mut k { if matches!(p.part.shape, Shape::Ellipse { .. }) && p.of.is_some() { p.part.shape = map_shape(&p.part.shape, &|q| [q[0] + 0.3 * h.rx * h.mirror, q[1]]); } }
        }
        if side { k.retain(|p| p.of.is_none() || !matches!(p.part.shape, Shape::Ellipse { .. })); }
        h.out.extend(k);
        return;
    };
    let t = "turban";
    let cap = |h: &mut Hd, top: f64, low: f64, ink: Ink| {
        let fx = if side { 0.1 } else { 0.0 };
        h.f(&[(-1.2, low), (-1.15, -1.0), (-0.5, top + 0.15), (0.1, top), (0.75, top + 0.2 + 0.1), (1.15 + fx, -1.0), (1.2 - fx * 0.5, low), (0.0, low - 0.18)], ink, t);
    };
    let gem = if side { 1.05 } else { o };
    match kind {
        "hair" => hair(h, view, "short", Hair, t),
        "veil" | "hood" => {
            let ink = if kind == "veil" { kept_ink.unwrap_or(Secondary) } else { Accent };
            if kind == "veil" && view == View::Front { let k = h.keep(s, &s.hat, 0.03, 1.0, false); h.out.extend(k); return; }
            if view == View::Side {
                h.f(&[(0.95, -0.55), (0.5, -1.2), (-0.5, -1.25), (-1.25, -0.5), (-1.35, 0.8), (-1.3, 1.8), (0.3, 1.75), (0.15, 1.0), (-0.05, 0.0), (0.4, -0.6)], ink, t);
            } else if view == View::Back {
                h.f(&[(-1.15, -0.5), (0.0, -1.35), (1.15, -0.5), (1.3, 0.8), (1.65, 1.8), (0.0, 2.1), (-1.65, 1.8), (-1.3, 0.8)], ink, t);
            } else {
                h.b(&[(-1.2, 0.0), (0.0, -1.3), (1.2, 0.0), (1.5, 1.7), (-1.5, 1.7)], ink, t);
                h.f(&[(-1.2, 0.9), (-1.3, -0.5), (-0.7, -1.3), (0.0, -1.5), (0.7, -1.3), (1.3, -0.5), (1.2, 0.9), (1.0, 1.3), (o + 0.9 - o * 0.6, -0.2), (o, -0.75), (o - 0.9 + o * 0.3, -0.2), (-1.0, 1.3)], ink, t);
            }
        }
        "turban" => {
            cap(h, -1.8, -0.3, Secondary);
            h.l(&[(-1.05, -0.55), (0.0, -0.95), (1.05, -0.8)], Shade, 1.0, t); h.l(&[(-0.85, -1.05), (0.0, -1.35), (0.9, -1.2)], Shade, 1.0, t);
            if view != View::Back { h.e(gem * 0.9, -1.0, 0.2, 0.2, Accent, true, t); }
        }
        "cap" => {
            cap(h, -1.5, -0.4, Accent);
            match view {
                View::Side => h.f(&[(0.2, -0.62), (1.9, -0.5), (1.8, -0.36), (0.2, -0.45)], Accent, t),
                View::Back => {}
                _ => h.e(o, -0.48, 1.25, 0.16, Accent, true, t),
            }
        }
        "helmet" => {
            h.f(&[(-1.2, -0.3), (-1.05, -1.1), (0.0, -1.9), (1.05, -1.1), (1.2, -0.3)], Metal, t);
            h.g(&[(-1.25, -0.5), (1.25, -0.5), (1.25, -0.28), (-1.25, -0.28)], Metal, t);
            h.l(&[(0.0, -1.85), (-0.4 * (side as u8 as f64 + 0.5), -2.3)], Accent, 3.0, t); h.out.last_mut().unwrap().detail = 0;
            match view {
                View::Side => { h.g(&[(-1.15, -0.3), (0.1, -0.3), (0.0, 0.9), (-1.2, 0.7)], Metal, t); }
                View::Back => { h.g(&[(-1.2, -0.3), (1.2, -0.3), (1.3, 0.9), (-1.3, 0.9)], Metal, t); }
                _ => { h.g(&[(o - 0.08, -0.3), (o + 0.08, -0.3), (o + 0.06, 0.25), (o - 0.06, 0.25)], Metal, t);
                    for d in [-1.0, 1.0] { h.g(&[(d * 1.2, -0.3), (d * 0.85, -0.3), (d * 0.8, 0.6), (d * 1.1, 0.7)], Metal, t); } }
            }
        }
        "crown" => h.g(&[(-0.9, -0.55), (-1.05, -1.7), (-0.5, -1.2), (0.0, -1.9), (0.5, -1.2), (1.05, -1.7), (0.9, -0.55)], Metal, t),
        "fez" => { h.g(&[(-0.8, -0.65), (-0.6, -1.8), (0.6, -1.8), (0.8, -0.65)], Accent, t); h.l(&[(0.0, -1.8), (-0.75, -1.6), (-0.85, -1.0)], Dark, 1.5, t); }
        _ => {}
    }
}

fn make_head(s: &Src, kv: &[(String, String)], view: View, c: V, k: f64, mirror: f64) -> Hd {
    let face = get(kv, "face").unwrap_or("oval");
    let (fx, fy) = face_scale(face);
    let mut h = Hd { c, rx: (s.head[2] - s.head[0]) / 2.0 * fx * k, ry: (s.head[3] - s.head[1]) / 2.0 * fy * k, mirror, back: vec![], out: vec![] };
    let expr = get(kv, "expr").unwrap_or("neutral");
    let old = get(kv, "build") == Some("old");
    let (style, kind) = (get(kv, "hairstyle"), get(kv, "hat"));
    if matches!(view, View::Front | View::Back) { h.e(-0.99, 0.06, 0.18, 0.26, s.skin, true, "head"); h.e(0.99, 0.06, 0.18, 0.26, s.skin, true, "head"); }
    if view == View::Quarter { h.e(-0.98, 0.06, 0.2, 0.26, s.skin, true, "head"); }
    face_shape(&mut h, view, face, s.skin);
    let st = style.or(if s.hat.is_empty() || kind.is_some_and(|k| k != "none") || (kind == Some("none") && !s.hat.is_empty()) {
        Some(if get(kv, "outfit") == Some("dress") { "long" } else { "short" }) } else { None });
    if old && view != View::Back {
        let o = if view == View::Side { 0.5 } else if view == View::Quarter { 0.3 } else { 0.0 };
        h.l(&[(o - 0.25, -0.46), (o, -0.5), (o + 0.25, -0.46)], Shade, 0.8, "head");
    }
    if view == View::Back { beard(&mut h, s, view, get(kv, "facial"), old); }
    if let Some(st) = st { hair(&mut h, view, st, Hair, "hair"); }
    if view == View::Side && !matches!(st, Some("long" | "curly")) { h.e(-0.12, 0.1, 0.17, 0.24, s.skin, true, "head"); }
    if view != View::Back {
        let full = beard(&mut h, s, view, get(kv, "facial"), old);
        features(&mut h, view, expr);
        if !(full && expr == "neutral") { mouth(&mut h, view, expr, if full { Light } else { Line }); }
    }
    let mut ex = h.keep(s, &s.extra_head, 0.0, 1.0, false);
    h.out.append(&mut ex);
    hat(&mut h, s, view, kind, style);
    h
}

// ---------- 手 ----------

fn hand_parts(c: V, dir: V, r: f64, g: &str, ink: Ink, slot: &str) -> Vec<PartDef> {
    let n = [-dir[1], dir[0]];
    let q = |a: f64, b: f64| add(c, add(mul(dir, a * r), mul(n, b * r)));
    let mut out = Vec::new();
    let fingers: Vec<(V, V)> = match g {
        "open" => vec![(q(0.3, -0.5), q(1.15, -1.05)), (q(0.5, -0.2), q(1.6, -0.4)), (q(0.5, 0.2), q(1.6, 0.4)), (q(0.3, 0.5), q(1.15, 1.05)), (q(-0.2, -0.5), q(0.1, -1.4))],
        "point" => vec![(q(0.3, -0.3), q(2.3, -0.3))],
        _ => vec![],
    };
    let fr = if g == "point" { 0.3 } else { 0.24 };
    for (a, b) in fingers { out.push(fill(smooth(&limb(a, b, r * fr, r * fr * 0.85), true), ink, slot)); }
    out.push(fill(ell(c, r, r * 0.95, 0.0), ink, slot));
    if matches!(g, "fist" | "point") {
        out.push(stroke(&[q(-0.2, -0.5), q(0.0, 0.0), q(-0.2, 0.5)], Line, 0.8, slot));
        out.push(stroke(&[q(0.35, -0.45), q(0.5, 0.0), q(0.35, 0.45)], Line, 0.7, slot));
    }
    out
}

// ---------- 动作 ----------

#[derive(Clone, Copy)]
struct Pose {
    view: View, tilt: f64, waist: f64, neck: f64,
    /// [左/远侧, 右/近侧]：(上段角, 弯曲)
    arm: [(f64, f64); 2], leg: [(f64, f64); 2],
    hand: [&'static str; 2],
    look_back: bool, air: bool,
    /// 躺：肢体随全身转
    whole: f64,
    /// 0 平时 1 武器前指 2 武器躺平
    grip: u8,
}

fn pose_for(names: &[&str], kv: &[(String, String)], s: &Src) -> Pose {
    use View::*;
    let old = get(kv, "build") == Some("old");
    let main = names.iter().rev().find(|n| !matches!(**n, "hold" | "lead" | "hold_l" | "lead_l" | "raise" | "tilt" | "look_back" | "point")).copied();
    let gest = names.iter().any(|n| matches!(*n, "hold" | "lead" | "lead_l" | "look_back" | "point"));
    let mut view = match main { Some("stand") | None => if gest { Quarter } else if old && main.is_none() { Quarter } else { Front }, Some(_) => Side };
    if let Some(v) = get(kv, "view") { view = view_of(v); }
    let frontal = matches!(view, Front | Back);
    let mut p = Pose { view, tilt: 0.0, waist: 0.0, neck: 0.0, arm: [(10.0, 4.0); 2], leg: [(5.0, 0.0); 2], hand: ["relax"; 2], look_back: false, air: false, whole: 0.0, grip: 0 };
    if !frontal { p.arm = [(-6.0, 12.0), (6.0, 12.0)]; p.leg = [(-5.0, 0.0), (5.0, 0.0)]; }
    match main.unwrap_or("") {
        "walk" => if frontal { p.arm = [(18.0, 10.0), (6.0, 14.0)]; p.leg = [(8.0, 12.0), (3.0, 0.0)] } else { p.waist = 4.0; p.arm = [(28.0, 20.0), (-24.0, 18.0)]; p.leg = [(-22.0, 14.0), (26.0, 8.0)] },
        "run" => { p.waist = 16.0; p.neck = -6.0; p.arm = [(55.0, 70.0), (-45.0, 70.0)]; p.leg = [(-28.0, 75.0), (62.0, 62.0)]; p.hand = ["fist"; 2]; }
        "sit" => { p.waist = -3.0; p.arm = [(22.0, 38.0), (18.0, 45.0)]; p.leg = [(84.0, 84.0), (90.0, 88.0)]; }
        "kneel" => { p.waist = 8.0; p.neck = 10.0; p.arm = [(25.0, 40.0), (20.0, 50.0)]; p.leg = [(85.0, 85.0), (4.0, 94.0)]; }
        "crouch" => { p.waist = 28.0; p.neck = -18.0; p.arm = [(70.0, 15.0), (60.0, 25.0)]; p.leg = [(104.0, 138.0), (110.0, 142.0)]; }
        "bow" => { p.waist = 55.0; p.neck = -10.0; p.arm = [(30.0, 30.0), (22.0, 40.0)]; }
        "lie" => { p.whole = -90.0; p.arm = [(0.0, 6.0), (4.0, 14.0)]; p.leg = [(-3.0, 4.0), (14.0, 24.0)]; p.grip = 2; }
        "fight" => { p.waist = 12.0; p.neck = -8.0; p.arm = [(60.0, 55.0), (78.0, 18.0)]; p.leg = [(-32.0, 12.0), (42.0, 42.0)]; p.hand = ["fist"; 2]; p.grip = 1; }
        "carry" => { p.waist = -6.0; p.arm = [(28.0, 68.0), (14.0, 78.0)]; p.leg = [(-12.0, 8.0), (14.0, 8.0)]; }
        "shoulder" => { p.waist = 8.0; p.arm = [(15.0, 20.0), (40.0, 130.0)]; p.leg = [(-14.0, 8.0), (16.0, 8.0)]; p.hand[1] = "fist"; }
        "ride" => { p.waist = 5.0; p.arm = [(30.0, 30.0), (22.0, 35.0)]; p.leg = [(40.0, 55.0), (50.0, 66.0)]; p.hand = ["fist"; 2]; p.air = true; }
        "lean" => { p.tilt = -11.0; p.waist = -3.0; p.neck = 6.0;
            if frontal { p.arm = [(8.0, -30.0), (35.0, -75.0)]; p.leg = [(4.0, 0.0), (14.0, 22.0)] } else { p.arm = [(4.0, 12.0), (10.0, 60.0)]; p.leg = [(4.0, 0.0), (30.0, 45.0)] } }
        "reach" => { p.view = get(kv, "view").map(view_of).unwrap_or(Quarter); p.waist = 3.0; p.arm[1] = (62.0, 14.0); p.hand[1] = "open"; }
        "hug" => { p.waist = 7.0; p.neck = -4.0; p.arm = [(58.0, 62.0), (48.0, 78.0)]; p.leg = [(-6.0, 0.0), (8.0, 0.0)]; }
        "look_back_lead" => { p.waist = -8.0; p.arm = [(20.0, 20.0), (62.0, 8.0)]; p.leg = [(-22.0, 8.0), (24.0, 18.0)]; p.hand[1] = "fist"; p.look_back = true; }
        _ => if main.is_none() { for i in 0..2 { if let Some(a) = s.raised[i] { p.arm[i] = (a, 0.0); } } },
    }
    for n in names {
        match *n {
            "hold" => { p.arm[1] = (28.0, 62.0); p.hand[1] = "fist"; }
            "hold_l" => { p.arm[0] = (28.0, 62.0); p.hand[0] = "fist"; }
            "lead" => { p.arm[1] = (42.0, 35.0); p.hand[1] = "fist"; }
            "lead_l" => { p.arm[0] = (42.0, 35.0); p.hand[0] = "fist"; }
            "raise" => { p.arm[1] = (145.0, 15.0); p.hand[1] = "open"; }
            "point" => { p.arm[1] = (92.0, 0.0); p.hand[1] = "point"; }
            "tilt" => p.neck += 12.0,
            "look_back" => p.look_back = true,
            _ => {}
        }
    }
    if old { p.waist += 20.0; p.neck -= 12.0; for l in &mut p.leg { l.0 += 6.0; l.1 += 12.0; } }
    if let Some(v) = ang(kv, "hip") { p.tilt = v; }
    if let Some(v) = ang(kv, "waist") { p.waist = v; }
    if let Some(v) = ang(kv, "neck") { p.neck = v; }
    for (i, sd) in ["l", "r"].iter().enumerate() {
        if let Some(v) = ang(kv, &format!("arm_{}", sd)) { p.arm[i].0 = v; }
        if let Some(v) = ang(kv, &format!("elbow_{}", sd)) { p.arm[i].1 = v; }
        if let Some(v) = ang(kv, &format!("leg_{}", sd)) { p.leg[i].0 = v; }
        if let Some(v) = ang(kv, &format!("knee_{}", sd)) { p.leg[i].1 = v; }
    }
    if let Some(g) = get(kv, "gesture").and_then(|g| pick(CHOICES[8].2, g)) {
        if !frontal && g == "point" { p.hand[1] = g } else { p.hand = [g; 2] }
    }
    p
}

pub(super) struct Built { pub parts: Vec<PartDef>, pub joints: Vec<(String, [f64; 2])>, pub turned: bool }

fn warped(p: &Pose) -> (View, f64) { match p.view { View::Side => (View::Side, 0.56), View::Quarter => (View::Quarter, 0.8), v => (v, 1.0) } }

/// 单人。`swap` 把主色换一个角色，供人群区分。
fn build_one(r: &Resolved, s: &Src, kv: &[(String, String)], names: &[&str], inks: Option<(Ink, Ink)>) -> Built {
    let p = pose_for(names, kv, s);
    let (view, depth) = warped(&p);
    let frontal = matches!(view, View::Front | View::Back);
    let build = get(kv, "build").unwrap_or("normal");
    let outfit = get(kv, "outfit").unwrap_or("robe");
    let (bk, hk, lk) = match build { "fat" => (1.38, 1.05, 1.0), "thin" => (0.78, 1.0, 1.0), "strong" => (1.25, 1.0, 1.0), "child" => (0.95, 1.35, 0.8), _ => (1.0, 1.0, 1.0) };
    let (cloth, sleeve, sash) = match inks { Some((a, b)) => (a, a, Some(b)), None => (s.cloth, s.sleeve, s.sash) };
    let top = s.torso[1];
    let shank = 0.04 * (s.floor - top) / 0.69;
    let span = s.floor - top;
    let tw = s.torso[2] - s.torso[0];
    let u = span / 0.69; // 相对标准身材
    let hip: V = [s.cx, top + 0.46 * span];
    let tl = hip[1] - top;
    let half = (tw * 0.38).clamp(0.09 * u, 0.22 * u);
    let w = half * bk * depth;
    let leg_len = (span - tl - shank - 0.01 * u) * lk;
    let spread = if frontal { 1.0 } else if view == View::Quarter { 0.7 } else { 0.12 };
    // 肢体在各自的外侧坐标系里算
    let outer = |i: usize| -> f64 { if frontal && i == 0 { -1.0 } else { 1.0 } };
    let lw = u * (0.75 + 0.25 * bk) * (half / (0.152 * u)).clamp(0.85, 1.25);
    let body = p.tilt + p.waist;
    let torso_f = |x: f64, y: f64| -> V { add(hip, rot([x, y], body)) };
    let legs: Vec<[V; 3]> = (0..2).map(|i| {
        let o = outer(i); let sd = if i == 0 { -1.0 } else { 1.0 };
        let a = add(hip, rot([sd * half * bk * 0.5 * spread, 0.0], p.tilt));
        let d1 = down(p.leg[i].0 * o - p.tilt); let d2 = down((p.leg[i].0 - p.leg[i].1) * o - p.tilt);
        let k = if frontal { 0.75 } else if view == View::Quarter { 0.85 } else { 1.0 };
        let b = if frontal && p.leg[i].0 > 40.0 { add(a, [d1[0] * leg_len * 0.5 * 0.6, d1[1].max(-0.3) * leg_len * 0.2 * k]) } else { add(a, mul([d1[0] * k, d1[1]], leg_len * 0.5)) };
        [a, b, add(b, mul(d2, leg_len * 0.5))]
    }).collect();
    let skirt = match outfit { "robe" => 1.0, "dress" => 1.12, "tunic" => 0.55, "vest" => 0.22, _ => 0.4 };
    let (top_ink, sl_ink, leg_ink) = match outfit {
        "armor" => (Metal, cloth, if inks.is_some() { Secondary } else { Dark }),
        "vest" => (Secondary, Secondary, cloth), "dress" => (cloth, cloth, cloth), _ => (cloth, sleeve, s.pants) };
    let leg_w = 0.048 * lw;
    let leg_part = |i: usize| -> Vec<PartDef> {
        let sd = ["l", "r"][i]; let [a, b, c] = legs[i];
        let (t, n, f) = (format!("thigh_{}", sd), format!("shin_{}", sd), format!("foot_{}", sd));
        let mut v = Vec::new();
        let toe = if frontal { if i == 0 { -1.0 } else { 1.0 } } else { 1.0 };
        // 脚掌：腿竖直时平放，腿折起时随小腿转
        let d = sub(c, b); let sa = d[0].atan2(d[1]).to_degrees();
        let turn = if p.grip == 2 || sa.abs() < 25.0 { 0.0 } else { -sa * 0.8 };
        let turn = if p.leg[i].0 - p.leg[i].1 < -70.0 && p.leg[i].1 > 80.0 { 150.0 } else { turn };
        let len = if frontal { 0.7 } else { 1.0 } * u;
        let q = |x: f64, y: f64| add(c, rot([x * toe * len * if view == View::Back { 0.6 } else { 1.0 }, y * u], turn));
        v.push(fill(soft(&[q(-0.03, -0.015), q(0.025, -0.015), q(0.045, 0.012), q(0.095, 0.012), q(0.08, 0.047), q(-0.035, 0.047)], 0.3), s.shoe, &f));
        for (x, y, r0, r1, sl) in [(b, c, leg_w * 0.85, leg_w * 0.62, &n), (a, b, leg_w * 1.15, leg_w * 0.88, &t)] {
            v.push(fill(smooth(&limb(x, y, r0, r1), true), leg_ink, sl));
            if !frontal && i == 0 { v.push(blob(smooth(&limb(x, y, r0, r1), true), Shade, sl)); }
        }
        v
    };
    let aw = (s.arm_w * 0.5 * (0.7 + 0.3 * bk)).clamp(0.026 * u, 0.055 * u);
    let alen = s.arm * if build == "child" { 0.9 } else { 1.0 };
    let sh = |i: usize| -> V { let sd = if i == 0 { -1.0 } else { 1.0 };
        let off = match view { View::Side => 0.0, View::Quarter => 0.62, _ => 0.78 };
        torso_f(sd * w * off, -tl + 0.05 * u) };
    let arm_ik = |i: usize| -> [V; 4] {
        let o = outer(i); let a = sh(i);
        let base = if p.grip == 2 { 0.0 } else { -p.tilt * 0.5 };
        let d1 = down(p.arm[i].0 * o + base); let d2 = down((p.arm[i].0 + p.arm[i].1) * o + base);
        let b = add(a, mul(d1, alen * 0.52)); let c = add(b, mul(d2, alen * 0.5));
        [a, b, c, add(c, mul(d2, s.hand * 0.7))]
    };
    let arms = [arm_ik(0), arm_ik(1)];
    let prop = |i: usize| -> Vec<PartDef> {
        let Some(at) = s.hand_at[i] else { return vec![] };
        let sel: Vec<&PartDef> = r.parts.iter().filter(|q| s.props[i].iter().any(|x| x == host(q))).collect();
        let Some(b) = bbox_of(sel.iter().map(|q| &q.part)) else { return vec![] };
        let tall = b[3] - b[1] > 0.5 * span;
        if tall && (p.air || p.grip == 2) { return vec![]; }
        let flip = if i == 0 && !frontal { -1.0 } else { 1.0 };
        let turn = match p.grip { 1 => if tall { 80.0 } else { 45.0 }, 2 => 0.0, _ if p.arm[i].0 + p.arm[i].1 > 140.0 && !tall => -25.0, _ => 0.0 };
        let mut c = arms[i][3];
        if tall && p.grip == 0 { c[1] = at[1] + legs.iter().flatten().map(|q| q[1]).fold(f64::MIN, f64::max) + 0.047 * u - s.floor; }
        sel.into_iter().cloned().map(|mut q| { if q.part.slot.is_none() { q.part.slot = q.of.clone(); }
            q.part.shape = map_shape(&q.part.shape, &|v| { let d = sub(v, at); add(c, rot([d[0] * flip, d[1]], turn)) }); q }).collect()
    };
    let arm_part = |i: usize| -> Vec<PartDef> {
        let sd = ["l", "r"][i]; let [a, b, c, h] = arms[i];
        let (t, n) = (format!("arm_{}", sd), format!("forearm_{}", sd));
        let mut v = Vec::new();
        let sl = if outfit == "armor" { cloth } else { sl_ink };
        for (x, y, r0, r1, s_) in [(a, b, aw * 1.1, aw * 0.92, &t), (b, c, aw * 0.95, aw * 0.85, &n)] {
            v.push(fill(smooth(&limb(x, y, r0, r1), true), sl, s_));
        }
        // 盖住肘关节接缝
        v.push(blob(ell(b, aw * 0.78, aw * 0.78, 0.0), sl, &n));
        if view == View::Side && i == 0 { v.push(blob(smooth(&limb(a, b, aw * 1.1, aw * 0.92), true), Shade, &t)); }
        if outfit == "armor" { v.push(fill(ell(a, aw * 1.45, aw * 1.1, 0.0), Metal, &t)); }
        v.extend(prop(i));
        let d = sub(h, c); let l = d[0].hypot(d[1]).max(1e-6);
        v.extend(hand_parts(h, mul(d, 1.0 / l), s.hand, p.hand[i], s.skin, &format!("hand_{}", sd)));
        v
    };

    // 头
    let hry = (s.head[3] - s.head[1]) / 2.0;
    let hc0 = mid(s.head);
    let neck_at = torso_f(0.0, -tl);
    let fwd = if view == View::Side { 0.012 * u } else { 0.0 };
    let lift = (top - hc0[1]) + hry * (hk - 1.0) * 0.9 - if build == "old" { 0.012 * u } else { 0.0 };
    let hv = if p.look_back { if frontal { View::Side } else { view } } else { view };
    let mut h = make_head(s, kv, hv, [fwd, -lift], hk, if p.look_back { -1.0 } else { 1.0 });
    let (mut hb, mut hf) = (std::mem::take(&mut h.back), std::mem::take(&mut h.out));
    for g in [&mut hb, &mut hf] { map_all(g, &|q| add(neck_at, rot(q, body + p.neck))); }

    // 躯干
    let tf = |v: &[(f64, f64)]| -> Vec<V> { v.iter().map(|&(x, y)| torso_f(x * w, y * tl - tl)).collect() };
    let belly = if build == "fat" { if frontal { 1.08 } else { 1.45 } } else if view == View::Side { 1.0 } else { 0.95 };
    let waist_k = match outfit { "dress" => 0.78, "vest" | "armor" => 0.92, _ => 0.98 } * if frontal { belly } else { 1.0 };
    let chest_k = if build == "strong" { 1.12 } else { 1.0 };
    let hunch = if build == "old" && !frontal { 0.4 } else { 0.0 };
    let off = match view { View::Quarter => 0.35, View::Side => 0.92, _ => 0.0 };

    let mut out: Vec<PartDef> = Vec::new();
    // 自带配饰
    let body_extra: Vec<PartDef> = s.extra_body.iter().cloned().map(|mut q| {
        q.part.shape = map_shape(&q.part.shape, &|v| torso_f((v[0] - s.cx) * depth * bk, v[1] - hip[1])); q }).collect();
    out.extend(body_extra.iter().filter(|q| matches!(host(q), "cape" | "cloak")).cloned());

    // 下摆：沿两条腿包络
    let along = |i: usize, t: f64| -> V { let [a, b, c] = legs[i]; if t <= 0.5 { lerp(a, b, t * 2.0) } else { lerp(b, c, (t - 0.5) * 2.0) } };
    let sl = (0.2f64 + 0.6 * skirt).min(0.95);
    let bent = !frontal && (0..2).any(|i| p.leg[i].0.abs() > 35.0 || p.leg[i].1 > 40.0) || (!frontal && p.waist > 35.0);
    if !frontal { if view == View::Side || bent { out.extend(leg_part(0)); } out.extend(arm_part(0)); }
    let robe_long = skirt > 0.8;
    // 长袍下屈腿：近侧腿包着袍子
    let legged = bent && robe_long;
    if !legged && !( !frontal && (view == View::Side || bent)) { out.extend(leg_part(0)); }
    if !legged { out.extend(leg_part(1)); }
    out.extend(hb);
    out.push(fill(poly(&[torso_f(-0.03 * u, -tl - 0.05 * u), torso_f(0.03 * u, -tl - 0.05 * u), torso_f(0.035 * u, -tl + 0.03 * u), torso_f(-0.035 * u, -tl + 0.03 * u)]), s.skin, "neck"));
    let cx = off;
    let flare = w * (if outfit == "dress" { 0.75 } else if frontal { 0.42 } else { 0.35 });
    if legged {
        let mk = |i: usize, far: bool| -> Vec<PartDef> {
            let [a, b, _] = legs[i]; let c = along(i, sl);
            let mut v = leg_part(i);
            let end = { let d = sub(c, b); let l = d[0].hypot(d[1]).max(1e-6); [-d[1] / l, d[0] / l] };
            let hem = [add(c, mul(end, leg_w * 1.4)), add(c, mul(end, -leg_w * 1.4))];
            for (x, y, r0, r1) in [(b, c, leg_w * 1.25, leg_w * 1.4), (a, b, leg_w * 1.5, leg_w * 1.3)] {
                let mut g = limb(x, y, r0, r1); if x == b { g[3] = hem[0]; g[4] = c; g[5] = hem[1]; }
                // 袍摆随大腿/小腿分组，骑乘时能拆到坐骑两侧
                let sn = format!("{}_{}", if x == a { "thigh" } else { "shin" }, ["l", "r"][i]);
                v.push(fill(smooth(&g, true), cloth, &sn));
                if far { v.push(blob(smooth(&g, true), Shade, &sn)); }
            }
            v
        };
        let far = mk(0, true);
        let at = out.iter().position(|q| q.part.slot.as_deref().is_some_and(|z| z == "neck")).unwrap();
        let first = out.iter().position(|q| matches!(q.part.slot.as_deref(), Some("arm_l"))).unwrap_or(at);
        out.splice(first..first, far);
        out.extend(mk(1, false));
        let wm = tf(&[(-waist_k, 0.8), (belly, 0.8), (belly * 1.1, 1.12), (0.0, 1.25), (-1.1, 1.15)]);
        out.push(fill(soft(&wm, 0.45), cloth, "hips"));
        out.push(fill(soft(&tf(&[(-0.6 - hunch * 0.5, 0.02), (0.0, -0.04), (0.65, 0.03), (1.02, 0.22), (belly, 0.7), (belly * 0.95, 0.95), (0.0, 1.0), (-waist_k, 0.95), (-1.0, 0.55), (-1.0 - hunch, 0.22)]), 0.45), top_ink, "robe"));
    } else {
        let (e0, e1) = { let (a, b) = (along(0, sl), along(1, sl)); if a[0] <= b[0] { (a, b) } else { (b, a) } };
        out.push(blob(soft(&tf(&[(-0.7, 0.8), (0.7, 0.8), (0.7, 1.05), (-0.7, 1.05)]), 0.4), if outfit == "armor" { leg_ink } else { cloth }, "hips"));
        let ext = |e: V, sd: f64| -> V { [e[0] + sd * (flare + leg_w * 0.6).max(0.0), e[1]] };
        let (mut l0, mut l1) = (ext(e0, -1.0), ext(e1, 1.0));
        let need = w * (if outfit == "dress" { 1.5 } else if outfit == "robe" { 1.3 } else { 1.1 });
        let c = (l0[0] + l1[0]) / 2.0; l0[0] = l0[0].min(c - need); l1[0] = l1[0].max(c + need);
        let (wr, wl) = (torso_f(belly.max(waist_k) * w * if frontal { waist_k / belly } else { 1.0 }, -0.2 * tl), torso_f(-waist_k * w, -0.2 * tl));
        let hem = add(lerp(l0, l1, 0.5), [0.0, 0.03 * u]);
        let mut g = tf(&[(-0.65 - hunch * 0.5, 0.03), (0.0, -0.03), (0.65 * chest_k, 0.03), (1.0 * chest_k, 0.2)]);
        g.extend([wr, lerp(wr, l1, 0.6), l1, hem, l0, lerp(wl, l0, 0.6), wl]);
        g.extend(tf(&[(-1.0 * chest_k - hunch, 0.22)]));
        let ink = if outfit == "vest" { cloth } else if outfit == "armor" { cloth } else { top_ink };
        out.push(fill(soft(&g, 0.4), ink, "robe"));
        let dark = if frontal { vec![g[2], g[3], wr, lerp(wr, l1, 0.6), lerp(l1, hem, 0.15), lerp(l1, hem, 0.5), lerp(wr, wl, 0.25), g[3]] } else { vec![g[0], g[11], wl, lerp(wl, l0, 0.6), lerp(l0, hem, 0.15), lerp(l0, hem, 0.5), lerp(wl, wr, 0.25), g[11]] };
        out.push(blob(soft(&dark[..7], 0.4), Shade, "robe"));
        if outfit == "armor" { out.push(fill(smooth(&tf(&[(-0.65, 0.03), (0.65, 0.03), (1.05, 0.25), (belly.max(0.95), 0.85), (0.0, 0.95), (-0.95, 0.85), (-1.05, 0.25)]), true), Metal, "robe")); }
        if let (Some(t), true) = (s.trim, matches!(view, View::Front | View::Quarter) && outfit == "robe") {
            out.push(stroke(&[torso_f(cx * w, -0.95 * tl), torso_f(cx * w, -0.2 * tl), lerp(l0, l1, 0.5 + cx * 0.3)], t, 1.4, "robe"));
        }
    }
    if matches!(outfit, "armor") && legged {
        out.push(fill(smooth(&tf(&[(-0.65, 0.03), (0.65, 0.03), (1.05, 0.25), (belly.max(0.95), 0.85), (0.0, 0.95), (-0.95, 0.85), (-1.05, 0.25)]), true), Metal, "robe"));
    }
    if view != View::Side || outfit != "robe" {
        match outfit {
            "vest" => if view == View::Back { out.push(blob(smooth(&tf(&[(-0.6, 0.05), (0.6, 0.05), (0.95, 0.4), (0.95, 0.8), (-0.95, 0.8), (-0.95, 0.4)]), true), cloth, "robe")) }
                else if view == View::Side { out.push(fill(smooth(&tf(&[(-0.7, 0.04), (0.5, 0.05), (0.75, 0.4), (belly * 0.95, 0.8), (-0.95, 0.82), (-1.0, 0.3)]), true), cloth, "robe")) }
                else { for (a, b) in [(-0.95, cx - 0.3), (0.95, (cx + 0.3).min(0.75))] {
                    out.push(fill(soft(&tf(&[(a * 0.5 + b * 0.5, 0.0), (b, 0.45), (b, 0.8), (a * 0.98, 0.8), (a * 0.98, 0.25), (a * 0.75, 0.03)]), 0.2), cloth, "robe")); } },
            "armor" => for y in [0.45, 0.62] { out.push(stroke(&tf(&[(-0.8, y), (cx * 0.5, y + 0.06), (0.8, y)]), Shade, 1.3, "robe")); },
            "tunic" | "robe" | "dress" if matches!(view, View::Front | View::Quarter) => out.push(stroke(&tf(&[(cx - 0.35, 0.03), (cx, 0.14), (cx + 0.3, 0.03)]), s.trim.unwrap_or(Shade), 1.3, "robe")),
            _ => {}
        }
    }
    if let Some(sa) = sash.or(if outfit == "robe" { None } else { Some(Accent) }) {
        let (l, rr) = (-waist_k - 0.03, (if frontal { waist_k } else { belly }) + 0.03);
        let tl_x = if view == View::Side { 0.55 } else { cx - 0.4 };
        if view != View::Back && outfit != "armor" { out.push(fill(poly(&tf(&[(tl_x - 0.1, 0.9), (tl_x + 0.12, 0.9), (tl_x + 0.02, 1.32), (tl_x - 0.22, 1.32)])), sa, "sash")); }
        out.push(fill(soft(&tf(&[(l, 0.75), (0.0, 0.79), (rr, 0.75), (rr, 0.94), (0.0, 0.98), (l, 0.94)]), 0.15), sa, "sash"));
    }
    out.extend(body_extra.into_iter().filter(|q| !matches!(host(q), "cape" | "cloak")));
    let head_over = build == "old" || p.waist > 20.0;
    if frontal { out.extend(arm_part(0)); out.extend(arm_part(1)); out.extend(hf); }
    else if head_over && p.arm[1].0 < 90.0 { out.extend(arm_part(1)); out.extend(hf); }
    else if s.hat.iter().any(|q| unit_bbox(&q.part.shape)[3] > s.head[3] + 0.02) || get(kv, "hat") == Some("hood") { out.extend(arm_part(1)); out.extend(hf); }
    else { out.extend(hf); out.extend(arm_part(1)); }

    let mut joints: Vec<(String, V)> = vec![("neck".into(), neck_at), ("head".into(), neck_at), ("waist".into(), hip), ("hip".into(), hip), ("robe".into(), hip),
        ("seat".into(), [hip[0] - 0.02 * u, hip[1] + leg_w * 1.4]), ("saddle".into(), [hip[0], hip[1] + leg_w * 0.6]),
        ("back".into(), torso_f(-w, -0.7 * tl)), ("chest".into(), torso_f(w, -0.65 * tl)), ("lap".into(), lerp(arms[0][3], arms[1][3], 0.5)), ("shoulder".into(), sh(1))];
    for (i, sd) in ["l", "r"].iter().enumerate() {
        joints.extend([(format!("arm_{}", sd), arms[i][0]), (format!("forearm_{}", sd), arms[i][1]), (format!("grip_{}", sd), arms[i][3]),
            (format!("thigh_{}", sd), legs[i][0]), (format!("shin_{}", sd), legs[i][1]), (format!("hand_{}", sd), arms[i][2]), (format!("foot_{}", sd), legs[i][2])]);
    }
    let mv = |out: &mut Vec<PartDef>, joints: &mut Vec<(String, V)>, f: &dyn Fn(V) -> V| { map_all(out, f); for j in joints.iter_mut() { j.1 = f(j.1); } };
    if p.whole != 0.0 { mv(&mut out, &mut joints, &|q| add(hip, rot(sub(q, hip), p.whole))); }
    let b = tight(&out);
    let dy = s.floor - b[3];
    // 正面伸手时身体留在原处；大幅偏出时收回单位框
    let dx = if (b[0] < 0.0 || b[2] > 1.0) || p.whole != 0.0 { 0.5 - (b[0] + b[2]) / 2.0 } else { 0.0 };
    mv(&mut out, &mut joints, &|q| [q[0] + dx, q[1] + dy]);
    if !p.air { out.insert(0, fill(ell([(b[0] + b[2]) / 2.0 + dx, s.floor + 0.003], ((b[2] - b[0]) * 0.45).max(0.1), 0.02, 0.0), Shadow, "shadow")); out[0].part.slot = None; }
    Built { parts: out, joints, turned: !frontal }
}

pub(super) fn tight(ps: &[PartDef]) -> [f64; 4] {
    let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    for p in ps.iter().filter(|p| !p.part.style.is_cast_shadow() && p.part.slot.as_deref() != Some("shadow")) {
        let q = match &p.part.shape {
            Shape::Cubic { d, .. } => crate::flatten_cubic_str(d, 16).iter().flat_map(|(a, c)| [*a, *c])
                .fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, (x, y)| [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)]),
            o => unit_bbox(o),
        };
        b = [b[0].min(q[0]), b[1].min(q[1]), b[2].max(q[2]), b[3].max(q[3])];
    }
    b
}

pub(super) fn build(r: &Resolved, kv: &[(String, String)], names: &[&str]) -> Built {
    let s = read(r);
    let n = ang(kv, "crowd").unwrap_or(1.0) as usize;
    if n <= 1 { return build_one(r, &s, kv, names, None); }
    let mut seed = (ang(kv, "seed").unwrap_or(1.0) as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 0x2545_f491_4f6c_dd1d;
    let mut rnd = move |m: usize| { seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17; ((seed >> 11) % m as u64) as usize };
    let rows = if n > 30 { 4 } else if n > 16 { 3 } else if n > 6 { 2 } else { 1 };
    let cols = n.div_ceil(rows);
    let hw = (s.torso[2] - s.torso[0]).max(0.3);
    let step = hw * 0.95;
    let acts = ["stand", "walk", "raise", "tilt", "hold_l", "hold", "stand", "walk"];
    let mut all = Vec::new();
    let mut made = 0;
    for row in (0..rows).rev() {
        let cnt = (n - made).min(cols); made += cnt;
        for c in 0..cnt {
            let mut one: Kv = kv.iter().filter(|(k, _)| !matches!(k.as_str(), "crowd" | "seed")).cloned().collect();
            let mut vary = |k: &str, t: &[&str], rnd: &mut dyn FnMut(usize) -> usize| {
                let v = t[rnd(t.len())];
                if get(&one, k).is_none() && !v.is_empty() { one.push((k.into(), v.into())); }
            };
            vary("view", &["front", "front", "three_quarter"], &mut rnd);
            vary("build", &["normal", "normal", "fat", "thin", "strong"], &mut rnd);
            vary("face", &["oval", "round", "long", "square"], &mut rnd);
            vary("facial", &["", "none", "beard", "goatee", "mustache"], &mut rnd);
            vary("outfit", &["", "robe", "tunic", "vest"], &mut rnd);
            vary("expr", &["neutral", "neutral", "happy", "angry", "surprised"], &mut rnd);
            let flip_one = names.is_empty() && get(kv, "view").is_none() && rnd(2) == 0;
            let act = if names.is_empty() { vec![acts[rnd(acts.len())]] } else { names.to_vec() };
            let inks = [(Primary, Accent), (Primary, Accent), (Accent, Primary), (Secondary, Accent), (Dark, Accent)][rnd(5)];
            let mut b = build_one(r, &s, &one, &act, Some(inks));
            let k = (0.92 + rnd(16) as f64 * 0.01) * (1.0 - 0.1 * row as f64);
            let flip = if flip_one { -1.0 } else { 1.0 };
            let x = (c as f64 - (cnt as f64 - 1.0) / 2.0 + if row % 2 == 1 { 0.4 } else { 0.0 }) * step + (rnd(30) as f64 - 15.0) * 0.003;
            let y = s.floor - row as f64 * 0.16 * hw / 0.4 - rnd(10) as f64 * 0.002;
            map_all(&mut b.parts, &|q| [0.5 + x + (q[0] - s.cx) * k * flip, y + (q[1] - s.floor) * k]);
            for q in &mut b.parts { if matches!(q.part.style, Style::Stroke { .. }) && cols > 6 && !matches!(q.part.slot.as_deref(), Some("eyes" | "mouth" | "mustache" | "hand_l" | "hand_r")) { q.detail = q.detail.max(3); } }
            all.extend(b.parts.into_iter().filter(|q| q.detail <= 2 && !(row > 0 && q.part.style.is_cast_shadow())));
        }
    }
    let b = tight(&all);
    Built { parts: all, joints: vec![("neck".into(), [(b[0] + b[2]) / 2.0, b[1] + 0.25])], turned: get(kv, "view").is_some_and(|v| matches!(v, "side" | "three_quarter")) || !names.is_empty() }
}
/// 只改五官、脸型或手型：原身保留。
pub(super) fn touch_up(r: &Resolved, kv: &[(String, String)], parts: &mut Vec<PartDef>) {
    let (expr, face) = (get(kv, "expr"), get(kv, "face"));
    if let (true, Some(hb)) = (expr.is_some() || face.is_some(), sbox(parts, "head")) {
        let (c, rx, ry) = (mid(hb), (hb[2] - hb[0]) / 2.0, (hb[3] - hb[1]) / 2.0);
        let hi = parts.iter().position(|p| p.part.slot.as_deref() == Some("head")).unwrap();
        let f = face.unwrap_or("oval");
        let (fx, fy) = face_scale(f);
        let mk = |c: V| Hd { c, rx: rx * fx, ry: ry * fy, mirror: 1.0, back: vec![], out: vec![] };
        let on_face = |p: &PartDef| p.part.slot.is_none() && p.of.as_deref() == Some("head")
            && !matches!(p.part.style, Style::Fill { ink, .. } if OVERLAY.contains(&ink));
        let shift = bbox_of(parts[hi..].iter().filter(|p| on_face(p)).map(|p| &p.part)).map(|e| mid(e)[0] - c[0]).unwrap_or(0.0);
        let mut i = 0;
        parts.retain(|p| { i += 1; !(i > hi + 1 && on_face(p)) });
        if face.is_some() {
            let mut h = mk(c); face_shape(&mut h, View::Front, f, ink_of_part(&parts[hi]).unwrap_or(Skin));
            parts[hi].part.shape = h.out.remove(0).part.shape;
            for p in parts.iter_mut().filter(|p| p.part.slot.as_deref() != Some("head") && matches!(host(p), "head" | "beard" | "mustache")) {
                p.part.shape = map_shape(&p.part.shape, &|q| [c[0] + (q[0] - c[0]) * fx, c[1] + (q[1] - c[1]) * fy]);
            }
        }
        let mut h = mk([c[0] + shift, c[1]]);
        let e = expr.unwrap_or("neutral");
        features(&mut h, View::Front, e);
        let full = parts.iter().any(|p| p.part.slot.as_deref() == Some("beard"));
        if !(full && e == "neutral") { mouth(&mut h, View::Front, e, if full { Light } else { Line }); }
        let at = parts.iter().rposition(|p| matches!(host(p), "head" | "beard" | "mustache")).map(|k| k + 1).unwrap_or(hi + 1);
        parts.splice(at..at, h.out.into_iter().map(|mut p| { p.of = Some("head".into()); p }));
    }
    if let Some(g) = get(kv, "gesture") {
        for sd in ["l", "r"] {
            let name = format!("hand_{}", sd);
            let (Some(b), Some(at)) = (sbox(parts, &name), parts.iter().position(|p| p.part.slot.as_deref() == Some(&name))) else { continue };
            let ink = parts.iter().filter(|p| p.part.slot.as_deref() == Some(&name)).find_map(ink_of_part).unwrap_or(Skin);
            let from = joint(&r.joints, &format!("arm_{}", sd)).unwrap_or([mid(b)[0], mid(b)[1] - 0.3]);
            let d = sub(mid(b), from); let l = d[0].hypot(d[1]).max(1e-6);
            parts.retain(|p| p.part.slot.as_deref() != Some(&name));
            parts.splice(at..at, hand_parts(mid(b), mul(d, 1.0 / l), (b[2] - b[0]) / 2.0, g, ink, &name));
        }
    }
}

/// 另一只手的握持姿态 `hold_l` / `lead_l`：把数据里的握持姿态沿身体中线镜像。
pub(super) fn offhand(r: &Resolved, name: &str) -> Option<Delta> {
    let base = name.strip_suffix("_l").filter(|b| is_grip_pose(b))?;
    let d = &r.poses.iter().find(|(k, _)| k == base)?.1;
    if grip_slot(r).as_deref() != Some("hand_r") { return None; }
    let (a, b) = (mid_of(&r.parts, "hand_l")?, mid_of(&r.parts, "hand_r")?);
    sbox(&r.parts, "arm_l")?;
    let cx = (a[0] + b[0]) / 2.0;
    let x = Xform { mirror: true, ..Default::default() };
    let replace = d.replace.iter().filter(|(k, _)| k.ends_with("_r")).map(|(k, ps)| {
        let k2 = format!("{}_l", &k[..k.len() - 2]);
        (k2.clone(), ps.iter().filter(|p| !matches!(p.part.style, Style::Fill { ink: Shade, .. })).cloned().map(|mut p| {
            p.part.shape = xform_shape(&p.part.shape, &x, [cx, 0.0]); p.part.slot = Some(k2.clone()); p }).collect())
    }).collect();
    Some(Delta { replace, ..Default::default() })
}

/// 骨架人物的关节链：转动上段时下段跟着走。
pub(super) fn chain(r: &Resolved, key: &str) -> String {
    if key == "*" { return key.into(); }
    let mut v: Vec<String> = slot_set(key).into_iter().map(String::from).collect();
    let push = |v: &mut Vec<String>, s: String| if !v.contains(&s) { v.push(s) };
    for k in slot_set(key) {
        if k == "head" { for c in ["beard", "mustache", "hair", "eyes", "mouth", "brows"].iter().chain(HATS.iter()) { push(&mut v, c.to_string()); } }
        let Some((seg, sd)) = k.rsplit_once('_') else { continue };
        let kids: &[&str] = match seg { "arm" => &["forearm", "hand"], "forearm" => &["hand"], "thigh" => &["shin", "foot"], "shin" => &["foot"], _ => &[] };
        for c in kids { push(&mut v, format!("{}_{}", c, sd)); }
        if matches!(seg, "arm" | "forearm" | "hand") {
            let hand = format!("hand_{}", sd);
            if let Some(hb) = sbox(&r.parts, &hand) { for c in carried_in(r, hb) { push(&mut v, c); } }
        }
    }
    v.join("+")
}
