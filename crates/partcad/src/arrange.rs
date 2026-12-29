//! 平面剖分：所有轮廓的边互相打断，围出一组互不重叠的小面。整数网格（0.001mm）保证判定一致。
use crate::geom::{Ring, P};
use std::collections::HashMap;

pub type I = (i64, i64);
pub const Q: f64 = 1000.0;
pub fn qi(p: P) -> I { ((p.0 * Q).round() as i64, (p.1 * Q).round() as i64) }
pub fn fl(p: I) -> P { (p.0 as f64 / Q, p.1 as f64 / Q) }
pub fn orient(a: I, b: I, c: I) -> i128 { (b.0 - a.0) as i128 * (c.1 - a.1) as i128 - (b.1 - a.1) as i128 * (c.0 - a.0) as i128 }
pub fn area2(v: &[I]) -> i128 { (0..v.len()).map(|i| { let (a, b) = (v[i], v[(i + 1) % v.len()]); a.0 as i128 * b.1 as i128 - b.0 as i128 * a.1 as i128 }).sum() }

pub struct Face { pub outer: Vec<usize>, pub holes: Vec<Vec<usize>>, pub tris: Vec<[usize; 3]>, pub probe: P, pub mem: Vec<bool> }
pub struct Arr { pub v: Vec<I>, /** 有向边 e：from[e] → to[e]，面在左侧；e^1 为反向 */ pub from: Vec<usize>, pub face: Vec<usize>, pub faces: Vec<Face> }
pub const OUT: usize = usize::MAX;

/// 点 p 是否贴在线段 ab 中间
fn near_mid(a: I, b: I, p: I) -> bool {
    if p == a || p == b { return false; }
    let (dx, dy, px, py) = ((b.0 - a.0) as f64, (b.1 - a.1) as f64, (p.0 - a.0) as f64, (p.1 - a.1) as f64);
    let l2 = dx * dx + dy * dy;
    let t = (px * dx + py * dy) / l2;
    t > 0.0 && t < 1.0 && (dx * py - dy * px).abs() <= 1.5 * l2.sqrt()
}

fn bb(a: I, b: I) -> (i64, i64, i64, i64) { (a.0.min(b.0) - 2, a.1.min(b.1) - 2, a.0.max(b.0) + 2, a.1.max(b.1) + 2) }

/// 很近的点并成一个
struct Weld { pts: Vec<I>, map: HashMap<I, usize> }
impl Weld {
    fn id(&mut self, p: I) -> usize {
        for dx in -1..=1 { for dy in -1..=1 {
            let cell = ((p.0 + dx * 3).div_euclid(3), (p.1 + dy * 3).div_euclid(3));
            if let Some(&i) = self.map.get(&cell) { let q = self.pts[i]; if (q.0 - p.0).abs() <= 2 && (q.1 - p.1).abs() <= 2 { return i; } }
        } }
        self.pts.push(p);
        self.map.entry((p.0.div_euclid(3), p.1.div_euclid(3))).or_insert(self.pts.len() - 1);
        self.pts.len() - 1
    }
}

