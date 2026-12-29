//! geom-snap: 零模型热路径。纯数学、确定性、可复现、无 FFI、无网络。
//! 全部阈值集中配置，便于用固定测试集做召回率/规整度验收。

pub mod fit;
use ink_core::{BBox, Element, Point};

pub const RESAMPLE_N: usize = 64;

#[derive(Clone, Debug)]
pub struct SnapOptions {
    pub ortho_deg: f64,          // 水平/垂直吸附容差
    pub right_deg: f64,          // 直角容差
    pub corner_ratio: f64,       // DP 简化容差 = 包围盒对角 × 该比例
    pub closed_gap_ratio: f64,   // 首尾间隙 < 路径长 × 该比例 视为闭合
    pub line_deviation_ratio: f64,
    pub circle_rms_ratio: f64,   // rms/r < 该值才接受圆
    pub join_ratio: f64,         // 端点吸附 = 草图对角 × 该比例
    pub min_screen_size: f64,
}

impl Default for SnapOptions {
    fn default() -> Self {
        SnapOptions {
            ortho_deg: 8.0, right_deg: 12.0, corner_ratio: 0.015,
            closed_gap_ratio: 0.18, line_deviation_ratio: 0.035,
            circle_rms_ratio: 0.07, join_ratio: 0.06, min_screen_size: 25.0,
        }
    }
}

#[derive(Clone, Debug)]
pub struct FitResult {
    pub element: Element,
    /// 确定性置信度：由拟合误差推出，不是模型概率
    pub confidence: f32,
    pub explanation: String,
    /// 归一化残差；超过升级阈值时才允许交给语义层
    pub residual: f64,
}

// ---------- 基础工具 ----------

fn dist_seg(p: &Point, a: &Point, b: &Point) -> f64 {
    let dx = b.x - a.x; let dy = b.y - a.y;
    let l2 = dx * dx + dy * dy;
    if l2 < 1e-12 { return p.dist(a); }
    let mut t = ((p.x - a.x) * dx + (p.y - a.y) * dy) / l2;
    t = t.max(0.0).min(1.0);
    let px = a.x + t * dx; let py = a.y + t * dy;
    ((p.x - px).powi(2) + (p.y - py).powi(2)).sqrt()
}

/// 按弧长均匀重采样到 n 点，降低后续计算量并统一特征尺度。
pub fn resample(pts: &[Point], n: usize) -> Vec<Point> {
    if pts.len() < 2 { return pts.to_vec(); }
    let total: f64 = pts.windows(2).map(|w| w[0].dist(&w[1])).sum();
    if total < 1e-9 { return vec![pts[0].clone(); n]; }
    let step = total / (n - 1) as f64;
    let mut out = Vec::with_capacity(n);
    out.push(pts[0].clone());
    let mut seg = 1usize;
    let mut acc = 0.0f64;
    let mut target = step;
    while out.len() < n - 1 && seg < pts.len() {
        let a = &pts[seg - 1]; let b = &pts[seg];
        let d = a.dist(b);
        if acc + d >= target {
            let r = (target - acc) / d;
            out.push(Point::new(a.x + r * (b.x - a.x), a.y + r * (b.y - a.y),
                                a.t, a.pressure + r as f32 * (b.pressure - a.pressure)));
            target += step;
        } else { acc += d; seg += 1; }
    }
    out.push(pts[pts.len() - 1].clone());
    out
}

/// Douglas–Peucker 简化，返回保留点的索引。
pub fn simplify(pts: &[Point], eps: f64) -> Vec<usize> {
    if pts.len() < 3 { return (0..pts.len()).collect(); }
    let mut keep = vec![false; pts.len()];
    keep[0] = true; keep[pts.len() - 1] = true;
    let mut stack = vec![(0usize, pts.len() - 1)];
    while let Some((s, e)) = stack.pop() {
        let mut best = 0.0; let mut idx = s;
        for i in s + 1..e {
            let d = dist_seg(&pts[i], &pts[s], &pts[e]);
            if d > best { best = d; idx = i; }
        }
        if best > eps {
            keep[idx] = true;
            if idx > s + 1 { stack.push((s, idx)); }
            if idx + 1 < e { stack.push((idx, e)); }
        }
    }
    (0..pts.len()).filter(|&i| keep[i]).collect()
}

