//! 参考图矢量化 → `MotifDef`：确定性、零依赖。
//!
//! 背景判定 → 前景颜色 k-means → 堆叠图层（第 i 层覆盖第 i..n 个颜色，逐层叠画后每个像素恰好是自己的颜色，
//! 色块之间不会露缝）→ 像素边界轮廓（外轮廓与孔洞方向相反，非零环绕规则下孔洞自然镂空）→ RDP 简化 →
//! 保留尖角的三次贝塞尔 → 按内容盒归一化到 0..1（等比、贴底居中）→ 按面积分配色调角色并生成调色板。

use crate::{Class, Facing, Fit, Ink, MotifDef, Part, PartDef, Shape, Style};

#[derive(Clone, Debug)]
pub struct TraceOptions {
    /// 前景颜色数（2..=7，对应可用的实色角色）
    pub colors: usize,
    pub class: Class,
    pub faces: Facing,
    /// 轮廓简化容差（像素）
    pub tolerance: f64,
    /// 去掉原图自带的接触阴影并换成模板标准阴影
    pub shadow: bool,
    /// 按人体结构识别头、躯干、四肢并绑定骨架
    pub human: bool,
}

impl Default for TraceOptions {
    fn default() -> Self { TraceOptions { colors: 5, class: Class::Prop, faces: Facing::Front, tolerance: 1.2, shadow: true, human: false } }
}

const ROLES: [Ink; 7] = [Ink::Primary, Ink::Secondary, Ink::Accent, Ink::Skin, Ink::Hair, Ink::Metal, Ink::Dark];

fn px(rgba: &[u8], w: usize, x: usize, y: usize) -> [u8; 4] {
    let i = (y * w + x) * 4;
    [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
}
fn d2(a: [f64; 3], b: [f64; 3]) -> f64 { (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2) }
pub(crate) fn hex(c: [f64; 3]) -> String { format!("#{:02x}{:02x}{:02x}", c[0].round() as u8, c[1].round() as u8, c[2].round() as u8) }
fn luma(c: [f64; 3]) -> f64 { 0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2] }

/// 前景掩码：有透明像素时按 alpha，否则以边框最常见颜色为背景。
fn foreground(rgba: &[u8], w: usize, h: usize) -> (Vec<bool>, Option<[f64; 3]>) {
    let transparent = (0..w * h).any(|i| rgba[i * 4 + 3] < 128);
    if transparent { return ((0..w * h).map(|i| rgba[i * 4 + 3] >= 128).collect(), None); }
    let mut counts: std::collections::HashMap<[u8; 3], usize> = std::collections::HashMap::new();
    let mut border = |x: usize, y: usize| {
        let p = px(rgba, w, x, y);
        *counts.entry([p[0] >> 3, p[1] >> 3, p[2] >> 3]).or_default() += 1;
    };
    for x in 0..w { border(x, 0); border(x, h - 1); }
    for y in 0..h { border(0, y); border(w - 1, y); }
    let key = counts.into_iter().max_by_key(|(k, n)| (*n, *k)).map(|(k, _)| k).unwrap_or([31, 31, 31]);
    let bg = [(key[0] as f64 + 0.5) * 8.0, (key[1] as f64 + 0.5) * 8.0, (key[2] as f64 + 0.5) * 8.0];
    ((0..w * h).map(|i| {
        let c = [rgba[i * 4] as f64, rgba[i * 4 + 1] as f64, rgba[i * 4 + 2] as f64];
        d2(c, bg) > 30.0f64.powi(2)
    }).collect(), Some(bg))
}

