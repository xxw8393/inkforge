//! draft: 手绘笔迹 → 草图底稿 → 解释单 → 命令批次 → 偏离检查。

pub mod compile;
pub mod constrain;
pub mod offline;
pub mod numbers;
mod check;
mod terrain;
mod cands;

pub use compile::{run, seed, Check, Opts, Outcome};
pub use offline::run_offline;

use geom_snap::fit::{self, diag, Fit, Shape, P};
use ink_core::json::{self, J};
use ink_core::{Point, Stroke, Tool};

pub const SUMMARY_BUDGET: usize = 12000;

#[derive(Clone, Debug, PartialEq)]
pub struct Prim {
    pub id: String,
    pub fit: Fit,
    pub sources: Vec<u64>,
    pub raw: Vec<P>,
    pub bbox: [f64; 4],
}

#[derive(Clone, Debug, PartialEq)]
pub struct Group { pub id: String, pub prims: Vec<usize>, pub bbox: [f64; 4] }

#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub id: String,
    pub kind: String,
    pub a: String,
    pub b: String,
    pub extra: String,
    /// 相对偏差，越小越可信
    pub dev: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Draft {
    pub viewport: [f64; 4],
    pub strokes: Vec<(u64, Vec<(f64, f64, u64)>)>,
    pub prims: Vec<Prim>,
    pub groups: Vec<Group>,
    pub candidates: Vec<Candidate>,
    pub dropped: Vec<u64>,
}

pub(crate) fn n1(x: f64) -> String { let v = (x * 10.0).round() / 10.0; format!("{}", if v == 0.0 { 0.0 } else { v }) }
pub(crate) fn n2(x: f64) -> f64 { (x * 100.0).round() / 100.0 + 0.0 }
pub(crate) fn w(b: [f64; 4]) -> f64 { b[2] - b[0] }
pub(crate) fn h(b: [f64; 4]) -> f64 { b[3] - b[1] }
pub(crate) fn ctr(b: [f64; 4]) -> P { ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0) }
pub(crate) fn obj(kv: Vec<(&str, J)>) -> J { J::Obj(kv.into_iter().map(|(k, v)| (k.to_string(), v)).collect()) }
pub(crate) fn s(x: &str) -> J { J::Str(x.into()) }
pub(crate) fn num(x: f64) -> J { J::Num((x * 1e4).round() / 1e4) }
pub(crate) fn pj(p: P) -> J { J::Arr(vec![num(p.0), num(p.1)]) }
pub(crate) fn bj(b: [f64; 4]) -> J { J::Arr(b.iter().map(|&x| num(x)).collect()) }
pub(crate) fn get_s<'a>(j: &'a J, k: &str) -> Option<&'a str> { j.get(k).and_then(|x| x.str()).filter(|x| !x.trim().is_empty()) }
pub(crate) fn get_n(j: &J, k: &str) -> Option<f64> { match j.get(k)? { J::Num(n) => Some(*n), J::Str(t) => t.trim().parse().ok(), _ => None }.filter(|n: &f64| n.is_finite()) }
pub(crate) fn get_a<'a>(j: &'a J, k: &str) -> &'a [J] { j.get(k).and_then(|x| x.arr()).unwrap_or(&[]) }
pub(crate) fn put(j: &mut J, k: &str, v: J) {
    if let J::Obj(o) = j { if let Some(e) = o.iter_mut().find(|e| e.0 == k) { e.1 = v } else { o.push((k.into(), v)) } }
}
pub(crate) fn drop_key(j: &mut J, k: &str) { if let J::Obj(o) = j { o.retain(|e| e.0 != k) } }

impl Draft {
    pub fn parse(text: &str) -> Result<Draft, String> {
        let root = json::parse(text)?;
        let arr = root.get("strokes").and_then(|j| j.arr()).ok_or("缺 strokes")?;
        let mut strokes = vec![];
        let mut seen = std::collections::HashSet::new();
        for (k, st) in arr.iter().enumerate() {
            if get_s(st, "tool").is_some_and(|t| t.eq_ignore_ascii_case("eraser")) { continue; }
            let pts: Vec<Point> = get_a(st, "points").iter().filter_map(|p| {
                let (x, y) = (get_n(p, "x")?, get_n(p, "y")?);
                Some(Point::new(x, y, get_n(p, "t").unwrap_or(0.0).max(0.0) as u64, get_n(p, "pressure").unwrap_or(0.5) as f32))
            }).collect();
            let mut id = get_n(st, "id").map(|n| n as u64).unwrap_or(k as u64 + 1);
            while !seen.insert(id) { id += 100000; }
            strokes.push(Stroke { id, points: pts, tool: Tool::Pen });
        }
        let vp: Vec<f64> = get_a(&root, "viewport").iter().filter_map(|x| x.num()).collect();
        let vp = (vp.len() == 4 && vp[2] > vp[0] && vp[3] > vp[1]).then(|| [vp[0], vp[1], vp[2], vp[3]]);
        Draft::build(&strokes, vp)
    }

