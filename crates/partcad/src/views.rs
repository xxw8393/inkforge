//! 多视图合一：从正对六个面的照片合成一个参数化零件。
//! 物体坐标 X 向右、Y 向后、Z 向上。各视图里图像的右方和上方：
//! top (+X,+Y) bottom (-X,+Y) front (+X,+Z) back (-X,+Z) left (-Y,+Z) right (+Y,+Z)
use crate::geom::*;
use crate::j::*;
use crate::model;
use crate::recognize::{self as rc, Prim, Shapes, B};
use crate::solid;
use ink_core::json::J;
use std::f64::consts::{FRAC_PI_2, PI};

// ---------- 照片：硬币、主体、表面痕迹 ----------

/// 照片里的圆形参照物，圆心按图片像素（y 向下），d 取长轴
#[derive(Clone, Copy, Debug)]
pub struct Disc { pub c: P, pub d: f64, pub round: f64 }
pub struct Look { pub coin: Option<Disc>, pub coins: Vec<Disc>, pub mask: Vec<u8> }

struct Blob { px: Vec<usize>, hull: Ring, area: f64, disc: Option<Disc> }

fn blob_of(mut px: Vec<usize>, w: usize, h: usize) -> Blob {
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for &i in &px { let (x, y) = (i % w, i / w); x0 = x0.min(x); x1 = x1.max(x); y0 = y0.min(y); y1 = y1.max(y); }
    px.sort_unstable();
    let mut pts = vec![];
    for row in px.chunk_by(|a, b| a / w == b / w) { let (a, b, y) = ((row[0] % w) as f64, (row[row.len() - 1] % w) as f64 + 1.0, (row[0] / w) as f64); pts.extend([(a, y), (b, y), (a, y + 1.0), (b, y + 1.0)]); }
    let hl = rc::hull(&pts);
    let ha = area(&hl).max(1.0);
    let edge = x0 <= 1 || y0 <= 1 || x1 + 2 >= w || y1 + 2 >= h;
    let (c, a, b, _) = if hl.len() >= 3 { rc::obb(&hl) } else { ((0.0, 0.0), 1.0, 1.0, 0.0) };
    let (big, small) = (a.max(b), a.min(b));
    let fill = ha / (PI * big * small / 4.0);
    let disc = (!edge && small > 12.0 && big / small < 1.2 && (0.93..1.07).contains(&fill) && px.len() as f64 > ha * 0.6)
        .then(|| Disc { c, d: (4.0 * ha * big / small / PI).sqrt().min(big), round: small / big * (1.0 - (1.0 - fill).abs()) });
    Blob { px, hull: hl, area: ha, disc }
}
/// 量尺寸用的背景分割：按与底色的差取一半作边界，边缘不外扩；底色不均匀时退回漫水法
pub fn plain(rgba: &[u8], w: usize, h: usize) -> Vec<u8> {
    let pad = (w.min(h) / 50).max(2);
    let edge: Vec<usize> = (0..w * h).filter(|&i| { let (x, y) = (i % w, i / w); x < pad || y < pad || x + pad >= w || y + pad >= h }).collect();
    let bg = rc::median(rgba, &edge);
    let mut e: Vec<f64> = edge.iter().step_by(3).map(|&i| rc::cdist(rgba, i, bg)).collect(); e.sort_by(f64::total_cmp);
    let spread = e.get(e.len() * 9 / 10).copied().unwrap_or(999.0);
    if spread > 60.0 { return motifs::photo::plain_mask(rgba, w, h).into_iter().map(u8::from).collect(); }
    let thr = (spread * 1.6).max(28.0);
    let d: Vec<f32> = (0..w * h).map(|i| rc::cdist(rgba, i, bg) as f32).collect();
    let rough: Vec<bool> = d.iter().map(|&v| v as f64 > thr).collect();
    let mut out = vec![0u8; w * h];
    for b in rc::blobs(&rough, w, h) {
        if b.len() < 60 { break; }
        let mut v: Vec<f32> = b.iter().step_by((b.len() / 4000).max(1)).map(|&i| d[i]).collect(); v.sort_by(f32::total_cmp);
        let cut = (v[v.len() / 2] * 0.5).max(thr as f32);
        for i in b { if d[i] >= cut { out[i] = 1; } }
    }
    out
}

fn comps(m: &[bool], w: usize, h: usize) -> Vec<Blob> {
    let min = (w * h / 2500).max(100);
    rc::blobs(m, w, h).into_iter().take_while(|b| b.len() >= min).take(12).filter(|b| b.len() < w * h * 9 / 10).map(|b| blob_of(b, w, h)).collect()
}

/// 在照片里分开零件和圆形参照物。`at` 是用户点在参照物上的位置
pub fn inspect(rgba: &[u8], lab: Option<&[u8]>, plain: &[u8], w: usize, h: usize, at: Option<P>) -> Result<Look, String> {
    look(rgba, lab, plain, w, h, at.map(Pin::Click).unwrap_or(Pin::Auto), None)
}
/// 参照物如何确定
#[derive(Clone, Copy)]
pub enum Pin { Auto, Click(P), Given(Disc), Off }
/// `pick` 是用户点选的零件位置
pub fn look(rgba: &[u8], lab: Option<&[u8]>, plain: &[u8], w: usize, h: usize, pin: Pin, pick: Option<P>) -> Result<Look, String> {
    let mut vis: Vec<Blob> = vec![];
    if let Some(l) = lab { for k in 1..=*l.iter().max().unwrap_or(&0) { vis.extend(comps(&l.iter().map(|&v| v == k).collect::<Vec<_>>(), w, h).into_iter().take(2)); } }
    vis.sort_by(|a, b| b.area.total_cmp(&a.area));
    let bg = comps(&plain.iter().map(|&v| v > 0).collect::<Vec<_>>(), w, h);
    let set = if vis.is_empty() { &bg } else { &vis };
    let overlap = |b: &Blob, p: P| inside(p, &b.hull);
    let mut coins: Vec<Disc> = vis.iter().chain(&bg).filter_map(|b| b.disc).collect();
    let mut seen: Vec<Disc> = vec![];
    for c in coins.drain(..) { if !seen.iter().any(|s| dist(s.c, c.c) < s.d * 0.3) { seen.push(c); } }
    let coin = match pin {
        Pin::Given(d) => Some(d),
        Pin::Off => None,
        Pin::Click(p) => Some(vis.iter().chain(&bg).filter(|b| overlap(b, p)).filter_map(|b| b.disc).next()
            .or_else(|| disc_at(rgba, w, h, p)).ok_or("这里没找到圆形的参照物，请点在硬币中间，或点“手动画圈”自己框")?),
        Pin::Auto => {
            // 有不止一个物体、且恰好只有一个像硬币时才自动认定
            let all: Vec<&Blob> = set.iter().chain(bg.iter().filter(|b| !set.iter().any(|s| overlap(s, rc::centroid(&b.hull)) || overlap(b, rc::centroid(&s.hull))))).collect();
            let round: Vec<Disc> = all.iter().filter_map(|b| b.disc).filter(|d| d.round > 0.85).collect();
            (all.len() >= 2 && round.len() == 1).then(|| round[0])
        }
    };
    let is_coin = |b: &Blob| coin.is_some_and(|c| dist(rc::centroid(&b.hull), c.c) < c.d * 0.5 && b.area < PI * c.d * c.d * 0.5);
    let chosen = pick.and_then(|p| vis.iter().chain(&bg).find(|b| overlap(b, p)));
    let pick = chosen.or_else(|| vis.iter().find(|b| !is_coin(b))).or_else(|| bg.iter().find(|b| !is_coin(b)));
    let mut mask = vec![0u8; w * h];
    if let Some(b) = pick { for &i in &b.px { mask[i] = 1; } }
    if let Some(c) = coin { for (i, m) in mask.iter_mut().enumerate() { if *m == 1 && dist(((i % w) as f64 + 0.5, (i / w) as f64 + 0.5), c.c) < c.d * 0.6 { *m = 0; } } }
    Ok(Look { coin, coins: seen, mask })
}