/// 去掉原图自带的接触阴影：内容盒底部 15% 内、近无彩、比背景略暗（不透明底）或半透明暗色（透明底）的像素。
fn strip_ground_shadow(rgba: &[u8], w: usize, h: usize, fg: &mut [bool], bg: Option<[f64; 3]>) {
    let Some(y1) = (0..h).rev().find(|&y| (0..w).any(|x| fg[y * w + x])) else { return };
    let Some(y0) = (0..h).find(|&y| (0..w).any(|x| fg[y * w + x])) else { return };
    let band = y1 as f64 - 0.15 * (y1 - y0 + 1) as f64;
    for y in 0..h {
        if (y as f64) < band { continue; }
        for x in 0..w {
            let i = y * w + x;
            if !fg[i] { continue; }
            let c = [rgba[i * 4] as f64, rgba[i * 4 + 1] as f64, rgba[i * 4 + 2] as f64];
            let chroma = c.iter().cloned().fold(f64::MIN, f64::max) - c.iter().cloned().fold(f64::MAX, f64::min);
            let shadow = chroma < 14.0 && match bg {
                Some(b) => luma(c) < luma(b) && luma(c) > luma(b) - 75.0,
                None => rgba[i * 4 + 3] < 230,
            };
            if shadow { fg[i] = false; }
        }
    }
}

/// 确定性 k-means：首中心取均值，其余取离已有中心最远的采样点。
fn kmeans(samples: &[[f64; 3]], k: usize) -> Vec<[f64; 3]> {
    let mean = samples.iter().fold([0.0; 3], |a, c| [a[0] + c[0], a[1] + c[1], a[2] + c[2]]);
    let n = samples.len().max(1) as f64;
    let mut centers = vec![[mean[0] / n, mean[1] / n, mean[2] / n]];
    while centers.len() < k {
        let far = samples.iter().max_by(|a, b| {
            let da = centers.iter().map(|c| d2(**a, *c)).fold(f64::MAX, f64::min);
            let db = centers.iter().map(|c| d2(**b, *c)).fold(f64::MAX, f64::min);
            da.total_cmp(&db)
        });
        match far { Some(f) if centers.iter().all(|c| d2(*f, *c) > 1.0) => centers.push(*f), _ => break }
    }
    for _ in 0..12 {
        let mut acc = vec![[0.0f64; 4]; centers.len()];
        for s in samples {
            let i = nearest(&centers, *s);
            acc[i][0] += s[0]; acc[i][1] += s[1]; acc[i][2] += s[2]; acc[i][3] += 1.0;
        }
        for (c, a) in centers.iter_mut().zip(&acc) { if a[3] > 0.0 { *c = [a[0] / a[3], a[1] / a[3], a[2] / a[3]]; } }
    }
    centers
}

fn nearest(centers: &[[f64; 3]], c: [f64; 3]) -> usize {
    (0..centers.len()).min_by(|&a, &b| d2(c, centers[a]).total_cmp(&d2(c, centers[b]))).unwrap_or(0)
}

