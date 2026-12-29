//! 本地解释器：不调用模型时的降级。

use crate::compile::{compile, pin_item, refs_of, Opts, Outcome};
use crate::*;
use motifs::Class;

/// 意图里点名的模板。图表类模板关键词太泛（“力”“圆环”“球体”），只认全名。
pub fn mentions(text: &str) -> Vec<String> {
    motifs::mentioned(text).into_iter().filter(|m| motifs::class(m) != Some(Class::Diagram) || text.contains(m.as_str())).collect()
}

#[derive(Clone, Copy, PartialEq)]
enum Dir { Left, Right, Up, Down, Mid }

fn direction(t: &str) -> Option<Dir> {
    let l = t.to_lowercase();
    let hit = |ws: &[&str]| ws.iter().any(|w| l.contains(w));
    if hit(&["左", "left"]) { Some(Dir::Left) } else if hit(&["右", "right"]) { Some(Dir::Right) }
    else if hit(&["中间", "中央", "居中", "middle", "center"]) { Some(Dir::Mid) }
    else if hit(&["上边", "上面", "上方", "上部", "上角", "天空", "top"]) && !hit(&["马上"]) { Some(Dir::Up) }
    else if hit(&["下边", "下面", "下方", "下部", "底下", "bottom"]) { Some(Dir::Down) } else { None }
}

fn find_id(d: &Draft, t: &str) -> Option<String> {
    t.split(|c: char| !c.is_ascii_alphanumeric()).find(|w| w.len() > 1 && d.select(w).is_ok()).map(String::from)
}

fn is_support(d: &Draft, g: &Group) -> bool {
    g.prims.len() == 1 && !d.prims[g.prims[0]].fit.shape.closed()
        && (h(g.bbox) < 0.12 * w(g.bbox) || w(g.bbox) < 0.12 * h(g.bbox) || matches!(d.prims[g.prims[0]].fit.shape, Shape::Line { .. }))
}
fn is_open(d: &Draft, g: &Group) -> bool { g.prims.len() == 1 && !d.prims[g.prims[0]].fit.shape.closed() }

