//! 对零件的修改操作：校验后逐条应用。另含重新标定和规整建议。
use crate::geom::*;
use crate::j::*;
use crate::model::{self, label, spec, Ctx, SPECS};
use ink_core::json::J;

const NUMS: [&str; 27] = ["z", "w", "h", "t", "d", "d2", "r", "len", "l", "len2", "depth", "rise", "edge", "chamfer", "bend", "gusset", "at", "x", "y", "angle", "nx", "ny", "dx", "dy", "n", "bore", "cx"];
fn is_num(k: &str) -> bool { NUMS.contains(&k) || k == "cy" }
fn choices(k: &str) -> Option<&'static [&'static str]> {
    Some(match k { "head" => &["", "none", "bore", "sink", "nut"], "side" => &["", "top", "bottom"], "mirror" => &["", "x", "y", "xy"],
        "shape" => &["", "rect", "circle", "hex", "poly"], "corner" => &["", "fillet", "chamfer"], _ => return None })
}
fn src_of<'a>(p: &'a J, path: &str) -> &'a str { p.get("meta").and_then(|m| m.get(path)).map(|m| txt(m, "src")).unwrap_or("") }
pub fn mark(p: &mut J, path: &str, src: &str, why: &str) {
    if p.get("meta").and_then(J::obj).is_none() { set(p, "meta", J::Obj(vec![])); }
    let why: String = why.chars().take(80).collect();
    if let Some(m) = get_mut(p, "meta") { set(m, path, obj(vec![("src", s(src)), ("why", s(&why))])); }
}
pub fn current(p: &J, path: &str) -> Option<String> {
    let (a, k) = path.split_once('.')?;
    if a == "p" { return arr(p, "params").iter().find(|q| txt(q, "name") == k).map(|q| field(q, "v")); }
    model::holder(p, a).map(|h| field(h, k))
}
fn write(p: &mut J, path: &str, v: &str) {
    let Some((a, k)) = path.split_once('.') else { return };
    if a == "p" {
        if let Some(J::Arr(l)) = get_mut(p, "params") { if let Some(q) = l.iter_mut().find(|q| txt(q, "name") == k) { set(q, "v", s(v)); } }
    } else if let Some(h) = model::holder_mut(p, a) { if v.is_empty() { del(h, k) } else { set(h, k, s(v)) } }
}
fn settable(p: &J, a: &str, k: &str) -> bool {
    let body = p.get("body").unwrap_or(&J::Null);
    let h = model::holder(p, a).unwrap_or(&J::Null);
    let list: &[&str] = if a == "p" { return true } else if a == "body" {
        match txt(body, "kind") { "turned" => &["bore"], "bracket" => &["w", "t", "gusset"], _ => &["w", "h", "d", "t", "r", "edge", "corner"] }
    } else if arr(body, "segs").iter().any(|q| txt(q, "id") == a) { &["len", "d", "d2", "shape"] }
    else if arr(body, "flanges").iter().any(|q| txt(q, "id") == a) { &["len", "bend"] }
    else {
        if txt(h, "kind") == "cross" { return matches!(k, "on" | "x" | "z" | "d" | "spec" | "shape" | "w" | "h" | "depth" | "nx" | "dx"); }
        if k == "z" { return false; }
        if matches!(txt(h, "kind"), "groove" | "rib") && !matches!(k, "w" | "at" | "depth" | "on" | "y" | "len" | "len2") { return false; }
        if matches!(k, "t" | "d2" | "bend" | "gusset" | "edge" | "bore") { return false; }
        return is_num(k) || choices(k).is_some() || k == "spec" || k == "on";
    };
    list.contains(&k)
}
fn check_val(p: &J, c: &Ctx, k: &str, v: &str) -> Result<(), String> {
    if let Some(ch) = choices(k) { return if ch.contains(&v) { Ok(()) } else { Err(format!("{} 不能是 {}", k, v)) }; }
    match k {
        "spec" => if v.is_empty() || spec(v).is_some() { Ok(()) } else { Err(format!("没有规格 {}", v)) },
        "on" => if model::SIDES.iter().any(|s| s.0 == v) && txt(p.get("body").unwrap_or(&J::Null), "kind") == "plate" || arr(p.get("body").unwrap_or(&J::Null), "flanges").iter().any(|f| txt(f, "id") == v) { Ok(()) } else { Err(format!("没有翼板 {}", v)) },
        _ if v.is_empty() => Ok(()),
        _ => c.eval(v).map(|_| ()),
    }
}
pub fn next_id(p: &J) -> String { (1..).map(|i| format!("f{}", i)).find(|i| model::holder(p, i).is_none()).unwrap() }

