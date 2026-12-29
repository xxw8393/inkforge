//! 照片蒙版或手绘笔画 → 零件草稿。形状坐标一律 y 向上，单位是像素。
use crate::geom::*;
use crate::j::*;
use crate::model;
use geom_snap::fit::{self, Shape};
use ink_core::json::J;
use std::f64::consts::{FRAC_PI_2, PI};

#[derive(Clone, Default, Debug)]
pub struct Shapes { pub outer: Ring, pub holes: Vec<Ring>, /** 开放笔画，长的在前 */ pub open: Vec<Vec<P>>, pub loose: bool }
pub struct Stroke { pub pts: Vec<P>, pub closed: bool }

fn close(r: &[P]) -> Vec<P> { let mut v = r.to_vec(); if let Some(&p) = r.first() { v.push(p); } v }
pub(crate) fn sample(r: &[P], n: usize) -> Ring { let mut v = fit::resample(&close(r), n + 1); v.pop(); v }
pub(crate) fn diag(r: &[P]) -> f64 { fit::diag(bbox(r)) }
pub(crate) fn perim(r: &[P]) -> f64 { edges(r).map(|(a, b)| dist(a, b)).sum() }
pub(crate) fn centroid(r: &[P]) -> P {
    let (mut a, mut c) = (0.0, (0.0, 0.0));
    for (p, q) in edges(r) { let k = cross(p, q); a += k; c = add(c, mul(add(p, q), k)); }
    if a.abs() < 1e-12 { r[0] } else { mul(c, 1.0 / (3.0 * a)) }
}
fn line_x(a: P, u: P, b: P, v: P) -> Option<P> { let d = cross(u, v); (d.abs() > 0.15).then(|| add(a, mul(u, cross(sub(b, a), v) / d))) }

pub(crate) fn dp_ring(r: &[P], eps: f64) -> Ring {
    // 从离质心最远的点起，避免起点落在边中间
    let c = centroid(r);
    let i0 = (0..r.len()).max_by(|&a, &b| dist(r[a], c).total_cmp(&dist(r[b], c))).unwrap_or(0);
    let mut v: Vec<P> = r[i0..].iter().chain(&r[..i0]).copied().collect(); v.push(r[i0]);
    let mut o: Vec<P> = fit::dp(&v, eps).into_iter().map(|i| v[i]).collect(); o.pop(); o
}

// ---------- 输入 ----------

impl Shapes {
    pub fn sketch(mut st: Vec<Stroke>) -> Shapes {
        let mut open: Vec<Vec<P>> = vec![];
        let mut rings: Vec<Ring> = vec![];
        for s in st.drain(..) { if s.pts.len() < 2 { continue; } if s.closed && s.pts.len() >= 3 { rings.push(ccw(clean(&s.pts))); } else { open.push(s.pts); } }
        rings.sort_by(|a, b| area(b).total_cmp(&area(a)));
        open.sort_by(|a, b| fit::length(b).total_cmp(&fit::length(a)));
        let mut o = Shapes { open, loose: true, ..Default::default() };
        let mut it = rings.into_iter();
        if let Some(r) = it.next() {
            o.holes = it.filter(|h| inside(centroid(h), &r) && area(h) > area(&r) * 0.0005).collect();
            o.outer = r;
        }
        o
    }
    /// 手绘原始笔画：接上断笔、合并重描后再识别
    pub fn freehand(st: Vec<Vec<P>>) -> Shapes { Shapes::sketch(from_free(st)) }
}
/// 逐笔识别但先不区分外形与内孔
pub fn from_free(st: Vec<Vec<P>>) -> Vec<Stroke> {
        let all: Vec<P> = st.iter().flatten().copied().collect();
        let min = (diag(&all) * 0.015).max(4.0);
        let v: Vec<(u64, Vec<P>)> = st.into_iter().enumerate().map(|(i, s)| (i as u64, s)).collect();
        fit::assemble(&v, min).into_iter().map(|p| {
            let closed = p.fit.shape.closed();
            let pts = match &p.fit.shape {
                Shape::Ellipse { c, a, b, .. } if a / b < 1.3 => ngon(*c, (a + b) / 2.0, 64, 0.0),
                Shape::Curve { .. } => { let mut r = sample_free(&p.raw, closed); if closed { r = smooth(&r, 2, true); } r }
                s => { let mut o = s.outline(); if closed { o.pop(); } o }
            };
            Stroke { pts, closed }
        }).collect()
}
impl Shapes {
    pub fn to_json(&self) -> J {
        let ring = |r: &Vec<P>| J::Arr(r.iter().flat_map(|p| [n(p.0), n(p.1)]).collect());
        obj(vec![("outer", ring(&self.outer)), ("holes", J::Arr(self.holes.iter().map(ring).collect())), ("open", J::Arr(self.open.iter().map(ring).collect())), ("loose", J::Bool(self.loose))])
    }
    pub fn from_json(j: &J) -> Shapes {
        let many = |k| arr(j, k).iter().take(100).map(points).filter(|p| p.len() >= 2).collect::<Vec<_>>();
        Shapes { outer: Some(points(j.get("outer").unwrap_or(&J::Null))).filter(|p| p.len() >= 3).map(ccw).unwrap_or_default(),
            holes: many("holes").into_iter().filter(|p| p.len() >= 3).map(ccw).collect(), open: many("open"), loose: j.get("loose").and_then(J::bool) == Some(true) }
    }
    pub fn map(&mut self, f: impl Fn(P) -> P) {
        for r in std::iter::once(&mut self.outer).chain(self.holes.iter_mut()).chain(self.open.iter_mut()) { for p in r.iter_mut() { *p = f(*p); } }
    }
}
fn sample_free(r: &[P], closed: bool) -> Vec<P> { if closed { sample(r, 120) } else { fit::resample(r, 120) } }
/// 扁平数组 [x,y,x,y,…]
pub fn points(j: &J) -> Vec<P> {
    let v: Vec<f64> = j.arr().unwrap_or(&[]).iter().take(20000).filter_map(J::num).filter(|x| x.is_finite() && x.abs() < 1e6).collect();
    v.chunks_exact(2).map(|c| (c[0], c[1])).collect()
}
fn smooth(r: &[P], k: usize, closed: bool) -> Vec<P> {
    let n = r.len() as isize;
    (0..n).map(|i| {
        let k = if closed { k as isize } else { (k as isize).min(i).min(n - 1 - i) };
        let s = (-k..=k).fold((0.0, 0.0), |s, d| add(s, r[(i + d).rem_euclid(n) as usize]));
        mul(s, 1.0 / (2 * k + 1) as f64)
    }).collect()
}

