//! 零件描述（part.json）→ 实体与检查结果。
use crate::geom::{self, add, dist, left, mul, sub, Ring, P};
use crate::j::*;
use crate::solid::{self, Mesh, Op, Seam, V3};
use ink_core::json::{self, J};
use std::f64::consts::{PI, TAU};

pub const KINDS: [(&str, &str); 7] = [("hole", "孔"), ("slot", "腰形槽"), ("cut", "开口"), ("boss", "凸台"), ("groove", "环形槽"), ("rib", "加强筋"), ("cross", "横孔")];
pub fn kind_name(k: &str) -> &'static str { KINDS.iter().find(|x| x.0 == k).map(|x| x.1).unwrap_or("特征") }

/// 规格：公称、中等间隙通孔、沉孔径、沉孔深、沉头径、螺母对边、螺母厚
pub const SPECS: [(&str, [f64; 7]); 9] = [
    ("M2", [2.0, 2.4, 4.4, 2.2, 4.4, 4.0, 1.6]), ("M2.5", [2.5, 2.9, 5.0, 2.7, 5.5, 5.0, 2.0]), ("M3", [3.0, 3.4, 6.0, 3.2, 6.4, 5.5, 2.4]),
    ("M4", [4.0, 4.5, 8.0, 4.2, 8.6, 7.0, 3.2]), ("M5", [5.0, 5.5, 9.5, 5.2, 10.6, 8.0, 4.7]), ("M6", [6.0, 6.6, 11.0, 6.2, 12.8, 10.0, 5.2]),
    ("M8", [8.0, 9.0, 14.0, 8.4, 17.0, 13.0, 6.8]), ("M10", [10.0, 11.0, 17.5, 10.4, 21.0, 16.0, 8.4]), ("M12", [12.0, 13.5, 20.0, 12.5, 25.0, 18.0, 10.8])];
pub fn spec(name: &str) -> Option<[f64; 7]> { SPECS.iter().find(|s| s.0.eq_ignore_ascii_case(name)).map(|s| s.1) }

#[derive(Clone, Debug)]
pub struct Issue { pub block: bool, pub on: String, pub msg: String }
/// 展开后的一个特征实例，供二维图显示与拖动
#[derive(Clone, Debug)]
pub struct Inst { pub id: String, pub face: String, pub c: P, pub ring: Ring, pub add: bool, pub first: bool }
#[derive(Clone, Debug)]
pub struct Face { pub id: String, pub name: String, pub ring: Ring, /** 可放特征的 x 范围 */ pub span: (f64, f64), pub lateral: bool }

pub struct Built { pub mesh: Mesh, pub volume: f64, pub parts: Vec<String>, pub issues: Vec<Issue>, pub insts: Vec<Inst>, pub faces: Vec<Face>, pub params: Vec<(String, f64)> }
impl Built { pub fn blockers(&self) -> Vec<String> { self.issues.iter().filter(|i| i.block).map(|i| i.msg.clone()).collect() } }

pub struct Ctx { env: kernels::expr::Env, names: Vec<(String, String)>, fit: f64, min: f64, issues: Vec<Issue> }

fn ids(e: &str) -> Vec<(usize, usize)> {
    let mut o = vec![]; let mut st = None;
    let cs: Vec<(usize, char)> = e.char_indices().chain([(e.len(), ' ')]).collect();
    for (k, &(i, c)) in cs.iter().enumerate() {
        let ok = c.is_alphanumeric() || c == '_';
        match st {
            None if c.is_alphabetic() || c == '_' => if !(k > 0 && (cs[k - 1].1.is_ascii_digit() || cs[k - 1].1 == '.')) { st = Some(i) },
            Some(a) if !ok => { if !matches!(&e[a..i], "min" | "max" | "sqrt" | "abs" | "sin" | "cos") { o.push((a, i)); } st = None; }
            _ => {}
        }
    }
    o
}
pub fn refs(e: &str) -> Vec<String> { ids(e).into_iter().map(|(a, b)| e[a..b].to_string()).collect() }
pub fn valid_name(n: &str) -> bool { ids(n) == [(0, n.len())] && n != "pi" }

impl Ctx {
    pub fn new(p: &J) -> Result<(Ctx, Vec<(String, f64)>), String> {
        let pr = p.get("printer").unwrap_or(&J::Null);
        let nozzle = num(pr, "nozzle").unwrap_or(0.4).clamp(0.1, 2.0);
        let mut c = Ctx { env: kernels::expr::Env::new(), names: vec![("pi".into(), "v0".into())], fit: num(pr, "fit").unwrap_or(0.2).clamp(-2.0, 5.0), min: nozzle * 2.0, issues: vec![] };
        c.env.set("v0", PI);
        let mut todo: Vec<(String, String)> = vec![];
        for q in arr(p, "params") {
            let n = txt(q, "name");
            if !valid_name(n) { return Err(format!("参数名「{}」不合规：以文字开头，只用文字、数字和下划线", n)); }
            if c.names.iter().any(|x| x.0 == n) { return Err(format!("参数「{}」重复了", n)); }
            c.names.push((n.into(), format!("v{}", c.names.len())));
            todo.push((n.into(), field(q, "v")));
        }
        let mut done = vec![];
        while !todo.is_empty() {
            let before = todo.len();
            for (n, e) in std::mem::take(&mut todo) {
                for r in refs(&e) { if !c.names.iter().any(|x| x.0 == r) { return Err(format!("参数 {}：没有叫「{}」的参数", n, r)); } }
                if refs(&e).iter().all(|r| r == "pi" || done.iter().any(|d: &(String, f64)| d.0 == *r)) {
                    let v = c.eval(&e).map_err(|m| format!("参数 {}：{}", n, m))?;
                    let id = c.names.iter().find(|x| x.0 == n).unwrap().1.clone();
                    c.env.set(&id, v); done.push((n, v));
                } else { todo.push((n, e)); }
            }
            if todo.len() == before { return Err(format!("参数之间循环引用：{}", todo.iter().map(|t| t.0.as_str()).collect::<Vec<_>>().join("、"))); }
        }
        Ok((c, done))
    }
    pub fn eval(&self, e: &str) -> Result<f64, String> {
        let mut o = String::new(); let mut at = 0;
        let e2 = e.replace('（', "(").replace('）', ")").replace('，', ",").replace('×', "*");
        for (a, b) in ids(&e2) {
            o += &e2[at..a]; at = b;
            o += &self.names.iter().find(|x| x.0 == e2[a..b]).ok_or_else(|| format!("没有叫「{}」的参数", &e2[a..b]))?.1;
        }
        o += &e2[at..];
        if o.len() > 300 { return Err("算式太长".into()); }
        let v = kernels::expr::eval(&o, &self.env).map_err(|x| match x { kernels::expr::ExprError::DivZero => "除以零或结果无效".to_string(), _ => format!("看不懂算式「{}」", e) })?;
        if v.abs() > 1e5 { return Err("数值太大".into()); }
        Ok(v)
    }
    fn warn(&mut self, on: &str, m: String) { if !self.issues.iter().any(|i| i.on == on && i.msg == m) { self.issues.push(Issue { block: false, on: on.into(), msg: m }); } }
}