/// 最小二乘直线：PCA 主方向 + 端点投影，返回 (from, to, rms)。
pub fn fit_line(pts: &[Point]) -> ((f64, f64), (f64, f64), f64) {
    let n = pts.len() as f64;
    let mx = pts.iter().map(|p| p.x).sum::<f64>() / n;
    let my = pts.iter().map(|p| p.y).sum::<f64>() / n;
    let mut sxx = 0.0; let mut syy = 0.0; let mut sxy = 0.0;
    for p in pts {
        let u = p.x - mx; let v = p.y - my;
        sxx += u * u; syy += v * v; sxy += u * v;
    }
    let theta = 0.5 * (2.0 * sxy).atan2(sxx - syy);
    let (dx, dy) = (theta.cos(), theta.sin());
    let mut lo = f64::MAX; let mut hi = f64::MIN; let mut err = 0.0;
    for p in pts {
        let u = p.x - mx; let v = p.y - my;
        let t = u * dx + v * dy;
        lo = lo.min(t); hi = hi.max(t);
        let e = u * dy - v * dx;
        err += e * e;
    }
    ((mx + lo * dx, my + lo * dy), (mx + hi * dx, my + hi * dy), (err / n).sqrt())
}

/// Kåsa 最小二乘圆拟合，坐标先减均值以稳定求和。
pub fn fit_circle(pts: &[Point]) -> Option<(f64, f64, f64, f64)> {
    let n = pts.len() as f64;
    let mx = pts.iter().map(|p| p.x).sum::<f64>() / n;
    let my = pts.iter().map(|p| p.y).sum::<f64>() / n;
    let (mut suu, mut svv, mut suv) = (0.0, 0.0, 0.0);
    let (mut suuu, mut svvv, mut suvv, mut svuu) = (0.0, 0.0, 0.0, 0.0);
    for p in pts {
        let u = p.x - mx; let v = p.y - my;
        suu += u * u; svv += v * v; suv += u * v;
        suuu += u * u * u; svvv += v * v * v;
        suvv += u * v * v; svuu += v * u * u;
    }
    let det = suu * svv - suv * suv;
    if det.abs() < 1e-12 { return None; }
    let a = (suuu + suvv) / 2.0; let b = (svvv + svuu) / 2.0;
    let uc = (a * svv - b * suv) / det;
    let vc = (b * suu - a * suv) / det;
    let cx = mx + uc; let cy = my + vc;
    let r = (uc * uc + vc * vc + (suu + svv) / n).sqrt();
    let rms = (pts.iter().map(|p| ((p.x - cx).powi(2) + (p.y - cy).powi(2)).sqrt() - r)
               .map(|e| e * e).sum::<f64>() / n).sqrt();
    Some((cx, cy, r, rms))
}

/// 累计转角（按笔序，unwrap 到 (-π, π]），用于区分整圆与圆弧。
pub fn turn_about_center(pts: &[Point], cx: f64, cy: f64) -> f64 {
    let mut sum = 0.0;
    for w in pts.windows(2) {
        let a0 = (w[0].y - cy).atan2(w[0].x - cx);
        let a1 = (w[1].y - cy).atan2(w[1].x - cx);
        let mut d = a1 - a0;
        while d > std::f64::consts::PI { d -= 2.0 * std::f64::consts::PI; }
        while d <= -std::f64::consts::PI { d += 2.0 * std::f64::consts::PI; }
        sum += d;
    }
    sum
}

/// 方向吸附到 π/2 倍数；容差内才吸附，否则原样返回。
pub fn square_angle(a: f64, ortho_deg: f64) -> f64 {
    let q = (a / (std::f64::consts::PI / 2.0)).round() * (std::f64::consts::PI / 2.0);
    if (a - q).abs() <= ortho_deg * std::f64::consts::PI / 180.0 { q } else { a }
}

/// 闭合折线上某点的转角强度（0 = 共线，越大越像角点）
fn corner_strength(v: &[(f64, f64)], i: usize) -> f64 {
    let n = v.len();
    if n < 3 { return 0.0; }
    let (a, b, c) = (v[(i + n - 1) % n], v[i], v[(i + 1) % n]);
    let d1 = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt().max(1e-9);
    let d2 = ((c.0 - b.0).powi(2) + (c.1 - b.1).powi(2)).sqrt().max(1e-9);
    let u = ((b.0 - a.0) / d1, (b.1 - a.1) / d1);
    let w = ((c.0 - b.0) / d2, (c.1 - b.1) / d2);
    1.0 - (u.0 * w.0 + u.1 * w.1)
}

