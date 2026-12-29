//! 空间为主、停顿为辅的图元分组。

type P = (f64, f64);

#[derive(Clone, Debug)]
pub struct Item {
    /// 折线化外形，闭合时首尾重合
    pub path: Vec<P>,
    pub closed: bool,
    pub t0: u64,
    pub t1: u64,
}

fn bx(v: &[P]) -> [f64; 4] { v.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, p| [b[0].min(p.0), b[1].min(p.1), b[2].max(p.0), b[3].max(p.1)]) }
fn un(a: [f64; 4], b: [f64; 4]) -> [f64; 4] { [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])] }
fn dg(b: [f64; 4]) -> f64 { (b[2] - b[0]).hypot(b[3] - b[1]) }
fn box_gap(a: [f64; 4], b: [f64; 4]) -> f64 { (a[0] - b[2]).max(b[0] - a[2]).max(0.0).hypot((a[1] - b[3]).max(b[1] - a[3]).max(0.0)) }
fn sd(p: P, a: P, b: P) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let l = (dx * dx + dy * dy).max(1e-18);
    let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / l).clamp(0.0, 1.0);
    (p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy)
}
fn pd(p: P, v: &[P]) -> f64 { v.windows(2).map(|w| sd(p, w[0], w[1])).fold(f64::MAX, f64::min) }
fn crosses(a: P, b: P, c: P, d: P) -> bool {
    let o = |p: P, q: P, r: P| (q.0 - p.0) * (r.1 - p.1) - (q.1 - p.1) * (r.0 - p.0);
    o(a, b, c) * o(a, b, d) < 0.0 && o(c, d, a) * o(c, d, b) < 0.0
}
fn gap(a: &[P], b: &[P]) -> f64 {
    for s in a.windows(2).take(if a.len() * b.len() > 4000 { 0 } else { a.len() }) { for t in b.windows(2) { if crosses(s[0], s[1], t[0], t[1]) { return 0.0; } } }
    let x = a.iter().map(|&p| pd(p, b)).fold(f64::MAX, f64::min);
    b.iter().map(|&p| pd(p, a)).fold(x, f64::min)
}
pub fn contains(outer: &[P], inner: &[P]) -> bool {
    let inside = |p: P| { let mut c = false; for w in outer.windows(2) { let (a, b) = (w[0], w[1]);
        if (a.1 > p.1) != (b.1 > p.1) && p.0 < (b.0 - a.0) * (p.1 - a.1) / (b.1 - a.1) + a.0 { c = !c; } } c };
    !inner.is_empty() && inner.iter().filter(|&&p| inside(p)).count() * 10 >= inner.len() * 9
}
fn root(r: &mut [usize], mut i: usize) -> usize { while r[i] != i { r[i] = r[r[i]]; i = r[i]; } i }