/// 连通域标号，返回各域像素
pub(crate) fn blobs(m: &[bool], w: usize, h: usize) -> Vec<Vec<usize>> {
    let mut seen = vec![false; m.len()];
    let mut out = vec![];
    for i in 0..m.len() {
        if !m[i] || seen[i] { continue; }
        let (mut b, mut k) = (vec![i], 0);
        seen[i] = true;
        while k < b.len() {
            let p = b[k]; k += 1;
            let (x, y) = (p % w, p / w);
            for (ok, q) in [(x > 0, p.wrapping_sub(1)), (x + 1 < w, p + 1), (y > 0, p.wrapping_sub(w)), (y + 1 < h, p + w)] {
                if ok && m[q] && !seen[q] { seen[q] = true; b.push(q); }
            }
        }
        out.push(b);
    }
    out.sort_by_key(|b| std::cmp::Reverse(b.len()));
    out
}
pub(crate) fn median(rgba: &[u8], idx: &[usize]) -> [f64; 3] {
    let mut c = [0.0; 3];
    if idx.is_empty() { return c; }
    for (ch, o) in c.iter_mut().enumerate() {
        let mut hist = [0usize; 256]; let mut t = 0;
        for &i in idx.iter().step_by((idx.len() / 20000).max(1)) { hist[rgba[i * 4 + ch] as usize] += 1; t += 1; }
        let mut acc = 0;
        *o = hist.iter().position(|&v| { acc += v; acc * 2 >= t }).unwrap_or(0) as f64;
    }
    c
}
pub(crate) fn cdist(rgba: &[u8], i: usize, c: [f64; 3]) -> f64 { (0..3).map(|k| (rgba[i * 4 + k] as f64 - c[k]).powi(2)).sum::<f64>().sqrt() }

/// 在蒙版内找回颜色接近背景的通孔。`sens` 0..1，越大越容易把像素当成孔
pub fn recover_holes(rgba: &[u8], m: &mut [bool], w: usize, h: usize, sens: f64) {
    if sens <= 0.0 { return; }
    let fg: Vec<usize> = (0..m.len()).filter(|&i| m[i]).collect();
    if fg.is_empty() { return; }
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for &i in &fg { x0 = x0.min(i % w); x1 = x1.max(i % w); y0 = y0.min(i / w); y1 = y1.max(i / w); }
    let pad = (x1 - x0).max(y1 - y0) / 8 + 4;
    let (x0, y0, x1, y1) = (x0.saturating_sub(pad), y0.saturating_sub(pad), (x1 + pad).min(w - 1), (y1 + pad).min(h - 1));
    let bg: Vec<usize> = (y0..=y1).flat_map(|y| (x0..=x1).map(move |x| y * w + x)).filter(|&i| !m[i]).collect();
    if bg.len() < 50 { return; }
    let (cf, cb) = (median(rgba, &fg), median(rgba, &bg));
    let gap = (0..3).map(|k| (cf[k] - cb[k]).powi(2)).sum::<f64>().sqrt();
    if gap < 35.0 { return; }
    let mut cand = vec![false; m.len()];
    let lim = 0.15 + 0.45 * sens.min(1.0);
    for &i in &fg { let (a, b) = (cdist(rgba, i, cb), cdist(rgba, i, cf)); cand[i] = a < (a + b) * lim; }
    let min = (fg.len() / 4000).max((w * h / 40000).max(30));
    let mut cut = vec![];
    for b in blobs(&cand, w, h) {
        if b.len() < min { break; }
        if b.len() > fg.len() * 7 / 10 { continue; }
        let touches = b.iter().any(|&p| { let (x, y) = (p % w, p / w); x == 0 || y == 0 || x + 1 == w || y + 1 == h || !m[p - 1] || !m[p + 1] || !m[p - w] || !m[p + w] });
        if !touches { cut.extend(b); }
    }
    for p in cut { m[p] = false; }
}

pub fn from_mask(rgba: &[u8], mask: &[u8], w: usize, h: usize) -> Result<Shapes, String> { from_mask_with(rgba, mask, w, h, 0.6) }
pub fn from_mask_with(rgba: &[u8], mask: &[u8], w: usize, h: usize, sens: f64) -> Result<Shapes, String> {
    let m: Vec<bool> = mask.iter().map(|&v| v > 0).collect();
    let main = blobs(&m, w, h).into_iter().next().filter(|b| b.len() >= 200).ok_or("蒙版里没有足够大的主体")?;
    let mut m = vec![false; w * h];
    for &i in &main { m[i] = true; }
    // 填掉碎孔，去掉碎块
    recover_holes(rgba, &mut m, w, h, sens);
    let m: Vec<bool> = match blobs(&m, w, h).into_iter().next() { Some(b) => { let mut o = vec![false; w * h]; for i in b { o[i] = true; } o } None => m };
    let mut loops: Vec<(f64, Ring)> = motifs::trace::contours(&m, w, h).into_iter().map(|l| {
        let r: Ring = l.iter().map(|&(x, y)| (x as f64, h as f64 - y as f64)).collect(); (area(&r), r) }).collect();
    loops.sort_by(|a, b| (if a.0 < 0.0 { a.0 } else { 0.0 }).total_cmp(&(if b.0 < 0.0 { b.0 } else { 0.0 })));
    // 屏幕顺时针翻到 y 向上后面积为负
    let Some((a0, _)) = loops.first().filter(|l| l.0 < 0.0) else { return Err("没有找到闭合轮廓".into()) };
    let a0 = -a0;
    let tidy = |r: &Ring| { let k = ((perim(r) / 1.5) as usize).clamp(80, 1600); clean(&ccw(dp_ring(&smooth(&sample(r, k), 1, true), 0.35))) };
    let min = (a0 / 5000.0).max(30.0);
    let mut holes: Vec<&(f64, Ring)> = loops[1..].iter().filter(|l| l.0 >= min).collect();
    holes.sort_by(|a, b| b.0.total_cmp(&a.0));
    Ok(Shapes { outer: tidy(&loops[0].1), holes: holes.into_iter().take(60).map(|l| tidy(&l.1)).collect(), open: vec![], loose: false })
}