/// 带归属的字段读取
struct F<'a> { j: &'a J, id: &'a str }
pub fn label(k: &str) -> &str {
    match k { "w" => "宽", "h" => "高", "t" => "厚", "d" => "直径", "d2" => "末端直径", "r" => "圆角", "len" => "长", "l" => "长", "len2" => "另一边长", "depth" => "深",
        "rise" => "凸起高", "edge" => "倒角", "chamfer" => "倒角", "bend" => "折弯角", "gusset" => "转角加强", "at" => "位置", "z" => "高度", "x" => "X", "y" => "Y", o => o }
}
impl F<'_> {
    fn get(&self, c: &Ctx, k: &str, d: f64) -> Result<f64, String> {
        let e = field(self.j, k);
        if e.is_empty() { return Ok(d); }
        c.eval(&e).map_err(|m| format!("{} {}：{}", self.id, label(k), m))
    }
    fn pos(&self, c: &Ctx, k: &str, d: Option<f64>) -> Result<f64, String> {
        if d.is_none() && field(self.j, k).is_empty() { return Err(format!("{} 缺少{}", self.id, label(k))); }
        let v = self.get(c, k, d.unwrap_or(0.0))?;
        if !(0.05..=3000.0).contains(&v) { return Err(format!("{} 的{}应在 0.05 到 3000 毫米之间", self.id, label(k))); }
        Ok(v)
    }
    fn nonneg(&self, c: &Ctx, k: &str) -> Result<f64, String> {
        let v = self.get(c, k, 0.0)?;
        if v < 0.0 { return Err(format!("{} 的{}不能为负", self.id, label(k))); }
        Ok(v)
    }
    fn err<T>(&self, m: &str) -> Result<T, String> { Err(format!("{}：{}", self.id, m)) }
    /// 以原点为中心的截面（poly 的点原样）
    fn shape(&self, c: &mut Ctx, dflt: &str, centered: bool) -> Result<Ring, String> {
        let r = self.nonneg(c, "r")?;
        let ch = self.j.get("corner").and_then(J::str) == Some("chamfer");
        let (pts, rad): (Ring, Vec<f64>) = match Some(txt(self.j, "shape")).filter(|s| !s.is_empty()).unwrap_or(dflt) {
            "circle" => { let d = self.pos(c, "d", None)?; return Ok(geom::circle(if centered { (0.0, 0.0) } else { (d / 2.0, d / 2.0) }, d / 2.0)); }
            "hex" => { let h = geom::hex((0.0, 0.0), self.pos(c, "d", None)?); let b = geom::bbox(&h);
                (if centered { h } else { h.iter().map(|p| (p.0 - b[0], p.1 - b[1])).collect() }, vec![r; 6]) }
            "rect" => { let (w, h) = (self.pos(c, "w", None)?, self.pos(c, "h", None)?);
                (if centered { geom::rect(-w / 2.0, -h / 2.0, w, h) } else { geom::rect(0.0, 0.0, w, h) }, vec![r; 4]) }
            "poly" => {
                let a = arr(self.j, "pts");
                if a.len() < 3 || a.len() > 400 { return self.err("轮廓需要 3 到 400 个点"); }
                let (mut p, mut q) = (vec![], vec![]);
                for v in a {
                    let v = v.arr().filter(|v| v.len() >= 2).ok_or(format!("{}：轮廓点格式不对", self.id))?;
                    let g = |i: usize| -> Result<f64, String> { let e = v.get(i).map(val).unwrap_or_default(); if e.is_empty() { Ok(if i == 2 { r } else { 0.0 }) } else { c.eval(&e).map_err(|m| format!("{} 轮廓点：{}", self.id, m)) } };
                    let pt = (g(0)?, g(1)?);
                    if p.last().is_some_and(|&l| dist(l, pt) < 0.01) { continue; }
                    p.push(pt); q.push(g(2)?.max(0.0));
                }
                if p.len() > 3 && dist(p[0], p[p.len() - 1]) < 0.01 { p.pop(); q.pop(); }
                if !geom::simple(&p) || geom::area(&p).abs() < 0.01 { return self.err("轮廓自相交或没有面积"); }
                if geom::area(&p) < 0.0 { p.reverse(); q.reverse(); }
                (p, q)
            }
            o => return self.err(&format!("未知形状 {}", o)),
        };
        let (o, shrunk) = geom::fillet(&pts, &rad, ch);
        if shrunk { c.warn(self.id, "边太短，圆角或倒角已自动缩小".into()); }
        if !geom::simple(&o) { return self.err("倒圆后轮廓自相交"); }
        Ok(o)
    }
}

/// 一个待加工的特征实例
struct Tool<'a> { f: F<'a>, kind: &'a str, tag: u32, c: P, ring: Ring, d: f64, bottom: bool, depth: f64, first: bool }

