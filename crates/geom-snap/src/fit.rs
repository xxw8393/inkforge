//! 面向草图底稿的形状识别：多种候选同时拟合，按误差加复杂度择优。
//! 与 `classify` 相互独立，旧的 sketch / demo 链路不受影响。

use ink_core::Element;
use std::f64::consts::{PI, TAU};

pub type P = (f64, f64);
const N: usize = 128;
const ORTHO: f64 = 7.0 * PI / 180.0;

#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    Line { a: P, b: P },
    /// a ≥ b，rot 为弧度；a == b 即圆
    Ellipse { c: P, a: f64, b: f64, rot: f64 },
    /// 扫掠角带符号（弧度）
    Arc { c: P, r: f64, start: f64, sweep: f64 },
    Rect { v: [P; 4] },
    Triangle { v: [P; 3] },
    Polygon { v: Vec<P> },
    Polyline { v: Vec<P> },
    /// 平滑关键点；closed 时不重复首点
    Curve { v: Vec<P>, closed: bool },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Fit {
    pub shape: Shape,
    /// 相对对角线的均方根误差
    pub err: f64,
    pub confidence: f64,
    pub alt: Option<Shape>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    pub fit: Fit,
    pub sources: Vec<u64>,
    /// 整理后的原始走向
    pub raw: Vec<P>,
}

pub fn sub(a: P, b: P) -> P { (a.0 - b.0, a.1 - b.1) }
pub fn add(a: P, b: P) -> P { (a.0 + b.0, a.1 + b.1) }
pub fn mul(a: P, k: f64) -> P { (a.0 * k, a.1 * k) }
pub fn dist(a: P, b: P) -> f64 { (a.0 - b.0).hypot(a.1 - b.1) }
fn dot(a: P, b: P) -> f64 { a.0 * b.0 + a.1 * b.1 }
fn cross(a: P, b: P) -> f64 { a.0 * b.1 - a.1 * b.0 }
pub fn lerp(a: P, b: P, t: f64) -> P { (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t) }
fn unit(a: P) -> P { let l = a.0.hypot(a.1).max(1e-12); (a.0 / l, a.1 / l) }

pub fn bbox(v: &[P]) -> [f64; 4] {
    let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    for &(x, y) in v { b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)]; }
    if v.is_empty() { [0.0; 4] } else { b }
}
pub fn union(a: [f64; 4], b: [f64; 4]) -> [f64; 4] { [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])] }
pub fn diag(b: [f64; 4]) -> f64 { (b[2] - b[0]).hypot(b[3] - b[1]) }
pub fn length(v: &[P]) -> f64 { v.windows(2).map(|w| dist(w[0], w[1])).sum() }

pub fn seg_dist(p: P, a: P, b: P) -> f64 {
    let d = sub(b, a);
    let l2 = dot(d, d);
    if l2 < 1e-18 { return dist(p, a); }
    dist(p, lerp(a, b, (dot(sub(p, a), d) / l2).clamp(0.0, 1.0)))
}
pub fn path_dist(p: P, v: &[P]) -> f64 {
    if v.len() == 1 { return dist(p, v[0]); }
    v.windows(2).map(|w| seg_dist(p, w[0], w[1])).fold(f64::MAX, f64::min)
}

pub fn resample(v: &[P], n: usize) -> Vec<P> {
    let total = length(v);
    if v.len() < 2 || total < 1e-12 { return v.to_vec(); }
    let step = total / (n - 1) as f64;
    let mut out = vec![v[0]];
    let (mut acc, mut i) = (0.0, 1);
    while out.len() < n - 1 && i < v.len() {
        let d = dist(v[i - 1], v[i]);
        let target = step * out.len() as f64;
        if d > 0.0 && acc + d >= target { out.push(lerp(v[i - 1], v[i], (target - acc) / d)); }
        else { acc += d; i += 1; }
    }
    out.resize(n, v[v.len() - 1]);
    out
}

pub fn dp(v: &[P], eps: f64) -> Vec<usize> {
    if v.len() < 3 { return (0..v.len()).collect(); }
    let mut keep = vec![false; v.len()];
    keep[0] = true; keep[v.len() - 1] = true;
    let mut st = vec![(0, v.len() - 1)];
    while let Some((s, e)) = st.pop() {
        let (mut best, mut at) = (0.0, s);
        for i in s + 1..e { let d = seg_dist(v[i], v[s], v[e]); if d > best { best = d; at = i; } }
        if best > eps { keep[at] = true; st.push((s, at)); st.push((at, e)); }
    }
    (0..v.len()).filter(|&i| keep[i]).collect()
}

pub fn inside(p: P, ring: &[P]) -> bool {
    let mut c = false;
    let n = ring.len();
    for i in 0..n {
        let (a, b) = (ring[i], ring[(i + 1) % n]);
        if (a.1 > p.1) != (b.1 > p.1) && p.0 < (b.0 - a.0) * (p.1 - a.1) / (b.1 - a.1) + a.0 { c = !c; }
    }
    c
}

fn area(v: &[P]) -> f64 {
    (0..v.len()).map(|i| cross(v[i], v[(i + 1) % v.len()])).sum::<f64>() / 2.0
}

fn ring(v: &[P]) -> Vec<P> { let mut o = v.to_vec(); if let Some(&f) = v.first() { o.push(f); } o }

fn ell_pt(c: P, a: f64, b: f64, rot: f64, t: f64) -> P {
    let (x, y) = (a * t.cos(), b * t.sin());
    (c.0 + x * rot.cos() - y * rot.sin(), c.1 + x * rot.sin() + y * rot.cos())
}

fn num(x: f64) -> String { let s = format!("{:.3}", x); let s = s.trim_end_matches('0').trim_end_matches('.'); if s == "-0" { "0".into() } else { s.into() } }
fn pt(p: P) -> String { format!("{} {}", num(p.0), num(p.1)) }