/// `who`：`user` 用户直接修改；`tidy` 采纳规整建议，仍可随标定缩放；`edit` 模型按用户一句话改，可以改任何项；`model` 模型自动补全，守住锁定和实测值
/// 返回（新零件，已采用的操作，丢弃原因）
pub fn apply(p: &J, ops: &[J], who: &str) -> (J, Vec<J>, Vec<String>) {
    let (mut cur, mut done, mut drop) = (p.clone(), vec![], vec![]);
    let auto = who == "model";
    for op in ops.iter().take(60) {
        match one(&cur, op, auto, who) {
            Ok((q, o)) => { cur = q; done.push(o); }
            Err(e) => drop.push(e),
        }
    }
    (cur, done, drop)
}
fn touched(p: &J, id: &str) -> bool { p.get("meta").and_then(J::obj).unwrap_or(&[]).iter().any(|(k, v)| k.starts_with(&format!("{}.", id)) && txt(v, "src") == "user") }

fn one(p: &J, op: &J, auto: bool, who: &str) -> Result<(J, J), String> {
    let why = txt(op, "why");
    let mut q = p.clone();
    let mut out = op.clone();
    let src = if who == "user" { "user" } else if who == "tidy" { "measured" } else if who == "rule" { "default" } else { "model" };
    let (c, _) = Ctx::new(p)?;
    match txt(op, "op") {
        "set" => {
            let path = txt(op, "path");
            let mut v = field(op, "v");
            let (a, k) = path.split_once('.').filter(|(a, k)| current(p, path).is_some() && !k.is_empty() && settable(p, a, k)).ok_or(format!("没有可修改的项 {}", path))?;
            if k == "spec" && a != "p" { v = v.to_uppercase(); } else if let (true, Ok(x)) = (a != "p", v.parse::<f64>()) { v = fmt(x); }
            let old = current(p, path).unwrap();
            if old == v { return Err(format!("{} 没有变化", path)); }
            if a == "p" { if v.is_empty() { return Err(format!("{} 缺少值", path)); } c.eval(&v)?; }
            else {
                check_val(p, &c, k, &v)?;
            }
            if auto {
                let st = src_of(p, path);
                if st == "user" || (a != "body" && a != "p" && src_of(p, &format!("{}.*", a)) == "user") { return Err(format!("{} 已由你锁定", path)); }
                if !model::refs(&old).is_empty() && a != "p" && k != "shape" { return Err(format!("{} 由公式决定", path)); }
                if a == "p" { return Err(format!("参数 {} 只能由你来改", k)); }
                if st == "measured" {
                    if matches!(path, "body.w" | "body.h" | "body.d") || k == "len" || k == "bend" || a != "body" && k == "d2" || k == "d" && txt(model::holder(p, a).unwrap(), "kind").is_empty() { return Err(format!("{} 是实测尺寸，不自动改", path)); }
                    if let (Ok(x), Ok(y)) = (c.eval(&old), c.eval(&v)) {
                        let lim = if matches!(k, "x" | "y" | "z" | "angle") { 3.0 } else { (x.abs() * 0.2).max(0.6) };
                        if (x - y).abs() > lim { return Err(format!("{} 偏离实测值太多（{} → {}）", path, old, v)); }
                    } else { return Err(format!("{} 是实测值", path)); }
                }
                if k == "spec" {
                    let h = model::holder(p, a).unwrap(); let dk = if txt(h, "kind") == "slot" { "w" } else { "d" };
                    let dp = format!("{}.{}", a, dk);
                    if src_of(p, &dp) == "user" { return Err(format!("{} 已由你锁定", dp)); }
                    if let (Some(sp), Ok(d)) = (spec(&v), c.eval(&field(h, dk))) { if (d - sp[1]).abs() > (sp[1] * 0.3).max(1.0) && (d - sp[0]).abs() > 0.6 { return Err(format!("{} 的孔径 {} 和 {} 差得太多", a, fmt(d), v)); } }
                }
                if a != "p" && (k == "shape" && a.starts_with('f') || k == "on") { return Err(format!("{} 不自动改", path)); }
            }
            if who == "tidy" && k == "d" && !txt(model::holder(p, a).unwrap(), "spec").is_empty() { return Err("已选规格".into()); }
            write(&mut q, path, &v);
            if k == "spec" && !v.is_empty() && txt(model::holder(&q, a).unwrap(), "shape") != "rect" { let h = model::holder_mut(&mut q, a).unwrap(); let dk = if txt(h, "kind") == "slot" { "w" } else { "d" }; del(h, dk); }
            mark(&mut q, path, src, why);
            set(&mut out, "v", s(&v)); set(&mut out, "old", s(&old));
        }
        "add" => {
            let f = op.get("f").filter(|f| f.obj().is_some()).ok_or("新增特征缺少内容")?;
            let kind = txt(f, "kind");
            if !model::KINDS.iter().any(|x| x.0 == kind) { return Err(format!("未知特征 {}", kind)); }
            if auto && arr(p, "features").iter().filter(|f| src_of(p, &format!("{}.*", txt(f, "id"))) == "model").count() >= 8 { return Err("模型一次加的特征太多".into()); }
            let id = next_id(p);
            let mut nf = obj(vec![("id", s(&id)), ("kind", s(kind))]);
            for (k, v) in f.obj().unwrap() {
                let mut v = val(v);
                if v.is_empty() || !(is_num(k) || choices(k).is_some() || k == "spec" || k == "on") || k == "shape" && v == "poly" { continue; }
                if k == "spec" { v = v.to_uppercase(); }
                check_val(p, &c, k, &v)?;
                set(&mut nf, k, s(&v));
            }
            if arr(&q, "features").is_empty() { set(&mut q, "features", J::Arr(vec![])); }
            if let Some(J::Arr(l)) = get_mut(&mut q, "features") { l.push(nf.clone()); }
            mark(&mut q, &format!("{}.*", id), src, why);
            set(&mut out, "id", s(&id)); set(&mut out, "f", nf);
        }
        "del" => {
            let id = txt(op, "id");
            if !arr(p, "features").iter().any(|f| txt(f, "id") == id) { return Err(format!("没有特征 {}", id)); }
            if auto { return Err(format!("不会自动删除 {}{}", id, if touched(p, id) { "（已锁定）" } else { "" })); }
            if let Some(J::Arr(l)) = get_mut(&mut q, "features") { l.retain(|f| txt(f, "id") != id); }
            if let Some(J::Obj(m)) = get_mut(&mut q, "meta") { m.retain(|e| !e.0.starts_with(&format!("{}.", id))); }
        }
        o => return Err(format!("未知操作 {}", o)),
    }
    let b = model::build(&q)?;
    if who != "user" {
        if let Some(i) = b.issues.iter().find(|i| i.block && i.on == "body") { return Err(i.msg.clone()); }
        let id = txt(&out, "id");
        if txt(op, "op") == "add" { if let Some(i) = b.issues.iter().find(|i| i.on == id && (i.msg.contains("外面") || auto && i.msg.contains("重叠"))) { return Err(format!("新加的{}{}", model::kind_name(txt(out.get("f").unwrap(), "kind")), i.msg)); } }
    }
    Ok((q, out))
}