fn expand<'a>(c: &mut Ctx, fj: &'a J, tag: u32, mid: P) -> Result<Vec<Tool<'a>>, String> {
    let f = F { j: fj, id: txt(fj, "id") };
    let kind = txt(fj, "kind");
    let at = (f.get(c, "x", 0.0)?, f.get(c, "y", 0.0)?);
    let ang = f.get(c, "angle", 0.0)?.to_radians();
    let sp = match txt(fj, "spec") { "" => None, s => Some(spec(s).ok_or(format!("{}：没有规格 {}", f.id, s))?) };
    let fit = c.fit;
    let (ring, d) = match kind {
        "hole" => { let d = match sp { Some(s) => s[1] + fit, None => f.pos(c, "d", None)? }; if d < 0.2 { return f.err("孔径太小"); } (geom::circle((0.0, 0.0), d / 2.0), d) }
        "slot" => { let w = match sp { Some(s) => s[1] + fit, None => f.pos(c, "w", None)? }; let l = f.pos(c, "l", None)?;
            if l < w { return f.err("槽长不能小于槽宽"); } (geom::slot((0.0, 0.0), l, w, ang), w) }
        "cut" | "boss" => { let r = f.shape(c, if kind == "boss" { "circle" } else { "rect" }, true)?; let b = geom::bbox(&r); (geom::place(&r, (0.0, 0.0), ang), (b[2] - b[0]).min(b[3] - b[1])) }
        o => return f.err(&format!("这里不能用{}", if matches!(o, "rib" | "groove" | "cross") { kind_name(o) } else { o })),
    };
    let count = |k: &str| -> Result<usize, String> { let v = f.get(c, k, 1.0)?.round(); if (1.0..=60.0).contains(&v) { Ok(v as usize) } else { f.err("阵列数量应在 1 到 60 之间") } };
    let (nx, ny, nr) = (count("nx")?, count("ny")?, count("n")?);
    if nx * ny * nr > 120 { return f.err("阵列总数太多"); }
    let (dx, dy) = (f.get(c, "dx", 0.0)?, f.get(c, "dy", 0.0)?);
    let ctr = (f.get(c, "cx", mid.0)?, f.get(c, "cy", mid.1)?);
    let mut pl: Vec<(P, f64)> = vec![];
    for i in 0..nx { for k in 0..ny { let p = (at.0 + dx * i as f64, at.1 + dy * k as f64);
        for m in 0..nr { let t = TAU * m as f64 / nr as f64; pl.push((if m == 0 { p } else { add(ctr, geom::rot(sub(p, ctr), t)) }, t)); } } }
    let mir = txt(fj, "mirror");
    let mut all: Vec<(P, Ring)> = pl.iter().map(|&(p, t)| (p, geom::place(&ring, p, t))).collect();
    let base = all.clone();
    for (mx, my) in [(true, false), (false, true), (true, true)] {
        if !(mir == "xy" || mir == "x" && !my || mir == "y" && !mx) { continue; }
        let g = |p: P| (if mx { 2.0 * mid.0 - p.0 } else { p.0 }, if my { 2.0 * mid.1 - p.1 } else { p.1 });
        for (p, r) in &base { let q = g(*p); if !all.iter().any(|a| dist(a.0, q) < 0.01) { all.push((q, geom::ccw(r.iter().map(|&v| g(v)).collect()))); } }
    }
    let bottom = txt(fj, "side") == "bottom";
    let depth = if kind == "boss" { f.pos(c, "rise", None)? } else { f.nonneg(c, "depth")? };
    Ok(all.into_iter().enumerate().map(|(i, (c, ring))| Tool { f: F { j: fj, id: f.id }, kind, tag, c, ring, d, bottom, depth, first: i == 0 }).collect())
}

/// 各特征占用的竖直范围；`tops` 给定时（回转件）从该高度起算
fn apply(c: &mut Ctx, t: f64, tops: Option<&[f64]>, tools: &[Tool], ops: &mut Vec<Op>) -> Result<Vec<(f64, f64)>, String> {
    let mut bosses: Vec<(&Ring, f64)> = vec![];
    for k in tools.iter().filter(|k| k.kind == "boss") {
        if k.bottom { return k.f.err("凸台只能加在上面"); }
        ops.push(Op { tag: k.tag, ..Op::add(vec![k.ring.clone()], t, t + k.depth) });
        bosses.push((&k.ring, t + k.depth));
    }
    let through = ops.iter().filter(|o| o.add).map(|o| o.z1).fold(t, f64::max);
    let mut out = vec![];
    for (i, k) in tools.iter().enumerate() {
        if k.kind == "boss" { out.push((t, t + k.depth)); continue; }
        let top = match tops { Some(z) => z[i], None => bosses.iter().filter(|b| geom::inside(k.c, b.0)).map(|b| b.1).fold(t, f64::max) };
        let (face, sg) = if k.bottom { (0.0, 1.0) } else { (top, -1.0) };
        let full = k.depth == 0.0 || k.depth >= top - 1e-6;
        let inner = if full { if k.bottom { through + 1.0 } else { -1.0 } } else { face + sg * k.depth };
        let outer = if tops.is_some() && !k.bottom { through + 1.0 } else { face - sg * 1.0 };
        let range = |a: f64, b: f64| if a < b { (a, b) } else { (b, a) };
        let (z0, z1) = range(inner, outer);
        ops.push(Op { tag: k.tag, ..Op::cut(vec![k.ring.clone()], z0, z1) });
        out.push((inner.min(face).max(0.0), outer.min(through)));
        if k.kind != "hole" { continue; }
        let r = k.d / 2.0;
        let room = if full { top } else { k.depth };
        // 从表面向里 h 深处，半径由 rr 收到 r
        let cone = |ops: &mut Vec<Op>, rr: f64, h: f64| {
            let o = if k.bottom { Op::taper(false, k.c, rr, r, 0.0, h) } else { Op::taper(false, k.c, r, rr, top - h, top) };
            ops.push(Op { tag: k.tag, ..o });
            if outer > top + 1.0 && !k.bottom { ops.push(Op { tag: k.tag, ..Op::cut(vec![geom::circle(k.c, rr)], top, outer) }); }
        };
        let pocket = |ops: &mut Vec<Op>, ring: Ring, h: f64| { let (a, b) = range(face + sg * h, outer); ops.push(Op { tag: k.tag, ..Op::cut(vec![ring], a, b) }); };
        let head = txt(k.f.j, "head");
        let ch = k.f.nonneg(c, "chamfer")?;
        if !matches!(head, "" | "none") {
            let s = spec(txt(k.f.j, "spec")).ok_or(format!("{}：沉孔和螺母槽要先选螺丝规格", k.f.id))?;
            let g = c.fit / 2.0 + 0.1;
            let (h, rr) = match head { "bore" => (s[3], s[2] / 2.0 + g), "sink" => (s[4] / 2.0 + g - r, s[4] / 2.0 + g), "nut" => (s[6] + 0.3, s[5] / 2.0 + g), o => return k.f.err(&format!("未知头部形式 {}", o)) };
            if h >= room - 0.2 { return k.f.err(&format!("深度不够放下头部（需要大于 {} 毫米）", fmt(h + 0.2))); }
            match head { "bore" => pocket(ops, geom::circle(k.c, rr), h), "sink" => cone(ops, rr, h), _ => pocket(ops, geom::hex(k.c, rr * 2.0), h) }
        } else if ch > 0.0 {
            if ch >= room { return k.f.err("倒角比孔还深"); }
            cone(ops, r + ch, ch);
        }
    }
    Ok(out)
}