/// 首尾衔接的闭合平滑曲线；knots 里 sharp 的点两侧断开切线。
pub fn smooth_d(v: &[P], closed: bool, sharp: &[bool]) -> String {
    let n = v.len();
    if n == 0 { return String::new(); }
    let mut s = format!("M {}", pt(v[0]));
    let segs = if closed { n } else { n - 1 };
    let at = |i: isize| -> P { if closed { v[i.rem_euclid(n as isize) as usize] } else { v[i.clamp(0, n as isize - 1) as usize] } };
    let hard = |i: usize| sharp.get(i % n).copied().unwrap_or(false);
    for i in 0..segs {
        let k = i as isize;
        let (p1, p2) = (at(k), at(k + 1));
        if n < 3 || (hard(i) && hard((i + 1) % n) && closed && sharp.iter().all(|b| *b)) { s += &format!(" L {}", pt(p2)); continue; }
        let p0 = if hard(i) { p1 } else { at(k - 1) };
        let p3 = if hard((i + 1) % n) { p2 } else { at(k + 2) };
        // 切线长度受当前段长限制，疏密不均时不鼓包
        let l = dist(p1, p2);
        let tan = |a: P, m: P, b: P| { let d = sub(b, a); let span = (dist(a, m) + dist(m, b)).max(1e-9); mul(d, (l / span).min(1.0) / 3.0) };
        let c1 = add(p1, tan(p0, p1, p2));
        let c2 = sub(p2, tan(p1, p2, p3));
        s += &format!(" C {} {} {}", pt(c1), pt(c2), pt(p2));
    }
    if closed { s += " Z"; }
    s
}

pub fn poly_d(v: &[P], closed: bool) -> String {
    let mut s: Vec<String> = v.iter().enumerate().map(|(i, &p)| format!("{} {}", if i == 0 { "M" } else { "L" }, pt(p))).collect();
    if closed { s.push("Z".into()); }
    s.join(" ")
}

fn arc_d(c: P, r: f64, start: f64, sweep: f64) -> String {
    let n = (sweep.abs() / (PI / 2.0)).ceil().max(1.0) as usize;
    let d = sweep / n as f64;
    let k = 4.0 / 3.0 * (d / 4.0).tan() * r;
    let mut s = format!("M {}", pt(ell_pt(c, r, r, 0.0, start)));
    for i in 0..n {
        let (t0, t1) = (start + d * i as f64, start + d * (i + 1) as f64);
        let (p0, p1) = (ell_pt(c, r, r, 0.0, t0), ell_pt(c, r, r, 0.0, t1));
        let c1 = add(p0, mul((-t0.sin(), t0.cos()), k));
        let c2 = sub(p1, mul((-t1.sin(), t1.cos()), k));
        s += &format!(" C {} {} {}", pt(c1), pt(c2), pt(p1));
    }
    s
}

pub fn flatten(d: &str) -> Vec<P> {
    let segs = ink_core::flatten_path_cmds(&ink_core::parse_cubic_path(d), 8);
    let mut o: Vec<P> = segs.iter().map(|s| s.0).collect();
    if let Some(l) = segs.last() { o.push(l.1); }
    o
}

impl Shape {
    pub fn kind(&self) -> &'static str {
        match self {
            Shape::Line { .. } => "line",
            Shape::Ellipse { a, b, .. } => if a == b { "circle" } else { "ellipse" },
            Shape::Arc { .. } => "arc",
            Shape::Rect { .. } => "rect",
            Shape::Triangle { .. } => "triangle",
            Shape::Polygon { .. } => "polygon",
            Shape::Polyline { .. } => "polyline",
            Shape::Curve { .. } => "curve",
        }
    }
    pub fn closed(&self) -> bool {
        match self {
            Shape::Line { .. } | Shape::Arc { .. } | Shape::Polyline { .. } => false,
            Shape::Curve { closed, .. } => *closed,
            _ => true,
        }
    }
    /// 直边顶点
    pub fn vertices(&self) -> Option<Vec<P>> {
        match self {
            Shape::Line { a, b } => Some(vec![*a, *b]),
            Shape::Rect { v } => Some(v.to_vec()),
            Shape::Triangle { v } => Some(v.to_vec()),
            Shape::Polygon { v } | Shape::Polyline { v } => Some(v.clone()),
            _ => None,
        }
    }
    pub fn with_vertices(&self, v: Vec<P>) -> Shape {
        match self {
            Shape::Line { .. } => Shape::Line { a: v[0], b: v[1] },
            Shape::Triangle { .. } => Shape::Triangle { v: [v[0], v[1], v[2]] },
            Shape::Rect { .. } => Shape::Rect { v: [v[0], v[1], v[2], v[3]] },
            Shape::Polygon { .. } => Shape::Polygon { v },
            _ => Shape::Polyline { v },
        }
    }
    /// 围绕给定中心按轴缩放
    pub fn scaled(&self, c: P, kx: f64, ky: f64) -> Shape {
        let m = |p: P| (c.0 + (p.0 - c.0) * kx, c.1 + (p.1 - c.1) * ky);
        match self {
            Shape::Ellipse { c: o, a, b, rot } => Shape::Ellipse { c: m(*o), a: a * kx, b: b * kx, rot: *rot },
            Shape::Arc { c: o, r, start, sweep } => Shape::Arc { c: m(*o), r: r * kx, start: *start, sweep: *sweep },
            Shape::Curve { v, closed } => Shape::Curve { v: v.iter().map(|&p| m(p)).collect(), closed: *closed },
            o => o.with_vertices(o.vertices().unwrap().into_iter().map(m).collect()),
        }
    }
    pub fn edges(&self) -> Vec<(P, P)> {
        let Some(v) = self.vertices() else { return vec![] };
        let v = if self.closed() { ring(&v) } else { v };
        v.windows(2).map(|w| (w[0], w[1])).collect()
    }
    /// 折线化外形；闭合形状首尾重合
    pub fn outline(&self) -> Vec<P> {
        match self {
            Shape::Ellipse { c, a, b, rot } => (0..=64).map(|i| ell_pt(*c, *a, *b, *rot, i as f64 / 64.0 * TAU)).collect(),
            Shape::Arc { c, r, start, sweep } => (0..=32).map(|i| ell_pt(*c, *r, *r, 0.0, start + sweep * i as f64 / 32.0)).collect(),
            Shape::Curve { v, closed } => flatten(&smooth_d(v, *closed, &[])),
            s => { let v = s.vertices().unwrap(); if s.closed() { ring(&v) } else { v } }
        }
    }
    pub fn bbox(&self) -> [f64; 4] { bbox(&self.outline()) }
    pub fn element(&self) -> Element {
        match self {
            Shape::Line { a, b } => Element::Line { from: *a, to: *b },
            Shape::Ellipse { c, a, b, rot } => if (rot.abs() - PI / 2.0).abs() < 1e-9 {
                Element::Ellipse { center: *c, semi_major: *b, semi_minor: *a, rotation: 0.0 }
            } else { Element::Ellipse { center: *c, semi_major: *a, semi_minor: *b, rotation: *rot } },
            Shape::Arc { c, r, start, sweep } => Element::CubicPath { d: arc_d(*c, *r, *start, *sweep), closed: false },
            Shape::Rect { v } => Element::Rect { corners: *v },
            Shape::Triangle { v } => Element::Triangle { vertices: *v },
            Shape::Polygon { v } => Element::CubicPath { d: poly_d(v, true), closed: true },
            Shape::Polyline { v } => Element::Polyline { points: v.clone() },
            Shape::Curve { v, closed } => Element::CubicPath { d: smooth_d(v, *closed, &[]), closed: *closed },
        }
    }
}