/// 取转角最强的 k 个点，并保持笔序。让 DP 多保留几个采样点也能稳稳找到四角。
fn pick_corners(v: &[(f64, f64)], k: usize) -> Vec<(f64, f64)> {
    let mut idx: Vec<usize> = (0..v.len()).collect();
    idx.sort_by(|&a, &b| corner_strength(v, b).partial_cmp(&corner_strength(v, a)).unwrap());
    let mut top: Vec<usize> = idx.into_iter().take(k).collect();
    top.sort_unstable();
    top.into_iter().map(|i| v[i]).collect()
}

fn line_cross(l0: (f64, f64), l: (f64, f64), m0: (f64, f64), m: (f64, f64)) -> Option<(f64, f64)> {
    let det = l.0 * m.1 - l.1 * m.0;
    if det.abs() < 1e-9 { return None; }
    let t = ((m0.0 - l0.0) * m.1 - (m0.1 - l0.1) * m.0) / det;
    Some((l0.0 + l.0 * t, l0.1 + l.1 * t))
}

// ---------- 主分类器 ----------

/// 单个笔画 → 一个规整图元。纯确定性：同一输入永远同一输出。
pub fn classify(stroke: &[Point], opt: &SnapOptions) -> Option<FitResult> {
    if stroke.len() < 2 { return None; }
    let bbox = BBox::from_points(stroke);
    if bbox.diag() < opt.min_screen_size { return None; }
    let pts = resample(stroke, RESAMPLE_N);
    let path_len: f64 = pts.windows(2).map(|w| w[0].dist(&w[1])).sum();
    let gap = pts[0].dist(&pts[pts.len() - 1]);
    let closed = gap < opt.closed_gap_ratio * path_len;
    let eps = (opt.corner_ratio * bbox.diag()).max(1e-6);

    // 1) 直线：最大偏离小、且首尾跨度接近整条路径
    let (from, to, line_rms) = fit_line(&pts);
    let max_dev = pts.iter().map(|p| dist_seg(p, &pts[0], &pts[pts.len() - 1])).fold(0.0, f64::max);
    let straight = max_dev <= eps.max(opt.line_deviation_ratio * gap) && gap > 0.9 * path_len;
    if straight {
        let ang = (to.1 - from.1).atan2(to.0 - from.0);
        let sa = square_angle(ang, opt.ortho_deg);
        let (mut a, mut b) = (from, to);
        // sa != ang 表示发生了角度吸附；此时把端点压到共享坐标，做成精确水平/垂直
        if (sa - ang).abs() > 1e-12 {
            // 精确水平/垂直：共享一个坐标，避免 cos 的 6e-17 残差
            if (sa / (std::f64::consts::PI / 2.0)).round().abs() % 2.0 == 0.0 {
                let y = (a.1 + b.1) / 2.0; a.1 = y; b.1 = y;
            } else {
                let x = (a.0 + b.0) / 2.0; a.0 = x; b.0 = x;
            }
        }
        return Some(FitResult {
            element: Element::Line { from: a, to: b },
            confidence: confidence_from(line_rms, bbox.diag()),
            explanation: format!("直线拟合 rms={:.3}，正交吸附={}", line_rms, (sa - ang).abs() > 1e-12),
            residual: line_rms / bbox.diag().max(1e-6),
        });
    }

    // 2) 圆 / 椭圆近似：Kåsa 拟合 + 转角判定
    if let Some((cx, cy, r, rms)) = fit_circle(&pts) {
        let turn = turn_about_center(&pts, cx, cy);
        if rms / r < opt.circle_rms_ratio && r < 3.0 * bbox.diag()
            && turn.abs() > 0.85 * 2.0 * std::f64::consts::PI {
            let (sm, sn) = if bbox.width() >= bbox.height() {
                (bbox.width() / 2.0, bbox.height() / 2.0)
            } else { (bbox.height() / 2.0, bbox.width() / 2.0) };
            // 近圆判定：长短轴差 < 8% 则吸附成正圆
            let (sm, sn) = if (sm - sn).abs() / sm.max(1e-6) < 0.08 { (r, r) } else { (sm, sn) };
            return Some(FitResult {
                element: Element::Ellipse { center: (cx, cy), semi_major: sm, semi_minor: sn, rotation: 0.0 },
                confidence: confidence_from(rms, bbox.diag()),
                explanation: format!("Kåsa 圆拟合 rms/r={:.4}，累计转角={:.2}π", rms / r, turn / std::f64::consts::PI),
                residual: (rms / r).min(1.0),
            });
        }
    }

    // 3) 折线 / 多边形：DP 简化 → 角点 → 平方化 → 交点重建
    let idx = simplify(&pts, eps);
    let mut v: Vec<(f64, f64)> = idx.iter().map(|&i| (pts[i].x, pts[i].y)).collect();
    if closed && v.len() > 2 && v[0] == v[v.len() - 1] { v.pop(); }
    if closed && (4..=10).contains(&v.len()) {
        // DP 可能在角点附近多留采样点，取转角最强的 4 个，保持笔序
        let v = pick_corners(&v, 4);
        // 四边且接近直角 → 按首边方向重建精确矩形（保留倾斜）
        let sides: Vec<(f64, f64)> = (0..4).map(|i| {
            let a = v[i]; let b = v[(i + 1) % 4];
            let l = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt().max(1e-9);
            ((b.0 - a.0) / l, (b.1 - a.1) / l)
        }).collect();
        let mut right = true;
        for i in 0..4 {
            let dot = sides[i].0 * sides[(i + 1) % 4].0 + sides[i].1 * sides[(i + 1) % 4].1;
            if dot.abs() > (opt.right_deg * std::f64::consts::PI / 180.0).sin() { right = false; }
        }
        if right {
            let base = square_angle((sides[0].1).atan2(sides[0].0), opt.ortho_deg);
            let u = (base.cos(), base.sin());
            let w = (-base.sin(), base.cos());
            let mut lines = Vec::new();
            for i in 0..4 {
                let a = v[i]; let b = v[(i + 1) % 4];
                let mid = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
                let d = if i % 2 == 0 { u } else { w };
                lines.push((mid, d));
            }
            let corners = [
                line_cross(lines[3].0, lines[3].1, lines[0].0, lines[0].1),
                line_cross(lines[0].0, lines[0].1, lines[1].0, lines[1].1),
                line_cross(lines[1].0, lines[1].1, lines[2].0, lines[2].1),
                line_cross(lines[2].0, lines[2].1, lines[3].0, lines[3].1),
            ];
            if corners.iter().all(|c| c.is_some()) {
                let c: [(f64, f64); 4] = corners.map(|x| x.unwrap());
                return Some(FitResult {
                    element: Element::Rect { corners: c },
                    confidence: 0.95,
                    explanation: format!("闭合四边、直角容差 {}° 内，按首边平方化重建角点", opt.right_deg),
                    residual: eps / bbox.diag(),
                });
            }
        }
    }
    if v.len() == 3 && closed {
        return Some(FitResult {
            element: Element::Triangle { vertices: [v[0], v[1], v[2]] },
            confidence: 0.9, explanation: "闭合三边，保留真实角点".into(), residual: eps / bbox.diag(),
        });
    }
    if v.len() < 2 { return None; }
    let n_corners = v.len();
    Some(FitResult {
        element: Element::Polyline { points: v },
        confidence: 0.6,
        explanation: format!("未命中确定性图元，保留简化折线（{} 个角点）", n_corners),
        residual: 1.0, // 交给语义层的升级信号
    })
}

