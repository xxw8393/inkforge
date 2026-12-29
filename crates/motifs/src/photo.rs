//! 照片主体 → 可继续创作的模板素材。
use crate::{Class, Facing, MotifDef};

#[derive(Clone, Debug)]
pub struct PhotoOptions {
    /// 最多几种颜色（2–7）
    pub colors: usize,
    /// 0 保留细节，1 尽量概括
    pub simplify: f64,
    pub outline: bool,
    pub shadow: bool,
    pub class: Class,
    pub faces: Facing,
    /// 真实高度（米）
    pub height: Option<f64>,
    pub aliases: Vec<String>,
}

impl Default for PhotoOptions {
    fn default() -> Self { Self { colors: 6, simplify: 0.4, outline: true, shadow: true, class: Class::Prop, faces: Facing::Front, height: None, aliases: vec![] } }
}

pub struct Material {
    pub def: MotifDef,
    /// (调色板角色, 颜色)，按面积从大到小
    pub colors: Vec<(String, String)>,
}

use crate::trace::{contours, hex, signed_area, simplify, to_cubic};
use crate::{Fit, Ink, PartDef, Part, Shape, Style};

type P = (f64, f64);
type C = [f64; 3];
const SIDE: usize = 288;

fn neighbors(i: usize, w: usize, h: usize) -> impl Iterator<Item = usize> {
    let (x, y) = (i % w, i / w);
    [(x > 0).then(|| i - 1), (x + 1 < w).then(|| i + 1), (y > 0).then(|| i - w), (y + 1 < h).then(|| i + w)].into_iter().flatten()
}

/// 把取值相同的四连通像素分成块
fn components<T: PartialEq + Copy>(g: &[T], w: usize, h: usize) -> Vec<(T, Vec<usize>)> {
    let mut seen = vec![false; g.len()];
    let mut out = vec![];
    for i in 0..g.len() {
        if seen[i] { continue; }
        seen[i] = true;
        let mut comp = vec![i];
        let mut k = 0;
        while k < comp.len() {
            for j in neighbors(comp[k], w, h) {
                if !seen[j] && g[j] == g[i] { seen[j] = true; comp.push(j); }
            }
            k += 1;
        }
        out.push((g[i], comp));
    }
    out
}

fn rgb_d(a: C, b: C) -> f64 { ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt() }
fn px(r: &[u8], i: usize) -> C { [r[i * 4] as f64, r[i * 4 + 1] as f64, r[i * 4 + 2] as f64] }

fn blur(c: &[C], w: usize, h: usize, mask: Option<&[bool]>, r: usize) -> Vec<C> {
    // 积分图做盒式模糊，只平均蒙版内的像素
    let mut integ = vec![[0.0f64; 4]; (w + 1) * (h + 1)];
    for y in 0..h { for x in 0..w {
        let i = y * w + x;
        let v = if mask.is_some_and(|m| !m[i]) { [0.0; 4] } else { [c[i][0], c[i][1], c[i][2], 1.0] };
        for k in 0..4 { integ[(y + 1) * (w + 1) + x + 1][k] = v[k] + integ[y * (w + 1) + x + 1][k] + integ[(y + 1) * (w + 1) + x][k] - integ[y * (w + 1) + x][k]; }
    } }
    (0..w * h).map(|i| {
        let (x, y) = (i % w, i / w);
        let (x0, y0, x1, y1) = (x.saturating_sub(r), y.saturating_sub(r), (x + r + 1).min(w), (y + r + 1).min(h));
        let s = |k: usize| integ[y1 * (w + 1) + x1][k] - integ[y0 * (w + 1) + x1][k] - integ[y1 * (w + 1) + x0][k] + integ[y0 * (w + 1) + x0][k];
        let n = s(3);
        if n <= 0.0 { c[i] } else { [s(0) / n, s(1) / n, s(2) / n] }
    }).collect()
}