// ---------- 拟合 ----------

fn rms(r: impl Iterator<Item = f64>) -> f64 {
    let (mut s, mut n) = (0.0, 0.0);
    for e in r { s += e * e; n += 1.0; }
    (s / f64::max(n, 1.0)).sqrt()
}
fn p95(mut r: Vec<f64>) -> f64 {
    if r.is_empty() { return 0.0; }
    r.sort_by(|a, b| a.total_cmp(b));
    r[(r.len() * 95 / 100).min(r.len() - 1)].abs()
}

/// (质心, 单位方向)
fn tls(v: &[P]) -> (P, P) {
    let n = v.len() as f64;
    let m = mul(v.iter().fold((0.0, 0.0), |s, &p| add(s, p)), 1.0 / n);
    let (mut xx, mut yy, mut xy) = (0.0, 0.0, 0.0);
    for &p in v { let d = sub(p, m); xx += d.0 * d.0; yy += d.1 * d.1; xy += d.0 * d.1; }
    let t = 0.5 * (2.0 * xy).atan2(xx - yy);
    (m, (t.cos(), t.sin()))
}

fn solve(mut a: Vec<Vec<f64>>) -> Option<Vec<f64>> {
    let n = a.len();
    for i in 0..n {
        let p = (i..n).max_by(|&x, &y| a[x][i].abs().total_cmp(&a[y][i].abs()))?;
        a.swap(i, p);
        if a[i][i].abs() < 1e-12 { return None; }
        for r in 0..n { if r != i { let f = a[r][i] / a[i][i]; for c in i..=n { a[r][c] -= f * a[i][c]; } } }
    }
    Some((0..n).map(|i| a[i][n] / a[i][i]).collect())
}

fn circle(v: &[P]) -> Option<(P, f64)> {
    let pts: Vec<ink_core::Point> = v.iter().map(|p| ink_core::Point::new(p.0, p.1, 0, 1.0)).collect();
    let (x, y, r, _) = crate::fit_circle(&pts)?;
    let mut q = [x, y, r];
    gauss(&mut q, v, &|q, p| dist(p, (q[0], q[1])) - q[2]);
    (q[2] > 0.0 && q.iter().all(|x| x.is_finite())).then_some(((q[0], q[1]), q[2]))
}

fn gauss(q: &mut [f64], v: &[P], f: &dyn Fn(&[f64], P) -> f64) {
    let n = q.len();
    let cost = |q: &[f64]| v.iter().map(|&p| f(q, p).powi(2)).sum::<f64>();
    let mut cur = cost(q);
    let mut lam = 1e-3;
    for _ in 0..15 {
        let mut jtj = vec![vec![0.0; n + 1]; n];
        let h: Vec<f64> = (0..n).map(|_| 1e-5).collect();
        let mut w = q.to_vec();
        for &p in v {
            let r0 = f(q, p);
            let g: Vec<f64> = (0..n).map(|i| { w[i] = q[i] + h[i]; let r = f(&w, p); w[i] = q[i]; (r - r0) / h[i] }).collect();
            for i in 0..n { for j in 0..n { jtj[i][j] += g[i] * g[j]; } jtj[i][n] -= g[i] * r0; }
        }
        for i in 0..n { jtj[i][i] += lam * (jtj[i][i] + 1e-9); }
        let Some(d) = solve(jtj) else { return };
        let next: Vec<f64> = (0..n).map(|i| q[i] + d[i]).collect();
        let c = cost(&next);
        if c < cur { q.copy_from_slice(&next); let done = cur - c < 1e-9 * cur.max(1.0); cur = c; lam *= 0.3; if done { return; } }
        else { lam *= 10.0; if lam > 1e6 { return; } }
    }
}

/// 近似几何距离
fn ell_res(q: &[f64], p: P) -> f64 {
    let (s, c) = q[4].sin_cos();
    let d = (p.0 - q[0], p.1 - q[1]);
    let (x, y) = (d.0 * c + d.1 * s, -d.0 * s + d.1 * c);
    let (a, b) = (q[2].abs().max(1e-6), q[3].abs().max(1e-6));
    let k0 = (x / a).hypot(y / b);
    let k1 = (x / (a * a)).hypot(y / (b * b));
    if k1 < 1e-12 { return -a.min(b); }
    k0 * (k0 - 1.0) / k1
}

fn ellipse(v: &[P]) -> Option<(P, f64, f64, f64)> {
    let (m, d) = tls(v);
    let rot = d.1.atan2(d.0);
    let nrm = (-d.1, d.0);
    let su = (2.0 * v.iter().map(|&p| dot(sub(p, m), d).powi(2)).sum::<f64>() / v.len() as f64).sqrt();
    let sv = (2.0 * v.iter().map(|&p| dot(sub(p, m), nrm).powi(2)).sum::<f64>() / v.len() as f64).sqrt();
    let mut q = [m.0, m.1, su, sv, rot];
    gauss(&mut q, v, &ell_res);
    let (mut a, mut b, mut r) = (q[2].abs(), q[3].abs(), q[4]);
    if a < b { std::mem::swap(&mut a, &mut b); r += PI / 2.0; }
    r = (r + PI / 2.0).rem_euclid(PI) - PI / 2.0;
    (b > 1e-6 && a < diag(bbox(v)) * 1.5).then_some(((q[0], q[1]), a, b, r))
}

fn snap_angle(a: f64, period: f64) -> f64 {
    let q = (a / period).round() * period;
    if (a - q).abs() <= ORTHO { q } else { a }
}

fn rect_frame(v: &[P], m: P, t: f64) -> ([f64; 4], f64) {
    let (u, w) = ((t.cos(), t.sin()), (-t.sin(), t.cos()));
    let loc: Vec<P> = v.iter().map(|&p| (dot(sub(p, m), u), dot(sub(p, m), w))).collect();
    let mut b = bbox(&loc);
    for _ in 0..4 {
        let mut s = [(0.0, 0.0); 4];
        for &(x, y) in &loc {
            let ds = [(x - b[0]).abs(), (y - b[1]).abs(), (x - b[2]).abs(), (y - b[3]).abs()];
            let i = (0..4).min_by(|&i, &j| ds[i].total_cmp(&ds[j])).unwrap();
            // 角附近的点不参与定边，容忍圆角
            let (along, lo, hi) = if i % 2 == 0 { (y, b[1], b[3]) } else { (x, b[0], b[2]) };
            let f = (along - lo) / (hi - lo).max(1e-9);
            if (0.15..0.85).contains(&f) { s[i].0 += if i % 2 == 0 { x } else { y }; s[i].1 += 1.0; }
        }
        for i in 0..4 { if s[i].1 > 2.0 { b[i] = s[i].0 / s[i].1; } }
    }
    let e = rms(loc.iter().map(|&p| path_dist(p, &[(b[0], b[1]), (b[2], b[1]), (b[2], b[3]), (b[0], b[3]), (b[0], b[1])])));
    (b, e)
}

