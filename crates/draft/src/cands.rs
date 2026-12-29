//! 候选关系：只列出，不自动生效。

use crate::*;
use geom_snap::fit::{dist, sub, union};

pub(crate) fn relation(c: &Candidate) -> J {
    let mut j = match c.kind.as_str() {
        "align" => obj(vec![("rel", s("align")), ("items", J::Arr(vec![s(&c.a), s(&c.b)])), ("edge", s(&c.extra))]),
        "same" => obj(vec![("rel", s("same")), ("items", J::Arr(vec![s(&c.a), s(&c.b)])), ("prop", s(&c.extra))]),
        k => { let mut j = obj(vec![("rel", s(k)), ("a", s(&c.a))]); if !c.b.is_empty() { put(&mut j, "b", s(&c.b)); } j }
    };
    if c.kind == "coincident" {
        let (x, y) = c.extra.split_once('/').unwrap();
        put(&mut j, "a_end", s(x)); put(&mut j, "b_end", s(y));
    }
    j
}

fn near_overlap(a0: f64, a1: f64, b0: f64, b1: f64) -> f64 { a1.min(b1) - a0.max(b0) }

fn thin(d: &Draft, g: &Group) -> bool {
    g.prims.len() == 1 && !d.prims[g.prims[0]].fit.shape.closed() && h(g.bbox) < 0.12 * w(g.bbox)
}