/// 没有系统抠图时的退路：从四边沿相近颜色漫进去当背景，能跟住缓慢变化的光照。
pub fn plain_mask(rgba: &[u8], w: usize, h: usize) -> Vec<bool> {
    if rgba.len() != w * h * 4 || w < 4 || h < 4 { return vec![false; w * h]; }
    let raw: Vec<C> = (0..w * h).map(|i| px(rgba, i)).collect();
    let c = blur(&raw, w, h, None, (w.max(h) / 100).max(1));
    let border: Vec<usize> = (0..w * h).filter(|i| { let (x, y) = (i % w, i / w); x == 0 || y == 0 || x == w - 1 || y == h - 1 }).collect();
    let mut bg = vec![None::<C>; w * h];
    let mut q = std::collections::VecDeque::new();
    for i in border { bg[i] = Some(c[i]); q.push_back(i); }
    while let Some(i) = q.pop_front() {
        let seed = bg[i].unwrap();
        for j in neighbors(i, w, h) {
            if bg[j].is_none() && rgb_d(c[i], c[j]) < 9.0 && rgb_d(seed, c[j]) < 90.0 { bg[j] = Some(seed); q.push_back(j); }
        }
    }
    bg.iter().map(Option::is_none).collect()
}

fn lab(c: C) -> C {
    let l = |v: f64| { let v = v / 255.0; if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) } };
    let (r, g, b) = (l(c[0]), l(c[1]), l(c[2]));
    let f = |t: f64| if t > 0.008856 { t.cbrt() } else { 7.787 * t + 16.0 / 116.0 };
    let (x, y, z) = (f((0.4124 * r + 0.3576 * g + 0.1805 * b) / 0.9505), f(0.2126 * r + 0.7152 * g + 0.0722 * b), f((0.0193 * r + 0.1192 * g + 0.9505 * b) / 1.0888));
    [116.0 * y - 16.0, 500.0 * (x - y), 200.0 * (y - z)]
}