    pub fn build(strokes: &[Stroke], viewport: Option<[f64; 4]>) -> Result<Draft, String> {
        let input: Vec<(u64, Vec<P>)> = strokes.iter().map(|s| (s.id, s.points.iter().map(|p| (p.x, p.y)).collect())).collect();
        let all: Vec<P> = input.iter().flat_map(|s| s.1.iter().copied()).collect();
        if all.len() < 2 { return Err("没有有效笔画".into()); }
        let bb = fit::bbox(&all);
        let frame = match viewport {
            Some(v) => fit::union(v, bb),
            None => { let m = 0.06 * diag(bb).max(10.0); [bb[0] - m, bb[1] - m, bb[2] + m, bb[3] + m] }
        };
        let pieces = fit::assemble(&input, 0.008 * diag(frame));
        if pieces.is_empty() { return Err("没有有效笔画".into()); }
        if pieces.len() > 200 { return Err(format!("草图有 {} 个图元，超过上限 200，请精简笔迹", pieces.len())); }
        let used: std::collections::HashSet<u64> = pieces.iter().flat_map(|p| p.sources.iter().copied()).collect();
        let dropped = strokes.iter().map(|s| s.id).filter(|i| !used.contains(i)).collect();
        let span = |ids: &[u64]| {
            let ts = strokes.iter().filter(|s| ids.contains(&s.id)).flat_map(|s| s.points.iter().map(|p| p.t));
            ts.fold((u64::MAX, 0), |(a, b), t| (a.min(t), b.max(t)))
        };
        let prims: Vec<Prim> = pieces.into_iter().enumerate().map(|(i, p)| Prim {
            id: format!("p{}", i + 1), bbox: p.fit.shape.bbox(), fit: p.fit, sources: p.sources, raw: fit::resample(&p.raw, 64),
        }).collect();
        let items: Vec<grouping::cluster::Item> = prims.iter().map(|p| {
            let (t0, t1) = span(&p.sources);
            let o = p.fit.shape.outline();
            let path = if o.len() > 40 { fit::resample(&o, 40) } else { o };
            grouping::cluster::Item { path, closed: p.fit.shape.closed(), t0, t1 }
        }).collect();
        let groups = grouping::cluster::cluster(&items).into_iter().enumerate().map(|(i, g)| Group {
            id: format!("g{}", i + 1), bbox: g.iter().map(|&k| prims[k].bbox).reduce(fit::union).unwrap(), prims: g,
        }).collect();
        let mut d = Draft {
            viewport: frame, prims, groups, candidates: vec![], dropped,
            strokes: strokes.iter().filter(|s| !s.points.is_empty()).map(|s| (s.id, s.points.iter().map(|p| (p.x, p.y, p.t)).collect())).collect(),
        };
        d.candidates = cands::find(&d);
        Ok(d)
    }

    /// gN / pN → 图元下标
    pub fn select(&self, id: &str) -> Result<Vec<usize>, String> {
        if let Some(g) = self.groups.iter().find(|g| g.id == id) { return Ok(g.prims.clone()); }
        if let Some(i) = self.prims.iter().position(|p| p.id == id) { return Ok(vec![i]); }
        // 模型常把图元写成 g1.p2
        if let Some((g, p)) = id.split_once(['.', ':']) {
            if let (Some(g), Some(i)) = (self.groups.iter().find(|x| x.id == g), self.prims.iter().position(|x| x.id == p)) { if g.prims.contains(&i) { return Ok(vec![i]); } }
        }
        Err(format!("底稿里没有编号 {}（组 g1–g{}，图元 p1–p{}）", id, self.groups.len(), self.prims.len()))
    }
    pub fn bounds(&self, ids: &[usize]) -> [f64; 4] { ids.iter().map(|&i| self.prims[i].bbox).reduce(fit::union).unwrap_or_default() }