fn confidence_from(rms: f64, diag: f64) -> f32 {
    (1.0 - (rms / diag.max(1e-6)).min(1.0) * 4.0).max(0.1) as f32
}

/// 端点吸附：把松散端点拉到最近角点，容差 = 草图对角 × join_ratio。
pub fn join_endpoints(elements: &mut [Element], opt: &SnapOptions) -> usize {
    let mut corners: Vec<(f64, f64)> = Vec::new();
    for e in elements.iter() {
        match e {
            Element::Line { from, to } => { corners.push(*from); corners.push(*to); }
            Element::Rect { corners: c } => corners.extend_from_slice(c),
            Element::Triangle { vertices } => corners.extend_from_slice(vertices),
            Element::Polyline { points } => { if let Some(p) = points.first() { corners.push(*p); }
                                              if let Some(p) = points.last() { corners.push(*p); } }
            _ => {}
        }
    }
    if corners.is_empty() { return 0; }
    let bb = {
        let mut min_x = f64::MAX; let mut min_y = f64::MAX;
        let mut max_x = f64::MIN; let mut max_y = f64::MIN;
        for &(x, y) in &corners {
            min_x = min_x.min(x); min_y = min_y.min(y);
            max_x = max_x.max(x); max_y = max_y.max(y);
        }
        ((max_x - min_x).powi(2) + (max_y - min_y).powi(2)).sqrt()
    };
    let tol = opt.join_ratio * bb;
    let snap = |p: &mut (f64, f64)| -> bool {
        let mut best: Option<((f64, f64), f64)> = None;
        for &c in &corners {
            let d = ((p.0 - c.0).powi(2) + (p.1 - c.1).powi(2)).sqrt();
            if d > 1e-9 && d <= tol && best.map_or(true, |(_, bd)| d < bd) { best = Some((c, d)); }
        }
        if let Some((c, _)) = best { *p = c; true } else { false }
    };
    let mut joined = 0;
    for e in elements.iter_mut() {
        match e {
            Element::Line { from, to } => {
                if snap(from) { joined += 1; }
                if snap(to) { joined += 1; }
            }
            Element::Polyline { points } => {
                // 逐个借用，避免同时持有两个可变引用
                if let Some(p) = points.first_mut() { if snap(p) { joined += 1; } }
                if let Some(p) = points.last_mut() { if snap(p) { joined += 1; } }
            }
            _ => {}
        }
    }
    joined
}

