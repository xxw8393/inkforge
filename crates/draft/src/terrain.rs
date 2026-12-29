//! 已画出轮廓的地形改为描形。

use crate::compile::{chain, color, motif_label, pin_item, refs_of, rel_names, select_all, Opts};
use crate::*;
use geom_snap::fit::dist;

/// 山、岩石这类可拉伸的地形：草图画出了轮廓时改为沿笔迹描形。方框、圆这类占位照旧用模板。
/// 只用于模型和本地解释器给出的解释单；用户指定的原样执行。
pub fn trace_terrain(d: &Draft, plan: &str, opts: &Opts) -> (String, Vec<String>) {
    let same = (plan.to_string(), vec![]);
    if ["模板", "模版"].iter().any(|k| opts.intent.contains(k)) { return same; }
    let Ok(mut j) = json::parse(plan) else { return same };
    let pinned: Vec<usize> = opts.pins.iter().filter_map(|(k, v)| select_all(d, &refs_of(&pin_item(k, v))).ok()).flatten().collect();
    let rels: Vec<J> = get_a(&j, "relations").to_vec();
    let mut items = vec![];
    let (mut notes, mut done): (Vec<String>, Vec<(String, Vec<usize>)>) = (vec![], vec![]);
    'item: for it in get_a(&j, "items") {
        items.push(it.clone());
        if get_s(it, "as") != Some("place") { continue; }
        let (Ok(label), Ok(ids)) = (motif_label(it), select_all(d, &refs_of(it))) else { continue 'item };
        if ids.is_empty() || ids.iter().any(|i| pinned.contains(i)) || motifs::class(&label) != Some(motifs::Class::Terrain) || motifs::is_contain_label(&label) { continue; }
        let Some(name) = motifs::find(&label).map(|m| m.name.clone()).filter(|n| motifs::is_builtin(n)) else { continue };
        let shown = get_s(it, "name").map(|n| n.trim().to_string()).unwrap_or(motifs::split_label(&label).0.trim().to_string());
        let hits = |r: &J| rel_names(r).iter().any(|n| *n == shown || d.select(n).is_ok_and(|v| v.iter().any(|i| ids.contains(i))));
        // 需要模板内部结构的关系（坐、进、靠）保留模板
        let needs_motif = rels.iter().filter(|r| hits(r)).any(|r| {
            let k = get_s(r, "rel").unwrap_or("");
            matches!(k, "lead" | "hold" | "true_scale") || constrain::KINDS.contains(&k) || motifs::tether::act_kind(k).is_some_and(|a| !matches!(a, "look_at" | "point_at" | "face" | "chase"))
        });
        if needs_motif { continue; }
        let Some(out) = ridge(d, it, &ids, &label, &shown) else { continue };
        notes.push(format!("{} 画有轮廓，由模板「{}」改为沿笔迹描形", refs_of(it).join("+"), name));
        items.pop();
        items.extend(out);
        done.push((shown, ids));
    }
    if notes.is_empty() { return same; }
    // 落在平地上的山靠向地面；其余会挪动它的关系去掉，免得轮廓离开笔迹
    let which = |n: &str| done.iter().position(|(m, ids)| m == n || d.select(n).is_ok_and(|v| v.iter().any(|i| ids.contains(i))));
    let settle = |r: &J| -> bool {
        let (a, b) = (get_s(r, "a").unwrap_or(""), get_s(r, "b").unwrap_or(""));
        match (which(a), get_s(r, "rel").unwrap_or("")) {
            (_, "front") => true,
            (Some(k), "on") => {
                let host = items.iter().find(|i| get_s(i, "name") == Some(b)).and_then(|i| select_all(d, &refs_of(i)).ok()).or_else(|| d.select(b).ok()).map(|v| d.bounds(&v));
                let (Some(g), me) = (host, d.bounds(&done[k].1)) else { return false };
                h(g) < 0.05 * w(g) && ctr(g).1 >= me[3] - 0.05 * h(me) && (ctr(g).1 - me[3]).abs() < 0.1 * h(me)
            }
            (Some(_), _) => false,
            // 角色“站在山上”会落在与顶峰同高的半空
            (None, k) => if which(b).is_some() { k != "on" } else { rel_names(r).iter().all(|n| which(n).is_none()) },
        }
    };
    let kept: Vec<J> = rels.into_iter().filter(settle).collect();
    let accept: Vec<J> = get_a(&j, "accept").iter().filter(|c| d.candidates.iter().find(|x| Some(x.id.as_str()) == c.str()).map_or(true, |x| settle(&cands::relation(x)))).cloned().collect();
    put(&mut j, "items", J::Arr(items));
    if j.get("relations").is_some() { put(&mut j, "relations", J::Arr(kept)); }
    if j.get("accept").is_some() { put(&mut j, "accept", J::Arr(accept)); }
    (j.dump(), notes)
}

