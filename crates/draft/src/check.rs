//! 偏离检查：成品不能离草图太远。

use crate::compile::{Target, Use};
use crate::*;
use geom_snap::fit::{dist, path_dist, resample};
use ink_core::{Document, Element};

pub const KEEP_TOL: f64 = 0.05;
pub const PLACE_SHIFT: f64 = 0.25;
pub const PLACE_SIZE: (f64, f64) = (0.7, 1.4);
pub const TRACE_MEAN: f64 = 0.03;
pub const TRACE_P95: f64 = 0.08;

#[derive(Clone, Debug, Default)]
pub struct Check {
    pub failures: Vec<String>,
    /// 提示，不判失败
    pub warnings: Vec<String>,
    pub relaxed: Vec<String>,
    pub unmentioned: Vec<String>,
    /// 意图里提到却没画出来的模板
    pub missed: Vec<String>,
    pub coverage: f64,
    /// 0–100：偏离、覆盖率、意图命中
    pub score: f64,
}

impl Check {
    pub fn ok(&self) -> bool { self.failures.is_empty() }
}

fn bx(e: &Element) -> [f64; 4] { let b = commands::compose::visual_bbox(e); [b.min_x, b.min_y, b.max_x, b.max_y] }

fn path_of(e: &Element) -> Vec<P> {
    let ring = |v: &[P]| { let mut o = v.to_vec(); o.push(v[0]); o };
    match e {
        Element::Line { from, to } => vec![*from, *to],
        Element::Rect { corners } => ring(corners),
        Element::Triangle { vertices } => ring(vertices),
        Element::Polyline { points } => points.clone(),
        Element::Ellipse { center, semi_major, semi_minor, rotation } => Shape::Ellipse { c: *center, a: *semi_major, b: *semi_minor, rot: *rotation }.outline(),
        Element::CubicPath { d, .. } => fit::flatten(d),
        _ => vec![],
    }
}

/// 最大位移：拓扑相同逐点比，否则双向距离
fn max_shift(a: &[P], b: &[P]) -> f64 {
    if a.len() == b.len() { return a.iter().zip(b).map(|(p, q)| dist(*p, *q)).fold(0.0, f64::max); }
    let one = |x: &[P], y: &[P]| resample(x, 64).into_iter().map(|p| path_dist(p, y)).fold(0.0, f64::max);
    one(a, b).max(one(b, a))
}

fn nearest(p: P, set: &[Vec<P>]) -> f64 { set.iter().map(|v| path_dist(p, v)).fold(f64::MAX, f64::min) }

fn stats(mut v: Vec<f64>) -> (f64, f64) {
    if v.is_empty() { return (0.0, 0.0); }
    v.sort_by(|a, b| a.total_cmp(b));
    (v.iter().sum::<f64>() / v.len() as f64, v[((v.len() - 1) as f64 * 0.95).round() as usize])
}

fn remap(p: P, from: [f64; 4], to: [f64; 4]) -> P {
    let ax = |x: f64, i: usize| { let s = from[i + 2] - from[i]; if s < 1e-9 { to[i] + x - from[i] } else { to[i] + (x - from[i]) / s * (to[i + 2] - to[i]) } };
    (ax(p.0, 0), ax(p.1, 1))
}