/// 背景分割没分出硬币时，在点击处附近找最圆的一圈边缘
fn disc_at(rgba: &[u8], w: usize, h: usize, p: P) -> Option<Disc> {
    let g = |x: f64, y: f64| -> Option<f64> { (x >= 0.0 && y >= 0.0 && x < w as f64 && y < h as f64).then(|| { let i = (y as usize * w + x as usize) * 4; (rgba[i] as f64 + rgba[i + 1] as f64 + rgba[i + 2] as f64) / 3.0 }) };
    let maxr = w.min(h) as f64 * 0.3;
    // 沿 32 个方向记下边缘候选，再用最小二乘圆逐步收敛
    let dirs: Vec<P> = (0..48).map(|i| { let t = i as f64 / 48.0 * 2.0 * PI; (t.cos(), t.sin()) }).collect();
    let grad = |c: P, d: P, r: f64| -> f64 { let (a, b) = (add(c, mul(d, r - 2.5)), add(c, mul(d, r + 2.5))); match (g(a.0, a.1), g(b.0, b.1)) { (Some(a), Some(b)) => (b - a).abs(), _ => 0.0 } };
    let (mut c, mut r) = (p, 0.0);
    // 第一轮：点击不一定在圆心，先用各方向上的强边粗估
    let mut cand: Vec<Vec<(f64, f64)>> = vec![];
    for &d in &dirs {
        let prof: Vec<f64> = (0..maxr as usize).map(|r| grad(p, d, r as f64)).collect();
        let mut e: Vec<(f64, f64)> = (8..prof.len().saturating_sub(1)).filter(|&r| prof[r] > 12.0 && prof[r] >= prof[r - 1] && prof[r] > prof[r + 1]).map(|r| (r as f64, prof[r])).collect();
        e.sort_by(|a, b| b.1.total_cmp(&a.1)); e.truncate(6); cand.push(e);
    }
    let pts: Vec<P> = cand.iter().zip(&dirs).flat_map(|(e, &d)| e.iter().map(move |x| add(p, mul(d, x.0)))).collect();
    let mut best = 0.0;
    for i in (0..12).step_by(3) { for a in &cand[i] { for b in &cand[i + 24] { for q in &cand[i + 12] {
        let (a, b, q) = (add(p, mul(dirs[i], a.0)), add(p, mul(dirs[i + 24], b.0)), add(p, mul(dirs[i + 12], q.0)));
        let Some((cc, rr)) = circle3(a, b, q) else { continue };
        if rr > maxr || dist(cc, p) > rr * 0.6 { continue; }
        let hit = cand.iter().zip(&dirs).filter(|(e, &d)| e.iter().any(|x| (dist(add(p, mul(d, x.0)), cc) - rr).abs() < rr * 0.05 + 2.0)).count() as f64 + rr / maxr * 6.0;
        if hit > best { best = hit; c = cc; r = rr; }
    } } } }
    if best < 30.0 { return None; }
    let on: Vec<P> = pts.into_iter().filter(|&q| (dist(q, c) - r).abs() < r * 0.06 + 2.0).collect();
    if on.len() >= 12 { let ctr = mul(on.iter().fold((0.0, 0.0), |s, &q| add(s, q)), 1.0 / on.len() as f64); if dist(ctr, c) < r * 0.1 { c = ctr; } r = on.iter().map(|&q| dist(q, c)).sum::<f64>() / on.len() as f64; }
    Some(Disc { c, d: 2.0 * r, round: 1.0 })
}
fn circle3(a: P, b: P, c: P) -> Option<(P, f64)> {
    let d = 2.0 * (a.0 * (b.1 - c.1) + b.0 * (c.1 - a.1) + c.0 * (a.1 - b.1));
    if d.abs() < 1e-6 { return None; }
    let s = |p: P| dot(p, p);
    let o = ((s(a) * (b.1 - c.1) + s(b) * (c.1 - a.1) + s(c) * (a.1 - b.1)) / d, (s(a) * (c.0 - b.0) + s(b) * (a.0 - c.0) + s(c) * (b.0 - a.0)) / d);
    Some((o, dist(o, a)))
}

/// 零件表面上与周围明显不同、又看不到背景的一块，多半是盲孔或凹槽
#[derive(Clone, Debug)]
pub struct Mark { pub ring: Ring, pub dark: bool }

pub fn trace(rgba: &[u8], mask: &[u8], w: usize, h: usize, sens: f64, marks: bool) -> Result<(Shapes, Vec<Mark>), String> {
    let sh = rc::from_mask_with(rgba, mask, w, h, sens)?;
    Ok((sh.clone(), if marks { find_marks(rgba, &sh, w, h) } else { vec![] }))
}
fn lum(rgba: &[u8], i: usize) -> f64 { 0.3 * rgba[i * 4] as f64 + 0.59 * rgba[i * 4 + 1] as f64 + 0.11 * rgba[i * 4 + 2] as f64 }

/// 扫描线填充（y 向上的坐标），得到图片网格上的覆盖
fn raster(r: &[P], w: usize, h: usize, out: &mut [bool], v: bool) {
    let r: Ring = r.iter().map(|p| (p.0, h as f64 - p.1)).collect();
    let b = bbox(&r);
    for y in (b[1].max(0.0) as usize)..(b[3].ceil().max(0.0) as usize).min(h) {
        let fy = y as f64 + 0.5;
        let mut xs: Vec<f64> = edges(&r).filter(|(a, c)| (a.1 <= fy) != (c.1 <= fy)).map(|(a, c)| a.0 + (c.0 - a.0) * (fy - a.1) / (c.1 - a.1)).collect();
        xs.sort_by(f64::total_cmp);
        for s in xs.chunks_exact(2) { for x in ((s[0] - 0.5).ceil().max(0.0) as usize)..((s[1] - 0.5).ceil().max(0.0) as usize).min(w) { out[y * w + x] = v; } }
    }
}

fn find_marks(rgba: &[u8], sh: &Shapes, w: usize, h: usize) -> Vec<Mark> {
    let mut m = vec![false; w * h];
    raster(&sh.outer, w, h, &mut m, true);
    for r in &sh.holes { raster(r, w, h, &mut m, false); }
    // 离开边缘几像素，避开倒角阴影
    let pad = (w.max(h) / 200).max(3);
    let mut d = vec![0u32; w * h];
    for y in 1..h { for x in 1..w { let i = y * w + x; if m[i] { d[i] = 1 + d[i - 1].min(d[i - w]); } } }
    for y in (0..h - 1).rev() { for x in (0..w - 1).rev() { let i = y * w + x; if m[i] { d[i] = d[i].min(1 + d[i + 1].min(d[i + w])); } } }
    let inner: Vec<usize> = (0..w * h).filter(|&i| d[i] > pad as u32).collect();
    if inner.len() < 200 { return vec![]; }
    let med = rc::median(rgba, &inner);
    let ml = 0.3 * med[0] + 0.59 * med[1] + 0.11 * med[2];
    let mut devs: Vec<f64> = inner.iter().step_by(7).map(|&i| rc::cdist(rgba, i, med)).collect(); devs.sort_by(f64::total_cmp);
    let thr = (devs[devs.len() / 2] * 5.0).max(if ml < 80.0 { 45.0 } else { 60.0 });
    let total = inner.len();
    let mut out = vec![];
    for dark in [true, false] {
        let mut c = vec![false; w * h];
        for &i in &inner { if rc::cdist(rgba, i, med) > thr && (lum(rgba, i) < ml) == dark { c[i] = true; } }
        for mut b in rc::blobs(&c, w, h) {
            if b.len() < (total / 1500).max(40) { break; }
            if b.len() > total / 3 { continue; }
            // 贴着内缩边界的多是阴影带
            if b.iter().any(|&i| d[i] <= pad as u32 + 1) { continue; }
            b.sort_unstable();
            let (x0, y0) = (b.iter().map(|i| i % w).min().unwrap(), b[0] / w);
            let (bw, bh) = (b.iter().map(|i| i % w).max().unwrap() - x0 + 1, b.last().unwrap() / w - y0 + 1);
            let mut s = vec![false; bw * bh];
            for &i in &b { s[(i / w - y0) * bw + i % w - x0] = true; }
            let Some(l) = motifs::trace::contours(&s, bw, bh).into_iter().map(|l| l.iter().map(|&(x, y)| ((x + x0 as i32) as f64, h as f64 - (y + y0 as i32) as f64)).collect::<Ring>()).max_by(|a, c| area(a).abs().total_cmp(&area(c).abs())) else { continue };
            let l = ccw(rc::sample(&l, 120));
            // 只收规整的形状；亮斑只收偏圆的
            match rc::fit_prim(&l, true, false) {
                Prim::Circle(..) => {}
                Prim::Rect { .. } | Prim::Slot { .. } if dark => {}
                _ => continue,
            }
            out.push(Mark { ring: l, dark });
        }
    }
    out.sort_by(|a, b| area(&b.ring).total_cmp(&area(&a.ring)));
    out.truncate(24);
    out
}

// ---------- 视图对齐 ----------

pub const NAMES: [(&str, &str); 6] = [("top", "上面"), ("bottom", "底面"), ("front", "前面"), ("back", "后面"), ("left", "左面"), ("right", "右面")];
/// (横向轴, 方向, 纵向轴, 视线轴, 相机在该轴正侧)
fn axes(i: usize) -> (usize, f64, usize, usize, bool) { [(0, 1.0, 1, 2, true), (0, -1.0, 1, 2, false), (0, 1.0, 2, 1, false), (0, -1.0, 2, 1, true), (1, -1.0, 2, 0, false), (1, 1.0, 2, 0, true)][i] }

