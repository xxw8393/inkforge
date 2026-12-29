//! 分层实体：所有形体的轮廓投到同一张剖分图上，再按高度分层求出每个小面是否有料，直接生成封闭网格。
use crate::arrange::{self, fl, Arr, OUT};
use crate::geom::{self, Ring, P};
use std::collections::HashMap;

pub type V3 = [f64; 3];
#[derive(Clone, Debug, Default)]
pub struct Mesh { pub v: Vec<V3>, pub tri: Vec<[u32; 3]>, /** 每个三角形归属的形体编号 */ pub tag: Vec<u32>, pub steps: usize }

pub fn sub3(a: V3, b: V3) -> V3 { [a[0] - b[0], a[1] - b[1], a[2] - b[2]] }
pub fn cross3(a: V3, b: V3) -> V3 { [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]] }
pub fn dot3(a: V3, b: V3) -> f64 { a[0] * b[0] + a[1] * b[1] + a[2] * b[2] }

impl Mesh {
    pub fn volume(&self) -> f64 { self.tri.iter().map(|t| dot3(self.v[t[0] as usize], cross3(self.v[t[1] as usize], self.v[t[2] as usize])) / 6.0).sum() }
    pub fn bounds(&self) -> [f64; 6] {
        let mut b = [f64::MAX, f64::MAX, f64::MAX, f64::MIN, f64::MIN, f64::MIN];
        for p in &self.v { for k in 0..3 { b[k] = b[k].min(p[k]); b[k + 3] = b[k + 3].max(p[k]); } }
        b
    }
    pub fn normal(&self, t: [u32; 3]) -> V3 { let [a, b, c] = t.map(|i| self.v[i as usize]); cross3(sub3(b, a), sub3(c, a)) }
    /// 每条边恰好一正一反，且体积为正
    pub fn check(&self) -> Result<(), String> {
        if self.tri.is_empty() { return Err("零件被切空了".into()); }
        let mut m: HashMap<(u32, u32), i32> = HashMap::with_capacity(self.tri.len() * 3);
        for t in &self.tri { for k in 0..3 { *m.entry((t[k], t[(k + 1) % 3])).or_default() += 1; } }
        let (mut bad, mut pinch) = (0, 0);
        for (&(a, b), &n) in &m { if n > 1 { pinch += 1 } else if !m.contains_key(&(b, a)) { bad += 1 } }
        if pinch > 0 { return Err("有两块材料只在一条棱上相切接触，请让它们重叠或分开一点".into()); }
        if bad > 0 { return Err(format!("生成的网格不封闭（{} 条边），请微调附近的尺寸", bad)); }
        if self.volume() <= 1e-6 { return Err("零件没有体积".into()); }
        Ok(())
    }
    pub fn shells(&self) -> usize {
        let mut c: Vec<usize> = (0..self.v.len()).collect();
        fn r(c: &mut [usize], mut i: usize) -> usize { while c[i] != i { c[i] = c[c[i]]; i = c[i]; } i }
        for t in &self.tri { for k in 1..3 { let (a, b) = (r(&mut c, t[0] as usize), r(&mut c, t[k] as usize)); c[a] = b; } }
        let mut s: Vec<usize> = self.tri.iter().map(|t| r(&mut c, t[0] as usize)).collect();
        s.sort(); s.dedup(); s.len()
    }
    pub fn map(&mut self, f: impl Fn(V3) -> V3) { for p in &mut self.v { *p = f(*p); } }
    pub fn stl(&self) -> Vec<u8> {
        let mut o = vec![0u8; 80];
        o[..13].copy_from_slice(b"inkforge part");
        o.extend((self.tri.len() as u32).to_le_bytes());
        for &t in &self.tri {
            let n = self.normal(t);
            let l = dot3(n, n).sqrt().max(1e-30);
            for p in [n.map(|x| x / l)].into_iter().chain(t.map(|i| self.v[i as usize])) { for x in p { o.extend((x as f32).to_le_bytes()); } }
            o.extend([0, 0]);
        }
        o
    }
}