    pub fn to_json(&self) -> String {
        let shape = |sh: &Shape| {
            let mut j = obj(vec![("kind", s(sh.kind())), ("closed", J::Bool(sh.closed()))]);
            let list = |v: &[P]| J::Arr(v.iter().map(|&p| pj(p)).collect());
            match sh {
                Shape::Ellipse { c, a, b, rot } => { put(&mut j, "c", pj(*c)); put(&mut j, "a", num(*a)); put(&mut j, "b", num(*b)); put(&mut j, "rot", num(*rot)); }
                Shape::Arc { c, r, start, sweep } => { put(&mut j, "c", pj(*c)); put(&mut j, "r", num(*r)); put(&mut j, "start", num(*start)); put(&mut j, "sweep", num(*sweep)); }
                Shape::Curve { v, .. } => put(&mut j, "points", list(v)),
                o => put(&mut j, "points", list(&o.vertices().unwrap())),
            }
            j
        };
        let ids = |v: &[u64]| J::Arr(v.iter().map(|&i| J::Num(i as f64)).collect());
        let prims = J::Arr(self.prims.iter().map(|p| {
            let mut j = obj(vec![("id", s(&p.id)), ("shape", shape(&p.fit.shape)), ("bbox", bj(p.bbox)), ("confidence", num(p.fit.confidence)), ("sources", ids(&p.sources))]);
            if let Some(a) = &p.fit.alt { put(&mut j, "alt", shape(a)); }
            j
        }).collect());
        let groups = J::Arr(self.groups.iter().map(|g| obj(vec![("id", s(&g.id)), ("bbox", bj(g.bbox)),
            ("prims", J::Arr(g.prims.iter().map(|&i| s(&self.prims[i].id)).collect()))])).collect());
        let cs = J::Arr(self.candidates.iter().map(|c| {
            obj(vec![("id", s(&c.id)), ("relation", cands::relation(c)), ("dev", num(c.dev))])
        }).collect());
        obj(vec![("version", s("inkforge-draft-v1")), ("viewport", bj(self.viewport)), ("groups", groups), ("prims", prims), ("candidates", cs), ("dropped", ids(&self.dropped))]).dump()
    }

    /// 给模型的紧凑摘要；超预算时逐级压缩并返回说明。
    pub fn summary(&self) -> (String, Option<String>) {
        let levels = [(12, 60, true), (6, 30, true), (4, 15, false), (0, 8, false)];
        let bx = |b: [f64; 4]| format!("[{},{},{},{}]", b[0].round(), b[1].round(), b[2].round(), b[3].round());
        for (lv, &(k, nc, terse_off)) in levels.iter().enumerate() {
            let mut o = format!("画布 {}（x 向右，y 向下）\n", bx(self.viewport));
            for g in &self.groups {
                o += &format!("{} 范围{}\n", g.id, bx(g.bbox));
                for &i in &g.prims { o += &format!("  {}\n", describe(&self.prims[i], g.bbox, k, terse_off)); }
            }
            for c in self.candidates.iter().take(nc) { o += &format!("{} {}\n", c.id, cands::relation(c).dump()); }
            if o.len() <= SUMMARY_BUDGET {
                return (o, (lv > 0).then(|| format!("摘要超出预算，已压缩：曲线关键点 ≤{}，候选关系 {}/{}", k, nc.min(self.candidates.len()), self.candidates.len())));
            }
        }
        let mut o = format!("画布 {}（x 向右，y 向下）\n", bx(self.viewport));
        let mut shown = 0;
        for g in &self.groups {
            let kinds: Vec<&str> = g.prims.iter().take(4).map(|&i| self.prims[i].fit.shape.kind()).collect();
            let line = format!("{} 范围{} [{}]\n", g.id, bx(g.bbox), kinds.join(","));
            if o.len() + line.len() > SUMMARY_BUDGET { break; }
            o += &line; shown += 1;
        }
        (o, Some(format!("摘要超出预算，只列出组 {}/{}，候选关系全部省略", shown, self.groups.len())))
    }

