//! 二维轮廓工具。坐标单位毫米，外轮廓逆时针。
use std::f64::consts::{PI, TAU};
pub type P = (f64, f64);
pub type Ring = Vec<P>;

pub fn sub(a: P, b: P) -> P { (a.0 - b.0, a.1 - b.1) }
pub fn add(a: P, b: P) -> P { (a.0 + b.0, a.1 + b.1) }
pub fn mul(a: P, k: f64) -> P { (a.0 * k, a.1 * k) }
pub fn dot(a: P, b: P) -> f64 { a.0 * b.0 + a.1 * b.1 }
pub fn cross(a: P, b: P) -> f64 { a.0 * b.1 - a.1 * b.0 }
pub fn len(a: P) -> f64 { a.0.hypot(a.1) }
pub fn dist(a: P, b: P) -> f64 { len(sub(a, b)) }
pub fn unit(a: P) -> P { mul(a, 1.0 / len(a).max(1e-12)) }
pub fn left(a: P) -> P { (-a.1, a.0) }
pub fn lerp(a: P, b: P, t: f64) -> P { (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t) }
pub fn rot(a: P, t: f64) -> P { let (s, c) = t.sin_cos(); (a.0 * c - a.1 * s, a.0 * s + a.1 * c) }

pub fn area(r: &[P]) -> f64 { (0..r.len()).map(|i| cross(r[i], r[(i + 1) % r.len()])).sum::<f64>() / 2.0 }
pub fn area_of(rs: &[Ring]) -> f64 { rs.iter().map(|r| area(r)).sum() }
pub fn ccw(mut r: Ring) -> Ring { if area(&r) < 0.0 { r.reverse(); } r }
pub fn inside(p: P, r: &[P]) -> bool { geom_snap::fit::inside(p, r) }
pub fn bbox(v: &[P]) -> [f64; 4] { geom_snap::fit::bbox(v) }
pub fn edges(r: &[P]) -> impl Iterator<Item = (P, P)> + '_ { (0..r.len()).map(move |i| (r[i], r[(i + 1) % r.len()])) }

/// 弦高误差 0.02mm 所需段数
pub fn segs(r: f64) -> usize { let n = (PI / (1.0 - (0.02 / r.max(0.05)).min(1.0)).acos()).ceil() as usize; (n.clamp(16, 128) + 3) / 4 * 4 }
pub fn ngon(c: P, r: f64, n: usize, a0: f64) -> Ring { (0..n).map(|i| { let t = a0 + TAU * i as f64 / n as f64; (c.0 + r * t.cos(), c.1 + r * t.sin()) }).collect() }
pub fn circle(c: P, r: f64) -> Ring { ngon(c, r, segs(r), 0.0) }
/// 对边距离 f 的六边形
pub fn hex(c: P, f: f64) -> Ring { ngon(c, f / 3f64.sqrt(), 6, 0.0) }
pub fn rect(x: f64, y: f64, w: f64, h: f64) -> Ring { vec![(x, y), (x + w, y), (x + w, y + h), (x, y + h)] }
pub fn place(r: &[P], c: P, t: f64) -> Ring { r.iter().map(|&p| add(c, rot(p, t))).collect() }

/// 腰形槽，l 为总长
pub fn slot(c: P, l: f64, w: f64, t: f64) -> Ring {
    let (r, a) = (w / 2.0, ((l - w) / 2.0).max(0.0));
    if a < 1e-3 { return circle(c, r); }
    let n = segs(r) / 2;
    let mut o = vec![];
    for (cx, a0) in [(a, -PI / 2.0), (-a, PI / 2.0)] { for i in 0..=n { let s = a0 + PI * i as f64 / n as f64; o.push((cx + r * s.cos(), r * s.sin())); } }
    place(&o, c, t)
}

pub fn clean(r: &[P]) -> Ring {
    let mut o: Ring = vec![];
    for &p in r { if o.last().is_none_or(|q| dist(*q, p) > 2e-3) { o.push(p); } }
    while o.len() > 1 && dist(o[0], o[o.len() - 1]) <= 2e-3 { o.pop(); }
    o
}