/// 透视校正：把四个角点（任意顺序，周向相邻）映射到 w×h 的矩形
pub fn homography(q: [P; 4], w: f64, h: f64) -> Option<[f64; 9]> {
    let c = mul(q.iter().fold((0.0, 0.0), |s, &p| add(s, p)), 0.25);
    let mut q = q.to_vec();
    q.sort_by(|a, b| (a.1 - c.1).atan2(a.0 - c.0).total_cmp(&(b.1 - c.1).atan2(b.0 - c.0)));
    let i0 = (0..4).min_by(|&a, &b| (q[a].0 + q[a].1).total_cmp(&(q[b].0 + q[b].1))).unwrap();
    q.rotate_left(i0);
    // 第一条边对应较长或较短的一边，按图上的长短判断
    let (e0, e1) = (dist(q[0], q[1]) + dist(q[2], q[3]), dist(q[1], q[2]) + dist(q[3], q[0]));
    let (w, h) = if (e0 >= e1) == (w >= h) { (w, h) } else { (h, w) };
    let d = [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)];
    let mut a = [[0.0f64; 9]; 8];
    for i in 0..4 {
        let ((x, y), (u, v)) = (q[i], d[i]);
        a[2 * i] = [x, y, 1.0, 0.0, 0.0, 0.0, -u * x, -u * y, u];
        a[2 * i + 1] = [0.0, 0.0, 0.0, x, y, 1.0, -v * x, -v * y, v];
    }
    for i in 0..8 {
        let p = (i..8).max_by(|&x, &y| a[x][i].abs().total_cmp(&a[y][i].abs()))?;
        if a[p][i].abs() < 1e-9 { return None; }
        a.swap(i, p);
        for r in 0..8 { if r != i { let k = a[r][i] / a[i][i]; for c in i..9 { a[r][c] -= k * a[i][c]; } } }
    }
    let g = |i: usize| a[i][8] / a[i][i];
    Some([g(0), g(1), g(2), g(3), g(4), g(5), g(6), g(7), 1.0])
}
pub fn warp(m: &[f64; 9], (x, y): P) -> P { let z = m[6] * x + m[7] * y + 1.0; ((m[0] * x + m[1] * y + m[2]) / z, (m[3] * x + m[4] * y + m[5]) / z) }

// ---------- 拟合 ----------

#[derive(Clone, Debug)]
pub(crate) enum Prim { Circle(P, f64), Rect { c: P, w: f64, h: f64, t: f64, r: f64 }, Slot { c: P, l: f64, w: f64, t: f64 }, Poly(Ring, Vec<f64>) }

