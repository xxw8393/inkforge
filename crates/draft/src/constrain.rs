//! 编译期的点线约束与尺寸标定。

use crate::*;
use geom_snap::fit::{dist, sub};
use kernels::solver::{self, Constraint as C, SketchState};
use std::collections::BTreeMap;

pub(crate) const KINDS: [&str; 7] = ["horizontal", "vertical", "parallel", "perpendicular", "equal_length", "coincident", "length"];

/// 当前参与编译的可改几何，键为图元下标
pub(crate) struct Geo<'a> {
    pub d: &'a Draft,
    pub shapes: BTreeMap<usize, Shape>,
    pub names: Vec<(String, Vec<usize>)>,
}

impl Geo<'_> {
    /// "p3" / "p3.e2" / "名字" / "名字.e2" → (图元, 边)
    pub fn edge_ref(&self, r: &str) -> Result<(usize, usize), String> {
        let (base, e) = match r.rsplit_once(".e") { Some((b, n)) if n.parse::<usize>().is_ok() => (b, Some(n.parse::<usize>().unwrap())), _ => (r, None) };
        let ids = match self.names.iter().find(|n| n.0 == base) { Some(n) => n.1.clone(), None => self.d.select(base)? };
        if ids.len() != 1 { return Err(format!("{} 含多个图元，请改用具体图元编号如 {}", r, self.d.prims[ids[0]].id)); }
        let i = ids[0];
        let sh = self.shapes.get(&i).ok_or(format!("{} 所属图元不是 keep，点线约束和尺寸只作用于保留的几何", r))?;
        let n = sh.edges().len();
        match e {
            Some(k) if k >= 1 && k <= n => Ok((i, k - 1)),
            Some(_) => Err(format!("{} 不存在：该图元共 {} 条直边", r, n)),
            None if matches!(sh, Shape::Line { .. }) => Ok((i, 0)),
            None => Err(format!("{} 是 {}，请指明一条边{}.e1{}", r, sh.kind(), base, if n > 0 { format!("–{}.e{}", base, n) } else { String::new() })),
        }
    }
}

/// 量一个尺寸（像素）
pub(crate) fn measure(sh: &Shape, dim: &str) -> Result<f64, String> {
    let b = sh.bbox();
    let v = match (dim, sh) {
        ("w", Shape::Rect { v }) => { let (x, y) = (sub(v[1], v[0]), sub(v[2], v[1])); let l = |q: P| q.0.hypot(q.1); if x.0.abs() / l(x) >= y.0.abs() / l(y) { l(x) } else { l(y) } }
        ("h", Shape::Rect { v }) => { let (x, y) = (sub(v[1], v[0]), sub(v[2], v[1])); let l = |q: P| q.0.hypot(q.1); if x.0.abs() / l(x) >= y.0.abs() / l(y) { l(y) } else { l(x) } }
        ("w", _) => w(b),
        ("h", _) => h(b),
        ("d", Shape::Ellipse { a, .. }) => 2.0 * a,
        ("r", Shape::Ellipse { a, .. }) => *a,
        ("d", Shape::Arc { r, .. }) => 2.0 * r,
        ("r", Shape::Arc { r, .. }) => *r,
        ("len", Shape::Line { a, b }) => dist(*a, *b),
        _ => return Err(format!("{} 没有尺寸 {}（可用 w/h，圆和弧用 d/r，直线和边用 len）", sh.kind(), dim)),
    };
    if v < 1e-6 { Err(format!("该{}的 {} 为 0，不能作为尺寸", sh.kind(), dim)) } else { Ok(v) }
}