/// 确认模型推测；path 为空则全部确认
pub fn confirm(p: &J, path: &str) -> J {
    let mut q = p.clone();
    if let Some(J::Obj(m)) = get_mut(&mut q, "meta") { for (k, v) in m.iter_mut() { if (path.is_empty() && txt(v, "src") == "model") || k == path { set(v, "src", s("user")); } } }
    q
}

fn each_holder(p: &mut J, mut f: impl FnMut(&str, &mut J)) {
    if let Some(b) = get_mut(p, "body") {
        f("body", b);
        for l in ["segs", "flanges"] { if let Some(J::Arr(v)) = get_mut(b, l) { for x in v { let id = txt(x, "id").to_string(); f(&id, x); } } }
    }
    if let Some(J::Arr(v)) = get_mut(p, "features") { for x in v { let id = txt(x, "id").to_string(); f(&id, x); } }
}

/// 把从图上量到的尺寸整体乘 k，并标记为已标定
pub fn rescale(p: &J, k: f64) -> Result<J, String> {
    if !(0.001..=1000.0).contains(&k) { return Err("这个尺寸和现在相差太远".into()); }
    let mut q = p.clone();
    let any = p.get("meta").and_then(J::obj).unwrap_or(&[]).iter().any(|(_, v)| txt(v, "src") == "measured");
    let plane = |key: &str| matches!(key, "z" | "rise" | "w" | "h" | "d" | "d2" | "r" | "len" | "l" | "len2" | "x" | "y" | "dx" | "dy" | "cx" | "cy" | "t");
    each_holder(&mut q, |id, h| {
        // 改过顶点的轮廓仍属于这张图，一起缩放
        let whole = src_of(p, &format!("{}.*", id)) == "measured" || src_of(p, &format!("{}.pts", id)) == "measured";
        let J::Obj(o) = h else { return };
        for (key, v) in o.iter_mut() {
            if key == "pts" && (whole || !any) {
                if let J::Arr(pts) = v { for pt in pts { if let J::Arr(a) = pt { for e in a { if let Ok(x) = val(e).parse::<f64>() { *e = s(&fmt(x * k)); } } } } }
            } else if plane(key) && (if any { src_of(p, &format!("{}.{}", id, key)) == "measured" } else { key != "t" || id != "body" }) {
                if let Ok(x) = val(v).parse::<f64>() { *v = s(&fmt(x * k)); }
            }
        }
    });
    if let Some(v) = get_mut(&mut q, "view") { let o = num(v, "k").unwrap_or(1.0); set(v, "k", J::Num(o * k)); }
    set(&mut q, "calibrated", J::Bool(true));
    model::build(&q).map_err(|e| format!("按这个尺寸缩放后建不出来：{}", e))?;
    Ok(q)
}