/// 逐角倒圆或倒角；返回（轮廓，是否因边太短被缩小）
pub fn fillet(r: &[P], rad: &[f64], chamfer: bool) -> (Ring, bool) {
    let n = r.len();
    let mut cut = vec![0.0; n];
    let mut phi = vec![0.0; n];
    for i in 0..n {
        let (a, b, c) = (r[(i + n - 1) % n], r[i], r[(i + 1) % n]);
        let (u, v) = (unit(sub(a, b)), unit(sub(c, b)));
        phi[i] = dot(u, v).clamp(-1.0, 1.0).acos();
        if rad[i] > 0.0 && phi[i] > 0.02 && phi[i] < PI - 0.02 { cut[i] = if chamfer { rad[i] } else { rad[i] / (phi[i] / 2.0).tan() }; }
    }
    let mut k = vec![1.0f64; n];
    for i in 0..n { let j = (i + 1) % n; let need = cut[i] + cut[j]; let l = dist(r[i], r[j]); if need > l + 1e-9 { k[i] = k[i].min(l / need); k[j] = k[j].min(l / need); } }
    let (mut o, mut shrunk) = (vec![], false);
    for i in 0..n {
        let (a, b, c) = (r[(i + n - 1) % n], r[i], r[(i + 1) % n]);
        if cut[i] <= 0.0 { o.push(b); continue; }
        shrunk |= k[i] < 1.0 - 1e-6;
        let (u, v, d) = (unit(sub(a, b)), unit(sub(c, b)), cut[i] * k[i]);
        let (p, q) = (add(b, mul(u, d)), add(b, mul(v, d)));
        if chamfer { o.extend([p, q]); continue; }
        let rr = d * (phi[i] / 2.0).tan();
        let m = add(b, mul(unit(add(u, v)), rr / (phi[i] / 2.0).sin()));
        let sweep = PI - phi[i];
        let sgn = if cross(sub(p, m), sub(q, m)) < 0.0 { -1.0 } else { 1.0 };
        let steps = ((segs(rr) as f64 * sweep / TAU).ceil() as usize).max(2);
        for s in 0..=steps { o.push(add(m, rot(sub(p, m), sgn * sweep * s as f64 / steps as f64))); }
    }
    (clean(&o), shrunk)
}

pub fn seg_cross(a: P, b: P, c: P, d: P) -> Option<f64> {
    let (r, s) = (sub(b, a), sub(d, c));
    let den = cross(r, s);
    if den.abs() < 1e-12 { return None; }
    let (t, u) = (cross(sub(c, a), s) / den, cross(sub(c, a), r) / den);
    ((0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u)).then_some(t)
}

pub fn simple(r: &[P]) -> bool {
    let e: Vec<_> = edges(r).collect();
    let n = e.len();
    if n < 3 { return false; }
    for i in 0..n { for j in i + 2..n { if (j + 1) % n != i && seg_cross(e[i].0, e[i].1, e[j].0, e[j].1).is_some() { return false; } } }
    true
}

/// 两条闭合轮廓之间的最短距离，相交为 0
pub fn gap(a: &[P], b: &[P]) -> f64 {
    let sd = geom_snap::fit::seg_dist;
    let (ba, bb) = (bbox(a), bbox(b));
    let g = (ba[0] - bb[2]).max(bb[0] - ba[2]).max(ba[1] - bb[3]).max(bb[1] - ba[3]);
    if g > 20.0 { return g; }
    let mut m = f64::MAX;
    for (p, q) in edges(a) { for (s, t) in edges(b) {
        let lo = (p.0.min(q.0) - s.0.max(t.0)).max(s.0.min(t.0) - p.0.max(q.0)).max(p.1.min(q.1) - s.1.max(t.1)).max(s.1.min(t.1) - p.1.max(q.1));
        if lo >= m { continue; }
        if seg_cross(p, q, s, t).is_some() { return 0.0; }
        m = m.min(sd(p, s, t)).min(sd(s, p, q));
    } }
    m
}