fn rect(v: &[P]) -> ([P; 4], f64) {
    let m = mul(v.iter().fold((0.0, 0.0), |s, &p| add(s, p)), 1.0 / v.len() as f64);
    let coarse: Vec<P> = v.iter().step_by(2).copied().collect();
    let mut best = (0.0, f64::MAX);
    for i in 0..30 { let t = i as f64 * 3f64.to_radians(); let e = rect_frame(&coarse, m, t).1; if e < best.1 { best = (t, e); } }
    let t0 = best.0;
    for i in -6..=6 { let t = t0 + i as f64 * 0.5f64.to_radians(); let e = rect_frame(&coarse, m, t).1; if e < best.1 { best = (t, e); } }
    let t = snap_angle(best.0, PI / 2.0);
    let (b, e) = rect_frame(v, m, t);
    let (u, w) = if (t / (PI / 2.0)).fract() == 0.0 { let (s, c) = (t.sin().round(), t.cos().round()); ((c, s), (-s, c)) } else { ((t.cos(), t.sin()), (-t.sin(), t.cos())) };
    let g = |x: f64, y: f64| add(m, add(mul(u, x), mul(w, y)));
    let mut c = [g(b[0], b[1]), g(b[2], b[1]), g(b[2], b[3]), g(b[0], b[3])];
    let k = (0..4).min_by(|&i, &j| (c[i].0 + c[i].1).total_cmp(&(c[j].0 + c[j].1))).unwrap();
    c.rotate_left(k);
    (c, e)
}

fn turn(a: P, b: P, c: P) -> f64 { let (u, w) = (sub(b, a), sub(c, b)); cross(u, w).atan2(dot(u, w)) }

fn intersect(p: P, d: P, q: P, e: P) -> Option<P> {
    let den = cross(d, e);
    if den.abs() < 0.15 { return None; }
    Some(add(p, mul(d, cross(sub(q, p), e) / den)))
}

/// 折线化。v 为闭合环（不重复首点）或开放链；返回重建后的顶点和误差。
fn polygonal(v: &[P], closed: bool, dg: f64, eps: f64) -> Option<(Vec<P>, f64)> {
    let n = v.len();
    // 闭合环从离质心最远的点（多半是角）展开
    let off = if closed { let m = tls(v).0; (0..n).max_by(|&i, &j| dist(v[i], m).total_cmp(&dist(v[j], m))).unwrap() } else { 0 };
    let mut ch: Vec<P> = (0..n).map(|i| v[(i + off) % n]).collect();
    if closed { ch.push(ch[0]); }
    let mut idx = dp(&ch, eps * dg);
    if closed { idx.pop(); }
    loop {
        let k = idx.len();
        if k < 3 || (closed && k == 3) { break; }
        let range: Vec<usize> = if closed { (0..k).collect() } else { (1..k - 1).collect() };
        let get = |i: usize| ch[idx[i % k]];
        // 先去掉最平缓的点
        let weak = range.iter().copied().map(|i| (i, turn(get(i + k - 1), get(i), get(i + 1)).abs())).min_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
        if weak.1 < 28f64.to_radians() { idx.remove(weak.0); continue; }
        // 同向的两个相邻折点夹着很短的一段：圆角/倒角，并成一个角
        let segs = if closed { k } else { k - 3 };
        let start = if closed { 0 } else { 1 };
        let total = length(&ch);
        let short = (start..start + segs).find(|&i| {
            let (a, b, c, d) = (get(i + k - 1), get(i), get(i + 1), get(i + 2));
            let (t1, t2) = (turn(a, b, c), turn(b, c, d));
            t1 * t2 > 0.0 && dist(b, c) < 0.07 * total && (t1 + t2).abs() < 2.6
        });
        if let Some(i) = short {
            let j = (i + 1) % k;
            if j == 0 { idx.remove(i); idx.remove(0); } else { idx[i] = (idx[i] + idx[j]) / 2; idx.remove(j); }
            continue;
        }
        break;
    }
    let k = idx.len();
    if k < 3 || k > 10 { return None; }
    let segs = if closed { k } else { k - 1 };
    let coarse: Vec<P> = resample(&ch, 33);
    let total_turn: f64 = coarse.windows(3).map(|w| turn(w[0], w[1], w[2]).abs()).sum();
    let net: f64 = (0..if closed { k } else { k - 2 }).map(|i| { let g = |j: usize| ch[idx[j % k]]; turn(g(i), g(i + 1), g(i + 2)).abs() }).sum();
    if total_turn > net + 2.0 { return None; }
    let mut lines = vec![];
    let mut dirs = vec![];
    for i in 0..segs {
        let (s, mut e) = (idx[i], idx[(i + 1) % k]);
        if e <= s { e += n; }
        let len = e - s;
        if len < 4 { return None; }
        let cut = (len / 7).max(1);
        let mid: Vec<P> = (s + cut..=e - cut).map(|j| ch[j % n]).collect();
        let (m, d) = tls(&mid);
        // 单边必须够直，弯曲的边说明这是曲线
        let bend = mid.iter().map(|&p| cross(d, sub(p, m)).abs()).fold(0.0, f64::max);
        if bend > 0.025 * dg + 0.03 * dist(ch[s % n], ch[e % ch.len()]) { return None; }
        // 段中点相对两端连线的有符号弓高，占段长的比例
        let full: Vec<P> = (s..=e).map(|j| ch[if closed { j % n } else { j }]).collect();
        let (fa, fb) = (full[0], full[len]);
        let axis = unit(sub(fb, fa));
        let sag = full[len * 2 / 5..=len * 3 / 5].iter().map(|&p| cross(axis, sub(p, fa))).sum::<f64>() / (len * 3 / 5 - len * 2 / 5 + 1) as f64;
        dirs.push((fa, fb, sag, len));
        let ang = d.1.atan2(d.0);
        let sa = snap_angle(ang, PI / 2.0);
        let d2 = if sa != ang || (sa / (PI / 2.0)).fract() == 0.0 { (sa.cos().round(), sa.sin().round()) } else { d };
        lines.push((m, d2));
    }
    // 真角点：转角集中在拐点附近；平滑曲线的转角则摊在整段上
    let mut spread = vec![];
    for i in 0..segs {
        let (fa, fb, sag, len) = dirs[i];
        let l = dist(fa, fb).max(1e-9);
        let (mut want, mut w) = (0.0, 0.0);
        // 若整条是平滑弧，本段预期弓高约 L·θ/8
        if closed || i > 0 { let q = dirs[(i + segs - 1) % segs]; want += turn(q.0, fa, fb); w += 1.0; }
        if closed || i + 1 < segs { let q = dirs[(i + 1) % segs]; want += turn(fa, fb, q.1); w += 1.0; }
        let expect = -(want / w) * l / 8.0;
        if expect.abs() > 1e-9 && len > 0 { spread.push(sag / expect); }
    }
    spread.sort_by(|a, b| a.total_cmp(b));
    // 取中位数，个别手抖弯掉的边不影响
    if spread.get(spread.len() / 2).is_some_and(|m| *m > 0.5) && spread.iter().sum::<f64>() / spread.len() as f64 > 0.4 { return None; }
    let proj = |p: P, l: (P, P)| add(l.0, mul(l.1, dot(sub(p, l.0), l.1)));
    let mut out = vec![];
    for i in 0..k {
        let raw = ch[idx[i]];
        let p = if !closed && i == 0 { proj(raw, lines[0]) }
            else if !closed && i == k - 1 { proj(raw, lines[k - 2]) }
            else {
                let (l0, l1) = (lines[(i + segs - 1) % segs], lines[i]);
                match intersect(l0.0, l0.1, l1.0, l1.1) {
                    // 开放折线的尖角不能伸出笔迹太远，否则圆顶山峰会被拔高
                    Some(x) if !closed && path_dist(x, &ch) > 0.05 * dg => return None,
                    Some(x) if dist(x, raw) < 0.12 * dg => x, _ => raw }
            };
        out.push(p);
    }
    let path = if closed { ring(&out) } else { out.clone() };
    Some((out, rms(v.iter().map(|&p| path_dist(p, &path)))))
}