#[derive(Clone, Debug)]
pub struct Op {
    pub add: bool,
    pub shape: Vec<Ring>,
    pub z0: f64,
    pub z1: f64,
    /// 圆锥台：(圆心, 底半径, 顶半径)
    pub cone: Option<(P, f64, f64)>,
    pub tag: u32,
}
impl Op {
    pub fn add(shape: Vec<Ring>, z0: f64, z1: f64) -> Op { Op { add: true, shape, z0, z1, cone: None, tag: 0 } }
    pub fn cut(shape: Vec<Ring>, z0: f64, z1: f64) -> Op { Op { add: false, shape, z0, z1, cone: None, tag: 0 } }
    pub fn taper(add: bool, c: P, r0: f64, r1: f64, z0: f64, z1: f64) -> Op { Op { add, shape: vec![], z0, z1, cone: Some((c, r0, r1)), tag: 0 } }
}
/// 是不是以 c 为圆心的等分圆
fn round_at(s: &[P], c: P) -> Option<f64> {
    let r = geom::dist(*s.first()?, c);
    (s.len() >= 16 && s.len() % 4 == 0 && s.iter().all(|&p| (geom::dist(p, c) - r).abs() < 1e-6)).then_some(r)
}
fn radius(o: &Op, z: f64) -> f64 { let (_, a, b) = o.cone.unwrap(); a + (b - a) * (z - o.z0) / (o.z1 - o.z0) }

/// 把所有轮廓叠在一起，取出满足条件的区域
pub fn region(shapes: &[Vec<Ring>], f: impl Fn(&[bool]) -> bool) -> Result<Vec<Ring>, String> {
    let a = arrange::build(shapes)?;
    let on: Vec<bool> = a.faces.iter().map(|x| f(&x.mem)).collect();
    Ok(outline(&a, &on))
}
fn is(on: &[bool], f: usize) -> bool { f != OUT && on[f] }
pub fn outline(a: &Arr, on: &[bool]) -> Vec<Ring> {
    let keep: Vec<usize> = (0..a.from.len()).filter(|&e| is(on, a.face[e]) && !is(on, a.face[e ^ 1])).collect();
    let mut by: HashMap<usize, Vec<usize>> = HashMap::new();
    for &e in &keep { by.entry(a.from[e]).or_default().push(e); }
    let mut out = vec![];
    for &s in &keep {
        let Some(l) = by.get_mut(&a.from[s]) else { continue };
        let Some(k) = l.iter().position(|&e| e == s) else { continue };
        l.swap_remove(k);
        let mut r = vec![fl(a.v[a.from[s]])];
        let mut e = s;
        while let Some(n) = by.get_mut(&a.from[e ^ 1]).and_then(|l| l.pop()) { r.push(fl(a.v[a.from[n]])); e = n; }
        if r.len() >= 3 { out.push(r); }
    }
    out
}

pub struct Stack { pub z: Vec<f64>, pub layers: Vec<Vec<Ring>> }

fn levels(ops: &[Op]) -> Vec<f64> {
    let lo = ops.iter().filter(|o| o.add).map(|o| o.z0).fold(f64::MAX, f64::min);
    let hi = ops.iter().filter(|o| o.add).map(|o| o.z1).fold(f64::MIN, f64::max);
    let mut z: Vec<f64> = ops.iter().flat_map(|o| [o.z0, o.z1]).filter(|&z| z >= lo - 1e-9 && z <= hi + 1e-9).map(snap).collect();
    z.sort_by(f64::total_cmp);
    z.dedup_by(|a, b| (*a - *b).abs() < 0.004);
    z
}
fn snap(z: f64) -> f64 { (z * arrange::Q).round() / arrange::Q }

#[derive(Clone, Copy, PartialEq)]
enum Fill { Empty, Full(u32), Ramp { op: usize, under: bool, tag: u32 } }

pub fn build(ops: &[Op]) -> Result<Mesh, String> { Ok(build_with(ops, false)?.0) }

