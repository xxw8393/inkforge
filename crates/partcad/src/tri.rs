//! 带孔多边形三角化：保留全部输入顶点（含共线点），保证相邻面不错缝。
type I = (i64, i64);
fn or(a: I, b: I, c: I) -> i128 { (b.0 - a.0) as i128 * (c.1 - a.1) as i128 - (b.1 - a.1) as i128 * (c.0 - a.0) as i128 }
fn ar(v: &[I], l: &[usize]) -> i128 { (0..l.len()).map(|i| { let (a, b) = (v[l[i]], v[l[(i + 1) % l.len()]]); a.0 as i128 * b.1 as i128 - b.0 as i128 * a.1 as i128 }).sum() }

fn hits(a: I, b: I, c: I, d: I) -> bool {
    let (o1, o2, o3, o4) = (or(a, b, c), or(a, b, d), or(c, d, a), or(c, d, b));
    let on = |a: I, b: I, p: I| p.0 >= a.0.min(b.0) && p.0 <= a.0.max(b.0) && p.1 >= a.1.min(b.1) && p.1 <= a.1.max(b.1);
    if o1 == 0 && on(a, b, c) || o2 == 0 && on(a, b, d) || o3 == 0 && on(c, d, a) || o4 == 0 && on(c, d, b) { return true; }
    (o1 > 0) != (o2 > 0) && (o3 > 0) != (o4 > 0) && o1 != 0 && o2 != 0 && o3 != 0 && o4 != 0
}

/// 从 poly[i] 出发朝 q 的对角线是否落在多边形内侧
fn inward(v: &[I], poly: &[usize], i: usize, q: I) -> bool {
    let n = poly.len();
    let (a, b, c) = (v[poly[(i + n - 1) % n]], v[poly[i]], v[poly[(i + 1) % n]]);
    if or(a, b, c) >= 0 { or(b, q, c) < 0 && or(q, b, a) < 0 } else { !(or(b, q, a) <= 0 && or(q, b, c) <= 0) }
}

pub fn triangulate(v: &[I], outer: &[usize], holes: &[Vec<usize>]) -> Result<Vec<[usize; 3]>, ()> {
    let mut poly = outer.to_vec();
    if ar(v, &poly) < 0 { poly.reverse(); }
    let mut hs: Vec<Vec<usize>> = holes.iter().map(|h| { let mut h = h.clone(); if ar(v, &h) > 0 { h.reverse(); } h }).collect();
    let key = |i: &usize| (v[*i].0, v[*i].1);
    hs.sort_by_key(|h| std::cmp::Reverse(h.iter().map(key).max()));
    for hi in 0..hs.len() {
        let h = &hs[hi];
        let k = (0..h.len()).max_by_key(|&i| key(&h[i])).unwrap();
        let m = h[k];
        let mut cand: Vec<(i128, usize)> = (0..poly.len()).map(|i| { let (p, q) = (v[m], v[poly[i]]); ((p.0 - q.0) as i128 * (p.0 - q.0) as i128 + (p.1 - q.1) as i128 * (p.1 - q.1) as i128, i) }).collect();
        cand.sort();
        let pick = cand.iter().map(|c| c.1).find(|&i| {
            let t = poly[i];
            if v[t] == v[m] { return false; }
            if !inward(v, &poly, i, v[m]) || !inward(v, h, k, v[t]) { return false; }
            let blocked = |l: &[usize]| (0..l.len()).any(|j| {
                let (a, b) = (l[j], l[(j + 1) % l.len()]);
                let (pa, pb) = (v[a], v[b]);
                if ((pa == v[m]) as u8 + (pa == v[t]) as u8 + (pb == v[m]) as u8 + (pb == v[t]) as u8) == 2 { return false; }
                if pa == v[m] || pa == v[t] || pb == v[m] || pb == v[t] {
                    let (s, o, far) = if pa == v[m] { (pa, pb, v[t]) } else if pa == v[t] { (pa, pb, v[m]) } else if pb == v[m] { (pb, pa, v[t]) } else { (pb, pa, v[m]) };
                    return or(s, far, o) == 0 && o != far && (o.0 - s.0) * (far.0 - s.0) + (o.1 - s.1) * (far.1 - s.1) > 0
                        && (o.0 - s.0).abs() + (o.1 - s.1).abs() < (far.0 - s.0).abs() + (far.1 - s.1).abs();
                }
                if pa.0.max(pb.0) < v[m].0.min(v[t].0) || pa.0.min(pb.0) > v[m].0.max(v[t].0) || pa.1.max(pb.1) < v[m].1.min(v[t].1) || pa.1.min(pb.1) > v[m].1.max(v[t].1) { return false; }
                hits(v[m], v[t], pa, pb)
            });
            !blocked(&poly) && !hs[hi..].iter().any(|x| blocked(x))
        }).ok_or(())?;
        let mut ins: Vec<usize> = (0..=h.len()).map(|j| h[(k + j) % h.len()]).collect();
        ins.push(poly[pick]);
        poly.splice(pick + 1..pick + 1, ins);
    }
    clip(v, &poly)
}

fn clip(v: &[I], poly: &[usize]) -> Result<Vec<[usize; 3]>, ()> {
    let n = poly.len();
    let mut nx: Vec<usize> = (1..=n).map(|i| i % n).collect();
    let mut pv: Vec<usize> = (0..n).map(|i| (i + n - 1) % n).collect();
    let mut alive = vec![true; n];
    let at = |i: usize| v[poly[i]];
    let mut refl: Vec<bool> = (0..n).map(|i| or(at(pv[i]), at(i), at(nx[i])) <= 0).collect();
    let mut list: Vec<usize> = (0..n).filter(|&i| refl[i]).collect();
    let mut out = Vec::with_capacity(n);
    let (mut left, mut i, mut stall) = (n, 0usize, 0usize);
    while left > 3 {
        let (a, c) = (pv[i], nx[i]);
        let (pa, pb, pc) = (at(a), at(i), at(c));
        let mut ear = or(pa, pb, pc) > 0;
        if ear {
            let (x0, x1, y0, y1) = (pa.0.min(pb.0).min(pc.0), pa.0.max(pb.0).max(pc.0), pa.1.min(pb.1).min(pc.1), pa.1.max(pb.1).max(pc.1));
            if stall == 0 && out.len() % 128 == 127 { list.retain(|&j| alive[j] && refl[j]); }
            for &j in &list {
                if !alive[j] || !refl[j] { continue; }
                let q = at(j);
                if q == pa || q == pb || q == pc || q.0 < x0 || q.0 > x1 || q.1 < y0 || q.1 > y1 { continue; }
                if or(pa, pb, q) >= 0 && or(pb, pc, q) >= 0 && or(pc, pa, q) >= 0 { ear = false; break; }
            }
        }
        if ear {
            out.push([poly[a], poly[i], poly[c]]);
            alive[i] = false; nx[a] = c; pv[c] = a; left -= 1; stall = 0;
            for j in [a, c] { let r = or(at(pv[j]), at(j), at(nx[j])) <= 0; if r && !refl[j] { list.push(j); } refl[j] = r; }
            i = if out.len() % 2 == 0 { a } else { c };
        } else {
            i = nx[i]; stall += 1;
            if stall > left * 2 { return Err(()); }
        }
    }
    if left == 3 {
        let t = [at(pv[i]), at(i), at(nx[i])];
        if or(t[0], t[1], t[2]) <= 0 { return Err(()); }
        out.push([poly[pv[i]], poly[i], poly[nx[i]]]);
    }
    Ok(out)
}