#[derive(Clone, Debug, Default)]
pub struct View { pub name: String, pub outer: Ring, pub holes: Vec<Ring>, pub marks: Vec<Mark>, /** 每像素多少毫米 */ pub k: Option<f64> }
impl View { pub fn map(&mut self, f: impl Fn(P) -> P) { for r in std::iter::once(&mut self.outer).chain(self.holes.iter_mut()).chain(self.marks.iter_mut().map(|m| &mut m.ring)) { for p in r { *p = f(*p); } } } }

#[derive(Clone)]
struct Hole { ring: Ring, /** 看得见背景 */ open: bool, /** 在轴正侧的那张图上 */ hi: bool }
/// 一个方向上的一对视图，坐标已按物体轴摆正，单位毫米，原点在包围盒角上
#[derive(Clone, Default)]
struct Ax { outer: Ring, holes: Vec<Hole>, lo: bool, hi: bool }

fn ix(name: &str) -> Option<usize> { NAMES.iter().position(|n| n.0 == name) }
fn dims(r: &[P]) -> (f64, f64) { let b = bbox(r); (b[2] - b[0], b[3] - b[1]) }
fn norm(v: &mut View) { let b = bbox(&v.outer); v.map(|p| (p.0 - b[0], p.1 - b[1])); }
fn lo_eq(a: f64, b: f64) -> f64 { (a / b).ln().abs() }

/// 底面朝上：凸起多在上面、较宽的一头多在下面
fn upright(v: &View) -> i32 {
    let (_, h) = dims(&v.outer);
    let span = |y: f64| rc::chords(&v.outer.iter().map(|p| (p.1, p.0)).collect::<Vec<_>>(), y).map(|c| c.1 - c.0).unwrap_or(0.0);
    let (a, b) = (span(h * 0.15), span(h * 0.85));
    (a > b * 1.15) as i32 - (b > a * 1.15) as i32
}
/// 方向不确定时的打分：比较两张相对剪影
fn overlap(a: &[P], b: &[P]) -> f64 {
    let ((aw, ah), (bw, bh)) = (dims(a), dims(b));
    let (mut i, mut u) = (0, 0);
    for x in 0..24 { for y in 0..24 { let (s, t) = ((x as f64 + 0.5) / 24.0, (y as f64 + 0.5) / 24.0); let (p, q) = (inside((s * aw, t * ah), a), inside((s * bw, t * bh), b)); i += (p && q) as i32; u += (p || q) as i32; } }
    i as f64 / u.max(1) as f64
}
fn spin(v: &View, q: i32, flip: bool) -> View {
    let mut o = v.clone();
    o.map(|(x, y)| { let x = if flip { -x } else { x }; match q.rem_euclid(4) { 0 => (x, y), 1 => (-y, x), 2 => (-x, -y), _ => (y, -x) } });
    o.outer = ccw(o.outer); o.holes = o.holes.into_iter().map(ccw).collect(); for m in &mut o.marks { m.ring = ccw(m.ring.clone()); }
    norm(&mut o); o
}

pub fn fuse(vs: &[View], kind: &str) -> Result<(J, Vec<String>), String> { solve(vs, &[], kind).map(|r| (r.0, r.1)) }