pub fn build_with(ops: &[Op], want: bool) -> Result<(Mesh, Stack), String> {
    
    // 被其他高度切开的锥台拆成几段
    let z = levels(&ops);
    let mut parts: Vec<Op> = vec![];
    for o in ops {
        match o.cone {
            Some((c, _, _)) => for w in z.windows(2) {
                if w[0] >= snap(o.z0) - 0.003 && w[1] <= snap(o.z1) + 0.003 { parts.push(Op { tag: o.tag, ..Op::taper(o.add, c, radius(o, w[0].max(o.z0)), radius(o, w[1].min(o.z1)), w[0], w[1]) }); }
            },
            None => parts.push(o.clone()),
        }
    }
    let mut nseg: Vec<usize> = parts.iter().map(|o| o.cone.map(|k| geom::segs(k.1.max(k.2))).unwrap_or(0)).collect();
    // 同一圆心的锥台用相同段数，接缝才对齐
    for i in 0..parts.len() { if let Some((c, ..)) = parts[i].cone { nseg[i] = parts.iter().filter_map(|o| o.cone).filter(|k| k.0 == c).map(|k| geom::segs(k.1.max(k.2))).max().unwrap(); } }
    let mut stepped = vec![false; parts.len()];
    loop {
        let mut flat: Vec<Op> = vec![];
        let mut src: Vec<usize> = vec![];
        for (i, o) in parts.iter().enumerate() {
            if let (true, Some((c, _, _))) = (stepped[i], o.cone) {
                let n = (((o.z1 - o.z0) / 0.3).ceil() as usize).clamp(3, 16);
                for k in 0..n { let at = |k: usize| snap(o.z0 + (o.z1 - o.z0) * k as f64 / n as f64); let mut s = if o.add { Op::add(vec![], at(k), at(k + 1)) } else { Op::cut(vec![], at(k), at(k + 1)) };
                    s.shape = vec![geom::ngon(c, radius(o, (at(k) + at(k + 1)) / 2.0).max(0.05), nseg[i].min(64), 0.0)]; s.tag = o.tag; flat.push(s); src.push(i); }
            } else {
                let mut o = o.clone();
                if o.cone.is_none() { for (j, q) in parts.iter().enumerate() { let Some((c, r0, r1)) = q.cone else { continue };
                    for s in &mut o.shape { if let Some(r) = round_at(s, c) { if [r0, r1].iter().any(|x| (x - r).abs() < 0.002) { *s = geom::ngon(c, r, nseg[j], 0.0); } } } } }
                if let Some((c, a, b)) = o.cone { if (a - b).abs() < 0.01 { o.cone = None; o.shape = vec![geom::ngon(c, a.max(0.02), nseg[i], 0.0)]; } }
                flat.push(o); src.push(i);
            }
        }
        let segs: Vec<usize> = src.iter().map(|&i| nseg[i]).collect();
        match mesh(&flat, &segs, want) {
            Ok((mut m, s)) => { m.steps = stepped.iter().filter(|&&x| x).count(); return Ok((m, s)); }
            Err((bad, _)) if !bad.is_empty() => for b in bad { stepped[src[b]] = true; },
            Err((_, e)) => return Err(e),
        }
    }
}

/// 小面在这一层的归属；空为 None
fn eval(ops: &[Op], act: &[(usize, usize)], mem: &[bool]) -> Option<usize> {
    let mut r = None;
    for &(o, s) in act { if mem[s] { r = if ops[o].add { Some(o) } else { None }; } }
    r
}