pub(crate) fn find(d: &Draft) -> Vec<Candidate> {
    let fd = diag(d.viewport);
    let mut out: Vec<(u8, Candidate)> = vec![];
    let mut add = |pri: u8, kind: &str, a: &str, b: &str, extra: &str, dev: f64| {
        if !out.iter().any(|(_, c)| c.kind == kind && ((c.a == a && c.b == b) || (c.a == b && c.b == a))) {
            out.push((pri, Candidate { id: String::new(), kind: kind.into(), a: a.into(), b: b.into(), extra: extra.into(), dev }));
        }
    };
    // 空间关系：每组只看最近的邻居，避免 O(n²) 条
    for (i, ga) in d.groups.iter().enumerate() {
        let a = ga.bbox;
        let (ca, da) = (ctr(a), diag(a));
        let mut support: Option<(usize, f64)> = None;
        let mut right: Option<(usize, f64)> = None;
        let mut below: Option<(usize, f64)> = None;
        for (j, gb) in d.groups.iter().enumerate() {
            if i == j { continue; }
            let b = gb.bbox;
            let (cb, db) = (ctr(b), diag(b));
            let small = da.min(db).max(1.0);
            let ovx = near_overlap(a[0], a[2], b[0], b[2]);
            let ovy = near_overlap(a[1], a[3], b[1], b[3]);
            if !thin(d, ga) {
                let tol = 0.15 * h(a) + 0.01 * fd;
                let dy = (a[3] - if thin(d, gb) { cb.1 } else { b[1] }).abs();
                let wide = thin(d, gb) || w(b) > 1.3 * w(a);
                if wide && dy < tol && ca.0 > b[0] && ca.0 < b[2] && support.map_or(true, |x| dy < x.1) { support = Some((j, dy)); }
            }
            if !thin(d, ga) && !thin(d, gb) {
                if b[0] >= a[2] - 0.1 * small && ovy > 0.0 && right.map_or(true, |x| b[0] - a[2] < x.1) { right = Some((j, b[0] - a[2])); }
                if b[1] >= a[3] - 0.1 * small && ovx > 0.0 && below.map_or(true, |x| b[1] - a[3] < x.1) { below = Some((j, b[1] - a[3])); }
                if i < j && dist(ca, cb) < 0.5 * fd {
                    let k = small * 0.06;
                    for (e, x, y) in [("bottom", a[3], b[3]), ("top", a[1], b[1]), ("left", a[0], b[0]), ("right", a[2], b[2])] {
                        if (x - y).abs() < k { add(3, "align", &ga.id, &gb.id, e, (x - y).abs() / small); break; }
                    }
                    let (rw, rh) = ((w(a) - w(b)).abs() / w(a).max(1.0), (h(a) - h(b)).abs() / h(a).max(1.0));
                    if rw < 0.1 && rh < 0.1 { add(3, "same", &ga.id, &gb.id, "size", rw.max(rh)); }
                }
            }
            if i < j {
                let t = 0.015 * fd;
                if ovx > -t && ovy > -t {
                    let touch = ga.prims.iter().any(|&p| gb.prims.iter().any(|&q| {
                        let o = d.prims[q].fit.shape.outline();
                        fit::resample(&d.prims[p].fit.shape.outline(), 24).iter().any(|&x| fit::path_dist(x, &o) < t)
                    }));
                    if touch { add(4, "touch", &ga.id, &gb.id, "", 0.0); }
                }
            }
        }
        if let Some((j, dy)) = support { add(0, "on", &ga.id, &d.groups[j].id, "", dy / da); }
        if let Some((j, g)) = right { add(5, "left_of", &ga.id, &d.groups[j].id, "", g.max(0.0) / fd); }
        if let Some((j, g)) = below.filter(|b| Some(b.0) != support.map(|x| x.0)) { add(5, "above", &ga.id, &d.groups[j].id, "", g.max(0.0) / fd); }
    }
    // 图元级
    let prims = &d.prims;
    for (i, p) in prims.iter().enumerate() {
        let (a, sh) = (p.bbox, &p.fit.shape);
        let host = prims.iter().filter(|q| q.id != p.id && q.fit.shape.closed() && diag(q.bbox) > diag(a)
            && grouping::cluster::contains(&q.fit.shape.outline(), &p.raw)).min_by(|x, y| diag(x.bbox).total_cmp(&diag(y.bbox)));
        if let Some(q) = host {
            add(2, "inside", &p.id, &q.id, "", 0.0);
            let off = dist(ctr(a), ctr(q.bbox)) / diag(q.bbox);
            if off < 0.04 && (sh.kind() == "circle" || q.fit.shape.kind() == "circle") { add(0, "concentric", &q.id, &p.id, "", off); }
        }
        if let Shape::Ellipse { c: c1, a: r1, b: r1b, .. } = sh { if r1 == r1b {
            let mut mates = 0;
            for q in &prims[i + 1..] {
                let Shape::Ellipse { c: c2, a: r2, b: r2b, .. } = &q.fit.shape else { continue };
                if r2 != r2b || mates >= 2 { continue; }
                let tol = (0.25 * r1.min(*r2)).max(0.008 * fd);
                let (dr, dy, dx) = ((r1 - r2).abs() / r1.max(*r2), (c1.1 - c2.1).abs(), (c1.0 - c2.0).abs());
                if dr < 0.12 { add(1, "equal_radius", &p.id, &q.id, "", dr * 0.3); }
                if dy < tol { add(1, "center_h", &p.id, &q.id, "", dy / fd); }
                if dx < tol { add(1, "center_v", &p.id, &q.id, "", dx / fd); }
                if dr < 0.12 || dy < tol || dx < tol { mates += 1; }
            }
        } }
    }
    // 直边
    let edge_id = |i: usize, e: usize| if matches!(prims[i].fit.shape, Shape::Line { .. }) { prims[i].id.clone() } else { format!("{}.e{}", prims[i].id, e + 1) };
    let mut edges: Vec<(usize, usize, P, P)> = vec![];
    for (i, p) in prims.iter().enumerate().take(60) { for (e, (x, y)) in p.fit.shape.edges().into_iter().enumerate() { edges.push((i, e, x, y)); } }
    let dir = |x: P, y: P| { let v = sub(y, x); let l = v.0.hypot(v.1).max(1e-9); ((v.0 / l, v.1 / l), l) };
    for (k, &(i, e, x, y)) in edges.iter().enumerate() {
        let (u, lu) = dir(x, y);
        let id = edge_id(i, e);
        let (sx, sy) = (u.0.abs(), u.1.abs());
        if sy > 1e-9 && sy < 0.2 { add(2, "horizontal", &id, "", "", sy * 0.3); }
        if sx > 1e-9 && sx < 0.2 { add(2, "vertical", &id, "", "", sx * 0.3); }
        let ortho = sx < 1e-6 || sy < 1e-6;
        let mut made = 0;
        for &(j, f, x2, y2) in &edges[k + 1..] {
            if made >= 2 { break; }
            if matches!(prims[i].fit.shape, Shape::Rect { .. }) && (i == j || matches!(prims[j].fit.shape, Shape::Rect { .. })) { continue; }
            let (v, lv) = dir(x2, y2);
            if dist(ctr(union(fit::bbox(&[x, y]), fit::bbox(&[x2, y2]))), ctr(fit::bbox(&[x, y]))) > 0.3 * fd { continue; }
            let (sn, cs) = ((u.0 * v.1 - u.1 * v.0).abs(), (u.0 * v.0 + u.1 * v.1).abs());
            let other = edge_id(j, f);
            if !ortho && sn < 0.1 { add(1, "parallel", &id, &other, "", sn * 0.3); made += 1; }
            else if !ortho && cs > 1e-9 && cs < 0.12 && i == j && f == e + 1 { add(1, "perpendicular", &id, &other, "", cs * 0.3); }
            let dl = (lu - lv).abs() / lu.max(lv);
            if dl < 0.06 && lu > 0.05 * fd && fit_kind(prims, i) == fit_kind(prims, j) && made < 2 && !matches!(prims[i].fit.shape, Shape::Rect { .. }) {
                add(4, "equal_length", &id, &other, "", dl);
            }
        }
        if e == 0 && !prims[i].fit.shape.closed() {
            let ends = |m: usize| { let v = prims[m].fit.shape.vertices().unwrap(); [("start", v[0]), ("end", v[v.len() - 1])] };
                for (j, q) in prims.iter().enumerate().skip(i + 1) {
                    if q.fit.shape.closed() || q.fit.shape.vertices().is_none() { continue; }
                    for (n1_, p1) in ends(i) { for (n2_, p2) in ends(j) {
                        let g = dist(p1, p2);
                        if g < 0.02 * fd { add(1, "coincident", &prims[i].id, &q.id, &format!("{}/{}", n1_, n2_), g / fd); }
                    } }
                }
        }
    }
    out.sort_by(|x, y| x.0.cmp(&y.0).then(x.1.dev.total_cmp(&y.1.dev)));
    out.into_iter().take(60).enumerate().map(|(i, (_, mut c))| { c.id = format!("c{}", i + 1); c }).collect()
}

fn fit_kind(p: &[Prim], i: usize) -> &'static str { p[i].fit.shape.kind() }