fn dcheck(c: &mut Ctx, face: &Face, tools: &[Tool], zr: &[(f64, f64)]) {
    let cuts: Vec<usize> = (0..tools.len()).filter(|&i| tools[i].kind != "boss").collect();
    let m = c.min;
    for (n, &i) in cuts.iter().enumerate() {
        let k = &tools[i];
        if k.d < 1.0 { c.warn(k.f.id, format!("{} 小于 1 毫米，可能打不出来", kind_name(k.kind))); }
        let hit = k.ring.iter().any(|&p| geom::inside(p, &face.ring)) || geom::inside(face.ring[0], &k.ring);
        if !hit { c.warn(k.f.id, "落在零件外面，不起作用".into()); continue; }
        if k.kind == "hole" {
            let g = geom::gap(&k.ring, &face.ring);
            let r = k.d / 2.0;
            let rim = k.f.get(c, "chamfer", 0.0).unwrap_or(0.0).max(spec(txt(k.f.j, "spec")).map(|s| match txt(k.f.j, "head") { "bore" => s[2] / 2.0 - r, "sink" => s[4] / 2.0 - r, "nut" => s[5] / 1.732 - r, _ => 0.0 }).unwrap_or(0.0));
            if g - rim < m.max(1.2) { c.warn(k.f.id, "孔离边缘太近，边上容易断开".into()); }
        }
        for &j in &cuts[n + 1..] {
            let o = &tools[j];
            if zr[i].1 <= zr[j].0 + 1e-6 || zr[j].1 <= zr[i].0 + 1e-6 { continue; }
            let g = geom::gap(&k.ring, &o.ring);
            if g <= 1e-6 || geom::inside(o.c, &k.ring) || geom::inside(k.c, &o.ring) { c.warn(k.f.id, format!("和 {} 重叠", o.f.id)); }
            else if g < m { c.warn(k.f.id, format!("和 {} 之间只剩 {} 毫米", o.f.id, fmt(g))); }
        }
    }
    for k in tools.iter().filter(|k| k.kind == "boss") { if !k.ring.iter().any(|&p| geom::inside(p, &face.ring)) && !geom::inside(face.ring[0], &k.ring) && geom::gap(&k.ring, &face.ring) > 0.0 { c.warn(k.f.id, "凸台没有连在主体上".into()); } }
}

struct Out { c: Ctx, insts: Vec<Inst>, faces: Vec<Face> }
fn inst(out: &mut Vec<Inst>, face: &str, tools: &[Tool]) { out.extend(tools.iter().map(|k| Inst { id: k.f.id.into(), face: face.into(), c: k.c, ring: k.ring.clone(), add: k.kind == "boss", first: k.first })); }
fn face_of(id: &str, name: &str, ring: Ring) -> Face { let b = geom::bbox(&ring); Face { id: id.into(), name: name.into(), ring, span: (b[0], b[2]), lateral: false } }

pub fn build(p: &J) -> Result<Built, String> {
    if num(p, "version").unwrap_or(1.0) != 1.0 { return Err("不认识这个零件文件的版本".into()); }
    let (c, params) = Ctx::new(p)?;
    let body = p.get("body").ok_or("缺少主体")?;
    let all = arr(p, "features");
    if all.len() > 80 { return Err("特征太多（最多 80 个）".into()); }
    let mut parts: Vec<String> = vec![];
    let mut live: Vec<(&J, u32)> = vec![];
    for f in all {
        let id = txt(f, "id");
        if id.is_empty() || id == "body" || parts.iter().any(|x| x == id) { return Err(format!("特征编号「{}」为空或重复", id)); }
        parts.push(id.into());
        if f.get("off").and_then(J::bool) != Some(true) { live.push((f, parts.len() as u32)); }
    }
    let mut o = Out { c, insts: vec![], faces: vec![] };
    let bf = F { j: body, id: "body" };
    let r = match txt(body, "kind") { "plate" => plate(&mut o, &bf, &live), "turned" => turned(&mut o, &bf, &live), "bracket" => bracket(&mut o, &bf, &live), k => Err(format!("未知主体类型 {}", k)) };
    let mut mesh = r.map_err(|e| e.strip_prefix("body").map(|x| format!("主体{}", x)).unwrap_or(e))?;
    let Out { mut c, insts, faces } = o;
    let pr = p.get("printer").unwrap_or(&J::Null);
    orient(&mut mesh, txt(pr, "orient"), txt(body, "kind"));
    let b = mesh.bounds();
    let bed = arr(pr, "bed");
    let lim = |i: usize, d: f64| bed.get(i).and_then(J::num).filter(|x| *x > 0.0).unwrap_or(d);
    let (mut s, mut l) = ([b[3] - b[0], b[4] - b[1]], [lim(0, 220.0), lim(1, 220.0)]);
    s.sort_by(f64::total_cmp); l.sort_by(f64::total_cmp);
    if s[0] > l[0] || s[1] > l[1] || b[5] - b[2] > lim(2, 250.0) { c.warn("body", "超出了打印机的成型尺寸".into()); }
    if mesh.shells() > 1 { c.issues.insert(0, Issue { block: true, on: "body".into(), msg: format!("零件断开成了 {} 块", mesh.shells()) }); }
    let total: f64 = mesh.tri.iter().map(|&t| { let n = mesh.normal(t); solid::dot3(n, n).sqrt() / 2.0 }).sum();
    let hang: f64 = mesh.tri.iter().map(|&t| { let n = mesh.normal(t); let a = solid::dot3(n, n).sqrt(); if n[2] < -0.72 * a && t.iter().any(|&i| mesh.v[i as usize][2] > 0.3) { a / 2.0 } else { 0.0 } }).sum();
    if hang > total * 0.08 && hang > 100.0 { c.warn("body", format!("有约 {:.0} 平方毫米悬垂，打印可能要加支撑，试试换个摆放方向", hang)); }
    if mesh.steps > 0 { c.warn("body", "有锥面被其他特征切开，已改用细台阶近似".into()); }
    if p.get("calibrated").and_then(J::bool) != Some(true) { c.issues.insert(0, Issue { block: true, on: "scale".into(), msg: "还没有标定真实尺寸".into() }); }
    let guess: Vec<&(String, J)> = p.get("meta").and_then(J::obj).unwrap_or(&[]).iter().filter(|(k, v)| txt(v, "src") == "model" && exists(p, k)).collect();
    if !guess.is_empty() { c.issues.insert(0, Issue { block: true, on: "confirm".into(), msg: format!("还有 {} 处模型推测的内容没有确认", guess.len()) }); }
    Ok(Built { volume: mesh.volume(), mesh, parts, issues: c.issues, insts, faces, params })
}