/// `turn` 手工指定某张图逆时针转几个 90 度、是否先左右镜像，指定后不再自动转
/// 返回 (零件, 说明, 各视图最终的 1/4 圈数与是否镜像)
pub fn solve(vs: &[View], turn: &[(String, i32, bool)], kind: &str) -> Result<(J, Vec<String>, Vec<(String, i32, bool)>), String> {
    let mut v: Vec<(usize, View)> = vec![];
    for x in vs {
        let i = ix(&x.name).ok_or(format!("未知视图 {}", x.name))?;
        if v.iter().any(|y| y.0 == i) { return Err(format!("{}重复了", NAMES[i].1)); }
        if x.outer.len() < 3 || area(&x.outer).abs() < 1.0 { return Err(format!("{}的照片里没有主体", NAMES[i].1)); }
        let mut x = x.clone(); x.outer = ccw(x.outer);
        // 摆正小角度歪斜
        let t = rc::obb(&x.outer).3; let t = if is_hex(&x.outer) { 0.0 } else if t.abs() < 0.5 && fit_rectish(&x.outer) { t } else { straight(&x.outer) };
        x.map(|p| rot(p, -t)); x.k = x.k.filter(|k| *k > 0.0 && k.is_finite());
        norm(&mut x); v.push((i, x));
    }
    v.sort_by_key(|x| [0, 1, 2, 3, 5, 4][x.0]);
    if v.iter().all(|x| axes(x.0).3 == axes(v[0].0).3) { return Err("至少需要两个不同方向的照片，例如上面加前面".into()); }
    let mut notes = vec![];
    let cal = v.iter().any(|x| x.1.k.is_some());

    // 先定旋转：让共用的边长对得上
    let fixed = |i: usize| turn.iter().find(|t| t.0 == NAMES[i].0);
    let ext = |x: &View| { let (a, b) = dims(&x.outer); let k = x.k.unwrap_or(1.0); (a * k, b * k) };
    let axis_of = |i: usize, d: (f64, f64)| { let a = axes(i); let mut o = [None; 3]; o[a.0] = Some(d.0); o[a.2] = Some(d.1); o };
    // 枚举各自是否转 90 度；比例未知的图用长宽比和已知图推算
    let n_ = v.len();
    let mut best = (f64::MAX, 0usize);
    let ds: Vec<(f64, f64)> = v.iter().map(|(i, x)| match fixed(*i) { Some(t) => ext(&spin(x, t.1, t.2)), None => ext(x) }).collect();
    for combo in 0..1usize << n_ {
        let mut cost = 0.0;
        let mut ax = vec![];
        for j in 0..n_ { let r = combo >> j & 1 == 1; if r { if fixed(v[j].0).is_some() { cost += 100.0; } cost += 0.04; } let d = if r { (ds[j].1, ds[j].0) } else { ds[j] };
            // 没有任何依据时，侧面按横放理解
            if v[j].1.k.is_none() && v[j].0 >= 2 && d.1 > d.0 * 1.5 { cost += 0.06; }
            ax.push(axis_of(v[j].0, d)); }
        for a in 0..n_ { for b in a + 1..n_ {
            let shared: Vec<f64> = (0..3).filter_map(|k| Some((ax[a][k]? / ax[b][k]?).ln())).collect();
            match shared.as_slice() { [e, f] if !(v[a].1.k.is_some() && v[b].1.k.is_some()) => cost += (e - f).abs(), _ if v[a].1.k.is_some() && v[b].1.k.is_some() => cost += shared.iter().map(|e| e.abs()).sum::<f64>(), _ => {} }
        } }
        // 无比例时用三边闭环检查长宽比
        let mut r = [vec![], vec![], vec![]];
        for a in &ax { for k in 0..3 { for l in (k + 1)..3 { if let (Some(p), Some(q)) = (a[k], a[l]) { r[(k + l) % 3].push(((p / q).ln(), k, l)); } } } }
        let get = |k: usize, l: usize| r.iter().flatten().find(|e| e.1 == k && e.2 == l).map(|e| e.0);
        if let (Some(a), Some(b), Some(c)) = (get(0, 1), get(1, 2), get(0, 2)) { cost += (a + b - c).abs(); }
        if cost < best.0 { best = (cost, combo); }
    }
    let mut turns = vec![];
    let mut done: Vec<Option<Ring>> = vec![None; 3];
    for j in 0..n_ {
        let i = v[j].0; let (_, su, _, an, _) = axes(i);
        let to_world = |x: &View| if su < 0.0 { spin(x, 0, true) } else { x.clone() };
        let (x, q, fl);
        if let Some(t) = fixed(i) { q = t.1; fl = t.2; x = to_world(&spin(&v[j].1, q, fl)); }
        else {
            let base = (best.1 >> j & 1) as i32;
            let mut cand: Vec<(f64, i32, bool)> = vec![];
            for qq in [base, base + 2] { for f in [false, true] {
                let y = to_world(&spin(&v[j].1, qq, f));
                let mut s = -0.03 * (qq >= 2) as i32 as f64 - 0.03 * f as i32 as f64;
                if an != 2 && f { continue; }
                match &done[an] { Some(o) => s += overlap(o, &y.outer), None if an != 2 => s += 0.05 * upright(&y) as f64, None => {} }
                cand.push((s, qq, f));
            } }
            cand.sort_by(|a, b| b.0.total_cmp(&a.0)); q = cand[0].1; fl = cand[0].2;
            x = to_world(&spin(&v[j].1, q, fl));
        }
        if done[an].is_none() { done[an] = Some(x.outer.clone()); }
        turns.push((NAMES[i].0.to_string(), q, fl));
        v[j].1 = x;
    }
    // 推出每张图的比例
    let mut ks: Vec<Option<f64>> = v.iter().map(|x| x.1.k).collect();
    if !cal { ks[0] = Some(80.0 / { let d = dims(&v[0].1.outer); d.0.max(d.1) }); notes.push("照片里没有认出参照物，尺寸暂按最长边 80 毫米估算".into()); }
    let size = |j: usize, k: f64| { let d = dims(&v[j].1.outer); let mut o = [0.0; 3]; let a = axes(v[j].0); o[a.0] = d.0 * k; o[a.2] = d.1 * k; o };
    loop {
        let mut prog = false;
        for j in 0..n_ { if ks[j].is_some() { continue; }
            let mine = size(j, 1.0);
            let est: Vec<f64> = (0..n_).filter_map(|o| ks[o].map(|k| size(o, k))).flat_map(|s| (0..3).filter(|&a| s[a] > 0.0 && mine[a] > 0.0).map(|a| s[a] / mine[a]).collect::<Vec<_>>()).collect();
            if !est.is_empty() { ks[j] = Some(est.iter().sum::<f64>() / est.len() as f64); prog = true; }
        }
        if !prog { break; }
    }
    let mut sz = [0.0; 3];
    for a in 0..3 {
        let mut e: Vec<(f64, usize)> = (0..n_).map(|j| (size(j, ks[j].unwrap())[a], j)).filter(|e| e.0 > 0.0).collect();
        let known: Vec<(f64, usize)> = e.iter().copied().filter(|e| v[e.1].1.k.is_some()).collect();
        if !known.is_empty() { e = known; }
        e.sort_by(|a, b| a.0.total_cmp(&b.0));
        sz[a] = if e.len() % 2 == 1 { e[e.len() / 2].0 } else { (e[e.len() / 2 - 1].0 + e[e.len() / 2].0) / 2.0 };
        let (lo, hi) = (e[0], e[e.len() - 1]);
        if lo_eq(hi.0, lo.0) > 0.06 { notes.push(format!("{}向量出 {} 到 {} 毫米，{}和{}对不上，检查参照物、方向或拍摄角度", ["左右宽", "前后深", "高"][a], fmt((lo.0 * 10.0).round() / 10.0), fmt((hi.0 * 10.0).round() / 10.0), NAMES[v[lo.1].0].1, NAMES[v[hi.1].0].1)); }
    }
    let mut wld: [Option<Ax>; 3] = [None, None, None];
    for j in 0..n_ {
        let (i, mut x) = v[j].clone();
        let (au, _, av, an, hi) = axes(i);
        let d = dims(&x.outer);
        x.map(|p| (p.0 / d.0 * sz[au], p.1 / d.1 * sz[av]));
        let a = wld[an].get_or_insert_with(|| Ax { outer: x.outer.clone(), ..Default::default() });
        if hi { a.hi = true } else { a.lo = true }
        for r in x.holes { a.holes.push(Hole { ring: r, open: true, hi }); }
        for m in x.marks { a.holes.push(Hole { ring: m.ring, open: false, hi }); }
    }
    // 同一位置在两面上的痕迹合并
    let gs: [Option<Grp>; 3] = [0, 1, 2].map(|a| wld[a].as_ref().map(|w| group(w, &sz, a)));
    let kind = if kind.is_empty() || kind == "auto" { guess(&gs, &sz) } else { kind };
    let unsure: usize = gs.iter().flatten().map(|g| g.spots.iter().filter(|q| q.unsure).count()).sum();
    if unsure > 0 && kind != "bracket" { notes.push(format!("有 {} 个孔只拍到一面，暂按盲孔处理；如果是通孔，把深度清空即可", unsure)); }
    let mut p = match kind { "plate" => plate(&gs, sz, &mut notes)?, "turned" => turned(&gs, sz, &mut notes)?, "bracket" => bracket(&gs, sz, &mut notes)?, o => return Err(format!("未知类别 {}", o)) };
    del(&mut p, "view");
    set(&mut p, "calibrated", J::Bool(cal));
    // 合在一起建不出来时，从后往前去掉出错的特征
    for _ in 0..40 {
        match model::build(&p) {
            Ok(b) if !b.issues.iter().any(|i| i.block && i.on == "body") => return Ok((p, notes, turns)),
            r => {
                let e = match r { Err(e) => e, Ok(_) => "会把零件切断".into() };
                let Some(J::Arr(fs)) = get_mut(&mut p, "features") else { return Err(e) };
                if fs.is_empty() { return Err(e); }
                let k = fs.iter().position(|f| e.starts_with(&format!("{}：", txt(f, "id"))) || e.starts_with(&format!("{} ", txt(f, "id")))).unwrap_or(fs.len() - 1);
                let f = fs.remove(k);
                if let Some(J::Obj(m)) = get_mut(&mut p, "meta") { m.retain(|m| !m.0.starts_with(&format!("{}.", txt(&f, "id")))); }
                notes.push(format!("有一个{}放不下，已略过（{}）", model::kind_name(txt(&f, "kind")), e));
            }
        }
    }
    Err("这几张图合成不出有效的零件".into())
}
fn is_hex(r: &[P]) -> bool { let (_, a, b, _) = rc::obb(r); (a.max(b) / a.min(b) - 1.1547).abs() < 0.06 && (area(r) / (a * b) - 0.75).abs() < 0.05 && area(&rc::hull(r)) < area(r) * 1.05 && (5..=8).contains(&rc::dp_ring(r, a.max(b) * 0.04).len()) }
fn fit_rectish(r: &[P]) -> bool { let (_, a, b, _) = rc::obb(r); let s = rc::dp_ring(r, a.max(b) * 0.03).len(); a.max(b) > a.min(b) * 1.1 || s < 7 }
/// 用最长的直边把轮廓摆正
fn straight(r: &[P]) -> f64 {
    let g = rc::diag(r);
    let b = bbox(r); let (w, h) = (b[2] - b[0], b[3] - b[1]);
    if w.max(h) < w.min(h) * 1.1 && (area(r) / (w * h) - PI / 4.0).abs() < 0.04 { return 0.0; }
    let v = rc::dp_ring(&rc::sample(r, 300), g * 0.01);
    let (a, b) = edges(&v).max_by(|x, y| dist(x.0, x.1).total_cmp(&dist(y.0, y.1))).unwrap();
    let t = (b.1 - a.1).atan2(b.0 - a.0); let d = t - (t / FRAC_PI_2).round() * FRAC_PI_2;
    if dist(a, b) > g * 0.25 && d.abs() < 0.4 { d } else { 0.0 }
}

/// 在放大的坐标里拟合，再换回毫米
const Z: f64 = 5.0;
fn up(r: &[P]) -> Ring { r.iter().map(|&p| mul(p, Z)).collect() }
fn down(r: &[P]) -> Ring { r.iter().map(|&p| mul(p, 1.0 / Z)).collect() }
fn prim(r: &[P], loose: bool, outer: bool) -> Prim {
    let k = 1.0 / Z;
    match rc::fit_prim(&up(r), loose, outer) {
        Prim::Circle(c, r) => Prim::Circle(mul(c, k), r * k),
        Prim::Slot { c, l, w, t } => Prim::Slot { c: mul(c, k), l: l * k, w: w * k, t: rc::snap(t, 0.1) },
        Prim::Rect { c, w, h, t, r } => Prim::Rect { c: mul(c, k), w: w * k, h: h * k, t: rc::snap(t, 0.08), r: r * k },
        Prim::Poly(v, rr) => Prim::Poly(down(&v), rr.iter().map(|x| x * k).collect())
    }
}

#[derive(Clone)]
struct Spot { prim: Prim, c: P, /** 0 通孔，1 从正侧进入的盲孔，-1 从负侧 */ from: i32, /** 同位置更大的一圈：(半径, 是否在正侧) */ rim: Option<(f64, bool)>, size: f64, unsure: bool }
struct Grp { outer: Ring, spots: Vec<Spot>, w: f64, h: f64 }