/// 升级阀门：只有几何层拿不准，才允许进入冷路径（语义/Provider）。
pub const ESCALATE_RESIDUAL: f64 = 0.8;
pub const ESCALATE_CONFIDENCE: f32 = 0.35;

pub fn should_escalate(fit: &FitResult) -> bool {
    fit.residual >= ESCALATE_RESIDUAL || fit.confidence <= ESCALATE_CONFIDENCE
}

#[cfg(test)]
mod tests {
    use super::*;
    fn p(x: f64, y: f64, t: u64) -> Point { Point::new(x, y, t, 1.0) }
    #[test]
    fn wobbly_line_becomes_exact_horizontal() {
        let s = vec![p(0.0, 0.0, 0), p(25.0, 1.2, 10), p(50.0, -0.8, 20),
                     p(75.0, 0.9, 30), p(100.0, 0.0, 40)];
        let f = classify(&s, &SnapOptions::default()).unwrap();
        match f.element {
            Element::Line { from, to } => assert!((from.1 - to.1).abs() < 1e-9),
            _ => panic!("应为直线"),
        }
    }
    #[test]
    fn crooked_square_becomes_rect() {
        let s = vec![p(10.0, 10.0, 0), p(92.0, 12.0, 10), p(90.0, 88.0, 20),
                     p(11.0, 90.0, 30), p(10.0, 10.0, 40)];
        let f = classify(&s, &SnapOptions::default()).unwrap();
        assert_eq!(f.element.kind(), "rect");
    }
    #[test]
    fn noisy_circle_becomes_ellipse() {
        let mut s = Vec::new();
        for i in 0..64 {
            let a = i as f64 / 64.0 * 2.0 * std::f64::consts::PI;
            let jitter = if i % 7 == 0 { 1.5 } else { 0.0 };
            s.push(p(100.0 + (50.0 + jitter) * a.cos(), 100.0 + 50.0 * a.sin(), i as u64));
        }
        let f = classify(&s, &SnapOptions::default()).unwrap();
        assert_eq!(f.element.kind(), "ellipse");
    }
    #[test]
    fn deterministic() {
        let s = vec![p(0.0, 0.5, 0), p(30.0, 0.0, 1), p(60.0, 0.4, 2)];
        let a = classify(&s, &SnapOptions::default()).unwrap();
        let b = classify(&s, &SnapOptions::default()).unwrap();
        assert_eq!(a.element, b.element);
    }
}