// ---------- 规整建议 ----------

fn op(id: &str, k: &str, v: &str) -> J { obj(vec![("op", s("set")), ("path", s(&format!("{}.{}", id, k))), ("v", s(v))]) }
fn tip(title: String, delta: f64, ops: Vec<J>) -> J { obj(vec![("title", s(&title)), ("delta", n((delta * 10.0).round() / 10.0)), ("ops", J::Arr(ops))]) }

struct H { id: String, c: P, d: f64, on: String }

pub fn suggest(p: &J) -> Vec<J> {
    let Ok((c, _)) = Ctx::new(p) else { return vec![] };
    let lit = |f: &J, k: &str| field(f, k).parse::<f64>().ok();
    let free = |f: &J, k: &str| src_of(p, &format!("{}.{}", txt(f, "id"), k)) != "user" && src_of(p, &format!("{}.*", txt(f, "id"))) != "user";
    let feats: Vec<&J> = arr(p, "features").iter().filter(|f| f.get("off").and_then(J::bool) != Some(true)).collect();
    let body = p.get("body").unwrap_or(&J::Null);
    let ev = |k: &str| c.eval(&field(body, k)).ok();
    let mid = match (txt(body, "kind"), txt(body, "shape")) {
        ("plate", "rect" | "") => ev("w").zip(ev("h")).map(|(w, h)| (w / 2.0, h / 2.0)),
        ("plate", "circle") => ev("d").map(|d| (d / 2.0, d / 2.0)),
        ("turned", _) => Some((0.0, 0.0)),
        _ => None,
    };
    let size = mid.map(|m| len_(m).max(20.0)).unwrap_or(50.0);
    let tol = (size * 0.02).clamp(0.3, 2.0);
    let mut out = vec![];
    let mut hs: Vec<H> = vec![]; let mut fixed: Vec<String> = vec![];
    for f in &feats {
        let pat = ["nx", "ny", "n", "mirror"].iter().any(|k| !matches!(field(f, k).as_str(), "" | "1"));
        if txt(f, "kind") == "hole" && !pat {
            if let (Some(x), Some(y), Some(d)) = (lit(f, "x"), lit(f, "y"), lit(f, "d")) {
                if !(free(f, "x") && free(f, "y") && free(f, "d")) || !txt(f, "head").is_empty() || !field(f, "depth").is_empty() { fixed.push(txt(f, "id").into()); }
                if txt(f, "spec").is_empty() { hs.push(H { id: txt(f, "id").into(), c: (x, y), d, on: txt(f, "on").into() }); }
            }
        }
    }
    hs.retain(|h| !fixed.contains(&h.id));
    hs.sort_by(|a, b| a.d.total_cmp(&b.d));
    // 按直径分组
    let mut groups: Vec<&[H]> = vec![]; let mut i = 0;
    while i < hs.len() { let mut j = i + 1; while j < hs.len() && hs[j].d - hs[i].d <= (hs[i].d * 0.12).max(0.4) { j += 1; } groups.push(&hs[i..j]); i = j; }
    for g in &groups {
        let mean = g.iter().map(|h| h.d).sum::<f64>() / g.len() as f64;
        let d = (mean * 10.0).round() / 10.0;
        if g.len() > 1 && g[g.len() - 1].d - g[0].d > 0.02 {
            out.push(tip(format!("{} 个孔统一成相同直径 {} 毫米", g.len(), fmt(d)), (g[0].d - d).abs().max((g[g.len() - 1].d - d).abs()), g.iter().map(|h| op(&h.id, "d", &fmt(d))).collect()));
        }
        if let Some((nm, sp)) = SPECS.iter().min_by(|a, b| (a.1[1] - d).abs().total_cmp(&(b.1[1] - d).abs())) {
            if d >= sp[0] - 0.1 && d <= sp[1] + 0.5 && p.get("calibrated").and_then(J::bool) == Some(true) {
                out.push(tip(format!("约 {} 毫米的 {} 个孔改用 {} 通孔", fmt(d), g.len(), nm), (sp[1] - d).abs(), g.iter().map(|h| op(&h.id, "spec", nm)).collect()));
            }
        }
        if g.iter().any(|h| h.on != g[0].on) || !g[0].on.is_empty() { continue; }
        if let Some(m) = mid { if let Some(t) = pattern(g, m, d, tol) { out.push(t); continue; } }
        if let Some(t) = row(g, d, tol) { out.push(t); }
    }
    // 居中与对齐
    if let Some(m) = mid {
        let (mut os, mut dm, mut cnt) = (vec![], 0.0f64, 0);
        for f in &feats {
            let id = txt(f, "id");
            for (k, t) in [("x", m.0), ("y", m.1)] {
                if let Some(v) = lit(f, k) { let e = (v - t).abs(); if e > 0.02 && e < tol && free(f, k) && matches!(txt(f, "kind"), "hole" | "slot" | "cut" | "boss") { os.push(op(id, k, &fmt(t))); dm = dm.max(e); cnt += 1; } }
            }
        }
        if cnt > 0 { out.push(tip(format!("{} 处接近中线的位置对齐到中线", cnt), dm, os)); }
    }
    for k in ["x", "y"] {
        let mut v: Vec<(f64, &str)> = feats.iter().filter(|f| ["nx", "ny", "n", "mirror", "on"].iter().all(|q| field(f, q).is_empty()) && free(f, k)).filter_map(|f| Some((lit(f, k)?, txt(f, "id")))).collect();
        v.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (mut os, mut dm, mut i) = (vec![], 0.0f64, 0);
        while i < v.len() {
            let mut j = i + 1; while j < v.len() && v[j].0 - v[i].0 < tol { j += 1; }
            let g = &v[i..j]; i = j;
            let spread = g[g.len() - 1].0 - g[0].0;
            if g.len() > 1 && spread > 0.02 {
                let m = g.iter().map(|e| e.0).sum::<f64>() / g.len() as f64; dm = dm.max(spread / 2.0);
                os.extend(g.iter().filter(|e| fmt(e.0) != fmt(m)).map(|e| op(e.1, k, &fmt(m))));
            }
        }
        if !os.is_empty() { out.push(tip(if k == "x" { "把接近同一竖线的特征对齐".into() } else { "把接近同一横线的特征对齐".into() }, dm, os)); }
    }
    // 取整
    let mut q = p.clone(); let (mut os, mut dm) = (vec![], 0.0f64);
    each_holder(&mut q, |id, h| for k in ["w", "h", "d", "d2", "l", "len", "r"] {
        if src_of(p, &format!("{}.{}", id, k)) != "measured" { continue; }
        if let Some(v) = lit(h, k) { let st = if v >= 20.0 { 1.0 } else { 0.5 }; let r = (v / st).round() * st; if r > 0.0 && (r - v).abs() > 0.02 { os.push(op(id, k, &fmt(r))); dm = dm.max((r - v).abs()); } }
    });
    if !os.is_empty() { out.push(tip(format!("{} 个尺寸取整", os.len()), dm, os)); }
    out
}
fn len_(m: P) -> f64 { m.0.max(m.1) * 2.0 }