fn poly_shape(v: Vec<P>) -> Shape {
    match v.len() { 3 => Shape::Triangle { v: [v[0], v[1], v[2]] }, _ => Shape::Polygon { v } }
}

fn smooth(v: &[P], closed: bool) -> Vec<P> {
    let n = v.len() as isize;
    (0..n).map(|i| {
        if !closed && (i == 0 || i == n - 1) { return v[i as usize]; }
        let mut s = (0.0, 0.0);
        for d in -2..=2 { let j = if closed { (i + d).rem_euclid(n) } else { (i + d).clamp(0, n - 1) }; s = add(s, v[j as usize]); }
        mul(s, 0.2)
    }).collect()
}

/// 自由曲线关键点
pub fn knots(v: &[P], closed: bool, max: usize) -> Vec<P> {
    let s = smooth(v, closed);
    let path = if closed { ring(&s) } else { s };
    let dg = diag(bbox(&path)).max(1e-9);
    let mut eps = 0.012 * dg;
    loop {
        let mut idx = dp(&path, eps);
        if closed { idx.pop(); }
        if idx.len() <= max || eps > dg {
            if closed && idx.len() < 6 { return resample(&path, 9)[..8].to_vec(); }
            return idx.into_iter().map(|i| path[i]).collect();
        }
        eps *= 1.3;
    }
}

/// 起收笔的反折小钩
fn dehook(mut v: Vec<P>) -> Vec<P> {
    for _ in 0..2 {
        let n = v.len();
        let hit = (2..8).rev().find(|&i| turn(v[0], v[i], v[i + 8]).abs() > 1.9);
        if let Some(i) = hit { if n > 40 { v.drain(..i); } }
        v.reverse();
    }
    v
}

/// 找到闭合区间：在首尾两段里找最近的一对点。
fn closure(v: &[P]) -> Option<(usize, usize)> {
    let n = v.len();
    let dg = diag(bbox(v));
    let len = length(v);
    let mut best: Option<(usize, usize, f64)> = None;
    for i in 0..n / 5 {
        for j in (n * 2 / 3)..n {
            // 轻微偏好保留更长的路径
            let score = dist(v[i], v[j]) + 0.004 * len * ((i + n - 1 - j) as f64 / n as f64);
            if best.map_or(true, |b| score < b.2) { best = Some((i, j, score)); }
        }
    }
    let (i, j, _) = best?;
    let gap = dist(v[i], v[j]);
    let body = &v[i..=j];
    let l = length(body);
    let near = gap < 0.1 * l && gap < 0.3 * dg;
    if !near || area(body).abs() < 0.06 * dg * dg { return None; }
    // 总转角须接近一整圈
    let s = resample(body, 48);
    let tot: f64 = (1..47).map(|k| turn(s[k - 1], s[k], s[k + 1])).sum();
    // 从尖角起笔的三角形，少算了起笔处那一个角
    let corner_start = gap < 0.04 * l && tot.abs() > 2.8 && (tot + turn(s[45], lerp(s[0], s[47], 0.5), s[2])).abs() > 5.6;
    if tot.abs() < 4.0 && !corner_start { return None; }
    if tot.abs() > 7.6 { return None; }
    // 被裁掉的尾巴若很长且偏离主体，说明不是重叠
    for tail in [&v[..i], &v[j + 1..]] {
        // 出头的尖角可以稍长，但须在交叉点附近
        let over = gap < 0.04 * l && tail.len() <= n / 6;
        if tail.len() > 10 && tail.iter().any(|&p| path_dist(p, body) > if over { 0.25 } else { 0.12 } * dg) { return None; }
    }
    Some((i, j))
}

struct Cand { shape: Shape, err: f64, score: f64, ok: bool }

/// 识别一条笔画。`min_size` 以下视为噪点。
pub fn recognize(input: &[P], min_size: f64) -> Option<Fit> {
    let mut v: Vec<P> = vec![];
    for &p in input { if p.0.is_finite() && p.1.is_finite() && v.last().map_or(true, |&q| dist(p, q) > 1e-9) { v.push(p); } }
    if v.len() < 2 || diag(bbox(&v)) < min_size.max(1e-6) { return None; }
    let v = resample(&dehook(resample(&v, N)), N);
    match closure(&v) {
        Some((i, j)) => Some(fit_closed(&v[i..=j])),
        None => Some(fit_open(&v)),
    }
}