pub(crate) fn hull(r: &[P]) -> Ring {
    let mut p = r.to_vec();
    p.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let mut o: Ring = vec![];
    for pass in 0..2 {
        let base = o.len();
        let it: Box<dyn Iterator<Item = &P>> = if pass == 0 { Box::new(p.iter()) } else { Box::new(p.iter().rev()) };
        for &q in it { while o.len() >= base + 2 && cross(sub(o[o.len() - 1], o[o.len() - 2]), sub(q, o[o.len() - 1])) <= 0.0 { o.pop(); } o.push(q); }
        o.pop();
    }
    o
}
/// 最小外接矩形：(中心, 宽, 高, 转角)
pub(crate) fn obb(r: &[P]) -> (P, f64, f64, f64) {
    let h = hull(r);
    let mut best = (f64::MAX, 0.0, [0.0; 4]);
    for (a, b) in edges(&h) {
        let t = (b.1 - a.1).atan2(b.0 - a.0);
        let bx = bbox(&h.iter().map(|&p| rot(p, -t)).collect::<Vec<_>>());
        let s = (bx[2] - bx[0]) * (bx[3] - bx[1]);
        if s < best.0 { best = (s, t, bx); }
    }
    let (_, t, b) = best;
    let (mut w, mut hh) = (b[2] - b[0], b[3] - b[1]);
    let mut t2 = (t + FRAC_PI_2 / 2.0).rem_euclid(FRAC_PI_2) - FRAC_PI_2 / 2.0;
    if ((t - t2) / FRAC_PI_2).round().rem_euclid(2.0) == 1.0 { std::mem::swap(&mut w, &mut hh); }
    if t2.abs() < 1e-12 { t2 = 0.0; }
    (rot(((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0), t), w, hh, t2)
}
fn rms(s: &[P], r: &[P]) -> f64 { (s.iter().map(|&p| rdist(p, r).powi(2)).sum::<f64>() / s.len() as f64).sqrt() }
fn rdist(p: P, r: &[P]) -> f64 { edges(r).map(|(a, b)| fit::seg_dist(p, a, b)).fold(f64::MAX, f64::min) }
fn ang_norm(t: f64) -> f64 { (t + FRAC_PI_2).rem_euclid(PI) - FRAC_PI_2 }
pub(crate) fn snap(t: f64, tol: f64) -> f64 { let q = (t / FRAC_PI_2).round() * FRAC_PI_2; if (t - q).abs() < tol { if (q + FRAC_PI_2).abs() < 1e-6 { FRAC_PI_2 } else { q } } else { t } }

pub(crate) fn fit_prim(r: &[P], loose: bool, outer: bool) -> Prim {
    let s = sample(r, 160);
    let a = area(r);
    let (mut c, mut w, mut h, t) = obb(r);
    if !loose {
        // 外接框会被毛刺撑大，改取各边中段的中位数
        let q: Vec<P> = sample(r, 400).iter().map(|&p| rot(sub(p, c), -t)).collect();
        let side = |f: &dyn Fn(P) -> (f64, f64), half_: f64, other: f64| -> Option<f64> {
            let mut v: Vec<f64> = q.iter().map(|&p| f(p)).filter(|e| e.1.abs() < other * 0.25 && e.0 > half_ * 0.9).map(|e| e.0).collect();
            v.sort_by(f64::total_cmp); (v.len() >= 4).then(|| v[v.len() / 2])
        };
        let (a0, a1) = (side(&|p| (-p.0, p.1), w / 2.0, h), side(&|p| (p.0, p.1), w / 2.0, h));
        let (b0, b1) = (side(&|p| (-p.1, p.0), h / 2.0, w), side(&|p| (p.1, p.0), h / 2.0, w));
        if let (Some(a0), Some(a1), Some(b0), Some(b1)) = (a0, a1, b0, b1) { c = add(c, rot(((a1 - a0) / 2.0, (b1 - b0) / 2.0), t)); w = a0 + a1; h = b0 + b1; }
    }
    let small = w.min(h);
    let tol = if loose { small * 0.05 + 0.5 } else { (small * 0.008).max(0.9).min(small * 0.04).max(0.6) };
    let tol = tol.max(if loose { 0.0 } else { 0.8 });
    // 圆
    let (cc, cr) = (centroid(r), (a / PI).sqrt());
    let ce = (s.iter().map(|&p| (dist(p, cc) - cr).powi(2)).sum::<f64>() / 160.0).sqrt();
    if w.max(h) / small < if loose { 1.3 } else { 1.1 } && ce < tol.max(if loose { cr * 0.12 } else { cr * 0.03 }) { return Prim::Circle(cc, cr); }
    // 用整体缺角和四个角的内缩分别估圆角，取较稳的一个
    let sharp = place(&rect(-w / 2.0, -h / 2.0, w, h), c, t);
    let mut rs: Vec<f64> = sharp.iter().map(|&q| rdist(q, r) / (2f64.sqrt() - 1.0)).collect(); rs.sort_by(f64::total_cmp);
    let r4 = ((rs[1] + rs[2]) / 2.0).min(small / 2.0);
    let r4 = if r4 < (small * 0.02).max(if loose { small * 0.08 } else { 1.5 }) { 0.0 } else { r4 };
    let (l, wd, ts) = if w >= h { (w, h, t) } else { (h, w, t + FRAC_PI_2) };
    if !outer && l > wd * 1.12 && r4 > small * 0.3 {
        let e = rms(&s, &slot(c, l, wd, ts));
        if e < tol * 1.3 { return Prim::Slot { c, l, w: wd, t: ang_norm(ts) }; }
    }
    let rr = place(&fillet(&rect(-w / 2.0, -h / 2.0, w, h), &[r4; 4], false).0, c, t);
    if rms(&s, &rr) < tol && s.iter().all(|&p| rdist(p, &rr) < tol * 3.5) {
        if !outer && r4 > small * 0.4 { return Prim::Slot { c, l, w: wd, t: ang_norm(ts) }; }
        return Prim::Rect { c, w, h, t, r: r4 };
    }
    let (v, rad) = poly(r, loose);
    Prim::Poly(v, rad)
}

/// 直线拟合：质心与主方向
fn line(p: &[P]) -> (P, P) {
    let c = mul(p.iter().fold((0.0, 0.0), |s, &q| add(s, q)), 1.0 / p.len() as f64);
    let (mut xx, mut yy, mut xy) = (0.0, 0.0, 0.0);
    for &q in p { let d = sub(q, c); xx += d.0 * d.0; yy += d.1 * d.1; xy += d.0 * d.1; }
    let t = 0.5 * (2.0 * xy).atan2(xx - yy);
    (c, (t.cos(), t.sin()))
}

/// 直线加圆角的多边形；拟合不好就退回自由轮廓
fn poly(r: &[P], loose: bool) -> (Ring, Vec<f64>) {
    let g = diag(r);
    let s = sample(r, 360);
    let snapt = if loose { 0.14 } else { 0.05 };
    if r.len() <= 24 {
        let v = squash(r.to_vec(), snapt);
        if simple(&v) { let k = v.len(); return (ccw(v), vec![0.0; k]); }
    }
    let tol = if loose { g * 0.02 } else { (g * 0.005).max(1.0) };
    let coarse = dp_ring(&s, g * if loose { 0.04 } else { 0.018 });
    // 取足够长的直边
    let mut seg: Vec<(P, P, f64)> = vec![];
    for (a, b) in edges(&coarse) {
        let (u, l) = (unit(sub(b, a)), dist(a, b));
        if l < g * 0.06 { continue; }
        let on: Vec<P> = s.iter().copied().filter(|&p| { let k = dot(sub(p, a), u); k > l * 0.15 && k < l * 0.85 && fit::seg_dist(p, a, b) < tol * 2.0 }).collect();
        if on.len() < 3 { continue; }
        let (c, mut d) = line(&on);
        if dot(d, u) < 0.0 { d = mul(d, -1.0); }
        if on.iter().map(|&p| cross(d, sub(p, c)).abs()).sum::<f64>() / (on.len() as f64) > tol { continue; }
        let ang = d.1.atan2(d.0); let q = (ang / FRAC_PI_2).round() * FRAC_PI_2;
        if (ang - q).abs() < snapt { d = (q.cos().round(), q.sin().round()); }
        if let Some(last) = seg.last() { if dot(last.1, d) > 0.97 && cross(last.1, sub(c, last.0)).abs() < tol * 3.0 { continue; } }
        seg.push((c, d, l));
    }
    if seg.len() > 3 { let (f, l) = (seg[0], seg[seg.len() - 1]); if dot(f.1, l.1) > 0.97 && cross(f.1, sub(l.0, f.0)).abs() < tol * 3.0 { seg.pop(); } }
    let k = seg.len();
    if (3..=24).contains(&k) {
        let v: Option<Ring> = (0..k).map(|i| { let (a, b) = (seg[(i + k - 1) % k], seg[i]); line_x(a.0, a.1, b.0, b.1).filter(|&p| rdist(p, r) < g * 0.2) }).collect();
        if let Some(v) = v.filter(|v| simple(v) && area(v) > 0.0) {
            let rad: Vec<f64> = (0..k).map(|i| {
                let (u, w) = (unit(sub(v[(i + k - 1) % k], v[i])), unit(sub(v[(i + 1) % k], v[i])));
                let sn = (dot(u, w).clamp(-1.0, 1.0).acos() / 2.0).sin();
                let d = rdist(v[i], r);
                let rr = d * sn / (1.0 - sn);
                if d < tol * 1.8 || rr > g * 0.5 { 0.0 } else { rr }
            }).collect();
            let f = fillet(&v, &rad, false).0;
            if simple(&f) && rms(&s, &f) < tol * 1.5 && s.iter().all(|&p| rdist(p, &f) < tol * 5.0) { return (v, rad); }
        }
    }
    let mut e = g * if loose { 0.006 } else { 0.0025 };
    loop {
        let v = dp_ring(r, e);
        if v.len() <= 150 || e > g * 0.2 { let k = v.len(); return (v, vec![0.0; k]); }
        e *= 1.4;
    }
}
/// 近水平竖直的边摆正
fn squash(mut v: Ring, tol: f64) -> Ring {
    let k = v.len();
    for i in 0..k {
        let j = (i + 1) % k; let d = sub(v[j], v[i]);
        if d.1.abs() < d.0.abs() * tol { let m = (v[i].1 + v[j].1) / 2.0; v[i].1 = m; v[j].1 = m; }
        else if d.0.abs() < d.1.abs() * tol { let m = (v[i].0 + v[j].0) / 2.0; v[i].0 = m; v[j].0 = m; }
    }
    v
}

// ---------- 生成零件 ----------

pub(crate) struct B { pub part: J, pub meta: J, pub feats: Vec<J> }
impl B {
    pub(crate) fn new(name: &str, body: J) -> B {
        let ex = model::examples().remove(0).1;
        B { part: obj(vec![("version", n(1.0)), ("name", s(name)), ("calibrated", J::Bool(false)), ("printer", ex.get("printer").unwrap().clone()), ("params", J::Arr(vec![])), ("body", body)]), meta: J::Obj(vec![]), feats: vec![] }
    }
    pub(crate) fn put(&mut self, o: &mut J, id: &str, k: &str, v: f64, src: &str, why: &str) {
        set(o, k, s(&fmt(v)));
        self.mark(id, k, src, why);
    }
    pub(crate) fn mark(&mut self, id: &str, k: &str, src: &str, why: &str) { set(&mut self.meta, &format!("{}.{}", id, k), obj(vec![("src", s(src)), ("why", s(why))])); }
    pub(crate) fn feat(&mut self, kind: &str) -> (String, J) { let id = format!("f{}", self.feats.len() + 1); (id.clone(), obj(vec![("id", s(&id)), ("kind", s(kind))])) }
    pub(crate) fn raw(mut self, body: J) -> J {
        set(&mut self.part, "body", body); set(&mut self.part, "features", J::Arr(self.feats)); set(&mut self.part, "meta", self.meta); self.part
    }
    pub(crate) fn done(mut self, body: J, t: f64, o: P, k: f64, flip: bool) -> Result<J, String> {
        set(&mut self.part, "body", body);
        set(&mut self.part, "features", J::Arr(self.feats));
        set(&mut self.part, "meta", self.meta);
        set(&mut self.part, "view", obj(vec![("t", J::Num(t)), ("x", J::Num(o.0)), ("y", J::Num(o.1)), ("k", J::Num(k)), ("flip", J::Bool(flip))]));
        model::build(&self.part)?;
        Ok(self.part)
    }
}
pub(crate) fn pts_json(v: &[P], rad: &[f64], f: impl Fn(P) -> P, k: f64) -> J {
    J::Arr(v.iter().zip(rad).map(|(&p, &r)| { let q = mul(f(p), k); let mut a = vec![s(&fmt(q.0)), s(&fmt(q.1))]; if r > 0.0 { a.push(s(&fmt(r * k))); } J::Arr(a) }).collect())
}
pub(crate) fn half(x: f64) -> f64 { ((x * 2.0).round() / 2.0).max(0.5) }

/// 粗略猜类别
pub fn guess(sh: &Shapes) -> &'static str {
    if sh.outer.is_empty() { return "bracket"; }
    let (_, w, h, _) = obb(&sh.outer);
    let fill = area(&sh.outer) / (w * h);
    let th = 2.0 * area(&sh.outer) / perim(&sh.outer);
    if sh.holes.is_empty() && fill < 0.45 && th < w.min(h) * 0.3 && side_section(&sh.outer).is_ok() { return "bracket"; }
    if sh.holes.is_empty() && w.max(h) / w.min(h) > 2.2 { if let Ok(t) = profile(&sh.outer) { if t.asym < 0.03 && t.segs.len() >= 2 { return "turned"; } } }
    "plate"
}

