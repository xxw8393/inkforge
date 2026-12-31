//! 参数化零件工作台的后端与 `inkforge part` 命令。
use crate::photo::{decode, encode, rank, vision};
use evidence::Raster;
use ink_core::json::{self, J};
use partcad::geom::{self, P};
use partcad::j::*;
use partcad::recognize::{self as rc, Shapes, Stroke};
use partcad::views as vw;
use partcad::{model, ops};
use providers::http::CurlProvider;
use providers::ProviderError;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

type R = Result<J, (u16, String)>;
pub const PAGE: &str = include_str!("part.html");
pub const JS: &str = concat!(include_str!("part.js"), include_str!("part-views.js"));
fn bad(e: impl Into<String>) -> (u16, String) { (400, e.into()) }
fn one(p: J) -> J { obj(vec![("part", p)]) }
fn part(req: &J) -> Result<&J, (u16, String)> { req.get("part").filter(|p| p.obj().is_some()).ok_or(bad("缺少零件数据")) }

struct Shot { w: usize, h: usize, rgba: Vec<u8>, mask: Vec<u8>, /** 多视图用：(是否智能抠图, 背景分割) */ multi: Option<(bool, Vec<u8>)> }
static SHOTS: Mutex<Vec<(String, Arc<Shot>)>> = Mutex::new(vec![]);
static BUSY: Mutex<()> = Mutex::new(());
static OUT: Mutex<String> = Mutex::new(String::new());
pub fn bind_out(out: &str) { *OUT.lock().unwrap_or_else(|e| e.into_inner()) = out.into(); }
fn out_dir() -> String { OUT.lock().unwrap_or_else(|e| e.into_inner()).clone() }
fn sess() -> PathBuf { PathBuf::from(out_dir()).join("session") }
fn ok_id(id: &str) -> bool { !id.is_empty() && id.len() < 80 && id.chars().all(|c| c.is_ascii_hexdigit() || c == '-') }
fn shot_png(sh: &Shot) -> Vec<u8> {
    let mut r = Raster::new(sh.w, sh.h);
    for y in 0..sh.h { for x in 0..sh.w { let i = (y * sh.w + x) * 4; r.px[y * sh.w + x] = [sh.rgba[i], sh.rgba[i + 1], sh.rgba[i + 2]]; } }
    render::png::encode_rgb(&r)
}
fn dump_shot(id: &str, s: &Shot) {
    let dir = sess().join("shots");
    let _ = std::fs::create_dir_all(&dir);
    let mut b = b"IFSH".to_vec();
    b.extend(&(s.w as u32).to_le_bytes());
    b.extend(&(s.h as u32).to_le_bytes());
    match &s.multi {
        Some((smart, _)) => { b.push(1); b.push(*smart as u8); }
        None => { b.push(0); b.push(0); }
    }
    b.extend(&(s.mask.len() as u32).to_le_bytes());
    b.extend(&s.rgba);
    b.extend(&s.mask);
    if let Some((_, bg)) = &s.multi { b.extend(bg); }
    let _ = std::fs::write(dir.join(id), b);
    if let Ok(rd) = std::fs::read_dir(&dir) {
        let mut files: Vec<_> = rd.flatten().map(|e| e.path()).collect();
        files.sort_by_key(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
        while files.len() > 40 { let _ = std::fs::remove_file(files.remove(0)); }
    }
}
fn load_shot(id: &str) -> Option<Shot> {
    if !ok_id(id) { return None; }
    let b = std::fs::read(sess().join("shots").join(id)).ok()?;
    if b.len() < 18 || &b[..4] != b"IFSH" { return None; }
    let w = u32::from_le_bytes(b[4..8].try_into().ok()?) as usize;
    let h = u32::from_le_bytes(b[8..12].try_into().ok()?) as usize;
    if w < 16 || h < 16 || w > 1600 || h > 1600 { return None; }
    let n = w * h;
    let multi = b[12] == 1;
    let smart = b[13] == 1;
    let mask_n = u32::from_le_bytes(b[14..18].try_into().ok()?) as usize;
    let mut i = 18;
    let take = |i: &mut usize, n: usize, b: &[u8]| { let s = b.get(*i..*i + n)?.to_vec(); *i += n; Some(s) };
    let rgba = take(&mut i, n * 4, &b)?;
    let mask = take(&mut i, mask_n, &b)?;
    let multi = if multi { Some((smart, take(&mut i, n, &b)?)) } else { None };
    Some(Shot { w, h, rgba, mask, multi })
}

fn tpl_dir(out: &str) -> PathBuf { PathBuf::from(out).join("parts").join("templates") }
fn templates(out: &str) -> Vec<J> {
    let mut v: Vec<(String, J)> = std::fs::read_dir(tpl_dir(out)).into_iter().flatten().flatten().filter_map(|e| {
        let p = e.path(); if p.extension()? != "json" { return None; }
        Some((p.file_stem()?.to_str()?.to_string(), json::parse(&std::fs::read_to_string(&p).ok()?).ok()?)) }).collect();
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v.into_iter().map(|(n, p)| obj(vec![("name", s(&n)), ("part", p)])).collect()
}
pub fn info(out: &str) -> J {
    let p = CurlProvider::default();
    obj(vec![("examples", J::Arr(model::examples().into_iter().map(|(n, p)| obj(vec![("name", s(n)), ("part", p)])).collect())),
        ("templates", J::Arr(templates(out))),
        ("specs", J::Arr(model::SPECS.iter().map(|(nm, v)| obj(vec![("name", s(nm)), ("d", n(v[1]))])).collect())),
        ("model", obj(vec![("ready", J::Bool(p.ready())), ("name", s(&p.model))]))])
}

// ---------- 输入 ----------

fn cut(req: &J) -> R {
    let side = |k| num(req, k).filter(|v| (16.0..=1600.0).contains(v)).map(|v| v as usize).ok_or(bad("图片边长须在 16 到 1600 像素之间"));
    let (w, h) = (side("w")?, side("h")?);
    let rgb = decode(txt(req, "rgb"), w * h * 3)?;
    let rgba: Vec<u8> = rgb.chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect();
    let multi = req.get("views").and_then(J::bool) == Some(true);
    let plain = || motifs::photo::plain_mask(&rgba, w, h).into_iter().map(u8::from).collect::<Vec<u8>>();
    let mut note = String::new();
    if multi {
        let bg = vw::plain(&rgba, w, h);
        let lab = if txt(req, "mode") == "plain" { None } else { vision(&rgba, w, h).ok().filter(|m| m.iter().filter(|v| **v > 0).count() > w * h / 400) };
        let smart = lab.is_some();
        let id = keep(Shot { w, h, rgba, mask: lab.unwrap_or_default(), multi: Some((smart, bg)) });
        return Ok(obj(vec![("id", s(&id)), ("smart", J::Bool(smart))]));
    }
    let mut mask = match txt(req, "mode") {
        "plain" => plain(),
        _ => match vision(&rgba, w, h) {
            Ok(m) if m.iter().filter(|v| **v > 0).count() > w * h / 400 => m,
            _ => { note = "智能抠图没有找到主体，已按背景颜色抠。".into(); plain() }
        },
    };
    let subjects = rank(&mut mask);
    if subjects.is_empty() { note = "没有找到主体，请用画笔涂出零件。".into(); }
    // 默认取最大的主体；其他主体的编号保留给前端点选
    let enc = encode(&mask);
    let id = keep(Shot { w, h, rgba, mask, multi: None });
    Ok(obj(vec![("id", s(&id)), ("note", s(&note)), ("mask", s(&enc)), ("subjects", n(subjects.len() as f64))]))
}

fn keep(s: Shot) -> String {
    static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let mut v = SHOTS.lock().unwrap_or_else(|e| e.into_inner());
    let id = format!("{:x}-{}", SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0), COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
    dump_shot(&id, &s);
    v.push((id.clone(), Arc::new(s)));
    if v.len() > 16 { v.remove(0); }
    id
}
fn shot(req: &J) -> Result<Arc<Shot>, (u16, String)> {
    let id = txt(req, "id");
    let mut v = SHOTS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(s) = v.iter().find(|e| e.0 == id).map(|e| e.1.clone()) { return Ok(s); }
    let loaded = load_shot(id).ok_or((410, "照片已过期，请重新选择".to_string()))?;
    let s = Arc::new(loaded);
    v.push((id.to_string(), s.clone()));
    if v.len() > 16 { v.remove(0); }
    Ok(s)
}
pub fn shot_png_of(id: &str) -> Result<Vec<u8>, (u16, String)> {
    let sh = shot(&obj(vec![("id", s(id))]))?;
    Ok(shot_png(&sh))
}
fn save_src(req: &J) -> R {
    let png = if !txt(req, "id").is_empty() { shot_png(&*shot(req)?) }
        else {
            let side = |k| num(req, k).filter(|v| (16.0..=1600.0).contains(v)).map(|v| v as usize).ok_or(bad("图片边长须在 16 到 1600 像素之间"));
            let (w, h) = (side("w")?, side("h")?);
            let rgb = decode(txt(req, "rgb"), w * h * 3)?;
            let mut r = Raster::new(w, h);
            for y in 0..h { for x in 0..w { let i = (y * w + x) * 3; r.px[y * w + x] = [rgb[i], rgb[i + 1], rgb[i + 2]]; } }
            render::png::encode_rgb(&r)
        };
    let dir = sess();
    std::fs::create_dir_all(&dir).map_err(|e| (500, e.to_string()))?;
    std::fs::write(dir.join("src.png"), png).map_err(|e| (500, e.to_string()))?;
    Ok(obj(vec![("ok", J::Bool(true))]))
}
pub fn src_png() -> Result<Vec<u8>, (u16, String)> {
    std::fs::read(sess().join("src.png")).map_err(|_| (404, "没有可叠加的原图".into()))
}
fn views_state(req: &J) -> R {
    let dir = sess();
    let file = dir.join("views.json");
    match txt(req, "op") {
        "save" => {
            let st = req.get("state").filter(|x| x.obj().is_some()).ok_or(bad("缺会话状态"))?;
            std::fs::create_dir_all(&dir).map_err(|e| (500, e.to_string()))?;
            std::fs::write(&file, st.dump()).map_err(|e| (500, e.to_string()))?;
            Ok(obj(vec![("ok", J::Bool(true))]))
        }
        "load" => {
            let state = std::fs::read_to_string(&file).ok().and_then(|t| json::parse(&t).ok()).unwrap_or(J::Null);
            Ok(obj(vec![("state", state)]))
        }
        "clear" => { let _ = std::fs::remove_file(&file); Ok(obj(vec![("ok", J::Bool(true))])) }
        _ => Err(bad("op 应是 save、load 或 clear")),
    }
}
fn name_ok(nm: &str) -> bool { !nm.is_empty() && nm.chars().count() <= 30 && nm.chars().all(|c| c.is_alphanumeric() || " _-".contains(c)) }
fn rename_tpl(out: &str, req: &J) -> R {
    let (a, b) = (txt(req, "name"), txt(req, "to"));
    if !name_ok(a) || !name_ok(b) { return Err(bad("模板名只能用文字、数字、空格、- 和 _，最多 30 个字")); }
    let dir = tpl_dir(out);
    let src = dir.join(format!("{}.json", a));
    let dst = dir.join(format!("{}.json", b));
    if !src.is_file() { return Err((404, format!("没有模板「{}」", a))); }
    if dst.exists() && a != b { return Err((409, format!("已有模板「{}」", b))); }
    let mut p = json::parse(&std::fs::read_to_string(&src).map_err(|e| (500, e.to_string()))?).map_err(|e| bad(e))?;
    set(&mut p, "name", s(b));
    std::fs::write(&dst, p.dump()).map_err(|e| (500, e.to_string()))?;
    if src != dst { let _ = std::fs::remove_file(&src); }
    Ok(obj(vec![("templates", J::Arr(templates(out)))]))
}
fn drop_tpl(out: &str, req: &J) -> R {
    let nm = txt(req, "name");
    if !name_ok(nm) { return Err(bad("模板名不合法")); }
    let f = tpl_dir(out).join(format!("{}.json", nm));
    if !f.is_file() { return Err((404, format!("没有模板「{}」", nm))); }
    std::fs::remove_file(f).map_err(|e| (500, e.to_string()))?;
    Ok(obj(vec![("templates", J::Arr(templates(out)))]))
}

fn disc(d: &vw::Disc) -> J { J::Arr(vec![n(d.c.0), n(d.c.1), n(d.d)]) }
/// 多视图里的一张：找出参照物和零件
fn look(req: &J) -> R {
    let sh = shot(req)?;
    let Some((smart, bg)) = &sh.multi else { return Err(bad("这张照片不是按多视图上传的")) };
    let pt = |k| rc::points(req.get(k).unwrap_or(&J::Null)).first().copied();
    let given: Vec<f64> = arr(req, "coin").iter().filter_map(J::num).collect();
    let pin = if txt(req, "coin") == "off" { vw::Pin::Off }
        else if let [x, y, d] = given[..] { if !(d > 2.0 && d < 5000.0) { return Err(bad("参照物的圈太小")); } vw::Pin::Given(vw::Disc { c: (x, y), d, round: 1.0 }) }
        else if let Some(p) = pt("at") { vw::Pin::Click(p) } else { vw::Pin::Auto };
    let l = vw::look(&sh.rgba, smart.then_some(&sh.mask[..]), bg, sh.w, sh.h, pin, pt("pick")).map_err(bad)?;
    let (s, marks) = vw::trace(&sh.rgba, &l.mask, sh.w, sh.h, num(req, "sens").unwrap_or(0.6).clamp(0.0, 1.0), true).map_err(|_| bad("没有找到零件。换个干净的背景，或切换抠图方式"))?;
    Ok(obj(vec![("coin", l.coin.as_ref().map(disc).unwrap_or(J::Null)), ("coins", J::Arr(l.coins.iter().map(disc).collect())), ("shapes", s.to_json()),
        ("marks", J::Arr(marks.iter().map(|m| obj(vec![("ring", line(&m.ring)), ("dark", J::Bool(m.dark))])).collect()))]))
}
fn fuse(req: &J) -> R {
    let list = arr(req, "views");
    if list.len() > 6 { return Err(bad("最多六张照片")); }
    let (mut vs, mut turn) = (vec![], vec![]);
    for v in list {
        let sh = Shapes::from_json(v.get("shapes").unwrap_or(&J::Null));
        let marks = arr(v, "marks").iter().take(40).map(|m| vw::Mark { ring: geom::ccw(rc::points(m.get("ring").unwrap_or(&J::Null))), dark: m.get("dark").and_then(J::bool) != Some(false) }).filter(|m| m.ring.len() >= 3).collect();
        let name = txt(v, "name").to_string();
        if let Some(q) = num(v, "q") { turn.push((name.clone(), (q.round() as i32).rem_euclid(4), v.get("flip").and_then(J::bool) == Some(true))); }
        vs.push(vw::View { name, outer: sh.outer, holes: sh.holes, marks, k: num(v, "k").filter(|k| (1e-3..20.0).contains(k)) });
    }
    let (mut p, notes, turns) = vw::solve(&vs, &turn, txt(req, "kind")).map_err(bad)?;
    if let Some(pr) = req.get("printer").filter(|x| x.obj().is_some()) { set(&mut p, "printer", pr.clone()); }
    Ok(obj(vec![("part", p), ("notes", strs(&notes)), ("turns", J::Obj(turns.into_iter().map(|(k, q, f)| (k, obj(vec![("q", n(q as f64)), ("flip", J::Bool(f))]))).collect()))]))
}

fn trace(req: &J) -> R {
    let shot = shot(req)?;
    let m = if req.get("mask").is_some() { decode(txt(req, "mask"), shot.w * shot.h)? } else { shot.mask.iter().map(|&v| (v == 1) as u8).collect() };
    let sh = rc::from_mask_with(&shot.rgba, &m, shot.w, shot.h, num(req, "sens").unwrap_or(0.6).clamp(0.0, 1.0)).map_err(bad)?;
    Ok(obj(vec![("shapes", sh.to_json()), ("guess", s(rc::guess(&sh)))]))
}

fn sketch(req: &J) -> Result<Shapes, String> {
    if let Some(ink) = req.get("ink") {
        if arr(ink, "strokes").len() > 300 { return Err("笔画太多".into()); }
        let d = draft::Draft::parse(&ink.dump())?;
        let top = d.viewport[3];
        return Ok(Shapes::freehand(d.strokes.iter().map(|(_, v)| v.iter().map(|p| (p.0, top - p.1)).collect()).collect()));
    }
    let free: Vec<Vec<P>> = arr(req, "free").iter().take(200).map(rc::points).filter(|p| p.len() >= 2).collect();
    let mut st = rc::from_free(free);
    for e in arr(req, "exact").iter().take(200) { st.push(Stroke { pts: rc::points(e.get("pts").unwrap_or(&J::Null)), closed: e.get("closed").and_then(J::bool) == Some(true) }); }
    if st.is_empty() { return Err("还没有画出可识别的形状".into()); }
    Ok(Shapes::sketch(st))
}

fn extent(sh: &Shapes) -> f64 { let b = geom::bbox(if sh.outer.is_empty() { sh.open.first().map(|v| &v[..]).unwrap_or(&[(0.0, 0.0)]) } else { &sh.outer }); (b[2] - b[0]).max(b[3] - b[1]) }

fn recognize(req: &J) -> R {
    let mut sh = match req.get("shapes") { Some(j) if j.obj().is_some() && arr(req, "free").is_empty() && arr(req, "exact").is_empty() => Shapes::from_json(j), _ => sketch(req).map_err(bad)? };
    let q = rc::points(req.get("quad").unwrap_or(&J::Null));
    let mut warped = None;
    let mut k = num(req, "k").filter(|k| *k > 0.0).unwrap_or(80.0 / extent(&sh).max(1e-6));
    let mut cal = req.get("calibrated").and_then(J::bool) == Some(true);
    if !q.is_empty() {
        let q: [P; 4] = q.try_into().map_err(|_| bad("需要四个角点"))?;
        let dim = |k| num(req, k).filter(|v| (1.0..=3000.0).contains(v)).ok_or(bad("参照物尺寸应在 1 到 3000 毫米之间"));
        let m = rc::homography(q, dim("qw")?, dim("qh")?).ok_or(bad("这四个点围不成矩形"))?;
        sh.map(|p| rc::warp(&m, p));
        if !(1.0..3000.0).contains(&extent(&sh)) { return Err(bad("校正后零件大小不合理，检查四个角点")); }
        sh.outer = geom::ccw(sh.outer); sh.holes = sh.holes.into_iter().map(geom::ccw).collect();
        warped = Some(m); k = 1.0; cal = true;
    }
    let mut p = rc::to_part(&sh, txt(req, "kind"), k).map_err(bad)?;
    let keep = txt(req, "name"); if !keep.is_empty() { set(&mut p, "name", s(keep)); }
    if let Some(pr) = req.get("printer").filter(|x| x.obj().is_some()) { set(&mut p, "printer", pr.clone()); }
    set(&mut p, "calibrated", J::Bool(cal));
    if let (Some(m), Some(v)) = (warped, get_mut(&mut p, "view")) { set(v, "m", J::Arr(m.iter().map(|&x| J::Num(x)).collect())); }
    if let Some(m) = req.get("m").filter(|_| warped.is_none()) { if let Some(v) = get_mut(&mut p, "view") { set(v, "m", m.clone()); } }
    Ok(obj(vec![("part", p), ("shapes", sh.to_json())]))
}

// ---------- 生成 ----------

fn line(r: &[P]) -> J { J::Arr(r.iter().flat_map(|p| [n(p.0), n(p.1)]).collect()) }
fn size(b: &model::Built) -> [f64; 3] { let q = b.mesh.bounds(); [q[3] - q[0], q[4] - q[1], q[5] - q[2]] }

fn build(req: &J) -> R {
    let p = part(req)?;
    let b = model::build(p).map_err(bad)?;
    let pos: Vec<u8> = b.mesh.v.iter().flat_map(|v| v.iter().flat_map(|&x| (x as f32).to_le_bytes())).collect();
    let tri: Vec<u8> = b.mesh.tri.iter().flatten().flat_map(|i| i.to_le_bytes()).collect();
    let tag: Vec<u8> = b.mesh.tag.iter().flat_map(|&t| (t as u16).to_le_bytes()).collect();
    Ok(obj(vec![("pos", s(&encode(&pos))), ("tri", s(&encode(&tri))), ("tag", s(&encode(&tag))), ("parts", strs(&b.parts)),
        ("size", J::Arr(size(&b).iter().map(|&x| n(x)).collect())), ("volume", n(b.volume)),
        ("issues", J::Arr(b.issues.iter().map(|i| obj(vec![("block", J::Bool(i.block)), ("on", s(&i.on)), ("msg", s(&i.msg))])).collect())),
        ("faces", J::Arr(b.faces.iter().map(|f| obj(vec![("id", s(&f.id)), ("name", s(&f.name)), ("ring", line(&f.ring)), ("span", J::Arr(vec![n(f.span.0), n(f.span.1)])), ("lateral", J::Bool(f.lateral))])).collect())),
        ("insts", J::Arr(b.insts.iter().map(|i| obj(vec![("id", s(&i.id)), ("face", s(&i.face)), ("c", J::Arr(vec![n(i.c.0), n(i.c.1)])), ("ring", line(&i.ring)), ("add", J::Bool(i.add)), ("first", J::Bool(i.first))])).collect())),
        ("params", J::Obj(b.params.iter().map(|(k, v)| (k.clone(), n(*v))).collect())),
        ("vals", vals(p)),
        ("tips", J::Arr(ops::suggest(p)))]))
}
/// 公式字段的求值结果，前端拖动和显示用
fn vals(p: &J) -> J {
    let Ok((c, _)) = model::Ctx::new(p) else { return J::Obj(vec![]) };
    let body = p.get("body").unwrap_or(&J::Null);
    let mut o = vec![];
    let hs = std::iter::once(("body", body)).chain(["segs", "flanges"].iter().flat_map(|l| arr(body, l)).chain(arr(p, "features")).map(|h| (txt(h, "id"), h)));
    for (id, h) in hs { for (k, v) in h.obj().unwrap_or(&[]) {
        if k == "pts" { o.push((format!("{}.pts", id), J::Arr(v.arr().unwrap_or(&[]).iter().map(|q| J::Arr(q.arr().unwrap_or(&[]).iter().map(|e| n(c.eval(&val(e)).unwrap_or(0.0))).collect())).collect()))); }
        else if let J::Str(e) = v { if !matches!(k.as_str(), "id" | "kind" | "on" | "spec") { if let Ok(x) = c.eval(e) { o.push((format!("{}.{}", id, k), n(x))); } } }
        else if let J::Num(x) = v { o.push((format!("{}.{}", id, k), n(*x))); }
    } }
    J::Obj(o)
}

// ---------- 模型 ----------

const SYS: &str = r#"你是 3D 打印（FDM）机械零件设计助手。用户给你一个已参数化的零件，你只输出对它的修改操作，不输出几何。单位毫米、度。只输出一个 JSON 对象：
{"name":"简短中文零件名","summary":"一句话说明这是什么、你改了什么","kind":"plate|turned|bracket","ops":[...]}
kind 只在你认为当前类别判断错了时填写，否则省略。
操作三种：
{"op":"set","path":"对象编号.字段","v":"值","why":"简短中文理由"}  路径如 body.t、f1.d、s2.len、k1.bend、p.参数名
{"op":"add","f":{"kind":"hole","x":"10","y":"10","spec":"M3"},"why":"…"}
{"op":"del","id":"f3"}
主体：
plate 板：shape=rect(w,h,r)|circle(d)|hex(d)|poly，t 厚，edge 上缘倒角。原点在外接框左下角，x 向右 y 向上。
turned 回转件：segs 自下而上，每段 len 长、d 起始直径、d2 末端直径（锥面才写）、shape=hex 为六角（d 为对边）；body.bore 贯通内孔直径。端面孔的原点在轴心。
bracket 支架：w 宽、t 厚、gusset 转角加强；flanges 每块 len 外边长、bend 与下一块的折弯角（左转为正）。特征要写 on=翼板编号，x 沿翼板长度、y 沿宽度，且必须在可用 x 范围内。
特征：
hole 孔：x y，d 直径或 spec 规格；head=bore 柱形沉孔|sink 锥形沉头|nut 螺母槽（都要先有 spec）；chamfer 孔口倒角；depth 深（不写为通孔）；side=bottom 从底面加工。
slot 腰形槽：x y l(总长) w 或 spec，angle，depth。
cut 开口或凹槽：x y，shape=rect(w h r)|circle(d)|hex(d)，angle，depth。
boss 凸台（加在顶面）：x y，shape 同 cut，rise 凸起高度。孔落在凸台内时从凸台顶面起算。
cross 横孔（仅板件）：on=front|back|left|right，x 是正对该面时从左端量起的距离，z 离底面高度；d 或 spec，方孔写 shape=rect 和 w h；depth；可加 nx dx。
groove 环形槽（仅回转件）：at 起始高度 w 宽 depth 径向深。
rib 加强筋（仅支架，在 on 指定翼板末端的转角）：y 位置，w 筋厚，len 边长。筋占住的范围里不能有孔。
阵列：nx ny dx dy 线性或网格；n 环形阵列数量（绕面中心，可另给 cx cy）；mirror=x|y|xy 以面中心镜像。四角孔优先用一个孔加 mirror=xy。
规格只有 M2 M2.5 M3 M4 M5 M6 M8 M10 M12。值可以是算式。同一对象的多个修改按依赖顺序排（先 spec 后 head）。操作尽量少而准。"#;

const FILL: &str = "任务：补全这个零件。图上量到的（实测）尽量不动；不确定的（缺省）给出合理的值；你能判断出的内孔、沉孔、深度、规格、加强等可以补上。标了（锁定）的不要改。不要删除特征。尺寸未标定时不要套标准规格。没有把握就少改。";
const EDIT: &str = "任务：严格只执行用户这句话要求的修改，不要顺带改别的，省略 name 和 kind。做不到时 ops 留空并在 summary 说明。";

fn ask(p: &CurlProvider, user: &str, img: Option<&str>, multi: bool) -> Result<(J, bool), String> {
    let parse = |t: String| json::parse(&t).ok().filter(|j| j.obj().is_some()).ok_or_else(|| "模型的回答不是有效的 JSON".to_string());
    let why = |e: ProviderError| match e { ProviderError::Unavailable => "模型服务没有启动".to_string(), ProviderError::Timeout => "模型没有及时响应".into(), ProviderError::Cancelled => "已取消".into(), ProviderError::BadOutput(_) => "模型服务返回了错误".into() };
    if img.is_some() {
        match p.ask_json(SYS, &format!("{}\n{}", user, if multi { "附图是同一零件各面的照片拼图，每格标了所在的面（已摆正）。尺寸由硬币参照量得，尽量保持；可按照片判断盲孔深浅和是不是螺纹孔。" } else { "附图是原始照片或草图，红色编号对应特征。" }), img) {
            Ok(t) => if let Ok(j) = parse(t) { return Ok((j, true)); },
            Err(ProviderError::BadOutput(_)) => {}
            Err(e) => return Err(why(e)),
        }
    }
    Ok((parse(p.ask_json(SYS, user, None).map_err(why)?)?, false))
}
fn say(o: &J, p: &J) -> String {
    let owner = |id: &str| match id { "body" => "主体".to_string(), _ => match model::holder(p, id) { Some(h) if !txt(h, "kind").is_empty() => format!("{} {}", model::kind_name(txt(h, "kind")), id), _ => if id.starts_with('s') { format!("第 {} 段", &id[1..]) } else if id.starts_with('k') { format!("第 {} 块翼板", &id[1..]) } else { id.into() } } };
    match txt(o, "op") {
        "set" => { let (a, k) = txt(o, "path").split_once('.').unwrap_or(("", "")); let old = txt(o, "old");
            format!("{} {}：{} → {}", if a == "p" { "参数".into() } else { owner(a) }, if a == "p" { k } else { ops::field_name(k) }, if old.is_empty() { "无" } else { old }, Some(txt(o, "v")).filter(|v| !v.is_empty()).unwrap_or("无")) }
        "add" => { let f = o.get("f").unwrap_or(&J::Null);
            let d: Vec<String> = f.obj().unwrap_or(&[]).iter().filter(|e| e.0 != "id" && e.0 != "kind").map(|(k, v)| format!("{} {}", ops::field_name(k), val(v))).collect();
            format!("新增{} {}（{}）", model::kind_name(txt(f, "kind")), txt(f, "id"), d.join("，")) }
        _ => format!("删除 {}", txt(o, "id")),
    }
}

fn assist(req: &J) -> R {
    let p = part(req)?;
    model::build(p).map_err(bad)?;
    let want: String = txt(req, "ask").chars().take(600).collect();
    let note: String = txt(req, "note").chars().take(400).collect();
    let edit = !want.is_empty();
    let img = Some(txt(req, "image")).filter(|u| (u.starts_with("data:image/jpeg;base64,") || u.starts_with("data:image/png;base64,")) && u.len() < 4 << 20 && !edit);
    let _g = match BUSY.try_lock() { Ok(g) => g, Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(), Err(_) => return Err((409, "模型还在处理上一个请求".into())) };
    let pv = CurlProvider::default();
    let desc = ops::describe(p);
    let user = if edit { format!("{}\n\n{}\n用户要求：{}", EDIT, desc, want) } else { format!("{}\n{}\n\n{}", FILL, if note.is_empty() { String::new() } else { format!("用户补充：{}", note) }, desc) };
    let got = if pv.ready() { ask(&pv, &user, img, req.get("multi").and_then(J::bool) == Some(true)) } else { Err("没有连上本地模型".into()) };
    let (q, done, dropped, src, summary, kind, seen) = match got {
        Ok((a, seen)) => {
            let (mut q, done, dropped) = ops::apply(p, arr(&a, "ops"), if edit { "edit" } else { "model" });
            if !edit && matches!(txt(p, "name"), "板件" | "回转件" | "支架") {
                let nm: String = txt(&a, "name").chars().filter(|c| !c.is_control()).take(24).collect();
                if !nm.trim().is_empty() { set(&mut q, "name", s(nm.trim())); }
            }
            let cur = txt(p.get("body").unwrap_or(&J::Null), "kind");
            let kind = Some(txt(&a, "kind")).filter(|k| !edit && *k != cur && matches!(*k, "plate" | "turned" | "bracket")).unwrap_or("").to_string();
            (q, done, dropped, "model", txt(&a, "summary").chars().take(200).collect::<String>(), kind, seen)
        }
        Err(e) if edit => return Err((503, format!("{}，一句话修改暂时用不了。可以直接在左侧改参数。", e))),
        Err(e) => { let (q, done, _) = ops::apply(p, &ops::rules(p), "rule"); (q, done, vec![], "rules", format!("{}，改用内置规则", e), String::new(), false) }
    };
    let done = done.into_iter().map(|mut o| { let t = say(&o, &q); set(&mut o, "text", s(&t)); o }).collect();
    Ok(obj(vec![("part", q), ("done", J::Arr(done)), ("dropped", strs(&dropped)), ("source", s(src)), ("vision", J::Bool(seen)), ("summary", s(&summary)), ("kind", s(&kind))]))
}

// ---------- 导出 ----------

fn preview(b: &model::Built) -> Vec<u8> {
    use partcad::solid::{dot3, mul3};
    let (w, h) = (640usize, 480usize);
    let (az, el) = (0.6f64, 0.6f64);
    let right = [az.cos(), az.sin(), 0.0];
    let up = [-az.sin() * el.sin(), az.cos() * el.sin(), el.cos()];
    let fwd = [az.sin() * el.cos(), -az.cos() * el.cos(), el.sin()];
    let pr: Vec<[f64; 3]> = b.mesh.v.iter().map(|&v| [dot3(v, right), dot3(v, up), dot3(v, fwd)]).collect();
    let f = |i: usize, m: fn(f64, f64) -> f64, s0: f64| pr.iter().map(|p| p[i]).fold(s0, m);
    let (x0, x1, y0, y1) = (f(0, f64::min, f64::MAX), f(0, f64::max, f64::MIN), f(1, f64::min, f64::MAX), f(1, f64::max, f64::MIN));
    let k = (w as f64 * 0.85 / (x1 - x0)).min(h as f64 * 0.85 / (y1 - y0));
    let sp: Vec<[f64; 3]> = pr.iter().map(|p| [w as f64 / 2.0 + (p[0] - (x0 + x1) / 2.0) * k, h as f64 / 2.0 - (p[1] - (y0 + y1) / 2.0) * k, p[2]]).collect();
    let mut r = Raster::new(w, h); r.px.fill([244, 243, 240]);
    let mut zb = vec![f64::MIN; w * h];
    for (t, &tag) in b.mesh.tri.iter().zip(&b.mesh.tag) {
        let nn = b.mesh.normal(*t); let l = dot3(nn, nn).sqrt();
        if l == 0.0 { continue; }
        let nn = mul3(nn, 1.0 / l);
        let lit = 0.45 + 0.55 * dot3(nn, [0.3, -0.45, 0.84]).max(0.0);
        let base = if tag == 0 { [120.0, 160.0, 200.0] } else { [110.0, 140.0, 170.0] };
        let c = base.map(|x: f64| (x * lit) as u8);
        let [a, bb, cc] = t.map(|i| sp[i as usize]);
        let e = |p: [f64; 3], q: [f64; 3], x: f64, y: f64| (q[0] - p[0]) * (y - p[1]) - (q[1] - p[1]) * (x - p[0]);
        let ar = e(a, bb, cc[0], cc[1]);
        if ar.abs() < 1e-9 { continue; }
        let lo = |i: usize| a[i].min(bb[i]).min(cc[i]).floor().max(0.0) as usize;
        let hi = |i: usize, m: usize| (a[i].max(bb[i]).max(cc[i]).ceil() as usize).min(m - 1);
        for y in lo(1)..=hi(1, h) { for x in lo(0)..=hi(0, w) {
            let (fx, fy) = (x as f64 + 0.5, y as f64 + 0.5);
            let (u, v, ww) = (e(bb, cc, fx, fy) / ar, e(cc, a, fx, fy) / ar, e(a, bb, fx, fy) / ar);
            if u < 0.0 || v < 0.0 || ww < 0.0 { continue; }
            let z = u * a[2] + v * bb[2] + ww * cc[2];
            if z > zb[y * w + x] { zb[y * w + x] = z; r.px[y * w + x] = c; }
        } }
    }
    render::png::encode_rgb(&r)
}

pub fn report(p: &J, b: &model::Built) -> String {
    let [x, y, z] = size(b);
    let mut o = format!("# {}\n\n- 外形：{} × {} × {} 毫米\n- 体积：{} 立方厘米（实心 PLA 约 {} 克）\n- 网格：{} 个三角形，封闭\n\n## 检查\n\n", txt(p, "name"), fmt(x), fmt(y), fmt(z), fmt(b.volume / 1000.0), fmt(b.volume / 1000.0 * 1.24), b.mesh.tri.len());
    if b.issues.is_empty() { o += "没有发现问题。\n"; }
    for i in &b.issues { o += &format!("- {} {}：{}\n", if i.block { "阻止" } else { "提醒" }, i.on, i.msg); }
    let m = p.get("meta").and_then(J::obj).unwrap_or(&[]);
    for (src, title) in [("default", "仍是程序缺省值，建议核对"), ("model", "模型推测，尚未确认"), ("user", "由你给定或确认"), ("measured", "从图上量得")] {
        let v: Vec<String> = m.iter().filter(|(k, v)| txt(v, "src") == src && (model::exists(p, k) || k.strip_suffix(".pts").is_some_and(|a| model::holder(p, a).is_some()))).map(|(k, v)| format!("- `{}` = {} {}", k, ops::current(p, k).unwrap_or_default(), txt(v, "why")).trim_end().to_string()).collect();
        if !v.is_empty() { o += &format!("\n## {}\n\n{}\n", title, v.join("\n")); }
    }
    o + "\n配合尺寸建议先打小试件验证。\n"
}

fn gate(p: &J) -> Result<model::Built, String> {
    let b = model::build(p)?;
    let bl = b.blockers();
    if bl.is_empty() { Ok(b) } else { Err(bl.join("；")) }
}

fn export(out: &str, req: &J) -> R {
    let mut p = part(req)?.clone();
    del(&mut p, "view");
    let b = gate(&p).map_err(bad)?;
    let io = |e: std::io::Error| (500, format!("写出失败：{}", e));
    let base = format!("{}/parts", out);
    std::fs::create_dir_all(&base).map_err(io)?;
    let t = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let mut k = 0;
    let dir = loop {
        let d = if k == 0 { format!("{}/{}", base, t) } else { format!("{}/{}-{}", base, t, k) };
        match std::fs::create_dir(&d) { Ok(()) => break d, Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => k += 1, Err(e) => return Err(io(e)) }
    };
    let (stl, rep) = (b.mesh.stl(), report(&p, &b));
    for (f, d) in [("part.json", p.dump().into_bytes()), ("part.stl", stl.clone()), ("preview.png", preview(&b)), ("report.md", rep.clone().into_bytes())] { std::fs::write(format!("{}/{}", dir, f), d).map_err(io)?; }
    Ok(obj(vec![("dir", s(&dir)), ("stl", s(&encode(&stl))), ("json", s(&p.dump())), ("report", s(&rep))]))
}

fn save(out: &str, req: &J) -> R {
    let mut p = part(req)?.clone();
    let nm = Some(txt(req, "name")).filter(|x| !x.is_empty()).unwrap_or(txt(&p, "name")).to_string();
    if nm.is_empty() || nm.chars().count() > 30 || !nm.chars().all(|c| c.is_alphanumeric() || " _-".contains(c)) { return Err(bad("模板名只能用文字、数字、空格、- 和 _，最多 30 个字")); }
    gate(&p).map_err(|e| bad(format!("存成模板前请先处理：{}", e)))?;
    del(&mut p, "view"); del(&mut p, "meta");
    set(&mut p, "name", s(&nm));
    let d = tpl_dir(out); let f = d.join(format!("{}.json", nm));
    let io = |e: std::io::Error| (500, e.to_string());
    std::fs::create_dir_all(&d).map_err(io)?;
    if f.exists() && req.get("overwrite").and_then(J::bool) != Some(true) { return Err((409, format!("已有模板「{}」", nm))); }
    std::fs::write(f, p.dump()).map_err(io)?;
    Ok(obj(vec![("templates", J::Arr(templates(out)))]))
}

pub fn known(path: &str) -> bool { matches!(path.strip_prefix("/api/part/"), Some("cut" | "look" | "fuse" | "trace" | "recognize" | "build" | "apply" | "scale" | "confirm" | "assist" | "export" | "save" | "views" | "src" | "rename" | "drop")) }
pub fn route(path: &str, out: &str, req: &J) -> Option<R> {
    bind_out(out);
    let go = || -> R { Ok(match path.strip_prefix("/api/part/").unwrap_or("") {
        "cut" => cut(req)?, "look" => look(req)?, "fuse" => fuse(req)?, "trace" => trace(req)?, "recognize" => recognize(req)?, "build" => build(req)?, "assist" => assist(req)?, "export" => export(out, req)?, "save" => save(out, req)?,
        "views" => views_state(req)?, "src" => save_src(req)?, "rename" => rename_tpl(out, req)?, "drop" => drop_tpl(out, req)?,
        "apply" => { let who = match txt(req, "who") { w @ ("tidy" | "model" | "default" | "edit" | "rule") => if w == "default" { "rule" } else { w }, _ => "user" };
            let (q, done, dropped) = ops::apply(part(req)?, arr(req, "ops"), who); obj(vec![("part", q), ("done", J::Num(done.len() as f64)), ("dropped", strs(&dropped))]) }
        "scale" => { let g = |k| num(req, k).filter(|v| *v > 0.0).ok_or(bad("请填写大于 0 的长度")); one(ops::rescale(part(req)?, g("to")? / g("from")?).map_err(bad)?) }
        _ => one(ops::confirm(part(req)?, txt(req, "path"))),
    }) };
    known(path).then(go)
}

const USAGE: &str = "用法: inkforge part <part.json | ink.json> [--out 文件.stl] [--kind plate|turned|bracket] [--size 毫米] [--force]\n      inkforge part --list";
/// 命令行：part.json 或草图 → STL
pub fn run(args: &[String], out_dir: &str) -> Result<(), String> {
    let (mut file, mut out, mut kind, mut sz, mut force) = (None, None, String::new(), None, false);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut next = || it.next().cloned().ok_or(USAGE.to_string());
        match a.as_str() {
            "--list" => { for (n, p) in model::examples() { println!("{}\t{}", n, p.dump()); } return Ok(()); }
            "--out" => out = Some(next()?), "--kind" => kind = next()?, "--force" => force = true,
            "--size" => sz = Some(next()?.parse::<f64>().ok().filter(|v| *v >= 1.0 && *v <= 3000.0).ok_or("--size 应在 1 到 3000 毫米之间")?),
            f if !f.starts_with("--") && file.is_none() => file = Some(f.to_string()),
            _ => return Err(USAGE.into()),
        }
    }
    let file = file.ok_or(USAGE)?;
    let j = json::parse(&std::fs::read_to_string(&file).map_err(|e| format!("{}：{}", file, e))?)?;
    let mut p = j.clone();
    if j.get("strokes").is_some() {
        let sh = sketch(&obj(vec![("ink", j)]))?;
        p = rc::to_part(&sh, &kind, sz.unwrap_or(80.0) / extent(&sh).max(1e-6))?;
        set(&mut p, "calibrated", J::Bool(sz.is_some())); del(&mut p, "view");
    }
    let b = if force { model::build(&p)? } else { gate(&p).map_err(|e| format!("{}（草图用 --size 指定最长边；仍要导出加 --force）", e))? };
    let out = out.unwrap_or_else(|| { let _ = std::fs::create_dir_all(format!("{}/parts", out_dir)); format!("{}/parts/part.stl", out_dir) });
    std::fs::write(&out, b.mesh.stl()).map_err(|e| e.to_string())?;
    let js = format!("{}.json", out.strip_suffix(".stl").unwrap_or(&out));
    if out != js { std::fs::write(&js, p.dump()).map_err(|e| e.to_string())?; }
    println!("{}\n已写出 {} 和 {}", report(&p, &b), out, js);
    Ok(())
}