/// 按路径找到所在对象："body.t" "p.板宽" "f1.d" "s1.len"
pub fn exists(p: &J, path: &str) -> bool {
    let Some((a, k)) = path.split_once('.') else { return false };
    match holder(p, a) {
        Some(h) if a == "p" => arr(h, "params").iter().any(|q| txt(q, "name") == k),
        Some(h) => h.get("off").and_then(J::bool) != Some(true) && (k == "*" || !field(h, k).is_empty()),
        None => false,
    }
}
const LISTS: [&str; 2] = ["segs", "flanges"];
pub fn holder<'a>(p: &'a J, a: &str) -> Option<&'a J> {
    match a { "p" => Some(p), "body" => p.get("body"), _ => arr(p, "features").iter().chain(LISTS.iter().flat_map(|l| arr(p.get("body").unwrap_or(&J::Null), l))).find(|f| txt(f, "id") == a) }
}
pub fn holder_mut<'a>(p: &'a mut J, a: &str) -> Option<&'a mut J> {
    if a == "body" { return get_mut(p, "body"); }
    let has = |l: &[J]| l.iter().position(|f| txt(f, "id") == a);
    let (l, i, o) = match has(arr(p, "features")) {
        Some(i) => ("features", i, p),
        None => { let b = get_mut(p, "body")?; let (l, i) = LISTS.iter().find_map(|l| has(arr(b, l)).map(|i| (*l, i)))?; (l, i, b) }
    };
    if let Some(J::Arr(v)) = get_mut(o, l) { Some(&mut v[i]) } else { None }
}

fn orient(m: &mut Mesh, how: &str, kind: &str) {
    let poses: [(&str, fn(V3) -> V3); 6] = [("base", |[x, y, z]| [x, y, z]), ("flip", |[x, y, z]| [x, -y, -z]), ("front", |[x, y, z]| [x, z, -y]),
        ("back", |[x, y, z]| [x, -z, y]), ("left", |[x, y, z]| [z, y, -x]), ("right", |[x, y, z]| [-z, y, x])];
    // 接触底面越大、悬垂越小越好
    let score = |f: fn(V3) -> V3| {
        let z0 = m.v.iter().map(|&v| f(v)[2]).fold(f64::MAX, f64::min);
        m.tri.iter().map(|t| { let [a, b, c] = t.map(|i| f(m.v[i as usize])); let n = solid::cross3(solid::sub3(b, a), solid::sub3(c, a)); let l = solid::dot3(n, n).sqrt();
            if n[2] > -0.72 * l { 0.0 } else if a[2].max(b[2]).max(c[2]) < z0 + 0.05 { l * 0.5 } else { -l } }).sum::<f64>()
    };
    let pick = match poses.iter().position(|x| x.0 == how) {
        Some(i) => i,
        None => { let cand: &[usize] = match kind { "turned" | "plate" => &[0, 1], _ => &[0, 1, 2, 3, 4, 5] };
            let mut best = (score(poses[0].1), 0); for &i in &cand[1..] { let s = score(poses[i].1); if s > best.0 + 1.0 { best = (s, i); } } best.1 }
    };
    m.map(poses[pick].1);
    let b = m.bounds();
    m.map(|[x, y, z]| [x - (b[0] + b[3]) / 2.0, y - (b[1] + b[4]) / 2.0, z - b[2]]);
}

fn plate(o: &mut Out, f: &F, live: &[(&J, u32)]) -> Result<Mesh, String> {
    let ring = f.shape(&mut o.c, "rect", false)?;
    let t = f.pos(&o.c, "t", None)?;
    let e = f.nonneg(&o.c, "edge")?;
    if t < o.c.min { let m = fmt(o.c.min); o.c.warn("body", format!("板厚小于 {} 毫米，太薄", m)); }
    if e >= t { return f.err("倒角不能大于板厚"); }
    let b = geom::bbox(&ring);
    let mut tools = vec![];
    let (side, live): (Vec<_>, Vec<_>) = live.iter().copied().partition(|x| txt(x.0, "kind") == "cross");
    for &(j, tag) in &live { tools.extend(expand(&mut o.c, j, tag, ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0))?); }
    let mut ops = vec![Op::add(vec![ring.clone()], 0.0, t - e)];
    if e > 0.0 {
        if txt(f.j, "shape") == "circle" { let r = (b[2] - b[0]) / 2.0; if e >= r { return f.err("倒角太大"); } ops.push(Op::taper(true, ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0), r, r - e, t - e, t)); }
        else {
            let n = ((e / 0.2).ceil() as usize).clamp(3, 10);
            for k in 0..n {
                let d = e * (k as f64 + 0.5) / n as f64;
                let r = inset(&ring, d).ok_or("主体：这个轮廓做不了这么大的外缘倒角")?;
                ops.push(Op::add(vec![r], t - e + e * k as f64 / n as f64, t - e + e * (k + 1) as f64 / n as f64));
            }
        }
    }
    let zr = apply(&mut o.c, t, None, &tools, &mut ops)?;
    let face = face_of("top", "顶面", ring.clone());
    let tops: Vec<(Ring, f64)> = tools.iter().filter(|k| k.kind == "boss").map(|k| (k.ring.clone(), t + k.depth)).collect();
    dcheck(&mut o.c, &face, &tools, &zr);
    inst(&mut o.insts, "top", &tools);
    o.faces.push(face);
    let tall = ops.iter().filter(|o| o.add).map(|o| o.z1).fold(t, f64::max);
    for (i, (id, name)) in SIDES.iter().enumerate() {
        let mut s = face_of(id, name, geom::rect(0.0, 0.0, if i < 2 { b[2] - b[0] } else { b[3] - b[1] }, tall));
        s.lateral = true; o.faces.push(s);
    }
    if side.is_empty() { return solid::build(&ops); }
    let mut lat = vec![];
    let dmin = side.iter().map(|(j, _)| { let g = F { j, id: txt(j, "id") }; g.get(&o.c, if txt(j, "shape") == "rect" { "h" } else { "d" }, 5.0).unwrap_or(5.0) }).fold(f64::MAX, f64::min);
    let step = (dmin / 20.0).clamp(0.1, 0.5).max(tall / 600.0);
    let qz = |z: f64| (z / step).round() * step;
    for (j, tag) in side {
        let g = F { j, id: txt(j, "id") };
        let on = Some(txt(j, "on")).filter(|s| !s.is_empty()).unwrap_or("front");
        let Some(i) = SIDES.iter().position(|s| s.0 == on) else { return g.err("横孔要开在前、后、左、右四个面上") };
        let fb = geom::bbox(&o.faces[i + 1].ring);
        let (w, len) = (fb[2], if i < 2 { b[3] - b[1] } else { b[2] - b[0] });
        let (u, z) = (g.get(&o.c, "x", w / 2.0)?, g.get(&o.c, "z", tall / 2.0)?);
        let sp = match txt(j, "spec") { "" => None, s => Some(spec(s).ok_or(format!("{}：没有规格 {}", g.id, s))?) };
        let sq = txt(j, "shape") == "rect";
        let (hw, hh) = if sq { (g.pos(&o.c, "w", None)? / 2.0, g.pos(&o.c, "h", None)? / 2.0) } else { let d = match sp { Some(s) => s[1] + o.c.fit, None => g.pos(&o.c, "d", None)? }; (d / 2.0, d / 2.0) };
        let dep = g.nonneg(&o.c, "depth")?;
        let nx = g.get(&o.c, "nx", 1.0)?.round(); let dx = g.get(&o.c, "dx", 0.0)?;
        if !(1.0..=20.0).contains(&nx) { return g.err("阵列数量应在 1 到 20 之间"); }
        // 局部 (沿面, 向里) → 主体坐标
        let map = move |(u, v): P| -> P { match i { 0 => (b[0] + u, b[1] + v), 1 => (b[2] - u, b[3] - v), 2 => (b[0] + v, b[3] - u), _ => (b[2] - v, b[1] + u) } };
        if hw * 2.0 < 1.0 { o.c.warn(g.id, "横孔小于 1 毫米，可能打不出来".into()); }
        for k in 0..nx as usize {
            let u = u + dx * k as f64;
            let ring2 = if sq { geom::rect(u - hw, z - hh, hw * 2.0, hh * 2.0) } else { geom::circle((u, z), hw) };
            o.insts.push(Inst { id: g.id.into(), face: on.into(), c: (u, z), ring: ring2, add: false, first: k == 0 });
            if u + hw < 0.0 || u - hw > w || z + hh < 0.0 || z - hh > tall { o.c.warn(g.id, "落在零件外面，不起作用".into()); continue; }
            // 盲孔从料的表面量起
            let hit = |r: &Ring| geom::edges(r).filter_map(|(p, q)| line_hits(p, q, i, b, u)).fold(len, f64::min);
            let v0 = if z < t { hit(&ring) } else { tops.iter().filter(|k| z < k.1).map(|k| hit(&k.0)).fold(len, f64::min) };
            let v0 = if v0 >= len { 0.0 } else { v0 };
            let v1 = if dep == 0.0 || v0 + dep >= len { len + 1.0 } else { v0 + dep };
            let quad = |a: f64| geom::ccw([(u - a, -1.0), (u + a, -1.0), (u + a, v1), (u - a, v1)].into_iter().map(map).collect());
            if sq { lat.push(Op { tag, ..Op::cut(vec![quad(hw)], z - hh, z + hh) }); continue; }
            let n = ((hh * 2.0 / step).round() as usize).max(8);
            let (z0, st) = if (hh * 2.0 / step) >= 8.0 { (qz(z - hh), step) } else { (z - hh, hh * 2.0 / n as f64) };
            for s in 0..n {
                let zm = -hh + st * (s as f64 + 0.5);
                let a = (hh * hh - zm * zm).max(0.0).sqrt().max(0.05);
                lat.push(Op { tag, ..Op::cut(vec![quad(a)], z0 + st * s as f64, z0 + st * (s + 1) as f64) });
            }
        }
    }
    ops.extend(lat);
    solid::build(&ops)
}