pub fn run_offline(d: &Draft, opts: &Opts) -> Result<Outcome, String> {
    let mut taken: Vec<usize> = vec![];
    let mut placed: Vec<(String, String)> = vec![]; // 模板名, 引用
    for (id, v) in &opts.pins {
        let j = pin_item(id, v);
        for r in refs_of(&j) { taken.extend(d.select(&r)?); }
        if let Some(m) = get_s(&j, "motif").and_then(motifs::find) { placed.push((m.name.clone(), refs_of(&j)[0].clone())); }
    }
    let pinned = placed.len();
    let free = |taken: &[usize]| -> Vec<usize> { (0..d.groups.len()).filter(|&g| !d.groups[g].prims.iter().any(|i| taken.contains(i)) && !is_support(d, &d.groups[g])).collect() };

    // 拆出 (模板, 方位, 指定编号)
    let mut asks: Vec<(String, Option<Dir>, Option<String>)> = vec![];
    for clause in opts.intent.split(|c: char| "，,。；;！!？?\n、".contains(c)) {
        let ms = mentions(clause);
        let single = ms.len() == 1;
        for m in ms.iter() {
            if placed[..pinned].iter().any(|p| &p.0 == m) || asks.iter().any(|a| &a.0 == m) { continue; }
            asks.push((m.clone(), if single { direction(clause) } else { None }, if single { find_id(d, clause) } else { None }));
        }
    }
    let all = d.bounds(&(0..d.prims.len()).collect::<Vec<_>>());
    let terrain = |m: &str| motifs::class(m) == Some(Class::Terrain);
    let mut done: Vec<(usize, String)> = vec![]; // ask, ref
    let mut order: Vec<usize> = (0..asks.len()).collect();
    order.sort_by_key(|&i| (asks[i].2.is_none(), asks[i].1.is_none(), i));
    for i in order {
        let (m, dir, id) = &asks[i];
        if let Some(id) = id {
            let ids = d.select(id)?;
            if !ids.iter().any(|x| taken.contains(x)) { taken.extend(ids); done.push((i, id.clone())); continue; }
        }
        let pool = free(&taken);
        let solid: Vec<usize> = pool.iter().copied().filter(|&g| !is_open(d, &d.groups[g])).collect();
        let open: Vec<usize> = pool.iter().copied().filter(|&g| is_open(d, &d.groups[g])).collect();
        let pool = match (terrain(m), solid.is_empty(), open.is_empty()) { (true, _, false) if !motifs::is_contain_label(m) => open, (_, false, _) => solid, _ => pool };
        let c = |g: usize| ctr(d.groups[g].bbox);
        let key = |g: usize| -> f64 { match dir {
            Some(Dir::Right) => -c(g).0, Some(Dir::Up) => c(g).1, Some(Dir::Down) => -c(g).1,
            Some(Dir::Mid) => (c(g).0 - ctr(all).0).abs(), _ => c(g).0 } };
        let mut pick = pool.iter().copied().min_by(|&a, &b| key(a).total_cmp(&key(b)));
        if dir.is_none() && motifs::class(m) == Some(Class::Floating) { pick = pool.iter().copied().min_by(|&a, &b| c(a).1.total_cmp(&c(b).1)); }
        if let Some(g) = pick { taken.extend(&d.groups[g].prims); done.push((i, d.groups[g].id.clone())); }
    }
    done.sort();
    let mut items = vec![];
    for (i, r) in &done {
        let m = &asks[*i].0;
        let mut it = obj(vec![("use", J::Arr(vec![s(r)])), ("as", s("place")), ("name", s(m)), ("motif", s(m)), ("confidence", num(0.5)), ("why", s("本地按意图匹配"))]);
        if terrain(m) || motifs::class(m) == Some(Class::Floating) { put(&mut it, "layer", s("background")); }
        items.push(it);
        placed.push((m.clone(), r.clone()));
    }
    for grp in &d.groups {
        let rest: Vec<usize> = grp.prims.iter().copied().filter(|i| !taken.contains(i)).collect();
        if rest.is_empty() { continue; }
        let u = if rest.len() == grp.prims.len() { vec![s(&grp.id)] } else { rest.iter().map(|&i| s(&d.prims[i].id)).collect() };
        items.push(obj(vec![("use", J::Arr(u)), ("as", s("keep"))]));
    }
    let missing: Vec<String> = asks.iter().enumerate().filter(|(i, _)| !done.iter().any(|x| x.0 == *i)).map(|(_, a)| a.0.clone()).collect();

    // 可选关系：逐条试，加上后不合格就不要
    let mut wishes: Vec<J> = vec![];
    let at = |m: &str| placed.iter().find(|p| p.0 == m).map(|p| p.1.clone());
    let mut acts = motifs::tether::act_intents(&opts.intent);
    if let Some((a, b)) = motifs::tether::lead_intent(&opts.intent) { acts.insert(0, ("lead", a, b)); }
    for (k, a, b) in acts {
        if k == "give" { continue; }
        if let (Some(a), Some(b)) = (at(&a), at(&b)) { wishes.push(obj(vec![("rel", s(k)), ("a", s(&a)), ("b", s(&b))])); }
    }
    let support = |r: &str| d.candidates.iter().find(|c| c.kind == "on" && &c.a == r).map(|c| c.b.clone());
    for (m, r) in &placed {
        if matches!(motifs::class(m), Some(Class::Floating | Class::Diagram)) { continue; }
        if let Some(b) = support(r) {
            if placed.iter().any(|p| p.1 == b) { continue; }
            wishes.push(obj(vec![("rel", s("on")), ("a", s(r)), ("b", s(&b))]));
        }
    }
    let make = |rels: &[J]| {
        let plan = obj(vec![("items", J::Arr(items.clone())), ("relations", J::Arr(rels.to_vec()))]);
        let (traced, notes) = crate::terrain::trace_terrain(d, &plan.dump(), opts);
        if !notes.is_empty() {
            if let Ok(mut o) = compile(d, json::parse(&traced)?, opts, true) { if o.check.ok() { o.notes.extend(notes); return Ok(o); } }
        }
        compile(d, plan, opts, true)
    };
    let mut rels = vec![];
    let mut best = make(&rels)?;
    let mut skipped = vec![];
    for r in wishes.into_iter().take(24) {
        rels.push(r.clone());
        match make(&rels) {
            Ok(o) if o.check.ok() => best = o,
            _ => { rels.pop(); if get_s(&r, "rel") != Some("on") { skipped.push(format!("未采用互动 {}", r.dump())); } }
        }
    }
    best.notes.extend(skipped);
    if !missing.is_empty() { best.notes.push(format!("草图里没有多余的组来放：{}", missing.join("、"))); }
    Ok(best)
}