/// 像素边界轮廓：每个前景像素与空邻居之间的边按顺时针（屏幕坐标）定向，串成闭环。
/// 外轮廓顺时针、孔洞逆时针；对角相接处优先右转，保持对角像素分离。
pub fn contours(mask: &[bool], w: usize, h: usize) -> Vec<Vec<(i32, i32)>> {
    let at = |x: i32, y: i32| x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h && mask[y as usize * w + x as usize];
    let mut edges: Vec<((i32, i32), (i32, i32))> = Vec::new();
    for y in 0..h as i32 {
        for x in 0..w as i32 {
            if !at(x, y) { continue; }
            if !at(x, y - 1) { edges.push(((x, y), (x + 1, y))); }
            if !at(x + 1, y) { edges.push(((x + 1, y), (x + 1, y + 1))); }
            if !at(x, y + 1) { edges.push(((x + 1, y + 1), (x, y + 1))); }
            if !at(x - 1, y) { edges.push(((x, y + 1), (x, y))); }
        }
    }
    let mut from: std::collections::HashMap<(i32, i32), Vec<usize>> = std::collections::HashMap::new();
    for (i, e) in edges.iter().enumerate() { from.entry(e.0).or_default().push(i); }
    let mut used = vec![false; edges.len()];
    let mut loops = Vec::new();
    for start in 0..edges.len() {
        if used[start] { continue; }
        let mut lp = vec![edges[start].0];
        let mut cur = start;
        used[cur] = true;
        loop {
            let (a, b) = edges[cur];
            let dir = (b.0 - a.0, b.1 - a.1);
            let next = from.get(&b).and_then(|cands| {
                let free: Vec<usize> = cands.iter().copied().filter(|&i| !used[i]).collect();
                if free.len() <= 1 { return free.first().copied(); }
                let right = (-dir.1, dir.0);
                free.iter().copied().find(|&i| { let (p, q) = edges[i]; (q.0 - p.0, q.1 - p.1) == right }).or(free.first().copied())
            });
            match next {
                Some(n) => { used[n] = true; lp.push(b); cur = n; }
                None => break,
            }
        }
        // 去掉共线中间点
        let n = lp.len();
        let simple: Vec<(i32, i32)> = (0..n).filter(|&i| {
            let (p, c, q) = (lp[(i + n - 1) % n], lp[i], lp[(i + 1) % n]);
            (c.0 - p.0) * (q.1 - c.1) - (c.1 - p.1) * (q.0 - c.0) != 0
        }).map(|i| lp[i]).collect();
        if simple.len() >= 3 { loops.push(simple); }
    }
    loops
}

/// 有向面积（屏幕坐标下顺时针为正）。
pub fn signed_area(p: &[(f64, f64)]) -> f64 {
    let n = p.len();
    (0..n).map(|i| { let (a, b) = (p[i], p[(i + 1) % n]); a.0 * b.1 - b.0 * a.1 }).sum::<f64>() / 2.0
}

fn rdp(p: &[(f64, f64)], eps: f64, out: &mut Vec<(f64, f64)>) {
    if p.len() < 3 { out.extend_from_slice(&p[..p.len().saturating_sub(1)]); return; }
    let (a, b) = (p[0], p[p.len() - 1]);
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len = (dx * dx + dy * dy).sqrt().max(1e-9);
    let (mut idx, mut dmax) = (0, 0.0);
    for (i, q) in p.iter().enumerate().take(p.len() - 1).skip(1) {
        let d = ((q.0 - a.0) * dy - (q.1 - a.1) * dx).abs() / len;
        if d > dmax { dmax = d; idx = i; }
    }
    if dmax > eps { rdp(&p[..=idx], eps, out); rdp(&p[idx..], eps, out); } else { out.push(a); }
}

/// 闭环简化：从离首点最远处切成两段分别 RDP，保证闭合处也被简化。
pub(crate) fn simplify(lp: &[(f64, f64)], eps: f64) -> Vec<(f64, f64)> {
    if lp.len() <= 4 { return lp.to_vec(); }
    let far = (0..lp.len()).max_by(|&i, &j| {
        let di = (lp[i].0 - lp[0].0).powi(2) + (lp[i].1 - lp[0].1).powi(2);
        let dj = (lp[j].0 - lp[0].0).powi(2) + (lp[j].1 - lp[0].1).powi(2);
        di.total_cmp(&dj)
    }).unwrap_or(0);
    let mut out = Vec::new();
    let mut first: Vec<(f64, f64)> = lp[..=far].to_vec();
    rdp(&first, eps, &mut out);
    first = lp[far..].to_vec();
    first.push(lp[0]);
    rdp(&first, eps, &mut out);
    out
}