pub(crate) fn evaluate(d: &Draft, doc: &Document, targets: &[Target], touches: &[(String, String)], bound: &[(String, String)],
                       unmentioned: Vec<String>, intent: &str) -> Check {
    let fd = diag(d.viewport);
    let mut c = Check::default();
    let mut worst_use = 0.0f64; // 容差占用累计
    let mut counted = 0usize;
    let get = |n: &str| doc.object_by_name(n).map(|i| &doc.objects[&i].element);
    let mut placed: Vec<(&Target, [f64; 4])> = vec![];

    for t in targets {
        let Some(e) = get(&t.name) else { c.failures.push(format!("{} 没有落到成品里", t.name)); continue };
        let b = bx(e);
        let ids = t.prims.iter().map(|&i| d.prims[i].id.as_str()).take(4).collect::<Vec<_>>().join("+");
        let who = if ids == t.name { ids } else { format!("{}（{}）", t.name, ids) };
        let k = if t.relax.is_some() { 2.0 } else { 1.0 };
        if let Some(r) = &t.relax { c.relaxed.push(format!("{}：{}，容差放宽到 2 倍", who, r)); }
        if let Some(r) = &t.exempt { c.relaxed.push(format!("{}：{}，不受偏离容差限制", who, r)); continue; }
        let use_: f64;
        match &t.how {
            Use::Guide => continue,
            Use::Keep(sh) => {
                let m = max_shift(&path_of(&sh.element()), &path_of(e));
                let tol = (KEEP_TOL * diag(t.seed)).max(0.01 * fd) * k;
                use_ = m / tol;
                if m > tol { c.failures.push(format!("{} 偏离原图元 {}，超过容差 {}（原框 {} → 现框 {}）", who, n1(m), n1(tol), fb(t.seed), fb(b))); }
            }
            Use::Place { grounded, want, axis_h } => {
                let anchor = |q: [f64; 4]| if *grounded { ((q[0] + q[2]) / 2.0, q[3]) } else { ctr(q) };
                let m = dist(anchor(*want), anchor(b));
                let tol = PLACE_SHIFT * diag(t.seed).max(0.06 * fd) * k;
                if m > tol { c.failures.push(format!("{} 位置偏离草图 {}，超过容差 {}", who, n1(m), n1(tol))); }
                let size = |q: [f64; 4]| if *axis_h { h(q) } else { w(q) };
                let r = size(b) / size(*want).max(1e-6);
                let (lo, hi) = (1.0 - (1.0 - PLACE_SIZE.0) * k, 1.0 + (PLACE_SIZE.1 - 1.0) * k);
                if r < lo || r > hi { c.failures.push(format!("{} 尺寸是草图的 {:.2} 倍，应在 {:.2}–{:.2} 倍之间", who, r, lo, hi)); }
                let ru = if r < 1.0 { (1.0 - r) / (1.0 - lo) } else { (r - 1.0) / (hi - 1.0) };
                use_ = (m / tol).max(ru);
            }
            Use::Trace { expect, from } => {
                let dg = diag(t.seed).max(0.06 * fd);
                let ink: Vec<Vec<P>> = t.prims.iter().map(|&i| d.prims[i].fit.shape.outline()).collect();
                let out = vec![expect.iter().map(|&p| remap(p, *from, b)).collect::<Vec<P>>()];
                let mut v: Vec<f64> = resample(&out[0], 64).into_iter().map(|p| nearest(p, &ink)).collect();
                let per = (64 / ink.len()).max(8);
                for s in &ink { v.extend(resample(s, per).into_iter().map(|p| nearest(p, &out))); }
                let (mean, p95) = stats(v);
                let (ma, pa) = (TRACE_MEAN * dg * k, TRACE_P95 * dg * k);
                use_ = (mean / ma).max(p95 / pa);
                if mean > ma || p95 > pa {
                    c.failures.push(format!("{} 轮廓偏离笔迹：平均 {}（上限 {}），95 分位 {}（上限 {}）", who, n1(mean), n1(ma), n1(p95), n1(pa)));
                }
            }
        }
        worst_use += use_.min(1.5);
        counted += 1;
        placed.push((t, b));
    }

    // 原本分开的对象不得颠倒左右、上下
    let apart = 0.01 * fd;
    let mut flips = 0;
    for i in 0..placed.len() { for j in i + 1..placed.len() {
        let ((x, xb), (y, yb)) = (placed[i], placed[j]);
        if (x.seed == xb && y.seed == yb) || bound.iter().any(|(a, b)| (a == &x.name && b == &y.name) || (a == &y.name && b == &x.name)) { continue; }
        if dist(ctr(x.seed), ctr(xb)) < apart && dist(ctr(y.seed), ctr(yb)) < apart { continue; }
        // 只比较两两在另一轴上有交叠的对象
        for (ax, word) in [(0usize, "左右"), (1, "上下")] {
            let o = 1 - ax;
            let overlap = x.seed[o + 2].min(y.seed[o + 2]) - x.seed[o].max(y.seed[o]);
            if overlap <= 0.0 { continue; }
            let (first, second) = if x.seed[ax + 2] <= y.seed[ax] { ((x, xb), (y, yb)) } else if y.seed[ax + 2] <= x.seed[ax] { ((y, yb), (x, xb)) } else { continue };
            let mid = |q: [f64; 4]| (q[ax] + q[ax + 2]) / 2.0;
            if mid(first.1) - mid(second.1) > apart && flips < 5 {
                flips += 1;
                c.failures.push(format!("{} 与 {} 的{}顺序颠倒了", first.0.name, second.0.name, word));
            }
        }
    } }

    for (a, b) in touches {
        if let (Some(x), Some(y)) = (get(a).map(bx), get(b).map(bx)) {
            let g = (x[0] - y[2]).max(y[0] - x[2]).max(0.0).hypot((x[1] - y[3]).max(y[1] - x[3]).max(0.0));
            if g > 0.05 * fd { c.failures.push(format!("{} 与 {} 本应相接，现在相距 {}", a, b, n1(g))); }
        }
    }

    let total = d.prims.len().max(1) as f64;
    c.coverage = (d.prims.len() - unmentioned.len()) as f64 / total;
    c.unmentioned = unmentioned;

    let names: Vec<String> = doc.visible_objects(ink_core::RenderPurpose::Delivery).iter().filter_map(|o| match &o.element {
        Element::SemanticInstance { label, .. } => motifs::find(label).map(|m| m.name.clone()), _ => None }).collect();
    let shown: Vec<&str> = placed.iter().flat_map(|p| [Some(p.0.name.as_str()), p.0.stands_for.as_deref()]).flatten().collect();
    let want = crate::offline::mentions(intent);
    c.missed = want.iter().filter(|m| !names.contains(m) && !shown.iter().any(|n| motifs::find(n).is_some_and(|f| &f.name == *m))).cloned().collect();
    let hit = if want.is_empty() { 1.0 } else { 1.0 - c.missed.len() as f64 / want.len() as f64 };
    let fidelity = 1.0 - (worst_use / counted.max(1) as f64).min(1.0) * 0.6;
    c.score = ((40.0 * fidelity + 35.0 * c.coverage + 25.0 * hit - 15.0 * c.failures.len() as f64).max(0.0) * 10.0).round() / 10.0;
    c
}

fn fb(b: [f64; 4]) -> String { format!("[{}]", b.map(|x| format!("{}", x.round())).join(",")) }