/// 两端都在下半部、横跨大半个范围的一条山脊；闭合的则原样成环
fn traced_close(path: &[P], closed: bool) -> Option<&'static str> {
    let b = fit::bbox(path);
    if h(b) < 0.08 * w(b) || w(b) < 0.08 * h(b) { return None; }
    let (p, q) = (path[0], path[path.len() - 1]);
    if closed || dist(p, q) < 0.15 * diag(b) { return Some(if closed { "auto" } else { "direct" }); }
    let low = |e: P| e.1 > b[1] + 0.5 * h(b);
    let lower = (b[3] - p.1).min(b[3] - q.1) < 0.2 * h(b);
    (low(p) && low(q) && lower && (p.0 - q.0).abs() > 0.6 * w(b)).then_some("bottom")
}

fn ridge(d: &Draft, it: &J, ids: &[usize], label: &str, name: &str) -> Option<Vec<J>> {
    let sh = |i: usize| &d.prims[i].fit.shape;
    let pal = motifs::palette(label);
    let given = it.get("paint");
    let pick = |k: &str, def: &str| given.and_then(|g| get_s(g, k).or(if k == "fill" { g.str() } else { None })).and_then(color).unwrap_or(def.to_string());
    let (fill, line) = (pick("fill", &pal.primary), pick("stroke", &pal.line));
    let mut body = it.clone();
    for k in ["motif", "label", "params", "facing"] { drop_key(&mut body, k); }
    put(&mut body, "as", s("trace"));
    put(&mut body, "instead_of", s(motifs::split_label(label).0.trim()));
    if get_s(&body, "name").is_none() { put(&mut body, "name", s(name)); }
    put(&mut body, "paint", obj(vec![("fill", s(&fill)), ("stroke", s(&line))]));
    put(&mut body, "why", s(&format!("由模板 {} 改为沿笔迹描形", motifs::split_label(label).0)));
    let one = |i: usize| match sh(i).kind() { "rect" | "circle" | "ellipse" | "line" => None, _ => traced_close(&sh(i).outline(), sh(i).closed()) };
    if ids.len() == 1 { put(&mut body, "close", s(one(ids[0])?)); return Some(vec![body]); }
    let b = d.bounds(ids);
    if ids.iter().all(|&i| !sh(i).closed()) {
        if let Some(c) = chain(ids.iter().map(|&i| d.prims[i].raw.clone()).collect(), 0.15 * diag(b)) {
            let looped = dist(c[0], c[c.len() - 1]) < 0.2 * diag(b);
            let close = traced_close(&c, looped)?;
            put(&mut body, "close", s(close)); put(&mut body, "merge", s("chain"));
            return Some(vec![body]);
        }
    }
    // 主轮廓加几笔纹理
    let m = *ids.iter().max_by(|&&x, &&y| diag(d.prims[x].bbox).total_cmp(&diag(d.prims[y].bbox)))?;
    let rest: Vec<usize> = ids.iter().copied().filter(|&i| i != m).collect();
    if diag(d.prims[m].bbox) < 0.85 * diag(b) || rest.iter().any(|&i| sh(i).closed() || diag(d.prims[i].bbox) > 0.7 * diag(b)) { return None; }
    put(&mut body, "close", s(one(m)?));
    put(&mut body, "use", J::Arr(vec![s(&d.prims[m].id)]));
    let mut tex = body.clone();
    put(&mut tex, "use", J::Arr(rest.iter().map(|&i| s(&d.prims[i].id)).collect()));
    put(&mut tex, "name", s(&format!("{}.纹", name)));
    put(&mut tex, "close", s("open")); put(&mut tex, "merge", s("each"));
    put(&mut tex, "paint", obj(vec![("stroke", s(&line))]));
    Some(vec![body, tex])
}