/// 闭合折线 → 三次贝塞尔：平滑处用 Catmull-Rom 切线，转角 > 65° 处保留尖角。
pub(crate) fn to_cubic(p: &[(f64, f64)], map: &dyn Fn((f64, f64)) -> (f64, f64)) -> String {
    let n = p.len();
    let corner = |i: usize| {
        let (a, b, c) = (p[(i + n - 1) % n], p[i], p[(i + 1) % n]);
        let (u, v) = ((b.0 - a.0, b.1 - a.1), (c.0 - b.0, c.1 - b.1));
        let cos = (u.0 * v.0 + u.1 * v.1) / ((u.0.hypot(u.1) * v.0.hypot(v.1)).max(1e-9));
        cos < 0.42
    };
    let tangent = |i: usize| {
        if corner(i) { return (0.0, 0.0); }
        let (a, c) = (p[(i + n - 1) % n], p[(i + 1) % n]);
        ((c.0 - a.0) / 6.0, (c.1 - a.1) / 6.0)
    };
    let f = |q: (f64, f64)| { let m = map(q); format!("{:.4} {:.4}", m.0, m.1) };
    let mut s = format!("M {}", f(p[0]));
    for i in 0..n {
        let (b, c) = (p[i], p[(i + 1) % n]);
        let (t0, t1) = (tangent(i), tangent((i + 1) % n));
        if t0 == (0.0, 0.0) && t1 == (0.0, 0.0) {
            s.push_str(&format!(" L {}", f(c)));
        } else {
            s.push_str(&format!(" C {} {} {}", f((b.0 + t0.0, b.1 + t0.1)), f((c.0 - t1.0, c.1 - t1.1)), f(c)));
        }
    }
    s.push_str(" Z");
    s
}