pub fn build(shapes: &[Vec<Ring>]) -> Result<Arr, String> {
    let mut w = Weld { pts: vec![], map: HashMap::new() };
    let mut rings: Vec<Vec<Vec<I>>> = vec![];
    let mut es: Vec<(usize, usize)> = vec![];
    for s in shapes {
        let mut rr = vec![];
        for r in s {
            let mut ids: Vec<usize> = vec![];
            for &p in r { let i = w.id(qi(p)); if ids.last() != Some(&i) { ids.push(i); } }
            while ids.len() > 1 && ids[0] == ids[ids.len() - 1] { ids.pop(); }
            if ids.len() < 3 { continue; }
            for k in 0..ids.len() { let (a, b) = (ids[k], ids[(k + 1) % ids.len()]); es.push((a.min(b), a.max(b))); }
            rr.push(ids.iter().map(|&i| w.pts[i]).collect());
        }
        rings.push(rr);
    }
    es.sort(); es.dedup();
    if es.len() > 40000 { return Err("零件太复杂，请减少特征或阵列数量".into()); }
    for round in 0..8 {
        let boxes: Vec<_> = es.iter().map(|&(a, b)| bb(w.pts[a], w.pts[b])).collect();
        let mut ord: Vec<usize> = (0..es.len()).collect();
        ord.sort_by_key(|&i| boxes[i].0);
        let mut cut: Vec<Vec<usize>> = vec![vec![]; es.len()];
        let mut changed = false;
        for x in 0..ord.len() {
            let i = ord[x];
            let (a, b) = (w.pts[es[i].0], w.pts[es[i].1]);
            for &j in &ord[x + 1..] {
                if boxes[j].0 > boxes[i].2 { break; }
                if boxes[j].1 > boxes[i].3 || boxes[j].3 < boxes[i].1 { continue; }
                let (c, d) = (w.pts[es[j].0], w.pts[es[j].1]);
                let mut touch = false;
                for (p, id) in [(c, es[j].0), (d, es[j].1)] { if near_mid(a, b, p) { cut[i].push(id); touch = true; } }
                for (p, id) in [(a, es[i].0), (b, es[i].1)] { if near_mid(c, d, p) { cut[j].push(id); touch = true; } }
                if touch { changed = true; continue; }
                let (o1, o2, o3, o4) = (orient(a, b, c), orient(a, b, d), orient(c, d, a), orient(c, d, b));
                if (o1 > 0 && o2 < 0 || o1 < 0 && o2 > 0) && (o3 > 0 && o4 < 0 || o3 < 0 && o4 > 0) {
                    let t = o3 as f64 / (o3 - o4) as f64;
                    let id = w.id(((a.0 as f64 + (b.0 - a.0) as f64 * t).round() as i64, (a.1 as f64 + (b.1 - a.1) as f64 * t).round() as i64));
                    for (e, k) in [(i, id), (j, id)] { if es[e].0 != k && es[e].1 != k { cut[e].push(k); changed = true; } }
                }
            }
        }
        if !changed { break; }
        if round == 7 { return Err("形状在某处过于接近或相切，请错开一点".into()); }
        let mut next = Vec::with_capacity(es.len());
        for (k, &(a, b)) in es.iter().enumerate() {
            if cut[k].is_empty() { next.push((a, b)); continue; }
            let o = w.pts[a];
            cut[k].sort_by_key(|&i| { let p = w.pts[i]; (p.0 - o.0) as i128 * (p.0 - o.0) as i128 + (p.1 - o.1) as i128 * (p.1 - o.1) as i128 });
            let mut cur = a;
            for &i in cut[k].iter().chain([&b]) { if i != cur { next.push((cur.min(i), cur.max(i))); cur = i; } }
        }
        next.sort(); next.dedup();
        es = next;
    }
    let v = w.pts;
    // 去掉悬空的边
    loop {
        let mut deg = vec![0u32; v.len()];
        for &(a, b) in &es { deg[a] += 1; deg[b] += 1; }
        let n = es.len();
        es.retain(|&(a, b)| deg[a] > 1 && deg[b] > 1);
        if es.len() == n { break; }
    }
    let mut from = Vec::with_capacity(es.len() * 2);
    for &(a, b) in &es { from.push(a); from.push(b); }
    let to = |e: usize| from[e ^ 1];
    let mut out: Vec<Vec<usize>> = vec![vec![]; v.len()];
    for e in 0..from.len() { out[from[e]].push(e); }
    let mut pos = vec![0; from.len()];
    for (c, l) in out.iter_mut().enumerate() {
        let c = v[c];
        let half = |p: I| if p.1 > c.1 || p.1 == c.1 && p.0 > c.0 { 0 } else { 1 };
        l.sort_by(|&x, &y| { let (p, q) = (v[to(x)], v[to(y)]); half(p).cmp(&half(q)).then_with(|| orient(c, q, p).cmp(&0)) });
        for (k, &e) in l.iter().enumerate() { pos[e] = k; }
    }
    let next = |e: usize| { let l = &out[to(e)]; l[(pos[e ^ 1] + l.len() - 1) % l.len()] };
    let mut cyc = vec![OUT; from.len()];
    let mut cycles: Vec<(Vec<usize>, Vec<usize>, i128)> = vec![];
    for s in 0..from.len() {
        if cyc[s] != OUT { continue; }
        let (mut ce, mut e) = (vec![], s);
        while cyc[e] == OUT { cyc[e] = cycles.len(); ce.push(e); e = next(e); }
        let cv: Vec<usize> = ce.iter().map(|&e| from[e]).collect();
        let a = area2(&cv.iter().map(|&i| v[i]).collect::<Vec<_>>());
        cycles.push((ce, cv, a));
    }
    // 连通分量
    let mut comp: Vec<usize> = (0..v.len()).collect();
    fn root(c: &mut [usize], mut i: usize) -> usize { while c[i] != i { c[i] = c[c[i]]; i = c[i]; } i }
    for &(a, b) in &es { let (x, y) = (root(&mut comp, a), root(&mut comp, b)); comp[x] = y; }
    let pts = |l: &[usize]| l.iter().map(|&i| fl(v[i])).collect::<Ring>();
    let fv: Vec<P> = v.iter().map(|&p| fl(p)).collect();
    let mut faces = vec![];
    let mut owner = vec![OUT; cycles.len()];
    let mut boxes = vec![];
    for (k, c) in cycles.iter().enumerate() {
        if c.2 > 0 { owner[k] = faces.len(); boxes.push((crate::geom::bbox(&pts(&c.1)), c.2, root(&mut comp, c.1[0]))); faces.push(Face { outer: c.1.clone(), holes: vec![], tris: vec![], probe: (0.0, 0.0), mem: vec![] }); }
    }
    let bad = || "形状在某处过于接近或相切，请错开一点".to_string();
    for (k, c) in cycles.iter().enumerate() {
        if c.2 >= 0 { if c.2 == 0 { return Err(bad()); } continue; }
        let p = fv[c.1[0]];
        let me = root(&mut comp, c.1[0]);
        let mut best = (i128::MAX, OUT);
        for (f, (b, a, cc)) in boxes.iter().enumerate() {
            if *cc != me && *a < best.0 && p.0 >= b[0] && p.0 <= b[2] && p.1 >= b[1] && p.1 <= b[3] && crate::geom::inside(p, &pts(&faces[f].outer)) { best = (*a, f); }
        }
        if best.1 != OUT { owner[k] = best.1; faces[best.1].holes.push(c.1.clone()); }
    }
    let face: Vec<usize> = cyc.iter().map(|&k| owner[k]).collect();
    let rf: Vec<Vec<(Ring, [f64; 4])>> = rings.iter().map(|s| s.iter().map(|r| { let f: Ring = r.iter().map(|&p| fl(p)).collect(); let b = crate::geom::bbox(&f); (f, b) }).collect()).collect();
    for f in &mut faces {
        f.tris = crate::tri::triangulate(&v, &f.outer, &f.holes).map_err(|_| bad())?;
        let t = f.tris.iter().max_by_key(|t| orient(v[t[0]], v[t[1]], v[t[2]])).ok_or_else(bad)?;
        f.probe = (t.iter().map(|&i| fv[i].0).sum::<f64>() / 3.0, t.iter().map(|&i| fv[i].1).sum::<f64>() / 3.0);
        let p = f.probe;
        f.mem = rf.iter().map(|s| s.iter().filter(|(r, b)| p.0 >= b[0] && p.0 <= b[2] && p.1 >= b[1] && p.1 <= b[3] && crate::geom::inside(p, r)).count() % 2 == 1).collect();
    }
    Ok(Arr { v, from, face, faces })
}