fn pick(mut cs: Vec<Cand>, curve: Shape) -> Fit {
    cs.sort_by(|a, b| b.ok.cmp(&a.ok).then(a.score.total_cmp(&b.score)));
    let mut it = cs.into_iter().filter(|c| c.ok);
    match it.next() {
        Some(c) => Fit {
            confidence: (1.0 - c.err * 12.0).clamp(0.5, 0.99),
            err: c.err, shape: c.shape, alt: Some(it.next().map(|c| c.shape).unwrap_or(curve)),
        },
        None => Fit { shape: curve, err: 0.0, confidence: 0.4, alt: None },
    }
}

fn fit_open(v: &[P]) -> Fit {
    let dg = diag(bbox(v));
    let (s, e) = (v[0], v[v.len() - 1]);
    let mut cs = vec![];
    let (m, d) = tls(v);
    let d = if dot(d, sub(e, s)) < 0.0 { mul(d, -1.0) } else { d };
    let dev: Vec<f64> = v.iter().map(|&p| cross(d, sub(p, m)).abs()).collect();
    let err = rms(dev.iter().copied()) / dg;
    let maxdev = dev.iter().copied().fold(0.0, f64::max) / dg;
    let proj = |p: P| add(m, mul(d, dot(sub(p, m), d)));
    let (mut a, mut b) = (proj(s), proj(e));
    let ang = d.1.atan2(d.0);
    let sa = (ang / (PI / 2.0)).round() * (PI / 2.0);
    if (ang - sa).abs() <= ORTHO {
        if sa.cos().abs() > 0.5 { a.1 = m.1; b.1 = m.1; } else { a.0 = m.0; b.0 = m.0; }
    }
    let straight = dist(s, e) > 0.9 * length(v);
    cs.push(Cand { shape: Shape::Line { a, b }, err, score: err, ok: straight && maxdev < 0.06 && err < 0.022 });

    if let Some((c, r)) = circle(v) {
        let mut sweep = 0.0;
        let mut total = 0.0;
        for w in v.windows(2) {
            let t = turn_c(w[0], c, w[1]);
            sweep += t; total += t.abs();
        }
        let res: Vec<f64> = v.iter().map(|&p| (dist(p, c) - r).abs() / dg).collect();
        let err = rms(res.iter().copied());
        let ok = sweep.abs() > 0.9 && sweep.abs() > 0.85 * total && r < 2.0 * dg && err < 0.02 && p95(res) < 0.045;
        let st = sub(s, c);
        cs.push(Cand { shape: Shape::Arc { c, r, start: st.1.atan2(st.0), sweep }, err, score: err + 0.008, ok });
    }
    if let Some((k, e)) = polygonal(v, false, dg, 0.04) {
        let err = e / dg;
        let sharp = k.len() <= 7 && k.windows(3).all(|w| (0.6..2.7).contains(&turn(w[0], w[1], w[2]).abs()));
        let extra = 0.004 * (k.len() - 3) as f64;
        cs.push(Cand { shape: Shape::Polyline { v: k }, err, score: err + 0.006 + extra, ok: sharp && err < 0.025 });
    }
    pick(cs, Shape::Curve { v: knots(v, false, 24), closed: false })
}

fn turn_c(a: P, c: P, b: P) -> f64 { let (u, w) = (sub(a, c), sub(b, c)); cross(u, w).atan2(dot(u, w)) }

fn fit_closed(body: &[P]) -> Fit {
    let mut v = resample(&ring(body), N + 1);
    v.pop();
    let dg = diag(bbox(&v));
    let mut cs = vec![];
    let mut loose = vec![];
    let (c, _) = rect(&v);
    let err = rms(v.iter().map(|&p| path_dist(p, &ring(&c)))) / dg;
    let short = dist(c[0], c[1]).min(dist(c[1], c[2]));
    cs.push(Cand { shape: Shape::Rect { v: c }, err, score: err, ok: err < 0.026 && short > 0.08 * dg });
    if let Some((c, a, b, rot)) = ellipse(&v) {
        let err = rms(v.iter().map(|&p| ell_res(&[c.0, c.1, a, b, rot], p))) / dg;
        let ok = err < 0.028;
        let (a, b, rot) = if b / a > 0.86 { let r = (a + b) / 2.0; (r, r, 0.0) } else {
            let r = snap_angle(rot, PI / 2.0);
            (a, b, if (r + PI / 2.0).abs() < 1e-9 { PI / 2.0 } else { r })
        };
        // 人手画的圆通常比矩形更抖，给圆/椭圆一点折扣
        cs.push(Cand { shape: Shape::Ellipse { c, a, b, rot }, err, score: err * 0.8, ok });
    }
    for eps in [0.04, 0.07, 0.1] {
        if let Some((k, e)) = polygonal(&v, true, dg, eps) {
            if k.len() == 4 && is_rectish(&k) { continue; }
            let err = e / dg;
            let extra = 0.0025 * (k.len() as f64 - 3.0);
            cs.push(Cand { shape: poly_shape(k), err, score: err + 0.006 + extra, ok: err < 0.025 });
        }
    }
    let strict = cs.iter().filter(|c| c.ok).map(|c| c.score).fold(f64::MAX, f64::min);
    let ell_err = cs.iter().find(|c| matches!(c.shape, Shape::Ellipse { .. })).map_or(f64::MAX, |c| c.err);
    if strict > 0.008 {
        if let Some((q, e, sag)) = corners_k(&v, 3, dg) {
            let t = [q[0], q[1], q[2]];
            let err = e / dg;
            if sag < 0.55 {
                cs.push(Cand { shape: Shape::Triangle { v: t }, err, score: err + 0.002, ok: err < 0.025 });
                loose.push(Cand { shape: Shape::Triangle { v: t }, err, score: err, ok: err < 0.045 && sag < 0.4 && err < ell_err });
            }
        }
        if let Some((q, e, sag)) = corners_k(&v, 6, dg) {
            let err = e / dg;
            loose.push(Cand { shape: Shape::Polygon { v: q.clone() }, err, score: err + 0.01, ok: sag < 0.25 && err < 0.03 && err < 0.65 * ell_err });
            let c = Cand { shape: Shape::Polygon { v: q }, err, score: err, ok: sag < 0.25 && err < 0.022 && err < 0.65 * ell_err };
            cs.push(c);
        }
    }
    let curve = Shape::Curve { v: knots(&v, true, 24), closed: true };
    // 画得潦草时放宽一档，置信度相应降低
    if cs.iter().any(|c| c.ok) { pick(cs, curve) } else { pick(loose, curve) }
}