pub(crate) fn resize(sh: &Shape, dim: &str, target: f64) -> Result<Shape, String> {
    let k = target / measure(sh, dim)?;
    let c = ctr(sh.bbox());
    if let Shape::Rect { v } = sh {
        let x = sub(v[1], v[0]); let y = sub(v[2], v[1]);
        let (lx, ly) = (x.0.hypot(x.1), y.0.hypot(y.1));
        let (ux, uy) = (fit::mul(x, 1.0 / lx), fit::mul(y, 1.0 / ly));
        let first_is_w = ux.0.abs() >= uy.0.abs();
        let axis = if (dim == "w") == first_is_w { ux } else { uy };
        let m = |p: P| { let q = sub(p, c); let t = q.0 * axis.0 + q.1 * axis.1; fit::add(p, fit::mul(axis, t * (k - 1.0))) };
        return Ok(Shape::Rect { v: v.map(m) });
    }
    match (dim, sh) {
        ("w" | "h", Shape::Ellipse { c: o, a, b, rot }) if a != b => {
            let horizontal = rot.sin().abs() < 1e-6;
            if !horizontal && rot.cos().abs() > 1e-6 {
                if (k - 1.0).abs() > 1e-6 { return Err("斜放的椭圆不能单独改宽或高，请改用 d 或 r".into()); }
                return Ok(sh.clone());
            }
            let (a, b) = if (dim == "w") == horizontal { (a * k, *b) } else { (*a, b * k) };
            return Ok(Shape::Ellipse { c: *o, a, b, rot: *rot });
        }
        ("w" | "h", Shape::Ellipse { .. } | Shape::Arc { .. }) => return Ok(sh.scaled(c, k, k)),
        _ => {}
    }
    Ok(match dim { "w" => sh.scaled(c, k, 1.0), "h" => sh.scaled(c, 1.0, k), _ => sh.scaled(c, k, k) })
}

/// 矩形的一条边对应宽还是高
pub(crate) fn rect_axis(sh: &Shape, e: usize) -> Option<&'static str> {
    if !matches!(sh, Shape::Rect { .. }) { return None; }
    let len = |k: usize| { let (a, b) = sh.edges()[k % 4]; (a.0 - b.0).abs() / dist(a, b) };
    Some(if len(e) >= len(e + 1) { "w" } else { "h" })
}