type Fail = (Vec<usize>, String);
fn mesh(ops: &[Op], segs: &[usize], want: bool) -> Result<(Mesh, Stack), Fail> {
    let err = |e: String| (vec![], e);
    let z = levels(ops);
    if z.len() < 2 { return Err(err("没有实体".into())); }
    let mut shapes: Vec<Vec<Ring>> = vec![];
    let mut idx = vec![];
    for (i, o) in ops.iter().enumerate() {
        idx.push(shapes.len());
        match o.cone { Some((c, a, b)) => { shapes.push(vec![geom::ngon(c, a, segs[i], 0.0)]); shapes.push(vec![geom::ngon(c, b, segs[i], 0.0)]); } None => shapes.push(o.shape.clone()) }
    }
    let a = arrange::build(&shapes).map_err(err)?;
    let pts: Vec<P> = a.v.iter().map(|&p| fl(p)).collect();
    let ne = a.from.len();
    let nf = a.faces.len();
    let mut fill: Vec<Vec<Fill>> = vec![];
    // 每个面最后被哪个形体作用，用来标记侧壁
    let mut cutter: Vec<Vec<u32>> = vec![];
    let mut ramps: HashMap<(usize, usize), Vec<[usize; 3]>> = HashMap::new();
    let mut bad = vec![];
    let mut fedges: Vec<Vec<usize>> = vec![vec![]; nf];
    for e in 0..ne { if a.face[e] != OUT { fedges[a.face[e]].push(e); } }
    for (l, w) in z.windows(2).enumerate() {
        let mid = (w[0] + w[1]) / 2.0;
        let act: Vec<usize> = (0..ops.len()).filter(|&i| ops[i].z0 <= mid && ops[i].z1 >= mid).collect();
        let lo: Vec<(usize, usize)> = act.iter().map(|&i| (i, idx[i])).collect();
        let cones: Vec<usize> = act.iter().copied().filter(|&i| ops[i].cone.is_some()).collect();
        let hi: Vec<(usize, usize)> = act.iter().map(|&i| (i, idx[i] + ops[i].cone.is_some() as usize)).collect();
        let mut f = vec![Fill::Empty; nf];
        let mut ct = vec![u32::MAX; nf];
        for (k, face) in a.faces.iter().enumerate() {
            let b = eval(ops, &lo, &face.mem);
            let t = if cones.is_empty() { b } else { eval(ops, &hi, &face.mem) };
            let diff: Vec<usize> = cones.iter().copied().filter(|&i| face.mem[idx[i]] != face.mem[idx[i] + 1]).collect();
            f[k] = match (b, t) {
                (Some(x), Some(_)) => Fill::Full(ops[x].tag),
                (None, None) => Fill::Empty,
                _ if diff.len() == 1 => { let x = b.or(t).unwrap(); Fill::Ramp { op: diff[0], under: b.is_some(), tag: if ops[diff[0]].add { ops[x].tag } else { ops[diff[0]].tag } } }
                _ => { bad.extend(&diff); Fill::Empty }
            };
            if diff.len() > 1 { bad.extend(&diff); }
            if let Some(&(o, _)) = lo.iter().rev().find(|x| face.mem[x.1]) { ct[k] = ops[o].tag; }
            else if let Some(&o) = diff.first() { ct[k] = ops[o].tag; }
        }
        let get = |k: usize| if k == OUT { Fill::Empty } else { f[k] };
        for (k, &fk) in f.iter().enumerate() {
            let Fill::Ramp { op, under, .. } = fk else { continue };
            let (c, r0, r1) = ops[op].cone.unwrap();
            let (sm, bg) = (r0.min(r1), r0.max(r1));
            // 靠内圈一侧有料？
            let inner_full = if under { r0 > r1 } else { r1 > r0 };
            let face = &a.faces[k];
            let mut ok = face.holes.len() == 1 && bg - sm > 0.02 && sm > 0.05;
            // 只接受两圈原样、没被别的边碰到的环带
            let same = |l: &[usize], r: f64| l.len() == segs[op] && l.iter().all(|&i| (geom::dist(pts[i], c) - r).abs() < 0.005);
            if ok { ok = same(&face.outer, bg) && same(&face.holes[0], sm); }
            if ok {
                for &e in &fedges[k] {
                                                            let want_full = ((geom::dist(pts[a.from[e]], c) - sm).abs() < 0.005) == inner_full;
                    let g = get(a.face[e ^ 1]);
                    ok &= if want_full { matches!(g, Fill::Full(_)) } else { g == Fill::Empty };
                }
            }
            if ok { ramps.insert((l, k), zipper(&pts, c, &face.outer, &face.holes[0])); }
            else { bad.push(op); }
        }
        fill.push(f);
        cutter.push(ct);
    }
    if !bad.is_empty() { return Err((bad, String::new())); }

    let mut m = Mesh::default();
    let mut ids: HashMap<(usize, usize), u32> = HashMap::new();
    let mut vid = |m: &mut Mesh, i: usize, l: usize| *ids.entry((i, l)).or_insert_with(|| { m.v.push([pts[i].0, pts[i].1, z[l]]); (m.v.len() - 1) as u32 });
    let nl = z.len() - 1;
    let get = |l: usize, k: usize| if k == OUT { Fill::Empty } else { fill[l][k] };
    let bot = |l: usize, k: usize| l < nl && matches!(get(l, k), Fill::Full(_) | Fill::Ramp { under: true, .. });
    let top = |l: usize, k: usize| matches!(get(l, k), Fill::Full(_) | Fill::Ramp { under: false, .. });
    for l in 0..=nl {
        for k in 0..nf {
            let below = l > 0 && top(l - 1, k);
            let above = bot(l, k);
            if below == above { continue; }
            let owner = match if below { fill[l - 1][k] } else { fill[l][k] } { Fill::Full(t) => t, _ => 0 };
            // 凸台上的孔底等，标到切出它的形体上
            let cut = if below && l < nl { cutter[l][k] } else if above && l > 0 { cutter[l - 1][k] } else { u32::MAX };
            let tag = if cut != u32::MAX && cut != 0 { cut } else { owner };
            for t in &a.faces[k].tris {
                let q = t.map(|i| vid(&mut m, i, l));
                m.tri.push(if below { q } else { [q[0], q[2], q[1]] });
                m.tag.push(tag);
            }
        }
        if l == nl { break; }
        for k in 0..nf {
            match fill[l][k] {
                Fill::Empty => {}
                Fill::Ramp { op, under, tag } => {
                    let (c, r0, r1) = ops[op].cone.unwrap();
                    for t in &ramps[&(l, k)] {
                        let q = t.map(|i| vid(&mut m, i, l + ((geom::dist(pts[i], c) - r1).abs() < (geom::dist(pts[i], c) - r0).abs()) as usize));
                        m.tri.push(if under { q } else { [q[0], q[2], q[1]] });
                        m.tag.push(tag);
                    }
                }
                Fill::Full(owner) => for &e in &fedges[k] {
                    let o = a.face[e ^ 1];
                    if get(l, o) != Fill::Empty { continue; }
                    let tag = if o != OUT && cutter[l][o] != u32::MAX { cutter[l][o] } else { owner };
                    let (i, j) = (a.from[e], a.from[e ^ 1]);
                    let (p, q, r, s) = (vid(&mut m, i, l), vid(&mut m, j, l), vid(&mut m, j, l + 1), vid(&mut m, i, l + 1));
                    m.tri.extend([[p, q, r], [p, r, s]]);
                    m.tag.extend([tag, tag]);
                },
            }
        }
    }
    m.check().map_err(err)?;
    let layers = if want { fill.iter().map(|f| outline(&a, &f.iter().map(|x| *x != Fill::Empty).collect::<Vec<_>>())).collect() } else { vec![] };
    Ok((m, Stack { z, layers }))
}
/// 两个同心环之间连成三角带
fn zipper(p: &[P], c: P, outer: &[usize], inner: &[usize]) -> Vec<[usize; 3]> {
    use std::f64::consts::TAU;
    let ang = |i: usize| (p[i].1 - c.1).atan2(p[i].0 - c.0);
    let mut a = outer.to_vec();
    let s = (0..a.len()).min_by(|&x, &y| ang(a[x]).total_cmp(&ang(a[y]))).unwrap();
    a.rotate_left(s);
    let mut b = inner.to_vec();
    b.reverse();
    let a0 = ang(a[0]);
    let rel = |i: usize| (ang(i) - a0).rem_euclid(TAU);
    let s = (0..b.len()).min_by(|&x, &y| rel(b[x]).min(TAU - rel(b[x])).total_cmp(&rel(b[y]).min(TAU - rel(b[y])))).unwrap();
    b.rotate_left(s);
    let ra: Vec<f64> = a.iter().map(|&i| rel(i)).chain([TAU]).collect();
    let off = if rel(b[0]) > TAU / 2.0 { rel(b[0]) - TAU } else { rel(b[0]) };
    let rb: Vec<f64> = b.iter().map(|&i| off + (rel(i) - rel(b[0])).rem_euclid(TAU)).chain([off + TAU]).collect();
    let (n, m) = (a.len(), b.len());
    let (mut i, mut j, mut out) = (0, 0, vec![]);
    while i < n || j < m {
        if j == m || (i < n && ra[i + 1] <= rb[j + 1]) { out.push([a[i], a[(i + 1) % n], b[j % m]]); i += 1; }
        else { out.push([a[i % n], b[(j + 1) % m], b[j]]); j += 1; }
    }
    out
}