pub const SIDES: [(&str, &str); 4] = [("front", "前面"), ("back", "后面"), ("left", "左面"), ("right", "右面")];
/// 从第 i 个侧面 u 处向里看，碰到边的深度
fn line_hits(p: P, q: P, i: usize, b: [f64; 4], u: f64) -> Option<f64> {
    let loc = |p: P| match i { 0 => (p.0 - b[0], p.1 - b[1]), 1 => (b[2] - p.0, b[3] - p.1), 2 => (b[3] - p.1, p.0 - b[0]), _ => (p.1 - b[1], b[2] - p.0) };
    let (p, q) = (loc(p), loc(q));
    ((p.0 <= u) != (q.0 <= u)).then(|| p.1 + (q.1 - p.1) * (u - p.0) / (q.0 - p.0))
}

/// 轮廓向内偏移 d
fn inset(r: &[P], d: f64) -> Option<Ring> {
    let n = r.len();
    let o: Ring = (0..n).map(|i| { let (a, b, c) = (r[(i + n - 1) % n], r[i], r[(i + 1) % n]);
        let (u, v) = (left(geom::unit(sub(b, a))), left(geom::unit(sub(c, b))));
        add(b, mul(add(u, v), d / (1.0 + geom::dot(u, v)).max(0.3))) }).collect();
    (geom::simple(&o) && geom::area(&o) > 0.0).then_some(o)
}

fn turned(o: &mut Out, f: &F, live: &[(&J, u32)]) -> Result<Mesh, String> {
    let segs = arr(f.j, "segs");
    if segs.is_empty() || segs.len() > 60 { return f.err("需要 1 到 60 段"); }
    let mut ops = vec![];
    let mut prof: Vec<(f64, f64, f64, f64, bool)> = vec![];
    let (mut z, mut nseg) = (0.0, 0);
    let mut raw = vec![];
    for s in segs {
        let g = F { j: s, id: txt(s, "id") };
        let hex = txt(s, "shape") == "hex";
        let (len, d0) = (g.pos(&o.c, "len", None)?, g.nonneg(&o.c, "d")?);
        let d1 = if field(s, "d2").is_empty() || hex { d0 } else { g.nonneg(&o.c, "d2")? };
        if d0.max(d1) < 0.2 || d0.max(d1) > 3000.0 { return g.err("直径不合理"); }
        if !hex { nseg = nseg.max(geom::segs(d0.max(d1) / 2.0)); }
        raw.push((len, d0.max(0.4) / 2.0, d1.max(0.4) / 2.0, hex));
    }
    for (len, a, b, hex) in raw {
        ops.push(if hex { Op::add(vec![geom::hex((0.0, 0.0), a * 2.0)], z, z + len) }
            else if (a - b).abs() < 0.005 { Op::add(vec![geom::ngon((0.0, 0.0), a, nseg, 0.0)], z, z + len) }
            else { Op::taper(true, (0.0, 0.0), a, b, z, z + len) });
        prof.push((z, z + len, a, b, hex)); z += len;
    }
    let total = z;
    let rmax = prof.iter().map(|p| p.2.max(p.3)).fold(0.0, f64::max);
    let rmin = prof.iter().map(|p| p.2.min(p.3)).fold(f64::MAX, f64::min);
    let bore = f.nonneg(&o.c, "bore")?;
    if bore > 0.0 { ops.push(Op::cut(vec![geom::circle((0.0, 0.0), bore / 2.0)], -1.0, total + 1.0)); if rmin - bore / 2.0 < o.c.min { o.c.warn("body", "内孔太大，壁太薄".into()); } }
    let rat = |zz: f64| prof.iter().find(|p| zz >= p.0 && zz <= p.1).map(|p| p.2 + (p.3 - p.2) * (zz - p.0) / (p.1 - p.0)).unwrap_or(0.0);
    let mut tools = vec![];
    for &(j, tag) in live {
        if txt(j, "kind") == "groove" {
            let g = F { j, id: txt(j, "id") };
            let (at, w, d) = (g.nonneg(&o.c, "at")?, g.pos(&o.c, "w", None)?, g.pos(&o.c, "depth", None)?);
            if at + w > total + 1e-6 { return g.err("槽超出了零件长度"); }
            let r = rat(at + w / 2.0) - d;
            if r < 0.2 { return g.err("槽太深，会把零件切断"); }
            ops.push(Op { tag, ..Op::cut(vec![geom::circle((0.0, 0.0), rmax * 1.3), geom::ngon((0.0, 0.0), r, nseg.max(32), 0.0)], at, at + w) });
        } else if txt(j, "kind") == "boss" { return Err("回转件上请用增加一段来代替凸台".into()); }
        else { tools.extend(expand(&mut o.c, j, tag, (0.0, 0.0))?); }
    }
    // 偏心孔从它所在位置的最高端面起算
    let tops: Vec<f64> = tools.iter().map(|k| if k.bottom { total } else { prof.iter().filter(|p| geom::len(k.c) - k.d / 2.0 < p.2.max(p.3)).map(|p| p.1).fold(prof[0].1.min(total), f64::max) }).collect();
    apply(&mut o.c, total, Some(&tops), &tools, &mut ops)?;
    let face = face_of("top", "端面", geom::circle((0.0, 0.0), rmax));
    inst(&mut o.insts, "top", &tools);
    o.faces.push(face);
    solid::build(&ops)
}