fn merge(g: &[&H], keep: P, d: f64, extra: &[(&str, String)], title: String, dm: f64) -> J {
    let id = &g[0].id;
    let mut os = vec![op(id, "x", &fmt(keep.0)), op(id, "y", &fmt(keep.1)), op(id, "d", &fmt(d))];
    os.extend(extra.iter().map(|(k, v)| op(id, k, v)));
    os.extend(g[1..].iter().map(|h| obj(vec![("op", s("del")), ("id", s(&h.id))])));
    tip(title, dm, os)
}
fn pattern(g: &[H], m: P, d: f64, tol: f64) -> Option<J> {
    let mut v: Vec<&H> = g.iter().collect();
    v.sort_by(|a, b| (a.c.0 + a.c.1).total_cmp(&(b.c.0 + b.c.1)));
    let dev = |want: &dyn Fn(usize) -> P| (0..v.len()).map(|i| v.iter().map(|h| dist(h.c, want(i))).fold(f64::MAX, f64::min)).fold(0.0, f64::max);
    let (ox, oy) = (v.iter().map(|h| (h.c.0 - m.0).abs()).sum::<f64>() / v.len() as f64, v.iter().map(|h| (h.c.1 - m.1).abs()).sum::<f64>() / v.len() as f64);
    let t = tol * 1.5;
    if v.len() == 4 && ox > d && oy > d {
        let e = dev(&|i| (m.0 + if i & 1 == 0 { -ox } else { ox }, m.1 + if i & 2 == 0 { -oy } else { oy }));
        if e < t { return Some(merge(&v, (m.0 - ox, m.1 - oy), d, &[("mirror", "xy".into())], "4 个孔合并成四角对称".into(), e)); }
    }
    if v.len() == 2 {
        let (dx, dy) = (v[1].c.0 - v[0].c.0, v[1].c.1 - v[0].c.1); let mid = lerp(v[0].c, v[1].c, 0.5);
        if dy.abs() < t && (mid.0 - m.0).abs() < t && ox > d / 2.0 { return Some(merge(&v, (m.0 - ox, mid.1), d, &[("mirror", "x".into())], "2 个孔合并成左右对称".into(), (mid.0 - m.0).abs().max(dy.abs() / 2.0))); }
        if dx.abs() < t && (mid.1 - m.1).abs() < t && oy > d / 2.0 { return Some(merge(&v, (mid.0, m.1 - oy), d, &[("mirror", "y".into())], "2 个孔合并成上下对称".into(), (mid.1 - m.1).abs().max(dx.abs() / 2.0))); }
    }
    if v.len() >= 3 {
        let r = v.iter().map(|h| dist(h.c, m)).sum::<f64>() / v.len() as f64;
        if r > d {
            let step = std::f64::consts::TAU / v.len() as f64;
            let c0 = mul(unit(sub(v[0].c, m)), r);
            let e = dev(&|i| add(m, rot(c0, step * i as f64)));
            if e < t * 1.5 { return Some(merge(&v, add(m, c0), d, &[("n", v.len().to_string())], format!("{} 个孔合并成环形阵列", v.len()), e)); }
        }
    }
    None
}
fn row(g: &[H], d: f64, tol: f64) -> Option<J> {
    if g.len() < 3 { return None; }
    let mut v: Vec<&H> = g.iter().collect();
    v.sort_by(|a, b| (a.c.0 + a.c.1 * 0.5).total_cmp(&(b.c.0 + b.c.1 * 0.5)));
    let st = mul(sub(v[v.len() - 1].c, v[0].c), 1.0 / (v.len() - 1) as f64);
    v.sort_by(|a, b| dot(a.c, st).total_cmp(&dot(b.c, st)));
    let (a, b) = (v[0].c, v[v.len() - 1].c);
    let mut st = mul(sub(b, a), 1.0 / (v.len() - 1) as f64);
    let mut a0 = a;
    if st.1.abs() < tol { st.1 = 0.0; a0.1 = v.iter().map(|h| h.c.1).sum::<f64>() / v.len() as f64; } else if st.0.abs() < tol { st.0 = 0.0; a0.0 = v.iter().map(|h| h.c.0).sum::<f64>() / v.len() as f64; }
    let e = v.iter().enumerate().map(|(i, h)| dist(h.c, add(a0, mul(st, i as f64)))).fold(0.0, f64::max);
    (e < tol * 1.5 && geom_len(st) > d).then(|| merge(&v, a0, d, &[("nx", v.len().to_string()), ("dx", fmt(st.0)), ("dy", fmt(st.1))], format!("{} 个等距孔合并成一排阵列", v.len()), e))
}
use crate::geom::len as geom_len;