pub fn add3(a: V3, b: V3) -> V3 { [a[0] + b[0], a[1] + b[1], a[2] + b[2]] }
pub fn mul3(a: V3, k: f64) -> V3 { a.map(|x| x * k) }
/// 对接面：平面 (n, d) 上、落在盒子 quad 四边形里的公共面
pub struct Seam { pub q: [V3; 4] }

/// 把若干在公共面上对接的闭合网格缝成一个
pub fn stitch(parts: Vec<Mesh>, seams: &[Seam]) -> Result<Mesh, String> {
    let planes: Vec<(V3, V3, V3, V3, f64, f64)> = seams.iter().map(|s| {
        let (o, u, v) = (s.q[0], sub3(s.q[1], s.q[0]), sub3(s.q[3], s.q[0]));
        let (lu, lv) = (dot3(u, u).sqrt(), dot3(v, v).sqrt());
        let (u, v) = (mul3(u, 1.0 / lu), mul3(v, 1.0 / lv));
        (o, u, v, cross3(u, v), lu, lv)
    }).collect();
    const E: f64 = 0.006;
    let on = |p: V3| planes.iter().position(|(o, u, v, n, lu, lv)| { let d = sub3(p, *o); let (x, y) = (dot3(d, *u), dot3(d, *v)); dot3(d, *n).abs() < E && x > -E && x < lu + E && y > -E && y < lv + E });
    let mut m = Mesh::default();
    // 对接面上的点按位置焊接
    let mut shared: Vec<u32> = vec![];
    for p in parts {
        m.steps += p.steps;
        let map: Vec<u32> = p.v.iter().map(|&x| {
            if on(x).is_some() {
                if let Some(&s) = shared.iter().find(|&&s| { let d = sub3(m.v[s as usize], x); dot3(d, d) < E * E }) { return s; }
                shared.push(m.v.len() as u32);
            }
            m.v.push(x); (m.v.len() - 1) as u32
        }).collect();
        for (t, g) in p.tri.iter().zip(&p.tag) {
            let s = t.map(|i| on(p.v[i as usize]));
            if s[0].is_some() && s[0] == s[1] && s[1] == s[2] { continue; }
            m.tri.push(t.map(|i| map[i as usize])); m.tag.push(*g);
        }
    }
    let mut cnt: HashMap<(u32, u32), ()> = HashMap::new();
    for t in &m.tri { for k in 0..3 { cnt.insert((t[k], t[(k + 1) % 3]), ()); } }
    let mut open_v: Vec<u32> = cnt.keys().filter(|(a, b)| !cnt.contains_key(&(*b, *a))).map(|x| x.0).collect();
    open_v.sort(); open_v.dedup();
    let between = |v: &[V3], a: u32, b: u32| -> Vec<u32> {
        if cnt.contains_key(&(b, a)) { return vec![]; }
        let (pa, d) = (v[a as usize], sub3(v[b as usize], v[a as usize]));
        let l2 = dot3(d, d);
        let mut r: Vec<(f64, u32)> = open_v.iter().filter(|&&i| i != a && i != b).filter_map(|&i| {
            let w = sub3(v[i as usize], pa); let t = dot3(w, d) / l2;
            let e = sub3(w, mul3(d, t));
            (t > 0.0 && t < 1.0 && dot3(e, e) < E * E).then_some((t, i)) }).collect();
        r.sort_by(|x, y| x.0.total_cmp(&y.0));
        r.into_iter().map(|x| x.1).collect()
    };
    let (old, tags) = (std::mem::take(&mut m.tri), std::mem::take(&mut m.tag));
    for (t, g) in old.into_iter().zip(tags) {
        let ins = [0, 1, 2].map(|k| between(&m.v, t[k], t[(k + 1) % 3]));
        let used: Vec<usize> = (0..3).filter(|&k| !ins[k].is_empty()).collect();
        let mut push = |x: [u32; 3]| { m.tri.push(x); m.tag.push(g); };
        match used[..] {
            [] => push(t),
            [k] => { let c: Vec<u32> = [t[k]].into_iter().chain(ins[k].iter().copied()).chain([t[(k + 1) % 3]]).collect(); for w in c.windows(2) { push([w[0], w[1], t[(k + 2) % 3]]); } }
            _ => {
                let c = mul3(add3(add3(m.v[t[0] as usize], m.v[t[1] as usize]), m.v[t[2] as usize]), 1.0 / 3.0);
                m.v.push(c); let ci = (m.v.len() - 1) as u32;
                let ring: Vec<u32> = (0..3).flat_map(|k| [t[k]].into_iter().chain(ins[k].iter().copied())).collect();
                for k in 0..ring.len() { m.tri.push([ring[k], ring[(k + 1) % ring.len()], ci]); m.tag.push(g); }
            }
        }
    }
    m.check()?;
    Ok(m)
}