/// 沿 a 轴看时，图上横、纵对应的物体轴
fn extent(a: usize) -> (usize, usize) { [(1, 2), (0, 2), (0, 1)][a] }
fn mid(r: &[P]) -> P { let b = bbox(r); ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0) }
fn pmid(p: &Prim) -> (P, f64) {
    match p { Prim::Circle(c, r) => (*c, 2.0 * r), Prim::Slot { c, w, .. } => (*c, *w), Prim::Rect { c, w, h, .. } => (*c, w.min(*h)), Prim::Poly(v, _) => { let d = dims(v); (mid(v), d.0.min(d.1)) } }
}
fn remap(p: &Prim, f: &dyn Fn(P) -> P) -> Prim {
    let o = f((0.0, 0.0));
    let ang = |t: f64| { let d = sub(f((t.cos(), t.sin())), o); (d.1.atan2(d.0) + FRAC_PI_2).rem_euclid(PI) - FRAC_PI_2 };
    let fix = |a: f64| if (a + FRAC_PI_2).abs() < 1e-3 { FRAC_PI_2 } else { rc::snap(a, 1e-3) };
    match p {
        Prim::Circle(c, r) => Prim::Circle(f(*c), *r),
        Prim::Slot { c, l, w, t } => Prim::Slot { c: f(*c), l: *l, w: *w, t: fix(ang(*t)) },
        Prim::Rect { c, w, h, t, r } => { let a = fix(ang(*t)); if (a.abs() - FRAC_PI_2).abs() < 1e-3 { Prim::Rect { c: f(*c), w: *h, h: *w, t: 0.0, r: *r } } else { Prim::Rect { c: f(*c), w: *w, h: *h, t: a, r: *r } } }
        Prim::Poly(v, rad) => { let mut v: Ring = v.iter().map(|&q| f(q)).collect(); let mut rad = rad.clone(); if area(&v) < 0.0 { v.reverse(); rad.reverse(); } Prim::Poly(v, rad) }
    }
}
fn ring_of(p: &Prim) -> Ring {
    match p {
        Prim::Circle(c, r) => circle(*c, *r), Prim::Slot { c, l, w, t } => slot(*c, *l, *w, *t),
        Prim::Rect { c, w, h, t, r } => place(&fillet(&rect(-w / 2.0, -h / 2.0, *w, *h), &[*r; 4], false).0, *c, *t),
        Prim::Poly(v, rad) => fillet(v, rad, false).0,
    }
}

fn group(a: &Ax, s: &[f64; 3], an: usize) -> Grp {
    let (au, av) = extent(an);
    let (w, h) = (s[au], s[av]);
    let mut hs: Vec<(&Hole, Prim, P, f64)> = a.holes.iter().filter(|q| area(&q.ring) > 0.3).map(|q| { let p = prim(&q.ring, !q.open, false); let (c, d) = pmid(&p); (q, p, c, d) })
        .filter(|x| x.3 >= 1.0 && !matches!(&x.1, Prim::Poly(v, _) if !simple(v))).collect();
    hs.sort_by(|x, y| y.0.open.cmp(&x.0.open).then(x.3.total_cmp(&y.3)));
    let both = a.lo && a.hi;
    let side = |q: &Hole| if q.hi { 1 } else { -1 };
    let mut used = vec![false; hs.len()];
    let mut spots = vec![];
    for i in 0..hs.len() {
        if used[i] { continue; }
        let (q, c, d) = (hs[i].0, hs[i].2, hs[i].3);
        let mut sp = Spot { prim: hs[i].1.clone(), c, from: if q.open { 0 } else { side(q) }, rim: None, size: d, unsure: false };
        let mut group: Vec<usize> = vec![];
        for j in i + 1..hs.len() {
            if used[j] { continue; }
            let near = dist(hs[j].2, c);
            let other = hs[j].0.hi != q.hi && !group.iter().any(|&g| hs[g].0.hi == hs[j].0.hi && hs[g].0.open == hs[j].0.open);
            if near < if other { (d.max(hs[j].3) * 0.5).max(w.max(h) * 0.04) } else { d.max(hs[j].3) * 0.3 } { used[j] = true; group.push(j); }
        }
        if group.iter().any(|&j| hs[j].0.hi != q.hi) { sp.from = 0; }
        else if !q.open && !both { sp.unsure = true; }
        for &j in &group {
            let d2 = hs[j].3;
            match (&sp.prim, &hs[j].1) {
                (Prim::Circle(_, r1), Prim::Circle(_, r2)) => if d2 > d * 1.3 { sp.rim = Some((*r2, hs[j].0.hi)); } else {
                    sp.c = lerp(sp.c, hs[j].2, 0.5); let r = (r1 + r2) / 2.0; sp.prim = Prim::Circle(sp.c, r); sp.size = 2.0 * r; },
                _ => if d2 <= d * 1.3 { let to = lerp(sp.c, hs[j].2, 0.5); let o = sub(to, sp.c); sp.prim = remap(&sp.prim, &|p| add(p, o)); sp.c = to; },
            }
        }
        spots.push(sp);
    }
    spots.sort_by(|x, y| x.c.0.total_cmp(&y.c.0));
    Grp { outer: a.outer.clone(), spots, w, h }
}

fn filled(g: &Grp) -> f64 { area(&g.outer) / (g.w * g.h) }
fn round_face(g: &Grp) -> bool { matches!(prim(&g.outer, false, true), Prim::Circle(..)) }
/// 等厚折弯截面：(中心线, 厚度)
fn section(g: &Grp) -> Option<(Vec<P>, f64)> {
    if filled(g) > 0.6 { return None; }
    let (c, t, r) = rc::side_section(&up(&g.outer)).ok()?;
    let c = rc::squash_open(down(&c.iter().map(|&p| rot(p, r)).collect::<Vec<_>>()), 0.08);
    let t = t / Z;
    ((3..=9).contains(&c.len()) && t < g.w.min(g.h) * 0.3).then_some((c, t))
}
/// 六角形返回对边宽度
fn hexagon(g: &Grp) -> Option<f64> {
    if !is_hex(&g.outer) { return None; }
    let (_, p, q, _) = rc::obb(&g.outer); let (a, b) = (p.max(q), p.min(q));
    let ar = area(&g.outer);
    ((1.09..1.22).contains(&(a / b)) && (ar / (a * b * 0.75) - 1.0).abs() < 0.06 && area(&rc::hull(&g.outer)) < ar * 1.05
        && (5..=8).contains(&rc::dp_ring(&g.outer, a * 0.04).len())).then(|| (b + a * 3f64.sqrt() / 2.0) / 2.0)
}

fn mput(b: &mut B, o: &mut J, id: &str, k: &str, v: f64) { b.put(o, id, k, v, "measured", ""); }
fn blind(size: f64, room: f64) -> f64 { let d = (size * 1.5).min(room * 0.6); rc::half(d).min(room * 0.7).max(0.3) }
/// 生成一个孔、槽或开口。`room` 是这里的料厚
fn emit(b: &mut B, sp: &Spot, on: &str, from: i32, rim: Option<(f64, i32)>, room: f64) {
    if b.feats.len() > 70 { return; }
    let c = pmid(&sp.prim).0;
    let (id, mut f) = b.feat(match sp.prim { Prim::Circle(..) => "hole", Prim::Slot { .. } => "slot", _ => "cut" });
    if !on.is_empty() { set(&mut f, "on", s(on)); }
    mput(b, &mut f, &id, "x", c.0); mput(b, &mut f, &id, "y", c.1);
    let deg = |t: f64| (t.abs() > 1e-3).then(|| t.to_degrees());
    match &sp.prim {
        Prim::Circle(_, r) => mput(b, &mut f, &id, "d", 2.0 * r),
        Prim::Slot { l, w, t, .. } => { mput(b, &mut f, &id, "l", *l); mput(b, &mut f, &id, "w", *w); if let Some(d) = deg(*t) { mput(b, &mut f, &id, "angle", d); } }
        p => shape(b, &mut f, &id, p),
    }
    if from != 0 { b.put(&mut f, &id, "depth", blind(sp.size, room), "default", "照片看不出孔深，按孔径估"); if from < 0 { set(&mut f, "side", s("bottom")); } }
    b.feats.push(f);
    if let Some((r, side)) = rim {
        if from != 0 && from != side { return; }
        let (id, mut f) = b.feat("cut");
        if !on.is_empty() { set(&mut f, "on", s(on)); }
        mput(b, &mut f, &id, "x", c.0); mput(b, &mut f, &id, "y", c.1);
        set(&mut f, "shape", s("circle")); mput(b, &mut f, &id, "d", 2.0 * r);
        let lim = if from != 0 { blind(sp.size, room) } else { room };
        b.put(&mut f, &id, "depth", rc::half((sp.size).min(lim * 0.45)).min(lim * 0.5).max(0.2), "default", "孔口外面还有一圈，按沉孔估深度");
        if side < 0 { set(&mut f, "side", s("bottom")); }
        b.feats.push(f);
    }
}
/// 写入 cut / boss 的形状，中心点不动
fn shape(b: &mut B, f: &mut J, id: &str, p: &Prim) {
    match p {
        Prim::Circle(_, r) => { set(f, "shape", s("circle")); mput(b, f, id, "d", 2.0 * r); }
        Prim::Rect { w, h, t, r, .. } => { set(f, "shape", s("rect")); mput(b, f, id, "w", *w); mput(b, f, id, "h", *h);
            if *r > 0.0 { mput(b, f, id, "r", *r); } if t.abs() > 1e-3 { mput(b, f, id, "angle", t.to_degrees()); } }
        Prim::Slot { l, w, t, .. } => { set(f, "shape", s("rect")); mput(b, f, id, "w", *l); mput(b, f, id, "h", *w); mput(b, f, id, "r", w / 2.0); if t.abs() > 1e-3 { mput(b, f, id, "angle", t.to_degrees()); } }
        Prim::Poly(v, rad) => { let c = mid(v); set(f, "shape", s("poly")); set(f, "pts", rc::pts_json(v, rad, |p| sub(p, c), 1.0)); b.mark(id, "pts", "measured", ""); }
    }
}
fn sg(hi: bool) -> i32 { if hi { 1 } else { -1 } }
fn rim_of(sp: &Spot, k: i32) -> Option<(f64, i32)> { sp.rim.map(|(r, hi)| (r, sg(hi) * k)) }