/// 约束里的 length 已换算成像素。Rect 保持刚体。
pub(crate) fn apply(g: &mut Geo, rels: &[J]) -> Result<Vec<usize>, String> {
    if rels.is_empty() { return Ok(vec![]); }
    let mut st = SketchState::new(vec![]);
    let mut base: BTreeMap<usize, usize> = BTreeMap::new();
    let mut take = |st: &mut SketchState, i: usize| -> Result<usize, String> {
        if let Some(&b) = base.get(&i) { return Ok(b); }
        let sh = &g.shapes[&i];
        let v = sh.vertices().ok_or(format!("{} 不是直边图元", g.d.prims[i].id))?;
        let b = st.pts.len();
        for p in v { st.pts.push(p); st.fixed.push(matches!(sh, Shape::Rect { .. })); }
        base.insert(i, b);
        Ok(b)
    };
    let mut cs = vec![];
    let mut soft = vec![];
    let mut sized = vec![];
    for r in rels {
        let kind = get_s(r, "rel").unwrap();
        let a = get_s(r, "a").ok_or(format!("{} 缺 a", kind))?;
        let b = || get_s(r, "b").ok_or(format!("{} 缺 b", kind));
        if kind == "coincident" {
            let mut end = |name: &str, key: &str, st: &mut SketchState| -> Result<(usize, usize), String> {
                let ids = match g.names.iter().find(|n| n.0 == name) { Some(n) => n.1.clone(), None => g.d.select(name)? };
                let i = ids[0];
                let sh = g.shapes.get(&i).ok_or(format!("{} 不是 keep", name))?;
                let o = take(st, i)?;
                let n = sh.vertices().unwrap().len();
                Ok((o, match get_s(r, key) { Some("start") => 0, Some("end") => n - 1, Some(x) => return Err(format!("coincident 的 {} 应为 start/end，收到 {}", key, x)), None => usize::MAX }))
            };
            let (pa, mut ia) = end(a, "a_end", &mut st)?;
            let (pb, mut ib) = end(b()?, "b_end", &mut st)?;
            let cnt = |name: &str| { let ids = match g.names.iter().find(|n| n.0 == name) { Some(n) => n.1.clone(), None => g.d.select(name).unwrap() }; g.shapes[&ids[0]].vertices().unwrap().len() };
            if ia == usize::MAX || ib == usize::MAX {
                let ca = if ia == usize::MAX { vec![0, cnt(a) - 1] } else { vec![ia] };
                let cb = if ib == usize::MAX { vec![0, cnt(b()?) - 1] } else { vec![ib] };
                let best = ca.iter().flat_map(|&x| cb.iter().map(move |&y| (x, y))).min_by(|x, y| dist(st.pts[pa + x.0], st.pts[pb + x.1]).total_cmp(&dist(st.pts[pa + y.0], st.pts[pb + y.1]))).unwrap();
                (ia, ib) = best;
            }
            cs.push(C::Coincident { a: pa + ia, b: pb + ib });
            continue;
        }
        let mut edge = |name: &str, st: &mut SketchState| -> Result<(usize, usize), String> {
            let (i, e) = g.edge_ref(name)?;
            let o = take(st, i)?;
            let n = g.shapes[&i].vertices().unwrap().len();
            Ok((o + e, o + (e + 1) % n))
        };
        let (p, q) = edge(a, &mut st)?;
        match kind {
            "horizontal" => { cs.push(C::Horizontal { a: p, b: q }); soft.push((p, q)); }
            "vertical" => { cs.push(C::Vertical { a: p, b: q }); soft.push((p, q)); }
            "length" => { cs.push(C::Distance { a: p, b: q, d: get_n(r, "value").filter(|v| *v > 0.0).ok_or("length 需要正的 value")? }); sized.push((p, q)); }
            _ => {
                let (u, v) = edge(b()?, &mut st)?;
                cs.push(match kind {
                    "parallel" => { soft.extend([(p, q), (u, v)]); C::Parallel { a: p, b: q, c: u, d: v } }
                    "perpendicular" => { soft.extend([(p, q), (u, v)]); C::Perpendicular { a: p, b: q, c: u, d: v } }
                    _ => { sized.extend([(p, q), (u, v)]); C::EqualLength { a: p, b: q, c: u, d: v } }
                });
            }
        }
    }
    // 只改方向的边保持原长，防止塌缩；闭合多边形里被连带的边原本的正交性尽量保留
    let mut keep = vec![];
    for (&i, &o) in &base {
        let sh = &g.shapes[&i];
        if matches!(sh, Shape::Rect { .. }) { continue; }
        let n = sh.vertices().unwrap().len();
        for (e, (x, y)) in sh.edges().into_iter().enumerate() {
            let (p, q) = (o + e, o + (e + 1) % n);
            let has = |v: &[(usize, usize)]| v.contains(&(p, q));
            let touched = has(&soft) || has(&sized);
            if n > 2 && !touched {
                if (x.1 - y.1).abs() < 1e-6 { keep.push(C::Horizontal { a: p, b: q }); }
                if (x.0 - y.0).abs() < 1e-6 { keep.push(C::Vertical { a: p, b: q }); }
            }
            if has(&soft) && !has(&sized) { keep.push(C::Distance { a: p, b: q, d: dist(x, y) }); }
        }
    }
    let run = |cs: &[C]| {
        let mut s2 = st.clone();
        for _ in 0..8 { if solver::solve(&mut s2, cs).rms < 1e-6 { break; } }
        s2
    };
    let worst = |s2: &SketchState| solver::residuals(s2, &cs).iter().fold(0.0f64, |m, x| m.max(x.abs()));
    let mut all = cs.clone(); all.extend(keep);
    let mut out = run(&all);
    if worst(&out) > 1e-3 { out = run(&cs); }
    if worst(&out) > 2e-3 { return Err("点线约束互相冲突，无法同时满足；请去掉其中一条".into()); }
    let touched: Vec<usize> = base.keys().copied().collect();
    for (i, o) in base {
        let n = g.shapes[&i].vertices().unwrap().len();
        let sh = g.shapes[&i].with_vertices(out.pts[o..o + n].to_vec());
        g.shapes.insert(i, sh);
    }
    Ok(touched)
}