struct BodyZone { slot: &'static str, mask: Vec<bool>, rect: [usize; 4] }

/// 按站立人形的轮廓切分部位：颈部取上半段最窄处，胯部在中线，手臂在躯干两侧。
fn body_zones(fg: &[bool], w: usize, h: usize, [x0, y0, x1, y1]: [usize; 4]) -> Vec<BodyZone> {
    let bh = y1 - y0;
    let rows: Vec<Option<(usize, usize)>> = (0..h).map(|y| {
        let a = (x0..x1).find(|&x| fg[y * w + x])?; let b = (x0..x1).rev().find(|&x| fg[y * w + x])?; Some((a, b + 1)) }).collect();
    let width = |y: usize| rows[y].map(|(a, b)| b - a).unwrap_or(0) as f64;
    let at = |f: f64| (y0 + (bh as f64 * f) as usize).min(y1 - 1);
    let widest = (y0..at(0.2)).map(width).fold(1.0, f64::max);
    let neck = (at(0.1)..at(0.36).max(at(0.1) + 1)).filter(|&y| y > y0).min_by(|&a, &b| width(a).total_cmp(&width(b)))
        .filter(|&y| width(y) < 0.92 * widest.max(width(at(0.08)))).unwrap_or(at(0.22));
    let (hx0, hx1) = (y0..neck).filter_map(|y| rows[y]).fold((x1, x0), |m, r| (m.0.min(r.0), m.1.max(r.1)));
    let (hx0, hx1) = if hx1 > hx0 { (hx0, hx1) } else { (x0, x1) };
    let cx = ((hx0 + hx1) / 2).max(1);
    let mut ws: Vec<f64> = (neck..at(0.6).max(neck + 1)).map(width).collect();
    ws.sort_by(f64::total_cmp);
    let med = ws.get(ws.len() / 2).copied().unwrap_or(4.0).min(bh as f64 * 0.6);
    let core = (med * 0.33) as usize;
    let (tx0, tx1) = (cx.saturating_sub(core).max(x0), (cx + core).min(x1).max(cx + 1));
    let (crotch, wrist, ankle) = (at(0.58).max(neck + 1).min(y1), at(0.6), at(0.93));
    let mid_arm = (neck + wrist) / 2 + (wrist.saturating_sub(neck)) / 3;
    let rects: [(&str, [usize; 4]); 10] = [
        ("leg_l", [x0, crotch, cx, ankle]), ("leg_r", [cx, crotch, x1, ankle]),
        ("foot_l", [x0, ankle, cx, y1]), ("foot_r", [cx, ankle, x1, y1]),
        ("robe", [tx0, neck, tx1, crotch]),
        ("arm_l", [x0, neck, tx0, mid_arm]), ("arm_r", [tx1, neck, x1, mid_arm]),
        ("hand_l", [x0, mid_arm, tx0, crotch]), ("hand_r", [tx1, mid_arm, x1, crotch]),
        ("head", [x0, y0, x1, neck]),
    ];
    rects.into_iter().map(|(slot, mut rect)| {
        let mut mask = vec![false; w * h];
        for y in rect[1]..rect[3].max(rect[1]) { for x in rect[0]..rect[2].max(rect[0]) { if y < h && x < w { mask[y * w + x] = fg[y * w + x]; } } }
        if slot == "head" { rect = [hx0, y0, hx1, neck]; }
        BodyZone { slot, mask, rect }
    }).collect()
}

/// RGBA 参考图 → 模板定义。
pub fn trace(rgba: &[u8], w: u32, h: u32, name: &str, opt: &TraceOptions) -> Result<MotifDef, String> {
    let (w, h) = (w as usize, h as usize);
    if w < 8 || h < 8 || rgba.len() < w * h * 4 { return Err("参考图太小或数据不完整".into()); }
    let (mut fg, bg) = foreground(rgba, w, h);
    if opt.shadow { strip_ground_shadow(rgba, w, h, &mut fg, bg); }
    let n_fg = fg.iter().filter(|&&b| b).count();
    if n_fg < 32 { return Err("参考图里没有可识别的前景（透明底或纯色底上的物体）".into()); }
    let color = |i: usize| [rgba[i * 4] as f64, rgba[i * 4 + 1] as f64, rgba[i * 4 + 2] as f64];
    let stride = (n_fg / 12000).max(1);
    let samples: Vec<[f64; 3]> = (0..w * h).filter(|&i| fg[i]).step_by(stride).map(color).collect();
    let k = opt.colors.clamp(2, ROLES.len());
    let mut centers = kmeans(&samples, k);
    // 每个前景像素的颜色簇；面积过小（< 1.5%）的簇并入最近的大簇
    let mut label: Vec<usize> = (0..w * h).map(|i| if fg[i] { nearest(&centers, color(i)) } else { usize::MAX }).collect();
    loop {
        let mut area = vec![0usize; centers.len()];
        for &l in &label { if l != usize::MAX { area[l] += 1; } }
        let Some(small) = (0..centers.len()).filter(|&c| centers.len() > 1 && (area[c] as f64) < 0.015 * n_fg as f64).min_by_key(|&c| area[c]) else { break };
        let keep: Vec<usize> = (0..centers.len()).filter(|&c| c != small).collect();
        let kc: Vec<[f64; 3]> = keep.iter().map(|&c| centers[c]).collect();
        for l in label.iter_mut() {
            if *l == usize::MAX { continue; }
            *l = if *l == small { nearest(&kc, centers[small]) } else { keep.iter().position(|&c| c == *l).unwrap() };
        }
        centers = kc;
    }
    let mut area = vec![0usize; centers.len()];
    for &l in &label { if l != usize::MAX { area[l] += 1; } }
    let mut order: Vec<usize> = (0..centers.len()).collect();
    order.sort_by(|&a, &b| area[b].cmp(&area[a]).then(a.cmp(&b)));
    let rank: Vec<usize> = { let mut r = vec![0; centers.len()]; for (i, &c) in order.iter().enumerate() { r[c] = i; } r };

    // 归一化：内容盒等比放进单位方框，水平居中、贴底
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for y in 0..h { for x in 0..w { if fg[y * w + x] { x0 = x0.min(x); y0 = y0.min(y); x1 = x1.max(x + 1); y1 = y1.max(y + 1); } } }
    let (bw, bh) = ((x1 - x0) as f64, (y1 - y0) as f64);
    let s = bw.max(bh);
    let (ox, oy) = (x0 as f64 - (s - bw) / 2.0, y1 as f64 - s);
    let map = move |q: (f64, f64)| ((q.0 - ox) / s, (q.1 - oy) / s);

    let mut parts: Vec<PartDef> = Vec::new();
    if opt.shadow {
        let cx = ((x0 + x1) as f64 / 2.0 - ox) / s;
        parts.push(PartDef { part: Part { shape: Shape::Ellipse { cx, cy: 0.978, rx: 0.48 * bw / s, ry: 0.02, rot: 0.0 },
            style: Style::Fill { ink: Ink::Shadow, line: false }, slot: Some("shadow".into()) }, detail: 0, before: None, of: None });
    }
    let min_area = (0.0004 * n_fg as f64).max(6.0);
    let mut palette: Vec<(String, String)> = Vec::new();
    if opt.human {
        let zones = body_zones(&fg, w, h, [x0, y0, x1, y1]);
        let mode = |z: &BodyZone| -> Option<usize> {
            let mut n = vec![0usize; centers.len()];
            z.mask.iter().enumerate().for_each(|(i, &m)| if m { n[label[i]] += 1 });
            (0..n.len()).filter(|&c| n[c] > 0).max_by_key(|&c| (n[c], c))
        };
        let face = zones.iter().find(|z| z.slot == "head").unwrap();
        let skin = { let [a, b, c, d] = face.rect; let mut n = vec![0usize; centers.len()];
            for y in (b + (d - b) * 2 / 5)..(b + (d - b) * 4 / 5) { for x in (a + (c - a) / 4)..(c - (c - a) / 4) { if face.mask[y * w + x] { n[label[y * w + x]] += 1; } } }
            (0..n.len()).max_by_key(|&c| n[c]).unwrap() };
        let cloth = ["robe", "arm_r", "leg_r"].iter().filter_map(|s| zones.iter().find(|z| z.slot == *s).and_then(mode)).chain(order.iter().copied())
            .find(|&c| c != skin).unwrap_or(skin);
        // 其余颜色按面积分配剩余角色
        let mut roles: Vec<(Ink, &str)> = vec![(Ink::Primary, "primary"); centers.len()];
        let mut free = [(Ink::Secondary, "secondary"), (Ink::Accent, "accent"), (Ink::Hair, "hair"), (Ink::Metal, "metal"), (Ink::Dark, "dark")].into_iter();
        for &c in &order {
            roles[c] = if c == skin { (Ink::Skin, "skin") } else if c == cloth { (Ink::Primary, "primary") } else { free.next().unwrap_or((Ink::Dark, "dark")) };
            palette.push((roles[c].1.into(), hex(centers[c])));
        }
        for z in &zones {
            let Some(base) = mode(z) else { continue };
            let mut layers = vec![base];
            layers.extend(order.iter().copied().filter(|&c| c != base));
            for (li, &c) in layers.iter().enumerate() {
                let mask: Vec<bool> = (0..w * h).map(|i| z.mask[i] && (li == 0 || layers[li..].contains(&label[i]))).collect();
                let mut sub = Vec::new();
                for lp in contours(&mask, w, h) {
                    let pf: Vec<(f64, f64)> = lp.iter().map(|&(x, y)| (x as f64, y as f64)).collect();
                    if signed_area(&pf).abs() < min_area { continue; }
                    let sp = simplify(&pf, opt.tolerance);
                    if sp.len() >= 3 { sub.push(to_cubic(&sp, &map)); }
                }
                if sub.is_empty() { continue; }
                parts.push(PartDef { part: Part { shape: Shape::Cubic { d: sub.join(" "), closed: true }, style: Style::Fill { ink: roles[c].0, line: false },
                    slot: (li == 0).then(|| z.slot.to_string()) }, detail: 0, before: None, of: (li > 0).then(|| z.slot.to_string()) });
            }
        }
    }
    for (i, &c) in order.iter().enumerate().filter(|_| !opt.human) {
        let mask: Vec<bool> = label.iter().map(|&l| l != usize::MAX && rank[l] >= i).collect();
        let mut subpaths = Vec::new();
        for lp in contours(&mask, w, h) {
            let pf: Vec<(f64, f64)> = lp.iter().map(|&(x, y)| (x as f64, y as f64)).collect();
            if signed_area(&pf).abs() < min_area { continue; }
            let sp = simplify(&pf, opt.tolerance);
            if sp.len() >= 3 { subpaths.push(to_cubic(&sp, &map)); }
        }
        if subpaths.is_empty() { continue; }
        let ink = ROLES[i];
        let key = match ink { Ink::Primary => "primary", Ink::Secondary => "secondary", Ink::Accent => "accent", Ink::Skin => "skin",
                              Ink::Hair => "hair", Ink::Metal => "metal", _ => "dark" };
        palette.push((key.to_string(), hex(centers[c])));
        parts.push(PartDef {
            part: Part { shape: Shape::Cubic { d: subpaths.join(" "), closed: true }, style: Style::Fill { ink, line: i == 0 },
                         slot: Some(if i == 0 { "silhouette".to_string() } else { format!("color_{}", i) }) },
            detail: if i == 0 { 0 } else { 1 }, before: None, of: None,
        });
    }
    let darkest = order.iter().map(|&c| centers[c]).min_by(|a, b| luma(*a).total_cmp(&luma(*b))).unwrap_or([40.0; 3]);
    palette.push(("line".into(), hex([darkest[0] * 0.55, darkest[1] * 0.55, darkest[2] * 0.55])));
    let def = MotifDef {
        name: name.to_string(), keywords: vec![name.to_string()], base: None, fit: Some(Fit::Contain),
        class: Some(if opt.human { Class::Character } else { opt.class }), faces: Some(if opt.human { Facing::Front } else { opt.faces }), palette, parts, delta: Default::default(), poses: Vec::new(), joints: Vec::new(),
        height: opt.human.then_some(1.7), spec: None, auto_shade: false, ports: Vec::new(), figure: Vec::new(), rig: opt.human.then_some(true),
    };
    MotifDef::from_json(&def.to_json()).map_err(|e| format!("矢量化结果未通过模板校验：{}", e))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ring_image() -> (Vec<u8>, u32, u32) {
        let (w, h) = (64u32, 64u32);
        let mut v = vec![0u8; (w * h * 4) as usize];
        for y in 0..h { for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            let ring = (8..56).contains(&x) && (8..56).contains(&y) && !((24..40).contains(&x) && (24..40).contains(&y));
            let dot = (12..18).contains(&x) && (12..18).contains(&y);
            let c: Option<[u8; 3]> = if dot { Some([30, 60, 200]) } else if ring { Some([200, 40, 30]) } else { None };
            if let Some(c) = c { v[i..i + 4].copy_from_slice(&[c[0], c[1], c[2], 255]); }
        } }
        (v, w, h)
    }