// ---------- 类别 ----------

/// 侧面在各高度上占的区间。轮廓里横为 u、纵为 z
fn spans(r: &[P], z: f64) -> Vec<(f64, f64)> {
    let mut xs: Vec<f64> = edges(r).filter(|(a, c)| (a.1 <= z) != (c.1 <= z)).map(|(a, c)| a.0 + (c.0 - a.0) * (z - a.1) / (c.1 - a.1)).collect();
    xs.sort_by(f64::total_cmp);
    xs.chunks_exact(2).map(|c| (c[0], c[1])).collect()
}
/// 把侧面按轴向摆成 (沿轴, 横向)，求回转轮廓
fn lathe(g: &Grp, along: usize, side: usize) -> Option<(Vec<(f64, f64, f64, f64)>, f64)> {
    let vertical = extent(side).1 == along;
    let r: Ring = up(&g.outer.iter().map(|&p| if vertical { (p.1, p.0) } else { p }).collect::<Vec<_>>());
    let (_, w, h, _) = rc::obb(&r);
    let p = rc::profile_t(&r, if h > w { FRAC_PI_2 } else { 0.0 }).ok()?;
    // profile 可能把轴倒过来，统一成沿物体轴正向
    let d = rot((1.0, 0.0), p.t);
    if d.0.abs() < 0.9 { return None; }
    let total = p.segs.last()?.1;
    let mut v: Vec<_> = p.segs.iter().map(|q| (q.0 / Z, q.1 / Z, q.2 / Z, q.3 / Z)).collect();
    if d.0 < 0.0 { v = p.segs.iter().rev().map(|q| ((total - q.1) / Z, (total - q.0) / Z, q.3 / Z, q.2 / Z)).collect(); }
    Some((v, p.asym))
}
/// 回转轴。自动判断时要求端面对上、侧面细长或带台阶且对称
fn axis_for(gs: &[Option<Grp>; 3], sz: &[f64; 3], strict: bool) -> Option<usize> {
    [2, 0, 1].into_iter().find(|&a| {
        let (u, v) = extent(a);
        let end = gs[a].as_ref();
        let hex = end.is_some_and(|e| hexagon(e).is_some());
        let ok = match end { Some(e) => hex || round_face(e), None => !strict && lo_eq(sz[u], sz[v]) < 0.08 };
        if !ok { return false; }
        let Some((k, g)) = [u, v].into_iter().find_map(|k| gs[k].as_ref().map(|g| (k, g))) else { return false };
        let Some((segs, asym)) = lathe(g, a, k) else { return false };
        if !strict { return true; }
        let (l, d) = (sz[a], sz[u].max(sz[v]));
        asym < 0.04 && (l > d * 1.3 || segs.len() > 1 && (l > d * 0.7 || hex || a != 2) || hex)
    })
}
fn guess(gs: &[Option<Grp>; 3], sz: &[f64; 3]) -> &'static str {
    if axis_for(gs, sz, true).is_some() { return "turned"; }
    if bent(gs).is_some() { return "bracket"; }
    "plate"
}
/// 哪个方向的剪影是支架截面；其余方向应接近矩形
fn bent(gs: &[Option<Grp>; 3]) -> Option<(usize, Vec<P>, f64)> {
    [1, 0, 2].into_iter().find_map(|a| {
        let g = gs[a].as_ref()?;
        if (0..3).any(|k| k != a && gs[k].as_ref().is_some_and(|o| filled(o) < 0.75)) { return None; }
        section(g).map(|(c, t)| (a, c, t))
    })
}

// ---------- 板件 ----------

/// 侧面轮廓拆成自下而上的台阶：(z0, z1, 占的区间)
type Layers = Vec<(f64, f64, Vec<(f64, f64)>)>;
fn layers(g: &Grp, notes_slant: &mut bool) -> Layers {
    const N: usize = 300;
    let dz = g.h / N as f64;
    let tol = (g.w * 0.02).max(0.4);
    let rows: Vec<Vec<(f64, f64)>> = (0..N).map(|i| spans(&g.outer, dz * (i as f64 + 0.5)).into_iter().filter(|s| s.1 - s.0 > tol).collect()).collect();
    let alike = |a: &[(f64, f64)], b: &[(f64, f64)]| a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x.0 - y.0).abs() < tol && (x.1 - y.1).abs() < tol);
    let wide = |a: &[(f64, f64)]| a.iter().map(|s| s.1 - s.0).sum::<f64>();
    let mut runs: Vec<(usize, usize)> = vec![];
    let mut st = 0;
    for i in 1..=N { if i == N || !alike(&rows[i], &rows[st]) { runs.push((st, i)); st = i; } }
    let minl = ((0.04 * N as f64).max(0.6 / dz)) as usize;
    // 太薄的层并入相邻层
    while runs.len() > 1 {
        let Some(i) = (0..runs.len()).filter(|&i| runs[i].1 - runs[i].0 < minl).min_by_key(|&i| runs[i].1 - runs[i].0) else { break };
        let mid_of = |r: (usize, usize)| (r.0 + r.1) / 2;
        let r = runs.remove(i);
        // 碎层分给上下相邻层各一半
        if i == 0 { runs[0].0 = r.0 } else if i == runs.len() { runs[i - 1].1 = r.1 } else { runs[i - 1].1 = mid_of(r); runs[i].0 = mid_of(r) }
    }
    let rep = |r: (usize, usize)| -> Vec<(f64, f64)> { rows[(r.0 + r.1) / 2].clone() };
    let mut out: Vec<((usize, usize), Vec<(f64, f64)>)> = vec![];
    for r in runs {
        let m = rep(r);
        if m.is_empty() { continue; }
        if let Some(l) = out.last_mut() { if alike(&l.1, &m) { l.0.1 = r.1; l.1 = rep(l.0); continue; } }
        let k = (r.1 - r.0) / 6;
        if (wide(&rows[r.0 + k]) - wide(&rows[r.1 - 1 - k])).abs() > tol * 1.5 { *notes_slant = true; }
        out.push((r, m));
    }
    if out.len() > 4 { *notes_slant = true; while out.len() > 4 { let i = (0..out.len()).min_by_key(|&i| out[i].0.1 - out[i].0.0).unwrap(); let r = out.remove(i).0; if i == 0 { out[0].0.0 = r.0 } else { out[i - 1].0.1 = r.1 } } }
    if out.is_empty() { return vec![(0.0, g.h, vec![(0.0, g.w)])]; }
    out[0].0.0 = 0; let l = out.len() - 1; out[l].0.1 = N;
    for i in 1..out.len() { out[i].0.0 = out[i - 1].0.1; }
    out.into_iter().map(|(r, m)| (r.0 as f64 * dz, r.1 as f64 * dz, m.into_iter().map(|(a, b)| (if a < tol { 0.0 } else { a }, if g.w - b < tol { g.w } else { b })).collect())).collect()
}
fn cap(g: &Grp) -> Prim { remap(&prim(&g.outer, false, true), &|p| p) }