pub fn to_part(sh: &Shapes, kind: &str, k: f64) -> Result<J, String> {
    if !(k > 0.0 && k.is_finite()) { return Err("比例不对".into()); }
    let kind = if kind.is_empty() || kind == "auto" { guess(sh) } else { kind };
    if kind == "bracket" { return bracket(sh, k); }
    if sh.outer.len() < 3 { return Err("没有找到闭合的外轮廓，请把外形画成一圈".into()); }
    match kind { "plate" => plate(sh, k), "turned" => turned(sh, k), o => Err(format!("未知类别 {}", o)) }
}

pub(crate) fn plate(sh: &Shapes, k: f64) -> Result<J, String> {
    let loose = sh.loose;
    let mut t = match fit_prim(&sh.outer, loose, true) {
        Prim::Rect { w, h, t, .. } => if !loose && h > w { t + FRAC_PI_2 } else { t },
        Prim::Circle(..) => 0.0,
        Prim::Poly(v, _) => {
            // 用最长边摆正
            let (a, b) = edges(&v).max_by(|x, y| dist(x.0, x.1).total_cmp(&dist(y.0, y.1))).unwrap();
            let l = dist(a, b); let ang = (b.1 - a.1).atan2(b.0 - a.0);
            let d = ang - (ang / FRAC_PI_2).round() * FRAC_PI_2;
            if l > diag(&v) * 0.25 && (!loose || d.abs() < 0.15) { d } else { 0.0 }
        }
        Prim::Slot { .. } => 0.0,
    };
    if t.abs() < 1e-4 { t = 0.0; }
    let mut g = sh.clone();
    g.map(|p| rot(p, -t));
    let mut b = B::new("板件", J::Null);
    let mut body = obj(vec![("kind", s("plate"))]);
    let (o, ext) = match fit_prim(&g.outer, loose, true) {
        Prim::Circle(c, r) => { set(&mut body, "shape", s("circle")); b.put(&mut body, "body", "d", 2.0 * r * k, "measured", ""); ((c.0 - r, c.1 - r), 2.0 * r) }
        Prim::Rect { c, w, h, r, .. } => {
            set(&mut body, "shape", s("rect"));
            b.put(&mut body, "body", "w", w * k, "measured", ""); b.put(&mut body, "body", "h", h * k, "measured", "");
            if r > 0.0 { b.put(&mut body, "body", "r", r * k, "measured", ""); }
            ((c.0 - w / 2.0, c.1 - h / 2.0), w.min(h))
        }
        p => {
            let (v, rad) = match p { Prim::Poly(v, r) => (v, r), _ => dp_fallback(&g.outer) };
            let bx = bbox(&fillet(&v, &rad, false).0);
            set(&mut body, "shape", s("poly")); set(&mut body, "pts", pts_json(&v, &rad, |p| sub(p, (bx[0], bx[1])), k));
            b.mark("body", "pts", "measured", "");
            ((bx[0], bx[1]), (bx[2] - bx[0]).min(bx[3] - bx[1]))
        }
    };
    b.put(&mut body, "body", "t", half((ext * k * 0.08).clamp(2.0, 10.0)), "default", "图上看不出厚度，按板的大小估");
    let snapt = if loose { 0.2 } else { 0.06 };
    let mut holes = g.holes.clone();
    holes.sort_by(|a, c| { let (p, q) = (centroid(a), centroid(c)); (p.0 / 1e-3 + p.1 * 1e-6).total_cmp(&(q.0 / 1e-3 + q.1 * 1e-6)) });
    for h in holes {
        let mut prim = fit_prim(&h, loose, false);
        if let Prim::Poly(v, _) = &prim { if !simple(v) || area(v) * k * k < 0.1 { continue; } }
        // 草图里大小相近的孔直接并成同一孔径
        if loose { if let Prim::Circle(_, r) = &mut prim {
            if let Some(d) = b.feats.iter().filter(|f| txt(f, "kind") == "hole").filter_map(|f| field(f, "d").parse::<f64>().ok()).find(|d| (d - 2.0 * *r * k).abs() < d * 0.2) { *r = d / 2.0 / k; }
        } }
        let (kind, c) = match &prim { Prim::Circle(c, _) => ("hole", *c), Prim::Slot { c, .. } => ("slot", *c), Prim::Rect { c, .. } => ("cut", *c), Prim::Poly(v, _) => { let x = bbox(v); ("cut", ((x[0] + x[2]) / 2.0, (x[1] + x[3]) / 2.0)) } };
        let (id, mut f) = b.feat(kind);
        let mut put = |f: &mut J, key: &str, v: f64| b.put(f, &id, key, v, "measured", "");
        put(&mut f, "x", (c.0 - o.0) * k); put(&mut f, "y", (c.1 - o.1) * k);
        let deg = |t: f64| { let d = snap(t, snapt).to_degrees(); (d.abs() > 0.05).then_some(d) };
        match prim {
            Prim::Circle(_, r) => put(&mut f, "d", (2.0 * r * k).max(0.5)),
            Prim::Slot { l, w, t, .. } => { put(&mut f, "l", l * k); put(&mut f, "w", w * k); if let Some(d) = deg(t) { put(&mut f, "angle", d); } }
            Prim::Rect { w, h, t, r, .. } => { set(&mut f, "shape", s("rect")); put(&mut f, "w", w * k); put(&mut f, "h", h * k);
                if r > 0.0 { put(&mut f, "r", r * k); } if let Some(d) = deg(t) { put(&mut f, "angle", d); } }
            Prim::Poly(v, rad) => { set(&mut f, "shape", s("poly")); set(&mut f, "pts", pts_json(&v, &rad, |p| sub(p, c), k)); b.mark(&id, "pts", "measured", ""); }
        }
        b.feats.push(f);
    }
    b.done(body, t, o, k, false)
}
fn dp_fallback(r: &[P]) -> (Ring, Vec<f64>) { let v = dp_ring(r, diag(r) * 0.01); let k = v.len(); (v, vec![0.0; k]) }