/// 闭合环上取 k 个角，逐个挪动使多边形拟合误差最小。返回 (顶点, 误差, 各边平均弓高比)
fn corners_k(v: &[P], k: usize, dg: f64) -> Option<(Vec<P>, f64, f64)> {
    let n = v.len();
    let s: Vec<P> = smooth(v, true);
    // 凹进去的轮廓不在这里处理
    let ink = area(&s).abs();
    let cost = |a: usize, b: usize| -> f64 {
        let len = (b + n - a) % n;
        let ax = unit(sub(s[b], s[a]));
        (2..len).step_by(2).map(|i| { let d = cross(ax, sub(s[(a + i) % n], s[a])); d * d }).sum()
    };
    let mut best = (f64::MAX, vec![]);
    for shift in 0..2 {
        let mut idx: Vec<usize> = (0..k).map(|i| (i * n / k + shift * n / (2 * k)) % n).collect();
        for (step, reach, rounds) in [(4usize, 40usize, 2), (2, 6, 2), (1, 2, 1)] {
            for _ in 0..rounds { for i in 0..k {
                let (a, b) = (idx[(i + k - 1) % k], idx[(i + 1) % k]);
                let span = (b + n - a) % n;
                if span < 20 { return None; }
                let cur = (idx[i] + n - a) % n;
                let (lo, hi) = (cur.saturating_sub(reach).max(10), (cur + reach).min(span - 10));
                let mut top = (cost(a, idx[i]) + cost(idx[i], b), idx[i]);
                for o in (lo..=hi).step_by(step) {
                    let x = (a + o) % n;
                    let c = cost(a, x) + cost(x, b);
                    if c < top.0 { top = (c, x); }
                }
                idx[i] = top.1;
            } }
        }
        let c: f64 = (0..k).map(|i| cost(idx[i], idx[(i + 1) % k])).sum();
        if c < best.0 { best = (c, idx); }
    }
    let idx = best.1;
    let lens: Vec<usize> = (0..k).map(|i| (idx[(i + 1) % k] + n - idx[i]) % n).collect();
    let uneven = if k == 3 { 3 } else { 2 };
    if *lens.iter().min()? * uneven < *lens.iter().max()? { return None; }
    let raw: Vec<P> = idx.iter().map(|&i| s[i]).collect();
    let turn_of = |i: usize| turn(raw[(i + k - 1) % k], raw[i % k], raw[(i + 1) % k]);
    let sign = area(&raw).signum();
    let ideal = 2.0 * PI / k as f64;
    if (0..k).any(|i| turn_of(i) * sign < if k == 3 { 1.2 } else { 0.55 * ideal }) || area(&raw).abs() > ink * 1.2 { return None; }
    let (mut ratio, mut lines) = (0.0, vec![]);
    for i in 0..k {
        let (a, len) = (idx[i], lens[i]);
        let theta = (turn_of(i) + turn_of(i + 1)) / 2.0;
        // 只看中段自身的弯曲，避开圆角
        let cut = len / 6;
        let mid: Vec<P> = (cut..=len - cut).map(|j| s[(a + j) % n]).collect();
        let (ma, mb) = (mid[0], mid[mid.len() - 1]);
        let ax = unit(sub(mb, ma));
        let q = mid.len() * 2 / 5..=mid.len() * 3 / 5;
        let cn = q.clone().count() as f64;
        let bend: f64 = q.map(|j| cross(ax, sub(mid[j], ma))).sum::<f64>() / cn;
        ratio += (bend / (-theta * dist(ma, mb) * (2.0 / 3.0) / 8.0)).clamp(-0.5, 1.5);
        let (c, d) = tls(&mid);
        let sa = snap_angle(d.1.atan2(d.0), PI / 2.0);
        lines.push((c, if (sa / (PI / 2.0)).fract() == 0.0 { (sa.cos().round(), sa.sin().round()) } else { d }));
    }
    let mut out = vec![];
    for i in 0..k {
        let (l0, l1) = (lines[(i + k - 1) % k], lines[i]);
        let x = intersect(l0.0, l0.1, l1.0, l1.1)?;
        if dist(x, raw[i]) > 0.15 * dg { return None; }
        out.push(x);
    }
    let path = ring(&out);
    let err = rms(v.iter().map(|&p| path_dist(p, &path)));
    Some((out, err, ratio / k as f64))
}

fn is_rectish(k: &[P]) -> bool {
    (0..4).all(|i| (turn(k[i], k[(i + 1) % 4], k[(i + 2) % 4]).abs() - PI / 2.0).abs() < 0.3)
}

// ---------- 多笔整理 ----------

struct Chain { pts: Vec<P>, src: Vec<u64>, fit: Fit }

fn overlap(a: &[P], b: &[P], tol: f64) -> f64 {
    let s = resample(a, 32);
    s.iter().filter(|&&p| path_dist(p, b) < tol).count() as f64 / s.len() as f64
}

/// 两个端头之间的空隙；出头交叉时按 0 附近计
fn corner_gap(a: &[P], e: usize, b: &[P], f: usize) -> f64 {
    let tip = |v: &[P], e: usize| -> Vec<P> { if e == 0 { v[..12].to_vec() } else { v[52..].iter().rev().copied().collect() } };
    let (x, y) = (tip(a, e), tip(b, f));
    if dist(x[0], y[0]) > 0.4 * diag(bbox(a)).max(diag(bbox(b))) { return f64::MAX; }
    (path_dist(x[0], &y) + path_dist(y[0], &x)) / 2.0
}