/// 支架：一串等厚翼板。长度量到每个转角的外侧交点；翼板上的 x 从这段长度的起点量起。
fn bracket(o: &mut Out, f: &F, live: &[(&J, u32)]) -> Result<Mesh, String> {
    let fl = arr(f.j, "flanges");
    if fl.len() < 2 || fl.len() > 8 { return f.err("支架需要 2 到 8 块翼板"); }
    let (w, t, g) = (f.pos(&o.c, "w", None)?, f.pos(&o.c, "t", None)?, f.nonneg(&o.c, "gusset")?);
    if t < o.c.min { let m = fmt(o.c.min); o.c.warn("body", format!("板厚小于 {} 毫米，太薄", m)); }
    let h = t / 2.0;
    let k = fl.len();
    let (mut ids, mut lens, mut bend) = (vec![], vec![], vec![0.0; k + 1]);
    for (i, q) in fl.iter().enumerate() {
        let q = F { j: q, id: txt(q, "id") };
        ids.push(q.id);
        lens.push(q.pos(&o.c, "len", None)?);
        if i + 1 < k {
            let a = q.get(&o.c, "bend", 90.0)?;
            if !(10.0..=150.0).contains(&a.abs()) { return q.err("折弯角应在 10 到 150 度之间"); }
            bend[i + 1] = a.to_radians();
        }
    }
    for (j, _) in live { let on = txt(j, "on"); if !on.is_empty() && !ids.contains(&on) { return Err(format!("{}：没有翼板 {}", txt(j, "id"), on)); } }
    let tan = |i: usize| (bend[i].abs() / 2.0).tan() * h;
    // 每个转角上的加强筋：(y0, y1, 前边长, 后边长, tag)
    let mut ribs: Vec<Vec<(f64, f64, f64, f64, u32)>> = vec![vec![]; k + 1];
    for &(j, tag) in live.iter().filter(|x| txt(x.0, "kind") == "rib") {
        let q = F { j, id: txt(j, "id") };
        let i = ids.iter().position(|x| *x == txt(j, "on")).unwrap_or(0);
        if i + 1 == k { return q.err("最后一块翼板后面没有转角"); }
        let (th, l1) = (q.pos(&o.c, "w", Some(3.0))?, q.pos(&o.c, "len", None)?);
        let l2 = q.pos(&o.c, "len2", Some(l1))?;
        let y = q.get(&o.c, "y", w / 2.0)?;
        let y0 = (y - th / 2.0).clamp(0.0, (w - th).max(0.0));
        if th > w { return q.err("筋比支架还宽"); }
        ribs[i + 1].push((y0, y0 + th, l1, l2, tag));
    }
    let reach = |j: usize, after: bool| ribs[j].iter().map(|r| if after { r.3 } else { r.2 }).fold(g, f64::max);
    // 转角区向两侧延伸的距离（从中心线交点量）
    let da: Vec<f64> = (0..=k).map(|j| if j == 0 || j == k { 0.0 } else { tan(j) + reach(j, false) + 0.5 }).collect();
    let db: Vec<f64> = (0..=k).map(|j| if j == 0 || j == k { 0.0 } else { tan(j) + reach(j, true) + 0.5 }).collect();
    let mut node = vec![(0.0, 0.0)];
    let mut dir = vec![(1.0, 0.0)];
    for i in 0..k {
        if i > 0 { dir.push(geom::rot(dir[i - 1], bend[i])); }
        let cl = lens[i] - tan(i) - tan(i + 1);
        if cl - db[i] - da[i + 1] < 0.5 { return Err(format!("{}：翼板太短，放不下转角和加强筋", ids[i])); }
        node.push(add(node[i], mul(dir[i], cl)));
    }
    let side = |i: usize, s: f64, off: f64| add(add(node[i], mul(dir[i], s)), mul(left(dir[i]), off));
    let clen = |i: usize| dist(node[i], node[i + 1]);
    let mut hull: Vec<Ring> = vec![];
    for i in 0..k { hull.push(vec![side(i, 0.0, -h), side(i, clen(i), -h), side(i, clen(i), h), side(i, 0.0, h)]); }
    for i in 0..k { for j in i + 2..k { if geom::gap(&hull[i], &hull[j]) < 0.01 || geom::inside(hull[j][0], &hull[i]) { return f.err("翼板折回来撞到了自己"); } } }

    let w3 = |p: P, y: f64| -> V3 { [p.0, y, p.1] };
    let (mut meshes, mut seams) = (vec![], vec![]);
    for i in 0..k {
        let (s0, s1) = (tan(i) + db[i], tan(i) + clen(i) - da[i + 1]);
        let ring = geom::rect(s0, 0.0, s1 - s0, w);
        let mut tools = vec![];
        for &(j, tag) in live {
            if txt(j, "kind") == "rib" || ids.iter().position(|x| *x == txt(j, "on")).unwrap_or(0) != i { continue; }
            for tl in expand(&mut o.c, j, tag, (lens[i] / 2.0, w / 2.0))? {
                let b = geom::bbox(&tl.ring);
                let grow = if tl.kind == "hole" { tl.f.get(&o.c, "chamfer", 0.0)? + spec(txt(j, "spec")).map(|s| if matches!(txt(j, "head"), "" | "none") { 0.0 } else { s[4] / 2.0 - tl.d / 2.0 }).unwrap_or(0.0) } else { 0.0 };
                if (i > 0 && b[0] - grow < s0 + 0.1) || (i + 1 < k && b[2] + grow > s1 - 0.1) { return tl.f.err(&format!("伸进了转角区，请放在 {} 的 x={} 到 {} 之间", ids[i], fmt(s0 + 0.1), fmt(s1 - 0.1))); }
                if tl.kind == "boss" && tl.depth > t * 6.0 { return tl.f.err("支架上的凸台太高"); }
                tools.push(tl);
            }
        }
        let mut ops = vec![Op::add(vec![ring.clone()], 0.0, t)];
        let zr = apply(&mut o.c, t, None, &tools, &mut ops)?;
        let mut face = face_of(ids[i], &format!("第 {} 块翼板", i + 1), geom::rect(0.0, 0.0, lens[i], w));
        face.span = (s0, s1);
        dcheck(&mut o.c, &face, &tools, &zr);
        inst(&mut o.insts, ids[i], &tools);
        o.faces.push(face);
        let mut m = solid::build(&ops)?;
        let off = tan(i);
        m.map(|[x, y, z]| w3(side(i, x - off, z - h), y));
        meshes.push(m);
    }
    for j in 1..k {
        let (a, b) = (j - 1, j);
        let sg = bend[j].signum();
        let (p, q) = (clen(a) - da[j], db[j]);
        // 转角处两侧轮廓的交点
        let mit = |off: f64| { let bis = geom::unit(add(left(dir[a]), left(dir[b]))); add(node[j], mul(bis, off / (bend[j] / 2.0).cos())) };
        let (pin, pout) = (side(a, p, -h * sg), side(a, p, h * sg));
        let (qin, qout) = (side(b, q, -h * sg), side(b, q, h * sg));
        let ci = mit(h * sg);
        let (ua, ub) = (mul(dir[a], -1.0), dir[b]);
        let mut base = vec![pin, mit(-h * sg), qin, qout];
        let tri = |l1: f64, l2: f64| geom::ccw(vec![ci, add(ci, mul(ua, l1)), add(ci, mul(ub, l2))]);
        if g > 0.0 { base.extend([add(ci, mul(ub, g)), add(ci, mul(ua, g))]); } else { base.push(ci); }
        base.push(pout);
        let mut ops = vec![Op::add(vec![geom::ccw(base)], 0.0, w)];
        for r in &ribs[j] { ops.push(Op { tag: r.4, ..Op::add(vec![tri(r.2, r.3)], r.0, r.1) }); }
        // 局部 (x,z,y) 是左手系，交换后翻转三角形
        let mut m = solid::build(&ops)?;
        m.map(|[x, z, y]| [x, y, z]);
        for tr in &mut m.tri { tr.swap(1, 2); }
        meshes.push(m);
        for (u, v) in [(pin, pout), (qin, qout)] { seams.push(Seam { q: [w3(u, 0.0), w3(u, w), w3(v, w), w3(v, 0.0)] }); }
    }
    solid::stitch(meshes, &seams)
}