pub(crate) struct Prof { pub t: f64, pub o: P, /** (x0,x1,r0,r1) */ pub segs: Vec<(f64, f64, f64, f64)>, pub asym: f64 }

pub(crate) fn chords(r: &[P], x: f64) -> Option<(f64, f64)> {
    let (mut lo, mut hi) = (f64::MAX, f64::MIN);
    for (a, b) in edges(r) { if (a.0 <= x) != (b.0 <= x) { let y = a.1 + (b.1 - a.1) * (x - a.0) / (b.0 - a.0); lo = lo.min(y); hi = hi.max(y); } }
    (hi > lo).then_some((lo, hi))
}

/// 侧面轮廓 → 沿轴的若干段
pub(crate) fn profile(r: &[P]) -> Result<Prof, String> { profile_t(r, 0.0) }
pub(crate) fn profile_t(r: &[P], extra: f64) -> Result<Prof, String> {
    let (_, w, h, t) = obb(r);
    let t = if h > w { t + if t > 1e-6 { -FRAC_PI_2 } else { FRAC_PI_2 } } else { t } + extra;
    let g: Ring = r.iter().map(|&p| rot(p, -t)).collect();
    let bx = bbox(&g);
    let (l, m) = (bx[2] - bx[0], 400usize);
    if l < 1.0 { return Err("轮廓太小".into()); }
    let dx = l / m as f64;
    let ch: Vec<(f64, f64)> = (0..m).map(|i| chords(&g, bx[0] + dx * (i as f64 + 0.5)).unwrap_or(((bx[1] + bx[3]) / 2.0, (bx[1] + bx[3]) / 2.0))).collect();
    let mut mid: Vec<f64> = ch.iter().map(|c| (c.0 + c.1) / 2.0).collect();
    mid.sort_by(f64::total_cmp);
    let ax = mid[m / 2];
    let asym = ch.iter().map(|c| ((c.0 + c.1) / 2.0 - ax).abs()).sum::<f64>() / m as f64 / (bx[3] - bx[1]);
    let rad: Vec<f64> = ch.iter().map(|c| (c.1 - c.0) / 2.0).collect();
    let rmax = rad.iter().cloned().fold(0.0, f64::max);
    let eps = (rmax * 0.04).max(l * 0.008);
    // 先按陡变处切开，再各自简化
    let mut cut = vec![0];
    let steep = (eps * 1.2).max(dx * 2.5);
    let mut i = 1;
    while i < m {
        if (rad[i] - rad[i - 1]).abs() > steep || (i + 2 < m && (rad[i + 2] - rad[i - 1]).abs() > (steep * 1.5).max(dx * 7.0)) {
            let a = i; let mut b = i;
            while b + 1 < m && (0..3).any(|d| b + 1 + d < m && (rad[b + 1 + d] - rad[b + d]).abs() > steep * 0.6) { b += 1; }
            cut.push((a + b).div_ceil(2));
            i = b + 3;
        } else { i += 1; }
    }
    cut.push(m);
    let minl = 4;
    let mut segs: Vec<(usize, usize, f64, f64)> = vec![];
    for wnd in cut.windows(2) {
        let (a, b) = (wnd[0], wnd[1]);
        if b - a < minl { continue; }
        let trim = ((b - a) / 8).clamp(1, 6);
        let (ia, ib) = (a + trim, (b - trim).max(a + trim + 1));
        let run: Vec<P> = (ia..ib).map(|i| (i as f64 * dx, rad[i])).collect();
        let mut ks = fit::dp(&run, eps); ks.dedup();
        for (q, kw) in ks.windows(2).enumerate() {
            let (s0, s1) = (ia + kw[0], ia + kw[1]);
            let mut v = rad[s0..=s1].to_vec();
            let nn = v.len() as f64;
            let mx = (s1 - s0) as f64 / 2.0; let my = v.iter().sum::<f64>() / nn;
            let (sxy, sxx) = v.iter().enumerate().fold((0.0, 0.0), |c, (i, y)| (c.0 + (i as f64 - mx) * (y - my), c.1 + (i as f64 - mx).powi(2)));
            let sl = if sxx > 0.0 { sxy / sxx } else { 0.0 };
            let (e0, e1) = (if q == 0 { a } else { s0 }, if q + 2 == ks.len() { b } else { s1 });
            let ctr = s0 as f64 + mx + 0.5;
            let (mut r0, mut r1) = ((my + sl * (e0 as f64 - ctr)).max(0.0), (my + sl * (e1 as f64 - ctr)).max(0.0));
            if (r1 - r0).abs() < eps * 1.5 { v.sort_by(f64::total_cmp); r0 = v[v.len() / 2]; r1 = r0; }
            if e1 > e0 { segs.push((e0, e1, r0, r1)); }
        }
        if ks.len() < 2 { segs.push((a, b, rad[ia], rad[ia])); }
    }
    if segs.is_empty() { return Err("认不出回转轮廓".into()); }
    // 补齐被丢掉的碎段，合并近似段
    segs[0].0 = 0; let last = segs.len() - 1; segs[last].1 = m;
    for i in 1..segs.len() { let c = (segs[i - 1].1 + segs[i].0) / 2; segs[i - 1].1 = c; segs[i].0 = c; }
    let mut out: Vec<(f64, f64, f64, f64)> = vec![];
    for (a, b, r0, r1) in segs {
        let (x0, x1) = (a as f64 * dx, b as f64 * dx);
        if let Some(p) = out.last_mut() {
            if p.2 == p.3 && r0 == r1 && (p.2 - r0).abs() < eps { p.2 = (p.2 * (p.1 - p.0) + r0 * (x1 - x0)) / (x1 - p.0); p.3 = p.2; p.1 = x1; continue; }
            if (p.3 - r0).abs() < eps { let c = if r0 == r1 { r0 } else if p.2 == p.3 { p.3 } else { (p.3 + r0) / 2.0 }; p.3 = c; out.push((x0, x1, c, r1)); continue; }
        }
        out.push((x0, x1, r0, r1));
    }
    if out.len() > 40 { return Err("轮廓太碎，不像回转件".into()); }
    Ok(Prof { t, o: (bx[0], ax), segs: out, asym })
}