/// 合并重描、接上断笔、把多笔围成的环合成一个形状。输出按首笔先后。
pub fn assemble(strokes: &[(u64, Vec<P>)], min_size: f64) -> Vec<Piece> {
    let all: Vec<P> = strokes.iter().flat_map(|s| s.1.iter().copied()).collect();
    let scene = diag(bbox(&all));
    let mut ch: Vec<Chain> = vec![];
    'next: for (id, raw) in strokes {
        let Some(fit) = recognize(raw, min_size) else { continue };
        let pts = resample(raw, 64);
        let dg = diag(bbox(&pts));
        for c in ch.iter_mut() {
            let other = diag(bbox(&c.pts));
            let tol = 0.04 * dg.min(other);
            if tol <= 0.0 { continue; }
            if overlap(&pts, &c.pts, tol) > 0.85 {
                if overlap(&c.pts, &pts, tol) > 0.85 || dg < other { c.src.push(*id); continue 'next; }
            }
        }
        ch.push(Chain { pts, src: vec![*id], fit });
    }
    let ends = |c: &Chain| (c.pts[0], c.pts[c.pts.len() - 1]);
    let dir_out = |c: &Chain, end: usize| { let n = c.pts.len(); if end == 0 { unit(sub(c.pts[0], c.pts[8])) } else { unit(sub(c.pts[n - 1], c.pts[n - 9])) } };
    let ext: Vec<Vec<P>> = ch.iter().filter(|c| c.fit.shape.closed()).map(|c| c.fit.shape.outline()).collect();
    let tol_of = |x: f64, y: f64| (0.08 * x.min(y)).max(0.008 * scene).min(0.03 * scene);
    // 每个开放端找最近的另一个端点
    let open: Vec<usize> = (0..ch.len()).filter(|&i| !ch[i].fit.shape.closed()).collect();
    let ep = |i: usize, e: usize| { let (a, b) = ends(&ch[i]); if e == 0 { a } else { b } };
    let mut link: std::collections::BTreeMap<(usize, usize), (usize, usize)> = Default::default();
    for &i in &open { for e in 0..2 {
        let p = ep(i, e);
        let mut near = vec![];
        for &j in &open { if i == j { continue; } for f in 0..2 {
            let t = tol_of(diag(bbox(&ch[i].pts)), diag(bbox(&ch[j].pts)));
            let d = dist(p, ep(j, f));
            if d < t { near.push(((j, f), d)); }
        } }
        // 三岔口或搭在别的形状上的端点不接
        if near.len() == 1 && !ext.iter().any(|o| path_dist(p, o) < 0.012 * scene) { link.insert((i, e), near[0].0); }
    } }
    let links: std::collections::BTreeMap<_, _> = link.iter().filter(|(k, v)| link.get(v) == Some(*k)).map(|(k, v)| (*k, *v)).collect();

    let mut used = vec![false; ch.len()];
    let mut out: Vec<(usize, Piece)> = vec![];
    for &i in &open {
        if used[i] { continue; }
        let collinear = |a: (usize, usize), b: (usize, usize)| dot(dir_out(&ch[a.0], a.1), dir_out(&ch[b.0], b.1)) < -0.9;
        // 沿连接走一整条
        let walk = |only_straight: bool| -> (Vec<(usize, bool)>, bool) {
            let next = |k: (usize, usize)| links.get(&k).copied().filter(|v| !used[v.0] && (!only_straight || collinear(k, *v)));
            let (mut cur, mut e_in) = (i, 0usize);
            let mut guard = 0;
            let mut looped = false;
            while let Some((j, f)) = next((cur, e_in)) {
                if j == i { looped = true; cur = i; e_in = 0; break; }
                cur = j; e_in = 1 - f; guard += 1;
                if guard > ch.len() { break; }
            }
            let start = cur;
            let mut seq = vec![(cur, e_in == 1)];
            while let Some((j, f)) = next((cur, 1 - e_in)) { if j == start { break; } seq.push((j, f == 1)); cur = j; e_in = f; }
            (seq, looped)
        };
        let join = |seq: &[(usize, bool)]| -> (Vec<P>, Vec<u64>) {
            let mut pts = vec![]; let mut src = vec![];
            for &(k, rev) in seq { let mut p = ch[k].pts.clone(); if rev { p.reverse(); } pts.extend(p); src.extend(ch[k].src.iter().copied()); }
            src.sort_by_key(|id| strokes.iter().position(|s| s.0 == *id)); (pts, src)
        };
        let (seq, looped) = walk(false);
        let mut take = None;
        if seq.len() > 1 {
            let (pts, src) = join(&seq);
            if let Some(f) = recognize(&pts, min_size) {
                
                if looped && f.shape.closed() { take = Some((seq.clone(), f, pts, src)); }
            }
            if take.is_none() {
                let (seq, _) = walk(true);
                if seq.len() > 1 { let (pts, src) = join(&seq); if let Some(f) = recognize(&pts, min_size) { take = Some((seq, f, pts, src)); } }
            }
        }
        if let Some((seq, fit, raw, sources)) = take {
            for &(k, _) in &seq { used[k] = true; }
            out.push((seq.iter().map(|s| s.0).min().unwrap(), Piece { fit, sources, raw }));
        }
    }
    // 第二遍：角上留缝或出头较多的环，只接受拟合得出规整形状的
    let left: Vec<usize> = open.iter().copied().filter(|&i| !used[i]).collect();
    for &i in &left {
        if used[i] { continue; }
        let mut seq = vec![(i, false)];
        let mut gaps = vec![];
        let mut closed = false;
        while seq.len() <= 8 {
            let (cur, rev) = *seq.last().unwrap();
            let e = if rev { 0 } else { 1 };
            let mut cand: Vec<(f64, usize, usize)> = vec![];
            for &j in &left {
                if used[j] || (j != i && seq.iter().any(|q| q.0 == j)) || (j == i && seq.len() == 1) { continue; }
                for f in 0..if j == i { 1 } else { 2 } {
                    let t = 0.15 * diag(bbox(&ch[cur].pts)).max(diag(bbox(&ch[j].pts)));
                    let d = corner_gap(&ch[cur].pts, e, &ch[j].pts, f);
                    if d < t { cand.push((d, j, f)); }
                }
            }
            cand.sort_by(|a, b| a.0.total_cmp(&b.0));
            let Some(&(d, j, f)) = cand.first() else { break };
            if ext.iter().any(|o| path_dist(ep(cur, e), o) < 0.012 * scene) { break; }
            gaps.push(d);
            if j == i { closed = true; break; }
            seq.push((j, f == 1));
        }
        if !closed { continue; }
        let (mut pts, mut src) = (vec![], vec![]);
        for &(k, rev) in &seq {
            let mut p = ch[k].pts.clone();
            if rev { p.reverse(); }
            pts.extend(p);
            src.extend(ch[k].src.iter().copied());
        }
        let dg = diag(bbox(&pts));
        if gaps.iter().any(|&g| g > 0.1 * dg) || gaps.iter().sum::<f64>() > 0.25 * dg || area(&pts).abs() < 0.12 * dg * dg { continue; }
        let Some(f) = recognize(&pts, min_size) else { continue };
        if !f.shape.closed() || matches!(f.shape, Shape::Curve { .. }) { continue; }
        src.sort_by_key(|id| strokes.iter().position(|s| s.0 == *id));
        for &(k, _) in &seq { used[k] = true; }
        out.push((seq.iter().map(|s| s.0).min().unwrap(), Piece { fit: f, sources: src, raw: pts }));
    }
    for (i, c) in ch.into_iter().enumerate() { if !used[i] { out.push((i, Piece { fit: c.fit, sources: c.src, raw: c.pts })); } }
    out.sort_by_key(|x| x.0);
    out.into_iter().map(|x| x.1).collect()
}