    #[test]
    fn contours_keep_holes_with_opposite_winding() {
        let (img, w, h) = ring_image();
        let mask: Vec<bool> = (0..(w * h) as usize).map(|i| img[i * 4 + 3] > 0).collect();
        let loops = contours(&mask, w as usize, h as usize);
        assert_eq!(loops.len(), 2, "外轮廓 + 孔洞");
        let areas: Vec<f64> = loops.iter().map(|l| signed_area(&l.iter().map(|&(x, y)| (x as f64, y as f64)).collect::<Vec<_>>())).collect();
        assert!(areas.iter().any(|&a| a > 0.0) && areas.iter().any(|&a| a < 0.0), "{:?}", areas);
        assert_eq!(areas.iter().sum::<f64>(), (48 * 48 - 16 * 16) as f64, "净面积 = 环面积");
    }

    #[test]
    fn traced_template_is_valid_normalized_and_colored() {
        let (img, w, h) = ring_image();
        let def = trace(&img, w, h, "测试环", &TraceOptions { colors: 3, ..Default::default() }).unwrap();
        assert_eq!(def.fit, Some(Fit::Contain));
        let fills: Vec<&PartDef> = def.parts.iter().filter(|p| matches!(p.part.style, Style::Fill { ink, .. } if ink != Ink::Shadow)).collect();
        assert_eq!(fills.len(), 2, "红环 + 蓝点两层");
        let Shape::Cubic { d, .. } = &fills[0].part.shape else { panic!() };
        assert_eq!(d.matches('M').count(), 2, "第一层（剪影）含外轮廓与孔洞两个子路径：{}", d);
        assert!(def.palette.iter().any(|(k, v)| k == "primary" && v == "#c8281e"), "{:?}", def.palette);
        assert!(def.palette.iter().any(|(k, v)| k == "secondary" && v == "#1e3cc8"), "{:?}", def.palette);
        let nums: Vec<f64> = d.split_whitespace().filter_map(|t| t.parse().ok()).collect();
        assert!(nums.iter().all(|v| (-0.001..=1.001).contains(v)), "归一化到 0..1");
        assert!(nums.iter().any(|v| (*v - 1.0).abs() < 1e-3), "贴底");
    }