/// 感知色差。同一物体上的明暗变化时亮度比色度变得多，所以把亮度压低，避免一块颜色被光照切开。
fn dist(a: C, b: C) -> f64 {
    let chroma = ((a[1].hypot(a[2]) + b[1].hypot(b[2])) / 2.0 / 30.0).min(1.0);
    let wl = 0.8 - 0.35 * chroma;
    (((a[0] - b[0]) * wl).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}
fn near(cs: &[C], c: C) -> usize { (0..cs.len()).min_by(|&a, &b| dist(cs[a], c).total_cmp(&dist(cs[b], c))).unwrap() }
fn mean(v: impl Iterator<Item = C>) -> Option<C> {
    let (mut s, mut n) = ([0.0; 3], 0.0);
    for c in v { for k in 0..3 { s[k] += c[k]; } n += 1.0; }
    (n > 0.0).then(|| s.map(|x| x / n))
}

fn cluster(s: &[C], k: usize, merge: f64) -> Vec<C> {
    let first = mean(s.iter().copied()).unwrap();
    let mut cs = vec![s[near_sample(s, first)]];
    let mut far: Vec<f64> = s.iter().map(|c| dist(cs[0], *c)).collect();
    // 多找几个种子再合并相近的
    while cs.len() < k + 2 {
        let i = (0..s.len()).max_by(|&a, &b| far[a].total_cmp(&far[b])).unwrap();
        cs.push(s[i]);
        for (f, c) in far.iter_mut().zip(s) { *f = f.min(dist(s[i], *c)); }
    }
    loop {
        let mut n = vec![0usize; cs.len()];
        for _ in 0..10 {
            let lbl: Vec<usize> = s.iter().map(|c| near(&cs, *c)).collect();
            for (ci, c) in cs.iter_mut().enumerate() {
                n[ci] = lbl.iter().filter(|&&l| l == ci).count();
                if let Some(m) = mean(s.iter().zip(&lbl).filter(|(_, &l)| l == ci).map(|(c, _)| *c)) { *c = m; }
            }
        }
        let mut keep: Vec<(C, usize)> = cs.iter().copied().zip(n).filter(|c| c.1 > 0).collect();
        keep.sort_by(|a, b| b.1.cmp(&a.1));
        cs = keep.iter().map(|c| c.0).collect();
        if cs.len() == 1 { return cs; }
        let mut best = (0, 1, f64::MAX);
        for a in 0..cs.len() { for b in a + 1..cs.len() { let d = dist(cs[a], cs[b]); if d < best.2 { best = (a, b, d); } } }
        let last = cs.len() - 1;
        let (a, b) = if keep[last].1 * 120 < s.len() { (near(&cs[..last], cs[last]), last) }
            else if cs.len() > k || best.2 < merge { (best.0, best.1) } else { return cs };
        let (wa, wb) = (keep[a].1 as f64, keep[b].1 as f64);
        cs[a] = [0, 1, 2].map(|i| (cs[a][i] * wa + cs[b][i] * wb) / (wa + wb));
        cs.remove(b);
    }
}
fn near_sample(s: &[C], c: C) -> usize { (0..s.len()).min_by(|&a, &b| dist(s[a], c).total_cmp(&dist(s[b], c))).unwrap() }

/// 众数滤波抹平色块锯齿
fn mode(l: &mut [usize], w: usize, h: usize, k: usize) {
    let src = l.to_vec();
    for y in 1..h.saturating_sub(1) { for x in 1..w - 1 {
        let i = y * w + x;
        if src[i] == k { continue; }
        let mut n = [0u8; 16];
        for dy in 0..3 { for dx in 0..3 { n[src[i + dy * w + dx - w - 1]] += 1; } }
        n[k] = 0;
        let m = (0..k).max_by_key(|&c| (n[c], c == src[i])).unwrap();
        l[i] = m;
    } }
}

/// 太小的碎块并入相邻最多的颜色
fn absorb(l: &mut [usize], w: usize, h: usize, k: usize, min: usize) {
    for (c, comp) in components(l, w, h) {
        if c == k || comp.len() >= min { continue; }
        let mut n = [0usize; 16];
        for &i in &comp { for j in neighbors(i, w, h) { if l[j] != c && l[j] != k { n[l[j]] += 1; } } }
        if let Some(m) = (0..k).max_by_key(|&m| n[m]).filter(|&m| n[m] > 0) { for i in comp { l[i] = m; } }
    }
}

/// 去掉碎屑、填掉针孔
fn clean_mask(m: &mut [bool], w: usize, h: usize) -> usize {
    let comps: Vec<_> = components(m, w, h);
    let big = comps.iter().filter(|c| c.0).map(|c| c.1.len()).max().unwrap_or(0);
    let total: usize = comps.iter().filter(|c| c.0).map(|c| c.1.len()).sum();
    for (on, c) in comps {
        if on && c.len() * 25 < big { for i in c { m[i] = false; } }
        else if !on && c.len() * 400 < total && !c.iter().any(|&i| { let (x, y) = (i % w, i / w); x == 0 || y == 0 || x == w - 1 || y == h - 1 }) {
            for i in c { m[i] = true; }
        }
    }
    m.iter().filter(|&&v| v).count()
}

fn erode(m: &[bool], w: usize, h: usize, r: usize) -> Vec<bool> {
    let mut a = m.to_vec();
    for _ in 0..r { a = (0..w * h).map(|i| a[i] && neighbors(i, w, h).all(|j| a[j])).collect(); }
    a
}

/// 按弧长重新取样
fn resample(p: &[P], gap: f64) -> Vec<P> {
    let n = p.len();
    let seg = |i: usize| { let (a, b) = (p[i], p[(i + 1) % n]); (b.0 - a.0).hypot(b.1 - a.1) };
    let total: f64 = (0..n).map(seg).sum();
    let cnt = ((total / gap).round() as usize).max(3);
    let (mut out, mut i, mut run) = (vec![], 0, 0.0);
    for k in 0..cnt {
        let t = total * k as f64 / cnt as f64;
        while i + 1 < n && run + seg(i) < t { run += seg(i); i += 1; }
        let (a, b, f) = (p[i], p[(i + 1) % n], ((t - run) / seg(i).max(1e-9)).clamp(0.0, 1.0));
        out.push((a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f));
    }
    out
}

/// 沿轮廓做滑动平均，抹掉像素台阶
fn smooth(p: &[P], r: usize) -> Vec<P> {
    let p = resample(p, 1.0);
    let (n, r) = (p.len(), r.min(p.len() / 12));
    (0..n).map(|i| {
        let (mut x, mut y) = (0.0, 0.0);
        for d in 0..=2 * r { let q = p[(i + n + d - r) % n]; x += q.0; y += q.1; }
        let c = (2 * r + 1) as f64;
        (x / c, y / c)
    }).collect()
}

/// 过长的边中间补点，防止曲线在长短边相接处甩出去
fn even(p: &[P], max: f64) -> Vec<P> {
    (0..p.len()).flat_map(|i| {
        let (a, b) = (p[i], p[(i + 1) % p.len()]);
        let k = ((b.0 - a.0).hypot(b.1 - a.1) / max).ceil().max(1.0) as usize;
        (0..k).map(move |j| { let f = j as f64 / k as f64; (a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f) })
    }).collect()
}

/// 带一点概括感的用色：略提饱和度，过暗过亮往回收
fn vivid(c: C) -> C {
    let g = (c[0] + c[1] + c[2]) / 3.0;
    c.map(|v| 6.0 + (g + (v - g) * 1.2).clamp(0.0, 255.0) * 0.96)
}

/// `rgba` 的透明通道就是主体蒙版
pub fn build(rgba: &[u8], w: usize, h: usize, name: &str, o: &PhotoOptions) -> Result<Material, String> {
    if w < 8 || h < 8 || w.checked_mul(h).and_then(|n| n.checked_mul(4)) != Some(rgba.len()) { return Err("图片尺寸不对或数据损坏".into()); }
    let s = o.simplify.clamp(0.0, 1.0);
    let alpha: Vec<bool> = (0..w * h).map(|i| rgba[i * 4 + 3] >= 128).collect();
    let mut full = alpha.clone();
    if clean_mask(&mut full, w, h) < 200 { return Err("没有找到足够大的主体。换一张主体更清楚、背景更干净的图试试".into()); }
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for i in (0..w * h).filter(|&i| full[i]) { let (x, y) = (i % w, i / w); x0 = x0.min(x); x1 = x1.max(x); y0 = y0.min(y); y1 = y1.max(y); }
    let (bw, bh) = (x1 - x0 + 1, y1 - y0 + 1);
    let f = (SIDE as f64 / bw.max(bh) as f64).min(1.0);
    // 四周留一圈透明边，轮廓才能闭合
    let (cw, ch) = (((bw as f64 * f).round() as usize).max(2) + 4, ((bh as f64 * f).round() as usize).max(2) + 4);
    let (mut m, mut rgb) = (vec![false; cw * ch], vec![[0.0; 3]; cw * ch]);
    let mut had = vec![false; cw * ch];
    let step = ((1.0 / f).floor() as usize).max(1);
    for y in 0..ch - 4 { for x in 0..cw - 4 {
        let (sx, sy) = (x0 + ((x as f64 / f) as usize).min(bw - 1), y0 + ((y as f64 / f) as usize).min(bh - 1));
        let (mut acc, mut n, mut all) = ([0.0; 3], 0, 0);
        for yy in sy..(sy + step).min(h) { for xx in sx..(sx + step).min(w) {
            all += 1;
            let i = yy * w + xx;
            if full[i] { n += 1; let c = px(rgba, i); for k in 0..3 { acc[k] += c[k]; } }
        } }
        if n * 2 >= all { m[(y + 2) * cw + x + 2] = true; had[(y + 2) * cw + x + 2] = true; rgb[(y + 2) * cw + x + 2] = acc.map(|v| v / n as f64); }
    } }
    let area = clean_mask(&mut m, cw, ch);
    if area < 50 { return Err("主体太细碎，没法提炼成模板".into()); }
    let (w, h) = (cw, ch);
    // 用扩散后的颜色补上针孔，并抹掉细纹理
    // 蒙版边缘常混着背景色，取色只用内侧像素，再向外铺
    let inner = erode(&had, w, h, (w.max(h) / 100).max(1));
    let src = if inner.iter().filter(|&&v| v).count() * 2 > area { inner } else { had };
    let radius = ((w.max(h) as f64) * (0.004 + 0.012 * s)).round() as usize;
    let (close, wide) = (blur(&rgb, w, h, Some(&src), radius + 4), blur(&rgb, w, h, Some(&src), radius * 4 + 12));
    let reach = blur(&src.iter().map(|&v| [v as u8 as f64; 3]).collect::<Vec<_>>(), w, h, None, radius + 4);
    let mut rgb_s: Vec<C> = (0..w * h).map(|i| if src[i] { rgb[i] } else if reach[i][0] > 0.0 { close[i] } else { wide[i] }).collect();
    for _ in 0..2 { rgb_s = kuwahara(&rgb_s, &m, w, h, radius.max(1)); }

    let labs: Vec<C> = (0..w * h).map(|i| if m[i] { lab(rgb_s[i]) } else { [0.0; 3] }).collect();
    let samples: Vec<C> = (0..w * h).filter(|&i| m[i]).step_by((area / 5000).max(1)).map(|i| labs[i]).collect();
    let cs = cluster(&samples, o.colors.clamp(2, 7), 5.0 + 12.0 * s);
    let k = cs.len();
    let mut l: Vec<usize> = (0..w * h).map(|i| if m[i] { near(&cs, labs[i]) } else { k }).collect();
    for _ in 0..1 + (s * 4.0) as usize { mode(&mut l, w, h, k); }
    let min = ((area as f64) * (0.0006 + 0.01 * s)) as usize;
    absorb(&mut l, w, h, k, min.max(6));
    absorb(&mut l, w, h, k, min.max(6));

    let mut count = vec![0usize; k];
    l.iter().filter(|&&c| c < k).for_each(|&c| count[c] += 1);
    let mut order: Vec<usize> = (0..k).filter(|&c| count[c] > 0).collect();
    order.sort_by_key(|&c| (std::cmp::Reverse(count[c]), c));
    let base: Vec<C> = (0..k).map(|c| mean((0..w * h).filter(|&i| l[i] == c).map(|i| rgb_s[i])).map(vivid).unwrap_or_default()).collect();

    let (bw, bh) = ((w - 4) as f64, (h - 4) as f64);
    let side = bw.max(bh);
    let r4 = |v: f64| (v * 1e4).round() / 1e4;
    let map = |p: P| ((p.0 - 2.0 + (side - bw) / 2.0) / side, (p.1 - 2.0 + side - bh) / side);
    let tol = 0.8 + 1.6 * s;
    let part = |slot: String, shape: Shape, style: Style| PartDef { part: Part { shape, style, slot: Some(slot) }, detail: 0, before: None, of: None };
    let trace = |g: &[bool], floor: f64| -> String {
        contours(g, w, h).into_iter().map(|c| c.into_iter().map(|(x, y)| (x as f64, y as f64)).collect::<Vec<P>>())
            .filter(|c| signed_area(c).abs() >= floor).map(|c| simplify(&smooth(&c, 1 + (s * 5.0) as usize), tol))
            .filter(|c| c.len() >= 3).map(|c| to_cubic(&even(&c, 28.0), &map)).collect::<Vec<_>>().join(" ")
    };
    let mut palette: Vec<(String, String)> = vec![];
    let mut parts = vec![];
    if o.shadow && !matches!(o.class, Class::Floating | Class::Terrain | Class::Diagram) {
        parts.push(part("shadow".into(), Shape::Ellipse { cx: 0.5, cy: 0.978, rx: r4(0.48 * bw / side), ry: 0.02, rot: 0.0 }, Style::Fill { ink: Ink::Shadow, line: false }));
    }
    const ROLES: [(Ink, &str); 7] = [(Ink::Primary, "primary"), (Ink::Secondary, "secondary"), (Ink::Accent, "accent"), (Ink::Skin, "skin"), (Ink::Hair, "hair"), (Ink::Metal, "metal"), (Ink::Dark, "dark")];
    let mut colors = vec![];
    let mut rank = vec![usize::MAX; k + 1];
    for (r, &c) in order.iter().enumerate() { rank[c] = r; }
    let mut shape = String::new();
    // 上层色块在外缘收进一点，免得曲线越过剪影；收进的边由描边盖住
    let core = if o.outline { erode(&m, w, h, 1) } else { m.clone() };
    for (r, &c) in order.iter().enumerate() {
        let g: Vec<bool> = (0..w * h).map(|i| l[i] < k && rank[l[i]] >= r && (r == 0 || core[i])).collect();
        let d = trace(&g, if r == 0 { (area as f64 * 0.002).max(6.0) } else { (min as f64 * 0.6).max(8.0) });
        if d.is_empty() { continue; }
        let (n, (ink, role)) = (colors.len(), ROLES[colors.len()]);
        if n == 0 { shape = d.clone(); }
        palette.push((role.to_string(), hex(base[c])));
        colors.push((role.to_string(), hex(base[c])));
        parts.push(part(if n == 0 { "silhouette".into() } else { format!("color_{}", n) }, Shape::Cubic { d, closed: true }, Style::Fill { ink, line: false }));
    }
    if colors.is_empty() { return Err("主体太细碎，没法提炼成模板".into()); }
    // 底层描边会被上面的色块盖住，所以最后单独描一遍外轮廓
    if o.outline { parts.push(part("outline".into(), Shape::Cubic { d: shape, closed: true }, Style::Stroke { ink: Ink::Line, w: 1.2 })); }
    let dark = order.iter().map(|&c| base[c]).min_by(|a, b| a.iter().sum::<f64>().total_cmp(&b.iter().sum::<f64>())).unwrap();
    palette.push(("line".into(), hex([0, 1, 2].map(|i| dark[i] * 0.35 + base[order[0]][i] * 0.15))));
    let mut keywords = vec![name.to_string()];
    for a in &o.aliases { let a = a.trim().to_string(); if !a.is_empty() && !keywords.contains(&a) { keywords.push(a); } }
    let def = MotifDef { name: name.into(), keywords, base: None, fit: Some(Fit::Contain), class: Some(o.class), faces: Some(o.faces), palette, parts,
        delta: Default::default(), poses: vec![], joints: vec![], height: o.height, spec: None, auto_shade: false, ports: vec![], figure: vec![], rig: None };
    Ok(Material { def: MotifDef::from_json(&def.to_json())?, colors })
}

/// 四个象限里取最均匀的一块的均色：抹平纹理，同时保住色块边界
fn kuwahara(c: &[C], m: &[bool], w: usize, h: usize, r: usize) -> Vec<C> {
    let r = r.min(4);
    (0..w * h).map(|i| {
        if !m[i] { return c[i]; }
        let (x, y) = (i % w, i / w);
        let mut best = (f64::MAX, c[i]);
        for (sx, sy) in [(0, 0), (r, 0), (0, r), (r, r)] {
            let (mut a, mut q, mut n) = ([0.0; 3], 0.0, 0.0);
            for yy in (y + sy).saturating_sub(r)..=(y + sy).min(h - 1) { for xx in (x + sx).saturating_sub(r)..=(x + sx).min(w - 1) {
                let j = yy * w + xx;
                if !m[j] { continue; }
                let v = c[j];
                for k in 0..3 { a[k] += v[k]; }
                q += v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
                n += 1.0;
            } }
            if n == 0.0 { continue; }
            let a = a.map(|v| v / n);
            let var = q / n - a.iter().map(|v| v * v).sum::<f64>();
            if var < best.0 { best = (var, a); }
        }
        best.1
    }).collect()
}