pub fn examples() -> Vec<(&'static str, J)> {
    let ex: [(&str, &str); 5] = [
        ("四孔安装板", r#"{"name":"四孔安装板","params":[{"name":"板宽","v":"80","show":true},{"name":"板高","v":"50","show":true},{"name":"边距","v":"8","show":true}],
            "body":{"kind":"plate","shape":"rect","w":"板宽","h":"板高","t":"5","r":"5"},
            "features":[{"id":"f1","kind":"hole","x":"边距","y":"边距","spec":"M4","mirror":"xy"},{"id":"f2","kind":"hole","x":"板宽/2","y":"板高/2","d":"22"}]}"#),
        ("法兰盘", r#"{"name":"法兰盘","params":[{"name":"外径","v":"70","show":true}],"body":{"kind":"plate","shape":"circle","d":"外径","t":"6","edge":"1"},
            "features":[{"id":"f1","kind":"boss","shape":"circle","x":"外径/2","y":"外径/2","d":"32","rise":"10"},{"id":"f2","kind":"hole","x":"外径/2","y":"外径/2","d":"20"},
            {"id":"f3","kind":"hole","x":"外径-9","y":"外径/2","spec":"M5","head":"sink","n":"4"}]}"#),
        ("带槽垫块", r#"{"name":"带槽垫块","body":{"kind":"plate","shape":"rect","w":"70","h":"40","t":"10","r":"4"},
            "features":[{"id":"f1","kind":"cut","shape":"rect","x":"35","y":"20","w":"30","h":"20","r":"3","depth":"4"},{"id":"f2","kind":"slot","x":"10","y":"20","l":"20","spec":"M5","angle":"90","mirror":"x"}]}"#),
        ("轴套", r#"{"name":"轴套","params":[{"name":"孔径","v":"12","show":true}],"body":{"kind":"turned","bore":"孔径","segs":[{"id":"s1","len":"6","d":"40"},{"id":"s2","len":"4","d":"30","d2":"22"},{"id":"s3","len":"20","d":"22"}]},
            "features":[{"id":"f1","kind":"groove","at":"22","w":"3","depth":"1.5"},{"id":"f2","kind":"hole","x":"17.5","y":"0","spec":"M2.5","n":"3"}]}"#),
        ("L 形支架", r#"{"name":"L 形支架","params":[{"name":"宽度","v":"30","show":true}],"body":{"kind":"bracket","w":"宽度","t":"4","gusset":"3","flanges":[{"id":"k1","len":"50","bend":"90"},{"id":"k2","len":"45"}]},
            "features":[{"id":"f1","kind":"rib","on":"k1","y":"1.5","w":"3","len":"20"},{"id":"f4","kind":"rib","on":"k1","y":"宽度-1.5","w":"3","len":"20"},
            {"id":"f2","kind":"hole","x":"13","y":"宽度/2","on":"k1","spec":"M4","head":"sink"},{"id":"f3","kind":"slot","on":"k2","x":"34","y":"宽度/2","l":"12","spec":"M4"}]}"#),
    ];
    ex.iter().map(|(nm, t)| { let mut j = json::parse(t).unwrap(); set(&mut j, "version", n(1.0)); set(&mut j, "calibrated", J::Bool(true));
        set(&mut j, "printer", json::parse(r#"{"nozzle":0.4,"fit":0.2,"bed":[220,220,250],"orient":"auto"}"#).unwrap()); (*nm, j) }).collect()
}