    pub fn preview_svg(&self) -> String {
        let v = self.viewport;
        let f = diag(v) / 70.0;
        let colors = ["#2563eb", "#dc2626", "#059669", "#9333ea", "#d97706", "#0891b2", "#be185d"];
        let mut o = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="{} {} {} {}" font-family="sans-serif"><rect x="{}" y="{}" width="{}" height="{}" fill="white"/>"#, v[0], v[1], w(v), h(v), v[0], v[1], w(v), h(v));
        let line = |p: &[P]| p.iter().map(|q| format!("{},{}", n1(q.0), n1(q.1))).collect::<Vec<_>>().join(" ");
        for (_, st) in &self.strokes {
            let p: Vec<P> = st.iter().map(|q| (q.0, q.1)).collect();
            o += &format!(r##"<polyline points="{}" fill="none" stroke="#cbd5e1" stroke-width="{}"/>"##, line(&p), n1(f * 0.4));
        }
        for (gi, g) in self.groups.iter().enumerate() {
            let c = colors[gi % colors.len()];
            let m = f * 0.4;
            o += &format!(r#"<rect x="{}" y="{}" width="{}" height="{}" fill="none" stroke="{}" stroke-dasharray="{} {}"/>"#, g.bbox[0] - m, g.bbox[1] - m, w(g.bbox) + 2.0 * m, h(g.bbox) + 2.0 * m, c, n1(f * 0.4), n1(f * 0.3));
            o += &format!(r#"<text x="{}" y="{}" font-size="{}" font-weight="bold" fill="{}">{}</text>"#, n1(g.bbox[0]), n1((g.bbox[1] - f * 0.7).max(v[1] + f)), n1(f * 1.2), c, g.id);
            for &i in &g.prims {
                let p = &self.prims[i];
                let out = p.fit.shape.outline();
                o += &format!(r#"<polyline points="{}" fill="none" stroke="{}" stroke-width="{}"/>"#, line(&out), c, n1(f * 0.15));
                let at = out[out.len() / 8];
                o += &format!(r##"<text x="{}" y="{}" font-size="{}" fill="#334155" stroke="white" stroke-width="{}" paint-order="stroke">{} {}</text>"##,
                    n1(at.0 + f * 0.3), n1((at.1 + f).min(v[3] - 2.0)), n1(f * 0.8), n1(f * 0.2), p.id, p.fit.shape.kind());
            }
        }
        o + "</svg>"
    }
}

fn describe(p: &Prim, g: [f64; 4], k: usize, full: bool) -> String {
    let xy = |q: P| format!("({},{})", q.0.round(), q.1.round());
    let uv = |q: P| format!("({:.2},{:.2})", (q.0 - g[0]) / w(g).max(1e-9), (q.1 - g[1]) / h(g).max(1e-9));
    let b = p.bbox;
    let body = match &p.fit.shape {
        Shape::Line { a, b } => format!("{}→{}", xy(*a), xy(*b)),
        Shape::Ellipse { c, a, b, rot } if a != b => format!("心{} 半轴{},{} 转{}°", xy(*c), a.round(), b.round(), rot.to_degrees().round() + 0.0),
        Shape::Ellipse { c, a, .. } => format!("心{} r{}", xy(*c), a.round()),
        Shape::Arc { c, r, start, sweep } => format!("心{} r{} {}°起扫{}°", xy(*c), r.round(), start.to_degrees().round(), sweep.to_degrees().round()),
        Shape::Rect { v } => {
            let e = fit::sub(v[1], v[0]);
            format!("[{},{},{},{}]{}", b[0].round(), b[1].round(), b[2].round(), b[3].round(), if e.1.abs() > 1e-6 { format!(" 转{}°", e.1.atan2(e.0).to_degrees().round()) } else { String::new() })
        }
        Shape::Curve { v, closed } => {
            let pts: Vec<String> = if k == 0 { vec![] } else {
                let mut path = v.clone(); if *closed { path.push(v[0]); }
                let mut r = if v.len() <= k { v.clone() } else { fit::resample(&path, k + *closed as usize) };
                if *closed && v.len() > k { r.pop(); }
                r.into_iter().map(uv).collect()
            };
            format!("{} {}", if *closed { "闭合" } else { "开放" }, if pts.is_empty() { format!("[{},{},{},{}]", b[0].round(), b[1].round(), b[2].round(), b[3].round()) } else { format!("uv {}", pts.join("")) })
        }
        o => { let v = o.vertices().unwrap(); if k == 0 { format!("[{},{},{},{}]", b[0].round(), b[1].round(), b[2].round(), b[3].round()) } else { v.iter().map(|&q| xy(q)).collect::<Vec<_>>().join("→") } }
    };
    let mut t = format!("{} {} {}", p.id, p.fit.shape.kind(), body);
    if full {
        t += &format!(" 置信{:.1}", p.fit.confidence);
        if let Some(a) = &p.fit.alt { if a.kind() != "curve" { t += &format!(" 备选{}", a.kind()); } }
    }
    t
}