fn turned(sh: &Shapes, k: f64) -> Result<J, String> {
    let mut p = profile(&sh.outer)?;
    // 接近方形时选更对称的一根轴
    let (_, w, h, _) = obb(&sh.outer);
    if w.max(h) / w.min(h) < 1.3 {
        let alt = profile_t(&sh.outer, FRAC_PI_2)?;
        let up = |q: &Prof| (q.t.sin()).abs() > 0.7;
        if alt.asym + 0.01 < p.asym || (alt.asym - p.asym).abs() <= 0.01 && up(&alt) { p = alt; }
    }
    let total = p.segs[p.segs.len() - 1].1;
    // 粗的一头朝下
    let (a, z) = (p.segs[0], p.segs[p.segs.len() - 1]);
    let flip = (z.3 + z.2) > (a.2 + a.3) * 1.1;
    if flip { p.segs.reverse(); for q in &mut p.segs { *q = (total - q.1, total - q.0, q.3, q.2); } }
    let mut b = B::new("回转件", J::Null);
    let mut segs = vec![];
    for (i, q) in p.segs.iter().enumerate() {
        let id = format!("s{}", i + 1); let mut f = obj(vec![("id", s(&id))]);
        b.put(&mut f, &id, "len", (q.1 - q.0) * k, "measured", "");
        b.put(&mut f, &id, "d", (2.0 * q.2 * k).max(0.4), "measured", "");
        if q.3 != q.2 { b.put(&mut f, &id, "d2", (2.0 * q.3 * k).max(0.4), "measured", ""); }
        segs.push(f);
    }
    b.done(obj(vec![("kind", s("turned")), ("segs", J::Arr(segs))]), p.t, p.o, k, flip)
}

pub(crate) fn turn(a: P, b: P, c: P) -> f64 { cross(sub(b, a), sub(c, b)).atan2(dot(sub(b, a), sub(c, b))) }