// ---------- 缺省规则与文字描述 ----------

/// 没有模型时用的补全规则
pub fn rules(p: &J) -> Vec<J> {
    let Ok((c, _)) = Ctx::new(p) else { return vec![] };
    let body = p.get("body").unwrap_or(&J::Null);
    let mut out = vec![];
    let mut add = |id: &str, k: &str, v: String, why: &str| { if !matches!(src_of(p, &format!("{}.{}", id, k)), "user" | "measured") { let mut o = op(id, k, &v); set(&mut o, "why", s(why)); out.push(o); } };
    if txt(body, "kind") == "bracket" {
        let t = c.eval(&field(body, "t")).unwrap_or(4.0);
        if field(body, "gusset").is_empty() && arr(p, "features").is_empty() { add("body", "gusset", fmt((t * 0.75 * 2.0).round() / 2.0), "转角加一点斜撑，打印件更不易沿层裂开"); }
    }
    let cal = p.get("calibrated").and_then(J::bool) == Some(true);
    for f in arr(p, "features") {
        if txt(f, "kind") != "hole" || !txt(f, "spec").is_empty() { continue; }
        let d = c.eval(&field(f, "d")).unwrap_or(0.0);
        if cal && txt(f, "id") != "" { if let Some((nm, sp)) = SPECS.iter().min_by(|a, b| (a.1[1] - d).abs().total_cmp(&(b.1[1] - d).abs())) { if (d - sp[1]).abs() <= 0.35 || (d - sp[0]).abs() <= 0.2 { add(txt(f, "id"), "spec", nm.to_string(), "接近标准螺丝通孔"); } } }
    }
    out
}