    #[test]
    fn opaque_background_is_detected_from_border() {
        let (mut img, w, h) = ring_image();
        for px in img.chunks_mut(4) { if px[3] == 0 { px.copy_from_slice(&[250, 248, 240, 255]); } }
        let def = trace(&img, w, h, "测试环白底", &TraceOptions { colors: 3, ..Default::default() }).unwrap();
        assert!(def.palette.iter().any(|(k, v)| k == "primary" && v == "#c8281e"), "{:?}", def.palette);
    }

    #[test]
    fn source_ground_shadow_is_replaced_and_colors_are_tone_detail() {
        let (w, h) = (80usize, 64usize);
        let mut img = vec![255u8; w * h * 4];
        for y in 0..h { for x in 0..w {
            let i = (y * w + x) * 4;
            let (dx, dy) = ((x as f64 - 40.0) / 34.0, (y as f64 - 58.0) / 4.0);
            if dx * dx + dy * dy < 1.0 { img[i..i + 3].copy_from_slice(&[208, 208, 206]); }
            if (25..55).contains(&x) && (10..57).contains(&y) { img[i..i + 3].copy_from_slice(&[200, 40, 30]); }
            if (35..45).contains(&x) && (20..30).contains(&y) { img[i..i + 3].copy_from_slice(&[30, 60, 200]); }
        } }
        let def = trace(&img, w as u32, h as u32, "测试去影", &TraceOptions { colors: 4, ..Default::default() }).unwrap();
        assert!(!def.palette.iter().any(|(_, v)| v.starts_with("#d")), "原图接触阴影不应成为色块：{:?}", def.palette);
        let sil = def.parts.iter().find(|p| p.part.slot.as_deref() == Some("silhouette")).unwrap();
        let Shape::Cubic { d, .. } = &sil.part.shape else { panic!() };
        let xs: Vec<f64> = d.split_whitespace().filter_map(|t| t.parse().ok()).step_by(2).collect();
        let span = xs.iter().cloned().fold(f64::MIN, f64::max) - xs.iter().cloned().fold(f64::MAX, f64::min);
        assert!(span < 0.7, "剪影只剩主体（宽 30/47），不含 68 宽的影子：{}", span);
        assert_eq!(sil.detail, 0);
        assert!(def.parts.iter().filter(|p| p.part.slot.as_deref().is_some_and(|s| s.starts_with("color_"))).all(|p| p.detail == 1));
        let keep = trace(&img, w as u32, h as u32, "测试留影", &TraceOptions { colors: 4, shadow: false, ..Default::default() }).unwrap();
        assert!(keep.palette.iter().any(|(_, v)| v.starts_with("#d")), "shadow=false 时原样保留：{:?}", keep.palette);
    }
}