/// 返回各组的图元下标；组按中心从左到右，组内保持原序。
pub fn cluster(items: &[Item]) -> Vec<Vec<usize>> {
    let n = items.len();
    if n == 0 { return vec![]; }
    let boxes: Vec<[f64; 4]> = items.iter().map(|i| bx(&i.path)).collect();
    let all = boxes.iter().copied().reduce(un).unwrap();
    let (w, h, d) = (all[2] - all[0], all[3] - all[1], dg(all));
    let mut alone = vec![false; n];
    let inner: Vec<Option<usize>> = (0..n).map(|i| (0..n)
        .filter(|&j| j != i && items[j].closed && dg(boxes[j]) > dg(boxes[i]) && contains(&items[j].path, &items[i].path))
        .min_by(|&a, &b| dg(boxes[a]).total_cmp(&dg(boxes[b])))).collect();
    for i in 0..n {
        let it = &items[i];
        if it.closed || n < 3 || inner[i].is_some() { continue; }
        let b = boxes[i];
        let len: f64 = it.path.windows(2).map(|s| (s[1].0 - s[0].0).hypot(s[1].1 - s[0].1)).sum();
        let (s, e) = (it.path[0], it.path[it.path.len() - 1]);
        let straight = (e.0 - s.0).hypot(e.1 - s.1) > 0.9 * len.max(1e-9);
        let spans = straight && ((b[2] - b[0] > 0.7 * w && b[2] - b[0] > 0.5 * d) || (b[3] - b[1] > 0.85 * h && b[3] - b[1] > 0.75 * d));
        let others_touch = (0..n).filter(|&j| j != i && gap(&items[j].path, &it.path) < 0.05 * d).count();
        if spans && (others_touch >= 2 || (others_touch >= 1 && it.path.len() == 2 && b[2] - b[0] > 0.8 * w)) { alone[i] = true; continue; }
        let host = |p: P| (0..n).filter(|&j| j != i && items[j].closed && inner[j].is_none() && pd(p, &items[j].path) < 0.03 * d)
            .min_by(|&a, &b| pd(p, &items[a].path).total_cmp(&pd(p, &items[b].path)));
        if let (Some(a), Some(c)) = (host(s), host(e)) {
            if a != c {
                let sep = box_gap(boxes[a], boxes[c]);
                let par = (0..n).filter(|&j| j != i && !items[j].closed).filter(|&j| {
                    let q = &items[j].path;
                    let (x, y) = (host(q[0]), host(q[q.len() - 1]));
                    (x == Some(a) && y == Some(c)) || (x == Some(c) && y == Some(a))
                }).count();
                if par == 0 && sep > 0.4 * dg(boxes[a]).min(dg(boxes[c])) { alone[i] = true; }
            }
        }
    }
    let merge = |skip: &[bool]| -> Vec<usize> {
        let mut r: Vec<usize> = (0..n).collect();
        for i in 0..n {
            if let Some(j) = inner[i] { let (a, b) = (root(&mut r, i), root(&mut r, j)); r[a.max(b)] = a.min(b); }
        }
        for i in 0..n { for j in i + 1..n {
            if alone[i] || alone[j] || skip[root(&mut r, i)] || skip[root(&mut r, j)] { continue; }
            let (a, b) = (root(&mut r, i), root(&mut r, j));
            if a == b { continue; }
            let pause = if items[i].t1 <= items[j].t0 { items[j].t0 - items[i].t1 } else { items[i].t0.saturating_sub(items[j].t1) };
            let k = if pause <= crate::IDLE_MS { 1.4 } else if pause > 4000 { 0.6 } else { 1.0 };
            let tol = (0.15 * dg(boxes[i]).min(dg(boxes[j]))).clamp(0.015 * d, 0.06 * d) * k;
            if box_gap(boxes[i], boxes[j]) <= tol && gap(&items[i].path, &items[j].path) <= tol { r[a.max(b)] = a.min(b); }
        } }
        (0..n).map(|i| root(&mut r, i)).collect()
    };
    // 宽平台上并排站着两件以上互不相连的东西：平台自己一组
    let owner: Vec<usize> = (0..n).map(|mut i| { while let Some(j) = inner[i] { i = j; } i }).collect();
    let wide = |i: usize| items[i].closed && inner[i].is_none() && boxes[i][2] - boxes[i][0] > 0.4 * w && boxes[i][2] - boxes[i][0] >= boxes[i][3] - boxes[i][1];
    let mut base = vec![false; n];
    let mut try_base: Vec<usize> = (0..n).filter(|&i| wide(i)).collect();
    try_base.sort_by(|&a, &b| (boxes[b][2] - boxes[b][0]).total_cmp(&(boxes[a][2] - boxes[a][0])).then(a.cmp(&b)));
    for b in try_base.into_iter().take(4) {
        let mut skip = base.clone();
        skip[b] = true;
        let r = merge(&skip);
        let bb = boxes[b];
        let mut tops: Vec<usize> = vec![];
        for k in (0..n).filter(|&k| r[k] == k && owner[k] != b && !alone[k] && !base[k]) {
            let mem: Vec<usize> = (0..n).filter(|&m| r[m] == k).collect();
            let o = mem.iter().map(|&m| boxes[m]).reduce(un).unwrap();
            let cx = (o[0] + o[2]) / 2.0;
            let tol = 0.04 * d;
            if (o[2] - o[0]) * 2.0 < bb[2] - bb[0] && cx > bb[0] && cx < bb[2] && (o[3] - bb[1]).abs() < tol && o[3] - o[1] > 0.05 * d
                && mem.iter().any(|&m| gap(&items[m].path, &items[b].path) < tol) { tops.push(k); }
        }
        if tops.len() >= 2 { base[b] = true; }
    }
    let r = merge(&base);
    let mut groups: Vec<Vec<usize>> = vec![];
    let mut slot = vec![usize::MAX; n];
    for i in 0..n {
        let k = r[i];
        if slot[k] == usize::MAX { slot[k] = groups.len(); groups.push(vec![]); }
        groups[slot[k]].push(i);
    }
    let key = |g: &Vec<usize>| { let b = g.iter().map(|&i| boxes[i]).reduce(un).unwrap(); (b[0] + b[2]) / 2.0 };
    groups.sort_by(|a, b| key(a).total_cmp(&key(b)).then(a[0].cmp(&b[0])));
    groups
}