/// 给模型看的精简描述
pub fn describe(p: &J) -> String {
    let mut o = String::new();
    let body = p.get("body").unwrap_or(&J::Null);
    let line = |id: &str, h: &J| -> String {
        let mut t = format!("[{}]", id);
        for (k, v) in h.obj().unwrap_or(&[]) {
            if k == "pts" { let ps: Vec<String> = v.arr().unwrap_or(&[]).iter().map(|q| q.arr().unwrap_or(&[]).iter().take(2).map(val).collect::<Vec<_>>().join(",")).collect();
                t += &if ps.len() <= 16 { format!(" pts=({})", ps.join(" ")) } else { format!(" pts=({}个点的自由轮廓)", ps.len()) }; }
            else if matches!(v, J::Str(_) | J::Num(_)) && k != "id" {
                let st = match src_of(p, &format!("{}.{}", id, k)) { "user" => "(锁定)", "measured" => "(实测)", "default" => "(缺省)", "model" => "(推测)", _ => "" };
                t += &format!(" {}={}{}", k, val(v), st);
            } else if k == "off" && v.bool() == Some(true) { t += " (已关闭)"; }
        }
        t + "\n"
    };
    o += &format!("名称：{}；尺寸{}\n", txt(p, "name"), if p.get("calibrated").and_then(J::bool) == Some(true) { "已标定" } else { "未标定（比例是估的）" });
    for q in arr(p, "params") { o += &format!("参数 p.{}={}\n", txt(q, "name"), field(q, "v")); }
    o += &line("body", body);
    for l in ["segs", "flanges"] { for x in arr(body, l) { o += &line(txt(x, "id"), x); } }
    for x in arr(p, "features") { o += &line(txt(x, "id"), x); }
    if let Ok(b) = model::build(p) {
        for f in b.faces.iter().filter(|f| !f.lateral || b.insts.iter().any(|i| i.face == f.id) || f.id == "front" || f.id == "right") { let r = bbox(&f.ring); if f.lateral { o += &format!("侧面 {}：横孔范围 x 0..{}，z 0..{}\n", f.id, fmt(r[2]), fmt(r[3])); continue; } o += &format!("面 {}：范围 x {}..{}，y {}..{}，可用 x {}..{}\n", f.id, fmt(r[0]), fmt(r[2]), fmt(r[1]), fmt(r[3]), fmt(f.span.0), fmt(f.span.1)); }
        for i in b.issues.iter().filter(|i| !i.block).take(8) { o += &format!("提醒 {}：{}\n", i.on, i.msg); }
    }
    o
}
pub fn field_name(k: &str) -> &str {
    match k { "spec" => "规格", "head" => "头部", "side" => "所在面", "angle" => "角度", "mirror" => "镜像", "nx" => "X 向数量", "ny" => "Y 向数量", "dx" => "X 间距", "dy" => "Y 间距", "n" => "环形数量", "bore" => "内孔", "shape" => "形状", "corner" => "转角形式", "cx" => "阵列中心 X", "cy" => "阵列中心 Y", "on" => "所在翼板", o => label(o) }
}