fn plate(gs: &[Option<Grp>; 3], sz: [f64; 3], notes: &mut Vec<String>) -> Result<J, String> {
    let mut slant = false;
    let full = |a: usize| -> Layers { vec![(0.0, sz[2], vec![(0.0, sz[a])])] };
    let lx = match &gs[1] { Some(g) => layers(g, &mut slant), None => full(0) };
    let ly = match &gs[0] { Some(g) => layers(g, &mut slant), None => full(1) };
    if slant { notes.push("侧面有斜面或太碎的台阶，已按直角台阶近似".into()); }
    let at = |l: &Layers, z: f64| l.iter().find(|q| z < q.1).unwrap_or(l.last().unwrap()).2.clone();
    let mut zs: Vec<f64> = lx.iter().chain(&ly).map(|q| q.1).collect();
    zs.sort_by(f64::total_cmp);
    let gap = (sz[2] * 0.07).max(0.6);
    let mut cuts: Vec<f64> = vec![];
    for z in zs { match cuts.last_mut() { Some(l) if z - *l < gap => *l = if z >= sz[2] - 1e-9 { sz[2] } else { (*l + z) / 2.0 }, _ => cuts.push(z) } }
    if cuts[0] < gap && cuts.len() > 1 { cuts.remove(0); }
    let mut z0 = 0.0;
    let mut slabs = vec![];
    for z in cuts { let m = (z0 + z) / 2.0; slabs.push((z0, z, at(&lx, m), at(&ly, m))); z0 = z; }
    // 凸台只能朝上：上方比下方宽时合并到底层
    let wid = |v: &[(f64, f64)]| v.iter().map(|s| s.1 - s.0).sum::<f64>();
    let mut base = 0;
    for i in 1..slabs.len() { if wid(&slabs[i].2) > wid(&slabs[i - 1].2) * 1.04 || wid(&slabs[i].3) > wid(&slabs[i - 1].3) * 1.04 { base = i; } }
    if base > 0 { notes.push("零件下窄上宽，底部的收窄已补平；拍的时候可把大的一面朝下".into()); }
    let t = slabs[base].1;

    let mut b = B::new("板件", J::Null);
    let mut body = obj(vec![("kind", s("plate"))]);
    let outline = match &gs[2] { Some(g) => cap(g), None => {
        notes.push("没有上面或底面的照片，俯视外形暂按矩形".into());
        Prim::Rect { c: (sz[0] / 2.0, sz[1] / 2.0), w: sz[0], h: sz[1], t: 0.0, r: 0.0 } } };
    let (o, outer) = match &outline {
        Prim::Circle(c, r) => { set(&mut body, "shape", s("circle")); mput(&mut b, &mut body, "body", "d", 2.0 * r); ((c.0 - r, c.1 - r), circle(*c, *r)) }
        Prim::Rect { c, w, h, t: tt, r } if tt.abs() < 1e-9 => { set(&mut body, "shape", s("rect")); mput(&mut b, &mut body, "body", "w", *w); mput(&mut b, &mut body, "body", "h", *h);
            if *r > 0.0 { mput(&mut b, &mut body, "body", "r", *r); } ((c.0 - w / 2.0, c.1 - h / 2.0), ring_of(&outline)) }
        p => { let (v, rad) = match p { Prim::Poly(v, r) => (v.clone(), r.clone()), p => { let v = ring_of(p); let k = v.len(); (v, vec![0.0; k]) } };
            let ring = fillet(&v, &rad, false).0; let bx = bbox(&ring); let o = (bx[0], bx[1]);
            set(&mut body, "shape", s("poly")); set(&mut body, "pts", rc::pts_json(&v, &rad, |p| sub(p, o), 1.0)); b.mark("body", "pts", "measured", ""); (o, ring) }
    };
    mput(&mut b, &mut body, "body", "t", t);
    let (wld, hd) = dims(&outer);
    let top: Vec<Spot> = gs[2].as_ref().map(|g| g.spots.clone()).unwrap_or_default();
    let mut used = vec![false; top.len()];
    let mut bosses: Vec<(Ring, f64)> = vec![];
    let only = gs[0].is_none() || gs[1].is_none();
    let mut guessed = false;
    for sl in &slabs[base + 1..] {
        let (xs, ys) = (&sl.2, &sl.3);
        let mut cells = vec![];
        for x in xs { for y in ys { cells.push((x.0, y.0, x.1, y.1)); } }
        if xs.len() > 1 && ys.len() > 1 {
            // 多个凸起交叉时靠俯视图上的痕迹来配对
            let hit: Vec<_> = cells.iter().copied().filter(|c| top.iter().any(|q| q.c.0 > c.0 && q.c.0 < c.2 && q.c.1 > c.1 && q.c.1 < c.3)).collect();
            if hit.is_empty() { notes.push(format!("在 {} 毫米高处有多处凸起，配对可能有误", fmt(sl.1))); } else { cells = hit; }
        }
        for c in cells {
            let (cw, ch) = (c.2 - c.0, c.3 - c.1); let m = ((c.0 + c.2) / 2.0, (c.1 + c.3) / 2.0);
            let close = |a: f64, e: f64| (a - e).abs() < (e * 0.15).max(1.0);
            let seen = (0..top.len()).find(|&i| { let q = &top[i]; let (qw, qh) = dims(&ring_of(&q.prim));
                let (ox, oy) = (close(qw, cw) && (m.0 - q.c.0).abs() < cw * 0.12 + 1.0, close(qh, ch) && (m.1 - q.c.1).abs() < ch * 0.12 + 1.0);
                q.from > 0 && (ox || gs[1].is_none()) && (oy || gs[0].is_none()) });
            let pr = if let Some(i) = seen { used[i] = true; top[i].prim.clone() }
            else if only {
                guessed = true;
                if gs[1].is_some() { if matches!(outline, Prim::Circle(..)) && cw < hd { Prim::Circle(m, cw / 2.0) } else { Prim::Rect { c: m, w: cw, h: hd, t: 0.0, r: 0.0 } } }
                else if matches!(outline, Prim::Circle(..)) && ch < wld { Prim::Circle(m, ch / 2.0) } else { Prim::Rect { c: m, w: wld, h: ch, t: 0.0, r: 0.0 } }
            } else if matches!(outline, Prim::Circle(..)) && lo_eq(cw, ch) < 0.12 { Prim::Circle(m, (cw + ch) / 4.0) }
            else {
                let clip = solid::region(&[vec![rect(c.0, c.1, cw, ch)], vec![outer.clone()]], |k| k[0] && k[1]).unwrap_or_default();
                let Some(r) = clip.into_iter().filter(|r| area(r) > 1.0).max_by(|a, b| area(a).total_cmp(&area(b))) else { continue };
                if area(&r) > cw * ch * 0.985 { Prim::Rect { c: m, w: cw, h: ch, t: 0.0, r: 0.0 } } else { remap(&prim(&r, false, true), &|p| p) }
            };
            let (id, mut f) = b.feat("boss");
            let ring = ring_of(&pr); let cc = sub(pmid(&pr).0, o);
            mput(&mut b, &mut f, &id, "x", cc.0); mput(&mut b, &mut f, &id, "y", cc.1);
            shape(&mut b, &mut f, &id, &pr); mput(&mut b, &mut f, &id, "rise", sl.1 - t);
            b.feats.push(f); bosses.push((ring, sl.1));
        }
    }
    if guessed { notes.push("只拍了一个侧面，凸台在另一个方向的尺寸是估的".into()); }
    for (i, q) in top.iter().enumerate() {
        if used[i] { continue; }
        let room = bosses.iter().filter(|k| inside(q.c, &k.0)).map(|k| k.1).fold(t, f64::max);
        let loc = Spot { prim: remap(&q.prim, &|p| sub(p, o)), ..q.clone() };
        emit(&mut b, &loc, "", q.from, rim_of(q, 1), room);
    }
    for a in [1, 0] {
        let Some(g) = &gs[a] else { continue };
        for q in &g.spots {
            // 通孔统一从前面或左面开
            let (on, u) = match (a, q.from > 0) { (1, false) => ("front", q.c.0 - o.0), (1, true) => ("back", o.0 + wld - q.c.0), (_, false) => ("left", o.1 + hd - q.c.0), _ => ("right", q.c.1 - o.1) };
            let (id, mut f) = b.feat("cross");
            set(&mut f, "on", s(on));
            mput(&mut b, &mut f, &id, "x", u); mput(&mut b, &mut f, &id, "z", q.c.1);
            if let Prim::Circle(_, r) = q.prim { mput(&mut b, &mut f, &id, "d", 2.0 * r); }
            else { let (w, h) = dims(&ring_of(&q.prim)); set(&mut f, "shape", s("rect")); mput(&mut b, &mut f, &id, "w", w); mput(&mut b, &mut f, &id, "h", h); }
            if q.from != 0 { b.put(&mut f, &id, "depth", blind(q.size, (if a == 1 { hd } else { wld }).min(q.size * 4.0 + 5.0)), "default", "照片看不出孔深，按孔径估"); }
            b.feats.push(f);
        }
    }
    Ok(b.raw(body))
}

// ---------- 回转件 ----------