/// 等厚截面 → (中心线折点, 厚度)，已转到摆正后的坐标
pub(crate) fn side_section(r: &[P]) -> Result<(Vec<P>, f64, f64), String> {
    let err = || "这个截面不像等厚的折弯件。可以改用折线画出支架的侧面".to_string();
    let t = obb(r).3;
    let t = if t.abs() > 0.7 { 0.0 } else { t };
    let g0: Ring = r.iter().map(|&p| rot(p, -t)).collect();
    let th0 = 2.0 * area(r) / perim(r);
    if th0 <= 0.0 || area(r) / (th0 * th0) < 5.0 { return Err(err()); }
    let v = dp_ring(&g0, (th0 * 0.35).max(diag(r) * 0.01));
    let k = v.len();
    if !(6..=24).contains(&k) { return Err(err()); }
    // 估计厚度：找平行且相对的长边
    let e: Vec<(P, P)> = edges(&v).collect();
    let same = |i: usize, j: usize, th: f64| -> bool {
        let (a, b) = e[i]; let (c, d) = e[j]; let (u, w) = (unit(sub(b, a)), unit(sub(d, c)));
        dot(u, w) < -0.95 && { let off = cross(u, sub(lerp(c, d, 0.5), a)); off > th * 0.5 && off < th * 1.8 } &&
            { let (s0, s1) = (dot(u, sub(d, a)), dot(u, sub(c, a))); s1.min(dist(a, b)) - s0.max(0.0) > th * 0.3 }
    };
    // 两端短边：长度接近厚度
    let cap = |i: usize| { let l = dist(e[i].0, e[i].1); l < th0 * 2.0 && !(0..k).any(|j| j != i && same(i, j, th0)) && dist(e[(i + 1) % k].0, e[(i + 1) % k].1) > l && dist(e[(i + k - 1) % k].0, e[(i + k - 1) % k].1) > l };
    let caps: Vec<usize> = (0..k).filter(|&i| cap(i)).collect();
    let (a, b) = match caps.as_slice() { [a, b] => (*a, *b), _ => return Err(err()) };
    let side1: Vec<P> = (a + 1..=b).map(|i| v[i % k]).collect();
    let side2: Vec<P> = (b + 1..=a + k).rev().map(|i| v[i % k]).collect();
    if side1.len() != side2.len() || side1.len() < 3 { return Err(err()); }
    let mut c: Vec<P> = side1.iter().zip(&side2).map(|(&p, &q)| lerp(p, q, 0.5)).collect();
    let len = fit::length(&c);
    let th = area(r) / len;
    // 让第一段对齐
    let d = sub(c[1], c[0]);
    let fix = (d.1.atan2(d.0)) - (d.1.atan2(d.0) / FRAC_PI_2).round() * FRAC_PI_2;
    for p in &mut c { *p = rot(*p, -fix); }
    Ok((squash_open(c, 0.1), th, t + fix))
}
pub(crate) fn squash_open(mut v: Vec<P>, tol: f64) -> Vec<P> {
    for i in 1..v.len() { let d = sub(v[i], v[i - 1]);
        if d.1.abs() < d.0.abs() * tol { v[i].1 = v[i - 1].1 } else if d.0.abs() < d.1.abs() * tol { v[i].0 = v[i - 1].0 } }
    v
}

pub(crate) fn bracket(sh: &Shapes, k: f64) -> Result<J, String> {
    let line = sh.open.iter().find(|o| o.len() >= 3);
    let use_line = line.is_some_and(|o| sh.outer.is_empty() || fit::length(o) > perim(&sh.outer) * 0.4);
    let (mut c, th, t) = if use_line {
        let o = line.unwrap(); let g = diag(o);
        let mut v: Vec<P> = fit::dp(o, g * 0.04).into_iter().map(|i| o[i]).collect();
        v = squash_open(v, 0.18);
        // 去掉近乎直线的折点
        let mut i = 1; while i + 1 < v.len() { if turn(v[i - 1], v[i], v[i + 1]).abs() < 0.2 { v.remove(i); } else { i += 1; } }
        (squash_open(v, 0.18), None, 0.0)
    } else if sh.outer.len() >= 3 { let (c, th, t) = side_section(&sh.outer)?; (c, Some(th), t) }
    else { return Err("支架需要一条带折弯的折线，或一个等厚的侧面截面".into()); };
    if c.len() < 3 || c.len() > 9 { return Err("支架需要 2 到 8 段翼板".into()); }
    // 选一端作底：第一段水平、零件在它上方、向左转
    let last = c.len() - 1;
    let score = |v: &[P]| { let n = v.len(); let d = unit(sub(v[1], v[0])); let base = (dot(d, (1.0, 0.0)).abs() > 0.95) as i32 * 4;
        let up = (v[n - 1].1 > v[0].1 + 1e-6) as i32 * 2; base + up + (turn(v[0], v[1], v[2]) > 0.0) as i32 };
    let rev: Vec<P> = c.iter().rev().copied().collect();
    if score(&rev) > score(&c) { c = rev; }
    let total = fit::length(&c) * k;
    let thk = match th { Some(x) => x * k, None => half((total * 0.04).clamp(2.0, 8.0)) };
    let snapt = if sh.loose { 10.0 } else { 5.0 };
    let bend: Vec<f64> = (0..=last).map(|i| { if i == 0 || i == last { return 0.0; } let r = turn(c[i - 1], c[i], c[i + 1]).to_degrees(); if (r.abs() - 90.0).abs() < snapt { 90f64.copysign(r) } else { r.round() } }).collect();
    // 单线草图直接把画出的长度当外边长
    let ext = |i: usize| if th.is_none() { 0.0 } else { (bend[i].to_radians().abs() / 2.0).tan() * thk / 2.0 };
    let mut b = B::new("支架", J::Null);
    let mut body = obj(vec![("kind", s("bracket"))]);
    b.put(&mut body, "body", "w", half((total * 0.25).clamp(10.0, 60.0)), "default", "侧视图看不出宽度");
    if th.is_some() { b.put(&mut body, "body", "t", thk, "measured", ""); } else { b.put(&mut body, "body", "t", thk, "default", "单线草图没有厚度"); }
    let mut fl = vec![];
    for i in 0..last {
        let id = format!("k{}", i + 1); let mut f = obj(vec![("id", s(&id))]);
        b.put(&mut f, &id, "len", dist(c[i], c[i + 1]) * k + ext(i) + ext(i + 1), "measured", "");
        if i + 1 < last { b.put(&mut f, &id, "bend", bend[i + 1], "measured", ""); }
        fl.push(f);
    }
    set(&mut body, "flanges", J::Arr(fl));
    b.done(body, t, c[0], k, false)
}