fn turned(gs: &[Option<Grp>; 3], sz: [f64; 3], notes: &mut Vec<String>) -> Result<J, String> {
    let a = axis_for(gs, &sz, true).or_else(|| axis_for(gs, &sz, false)).ok_or("回转件需要一张圆形或六角形的端面照片，加一张侧面照片")?;
    let (u, v) = extent(a);
    let sides: Vec<usize> = [u, v].into_iter().filter(|&k| gs[k].is_some()).collect();
    let hex = gs[a].as_ref().and_then(hexagon);
    // 取横向最大的那张侧面
    let wide = |k: usize| if extent(k).0 == a { sz[extent(k).1] } else { sz[extent(k).0] };
    let k = *sides.iter().max_by(|x, y| wide(**x).total_cmp(&wide(**y))).unwrap();
    let (mut segs, _) = lathe(gs[k].as_ref().unwrap(), a, k).ok_or("认不出回转轮廓")?;
    let total = segs.last().unwrap().1;
    let (p0, p1) = (segs[0], segs[segs.len() - 1]);
    let flip = p1.2 + p1.3 > (p0.2 + p0.3) * 1.1;
    if flip { segs.reverse(); for q in &mut segs { *q = (total - q.1, total - q.0, q.3, q.2); } }
    let rmax = segs.iter().map(|q| q.2.max(q.3)).fold(0.0, f64::max);
    let rmin = segs.iter().map(|q| q.2.min(q.3)).fold(f64::MAX, f64::min);
    let mut b = B::new("回转件", J::Null);
    let mut list = vec![];
    for (i, q) in segs.iter().enumerate() {
        let id = format!("s{}", i + 1); let mut f = obj(vec![("id", s(&id))]);
        mput(&mut b, &mut f, &id, "len", q.1 - q.0);
        match hex { Some(d) if q.2.min(q.3) > rmax * 0.9 => { set(&mut f, "shape", s("hex")); mput(&mut b, &mut f, &id, "d", d); }
            _ => { mput(&mut b, &mut f, &id, "d", (2.0 * q.2).max(0.4)); if q.3 != q.2 { mput(&mut b, &mut f, &id, "d2", (2.0 * q.3).max(0.4)); } } }
        list.push(f);
    }
    if sides.iter().any(|&k| gs[k].as_ref().unwrap().spots.iter().any(|q| q.from == 0)) { notes.push("回转件侧面的孔暂不支持，已略过".into()); }
    let mut body = obj(vec![("kind", s("turned")), ("segs", J::Arr(list))]);
    if let Some(g) = &gs[a] {
        let c = mid(&g.outer);
        // 端面图的 (u,v) 换成从轴正侧看的右手坐标
        let handed = if a == 1 { -1.0 } else { 1.0 } * if flip { -1.0 } else { 1.0 };
        let k = if flip { -1 } else { 1 };
        for q in &g.spots {
            let from = q.from * k;
            let loc = Spot { prim: remap(&q.prim, &|p| { let d = sub(p, c); (d.0 * handed, d.1) }), ..q.clone() };
            if let Prim::Circle(cc, r) = loc.prim { if len(cc) < (r * 0.4).max(rmax * 0.1) {
                let cc = (0.0, 0.0);
                if from == 0 && r < rmin { mput(&mut b, &mut body, "body", "bore", 2.0 * r);
                    if let Some(rim) = rim_of(q, k) { let room = total; let n0 = b.feats.len(); emit(&mut b, &Spot { prim: Prim::Circle(cc, r), ..loc }, "", 0, Some(rim), room); let f = b.feats.remove(n0); for key in ["x", "y", "d"] { del(&mut b.meta, &format!("{}.{}", txt(&f, "id"), key)); } }
                    continue; }
                emit(&mut b, &Spot { prim: Prim::Circle(cc, r), ..loc }, "", if from == 0 { 1 } else { from }, rim_of(q, k), total * 0.8);
                continue; } }
            emit(&mut b, &loc, "", from, rim_of(q, k), total * 0.6);
        }
    } else { notes.push("没有端面照片，轴向的内孔看不到".into()); }
    Ok(b.raw(body))
}

// ---------- 支架 ----------

fn cross3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] { [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]] }
fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 { a[0] * b[0] + a[1] * b[1] + a[2] * b[2] }

fn bracket(gs: &[Option<Grp>; 3], sz: [f64; 3], notes: &mut Vec<String>) -> Result<J, String> {
    let (a, mut c, t) = bent(gs).or_else(|| [1, 0, 2].into_iter().find_map(|a| gs[a].as_ref().and_then(section).map(|(c, t)| (a, c, t)))).ok_or("没有哪张侧面照片像等厚的折弯截面")?;
    let last = c.len() - 1;
    let w = sz[a];
    let score = |v: &[P]| { let d = unit(sub(v[1], v[0])); (d.0.abs() > 0.95) as i32 * 4 + (v[last].1 > v[0].1 + 1e-6) as i32 * 2 };
    let rev: Vec<P> = c.iter().rev().copied().collect();
    if score(&rev) > score(&c) { c = rev; }
    // 截面镜像一下，让第一处向左转，便于建模
    let m = if rc::turn(c[0], c[1], c[2]) < 0.0 { for p in &mut c { p.0 = -p.0; } -1.0 } else { 1.0 };
    let bend: Vec<f64> = (0..=last).map(|i| { if i == 0 || i == last { return 0.0; } let r = rc::turn(c[i - 1], c[i], c[i + 1]).to_degrees(); if (r.abs() - 90.0).abs() < 6.0 { 90f64.copysign(r) } else { r.round() } }).collect();
    let tan = |i: usize| (bend[i].to_radians().abs() / 2.0).tan() * t / 2.0;
    let mut b = B::new("支架", J::Null);
    let mut body = obj(vec![("kind", s("bracket"))]);
    mput(&mut b, &mut body, "body", "w", w); mput(&mut b, &mut body, "body", "t", t);
    let mut fl = vec![];
    for i in 0..last {
        let id = format!("k{}", i + 1); let mut f = obj(vec![("id", s(&id))]);
        mput(&mut b, &mut f, &id, "len", dist(c[i], c[i + 1]) + tan(i) + tan(i + 1));
        if i + 1 < last { mput(&mut b, &mut f, &id, "bend", bend[i + 1]); }
        fl.push(f);
    }
    set(&mut body, "flanges", J::Arr(fl));
    // 模型坐标：x 沿翼板、y 沿宽度、z = x × y 且等于截面里的左法向，故 y 轴 = 左法向 × x
    let (cu, cv) = extent(a);
    let w3 = |p: P| { let mut o = [0.0; 3]; o[cu] = p.0 * m; o[cv] = p.1; o };
    let yax = cross3(w3(left((1.0, 0.0))), w3((1.0, 0.0)))[a];
    let mut lost = 0;
    for k in (0..3).filter(|&k| k != a) {
        let Some(g) = &gs[k] else { continue };
        let (gu, gv) = extent(k);
        let mut look = [0.0; 3]; look[k] = 1.0;
        for q in &g.spots {
            let mut pw = [0.0; 3]; pw[gu] = q.c.0; pw[gv] = q.c.1;
            let pc = (pw[cu] * m, pw[cv]);
            let mut hits: Vec<(usize, f64, f64)> = vec![];
            for i in 0..last {
                let (d, l) = (unit(sub(c[i + 1], c[i])), dist(c[i], c[i + 1]));
                let face = dot3(w3(left(d)), look);
                if face.abs() < 0.6 { continue; }
                let free = if cu == k { 1 } else { 0 };
                let (along, dv) = if free == 0 { (pc.0 - c[i].0, d.0) } else { (pc.1 - c[i].1, d.1) };
                let s = along / dv;
                if s > 0.0 && s < l { let at = w3(add(c[i], mul(d, s))); hits.push((i, s, at[k])); }
            }
            // 看得见的那一面取最近的翼板；通孔则穿过的每块翼板都开
            hits.sort_by(|x, y| x.2.total_cmp(&y.2));
            if q.from > 0 && hits.len() > 1 { hits = vec![*hits.last().unwrap()]; } else if q.from < 0 { hits.truncate(1); }
            if hits.is_empty() { lost += 1; continue; }
            if hits.len() > 1 && q.from == 0 { notes.push("有一个通孔穿过两块翼板，两块都已开孔".into()); }
            for (i, _, _) in hits {
                let d = unit(sub(c[i + 1], c[i]));
                let map = |p: P| { let mut o = [0.0; 3]; o[gu] = p.0; o[gv] = p.1; let r = sub((o[cu] * m, o[cv]), c[i]);
                    let along = if cu == k { r.1 / d.1 } else { r.0 / d.0 }; (along + tan(i), if yax > 0.0 { o[a] } else { w - o[a] }) };
                let loc = Spot { prim: remap(&q.prim, &map), ..q.clone() };
                let up = if dot3(w3(left(d)), look) > 0.0 { 1 } else { -1 };
                let from = if q.unsure { 0 } else { q.from * up };
                emit(&mut b, &loc, &format!("k{}", i + 1), from, rim_of(q, up), t);
            }
        }
    }
    if lost > 0 { notes.push(format!("有 {} 个孔没对到任何一块翼板上，已略过", lost)); }
    Ok(b.raw(body))
}
