//! 画布里“从照片创建模板”的后端：抠出主体 → 预览 → 存进用户模板库。照片只在内存里，原图不落盘。

use ink_core::json::J;
use motifs::photo::{self, PhotoOptions};
use motifs::{Class, Facing, Ink, MotifDef, Style};
#[cfg(target_os = "macos")]
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

type R = Result<J, (u16, String)>;
const MAX_SIDE: usize = 1024;
const ROLES: [(Ink, &str); 7] = [(Ink::Primary, "primary"), (Ink::Secondary, "secondary"), (Ink::Accent, "accent"), (Ink::Skin, "skin"), (Ink::Hair, "hair"), (Ink::Metal, "metal"), (Ink::Dark, "dark")];

struct Shot { w: usize, h: usize, rgba: Vec<u8>, labels: Vec<u8> }
#[derive(Default)]
struct State { next: u64, shots: Vec<(String, Arc<Shot>)>, drafts: Vec<(String, MotifDef)> }
fn state() -> MutexGuard<'static, State> { static S: std::sync::OnceLock<Mutex<State>> = std::sync::OnceLock::new(); S.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner()) }
fn id(st: &mut State) -> String {
    use std::hash::{BuildHasher, Hasher};
    st.next += 1;
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u64(st.next);
    format!("{:016x}", h.finish())
}
fn keep<T>(v: &mut Vec<(String, T)>, k: String, x: T) { v.push((k, x)); if v.len() > 6 { v.remove(0); } }
fn fetch<T: Clone>(v: &[(String, T)], k: &str) -> Result<T, (u16, String)> {
    v.iter().find(|e| e.0 == k).map(|e| e.1.clone()).ok_or((410, "这张照片已经过期，请重新选择".into()))
}

fn obj(kv: Vec<(&str, J)>) -> J { J::Obj(kv.into_iter().map(|(k, v)| (k.to_string(), v)).collect()) }
fn s(x: &str) -> J { J::Str(x.into()) }
fn text<'a>(j: &'a J, k: &str) -> &'a str { j.get(k).and_then(|x| x.str()).unwrap_or("").trim() }
fn num(j: &J, k: &str) -> Option<f64> { j.get(k).and_then(|x| x.num()).filter(|x| x.is_finite()) }
fn flag(j: &J, k: &str, d: bool) -> bool { j.get(k).and_then(|x| x.bool()).unwrap_or(d) }
fn bad(e: impl Into<String>) -> (u16, String) { (400, e.into()) }

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
pub(crate) fn encode(v: &[u8]) -> String {
    let mut o = String::with_capacity(v.len() * 4 / 3 + 4);
    for c in v.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 { o.push(if i <= c.len() { B64[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' }); }
    }
    o
}
pub(crate) fn decode(t: &str, len: usize) -> Result<Vec<u8>, (u16, String)> {
    let mut o = Vec::with_capacity(len);
    let (mut acc, mut bits) = (0u32, 0);
    for b in t.trim_end_matches('=').bytes() {
        let v = match b { b'A'..=b'Z' => b - b'A', b'a'..=b'z' => b - b'a' + 26, b'0'..=b'9' => b - b'0' + 52, b'+' => 62, b'/' => 63, _ => return Err(bad("图片数据损坏")) };
        acc = (acc << 6 | v as u32) & 0xffffff;
        bits += 6;
        if bits >= 8 { bits -= 8; o.push((acc >> bits) as u8); if o.len() > len { break; } }
    }
    if o.len() != len { return Err(bad("图片数据和尺寸对不上")); }
    Ok(o)
}

// ---- 系统抠图 ----

#[cfg(target_os = "macos")]
fn helper(work: &Path) -> Result<PathBuf, String> {
    use std::hash::{Hash, Hasher};
    static BUILD: Mutex<Option<String>> = Mutex::new(None);
    const SRC: &str = include_str!("cutout.swift");
    let mut failed = BUILD.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(e) = failed.as_ref() { return Err(e.clone()); }
    // 存在本人的缓存目录里；拿不到就每次现编到临时工作目录
    let cache = std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Caches/inkforge")).filter(|d| std::fs::create_dir_all(d).is_ok()).unwrap_or_else(|| work.into());
    let mut h = std::collections::hash_map::DefaultHasher::new();
    SRC.hash(&mut h);
    let bin = cache.join(format!("cutout-{:016x}", h.finish()));
    if bin.is_file() { return Ok(bin); }
    let r = (|| {
        let run = |c: &mut std::process::Command| c.output().map_err(|e| e.to_string());
        // 没装命令行工具时直接调 swiftc 会弹出安装框
        if !run(std::process::Command::new("xcode-select").arg("-p"))?.status.success() { return Err("没有安装 Xcode 命令行工具".to_string()); }
        let (src, tmp) = (work.join("cutout.swift"), work.join("cutout"));
        std::fs::write(&src, SRC).map_err(|e| e.to_string())?;
        let o = run(std::process::Command::new("swiftc").arg("-O").arg(&src).arg("-o").arg(&tmp))?;
        if !o.status.success() { return Err(format!("抠图组件编译失败：{}", String::from_utf8_lossy(&o.stderr).lines().next().unwrap_or(""))); }
        if cache != work {
            let part = cache.join(format!(".cutout-{}", std::process::id()));
            std::fs::copy(&tmp, &part).and_then(|_| std::fs::rename(&part, &bin)).map_err(|e| e.to_string())?;
        }
        Ok(bin)
    })();
    if let Err(e) = &r { *failed = Some(e.clone()); }
    r
}

#[cfg(target_os = "macos")]
pub(crate) fn vision(rgba: &[u8], w: usize, h: usize) -> Result<Vec<u8>, String> {
    use std::os::unix::fs::DirBuilderExt;
    let work = std::env::temp_dir().join(format!("inkforge-cut-{}-{}", std::process::id(), id(&mut state())));
    std::fs::DirBuilder::new().mode(0o700).create(&work).map_err(|e| e.to_string())?;
    let r = (|| {
        let bin = helper(&work)?;
        let (i, o) = (work.join("in"), work.join("out"));
        std::fs::write(&i, rgba).map_err(|e| e.to_string())?;
        let out = std::process::Command::new(bin).args([w.to_string(), h.to_string()]).args([&i, &o]).output().map_err(|e| e.to_string())?;
        if !out.status.success() { return Err(String::from_utf8_lossy(&out.stderr).trim().chars().take(160).collect()); }
        std::fs::read(o).map_err(|e| e.to_string()).and_then(|m| if m.len() == w * h { Ok(m) } else { Err("蒙版尺寸不对".into()) })
    })();
    let _ = std::fs::remove_dir_all(&work);
    r
}
#[cfg(not(target_os = "macos"))]
pub(crate) fn vision(_rgba: &[u8], _w: usize, _h: usize) -> Result<Vec<u8>, String> { Err("当前系统不支持智能抠图".into()) }

/// 按面积重排主体编号，丢掉碎块
pub(crate) fn rank(m: &mut [u8]) -> Vec<f64> {
    let mut n = [0usize; 256];
    for &v in m.iter() { n[v as usize] += 1; }
    let mut order: Vec<usize> = (1..256).filter(|&i| n[i] >= (m.len() / 400).max(50)).collect();
    order.sort_by_key(|&i| (std::cmp::Reverse(n[i]), i));
    let mut map = [0u8; 256];
    for (k, &i) in order.iter().enumerate() { map[i] = k as u8 + 1; }
    for v in m.iter_mut() { *v = map[*v as usize]; }
    order.iter().map(|&i| ((n[i] as f64 / m.len() as f64) * 1000.0).round() / 1000.0).collect()
}

fn cut(req: &J) -> R {
    let side = |k| num(req, k).filter(|v| (16.0..=MAX_SIDE as f64).contains(v) && v.fract() == 0.0).map(|v| v as usize).ok_or(bad(format!("图片边长须在 16 到 {} 像素之间", MAX_SIDE)));
    let (w, h) = (side("w")?, side("h")?);
    let rgba = decode(text(req, "rgba"), w * h * 4)?;
    let plain = || photo::plain_mask(&rgba, w, h).into_iter().map(u8::from).collect::<Vec<u8>>();
    let clear = rgba.chunks(4).filter(|p| p[3] < 128).count();
    let (mut source, mut note) = ("plain", String::new());
    let mut labels = match text(req, "mode") {
        "plain" => plain(),
        "whole" => { source = "whole"; vec![1; w * h] }
        "" | "auto" if clear > w * h / 50 => { source = "alpha"; rgba.chunks(4).map(|p| (p[3] >= 128) as u8).collect() }
        "" | "auto" => match vision(&rgba, w, h) {
            Ok(m) if m.iter().filter(|v| **v > 0).count() >= (w * h / 400).max(50) => { source = "vision"; m }
            Ok(_) => { note = "没有识别出明显的主体，已按背景颜色试着抠。可以用框选缩小范围，或用画笔修补。".into(); plain() }
            Err(e) => { note = format!("智能抠图不可用（{}），已按背景颜色抠图。", e); plain() }
        },
        o => return Err(bad(format!("未知抠图方式 {}", o))),
    };
    let mut subjects = rank(&mut labels);
    if source == "plain" && subjects.first().is_some_and(|&a| a > 0.92) {
        labels.fill(0);
        subjects.clear();
        note = "没能把主体和背景分开。试试框选主体，或保留整张图再用画笔擦除。".into();
    } else if subjects.is_empty() && note.is_empty() { note = "没有找到主体。试试保留整张图再用画笔擦除。".into(); }
    let mask = encode(&labels);
    let mut st = state();
    let k = id(&mut st);
    keep(&mut st.shots, k.clone(), Arc::new(Shot { w, h, rgba, labels }));
    Ok(obj(vec![("id", s(&k)), ("source", s(source)), ("note", s(&note)), ("mask", s(&mask)), ("subjects", J::Arr(subjects.into_iter().map(J::Num).collect()))]))
}

// ---- 预览 ----

fn svg(label: &str) -> Result<String, (u16, String)> { crate::library::svg_of(label).map_err(|e| (500, e)) }
fn colors(v: &[(String, String)]) -> J { J::Arr(v.iter().map(|(r, c)| obj(vec![("role", s(r)), ("color", s(c))])).collect()) }
fn class_of(req: &J) -> Result<Option<Class>, (u16, String)> { Some(text(req, "class")).filter(|c| !c.is_empty()).map(Class::parse).transpose().map_err(bad) }
fn tidy(d: &mut MotifDef) {
    if matches!(d.class, Some(Class::Floating | Class::Terrain | Class::Diagram)) { d.parts.retain(|p| !p.part.style.is_cast_shadow()); }
}

fn build(req: &J) -> R {
    let shot = fetch(&state().shots, text(req, "id"))?;
    let n = shot.w * shot.h;
    let mask = if req.get("mask").is_some() { decode(text(req, "mask"), n)? } else { shot.labels.iter().map(|&v| if v > 0 { 255 } else { 0 }).collect() };
    let mut rgba = shot.rgba.clone();
    for (p, m) in rgba.chunks_mut(4).zip(mask) { p[3] = m; }
    let d = PhotoOptions::default();
    let o = PhotoOptions { colors: num(req, "colors").map(|c| c as usize).unwrap_or(d.colors), simplify: num(req, "simplify").unwrap_or(d.simplify).clamp(0.0, 1.0),
        outline: flag(req, "outline", d.outline), shadow: flag(req, "shadow", d.shadow), class: class_of(req)?.unwrap_or(d.class), ..d };
    let m = photo::build(&rgba, shot.w, shot.h, "照片素材", &o).map_err(bad)?;
    let (k, out) = {
        static LOCK: Mutex<()> = Mutex::new(());
        let k = id(&mut state());
        let mut tmp = m.def.clone();
        tmp.name = format!("__inkforge_preview_{}", k);
        tmp.keywords.clear();
        let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        motifs::register(tmp.clone()).map_err(|e| (500, e))?;
        let out = svg(&tmp.name);
        motifs::restore_user(&tmp.name, None);
        (k, out?)
    };
    keep(&mut state().drafts, k.clone(), m.def);
    Ok(obj(vec![("draft", s(&k)), ("svg", s(&out)), ("colors", colors(&m.colors))]))
}

fn motif(req: &J) -> R {
    let label = text(req, "label");
    let (base, _) = motifs::split_label(label);
    if motifs::find(base).is_none_or(|d| d.name != base) { return Err((404, format!("没有模板「{}」", base))); }
    let warn = motifs::check_params(label);
    let (r, parts) = motifs::unit_parts(label).ok_or(bad("模板无法解析"))?;
    let pal = motifs::palette(label);
    let mut used: Vec<(String, String)> = vec![];
    for p in &parts {
        if let Style::Fill { ink, .. } = p.style {
            if let Some((_, role)) = ROLES.iter().find(|x| x.0 == ink) { if !used.iter().any(|u| u.0 == *role) { used.push((role.to_string(), pal.color(ink).to_string())); } }
        }
    }
    let b = motifs::content_bbox(label, &motifs::Frame { x0: 0.0, y0: 0.0, x1: 1.0, y1: 1.0 }).unwrap_or([0.0, 0.0, 1.0, 1.0]);
    let aspect = ((b[2] - b[0]) / (b[3] - b[1]).max(1e-6) * 1000.0).round() / 1000.0;
    Ok(obj(vec![("svg", s(&svg(label)?)), ("colors", colors(&used)), ("aspect", J::Num(aspect)), ("class", s(motifs::class_name(r.class))),
        ("warnings", J::Arr(warn.iter().map(|w| s(w)).collect()))]))
}

// ---- 保存 ----

fn check_name(n: &str, what: &str, lib: &[Arc<MotifDef>]) -> Result<(), (u16, String)> {
    let len = n.chars().count();
    if n.is_empty() { return Err(bad(format!("请填写{}", what))); }
    if len < if n.is_ascii() { 3 } else { 2 } || len > 24 { return Err(bad(format!("{}「{}」长度不合适：至少 2 个汉字或 3 个字母，最多 24 个字，太短会在描述里被误认", what, n))); }
    if !n.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '-') || n.starts_with('-') { return Err(bad(format!("{}「{}」只能用文字、数字、- 和 _", what, n))); }
    if ["keep", "trace", "guide", "ignore", "place"].contains(&n.to_lowercase().as_str()) { return Err(bad(format!("「{}」是保留字，换一个名字", n))); }
    let low = n.to_lowercase();
    for d in lib {
        if d.name.to_lowercase() == low { return Err((409, format!("已经有叫「{}」的模板，换一个更具体的名字，比如“我的{}”", n, n))); }
        if d.keywords.iter().any(|k| k.to_lowercase() == low) {
            return Err((409, format!("已有模板「{}」在用「{}」这个叫法，换一个更具体的，比如“我的{}”", d.name, n, n)));
        }
    }
    // 短词会被当成关键词做包含匹配，抢走别人名下的长叫法
    if let Some(d) = lib.iter().find(|d| d.keywords.iter().any(|k| k.to_lowercase().contains(&low))) {
        return Err((409, format!("「{}」包含在已有模板「{}」的叫法里，会互相抢匹配，换个更具体的名字", n, d.name)));
    }
    Ok(())
}

fn save(req: &J) -> R {
    let mut d = fetch(&state().drafts, text(req, "draft"))?;
    let dir = crate::library::save_dir().ok_or(bad("模板保存已关闭（INKFORGE_MOTIF_SAVE=0）"))?;
    static LOCK: Mutex<()> = Mutex::new(());
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let lib: Vec<_> = motifs::library().into_iter().filter_map(|m| motifs::find(&m.name)).collect();
    let name = text(req, "name");
    check_name(name, "名字", &lib)?;
    let mut kw = vec![name.to_string()];
    for a in req.get("aliases").and_then(|a| a.arr()).unwrap_or(&[]).iter().take(9) {
        let a = a.str().unwrap_or("").trim();
        if a.is_empty() || kw.iter().any(|k| k == a) { continue; }
        if kw.len() > 6 { return Err(bad("别名最多 6 个")); }
        check_name(a, "别名", &lib)?;
        kw.push(a.into());
    }
    (d.name, d.keywords) = (name.into(), kw);
    if let Some(c) = class_of(req)? { d.class = Some(c); }
    tidy(&mut d);
    if !text(req, "faces").is_empty() { d.faces = Some(Facing::parse(text(req, "faces")).map_err(bad)?); }
    if req.get("height").is_some_and(|h| *h != J::Null) { d.height = Some(num(req, "height").filter(|h| *h > 0.0 && *h <= 10000.0).ok_or(bad("高度要在 0 到 10000 米之间"))?); }
    for (k, v) in req.get("palette").and_then(|p| p.obj()).unwrap_or(&[]) {
        let c = v.str().filter(|c| c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|x| x.is_ascii_hexdigit())).ok_or(bad("颜色应写成 #rrggbb"))?;
        let slot = d.palette.iter_mut().find(|p| p.0 == *k).ok_or(bad(format!("这个素材没有 {} 这种颜色", k)))?;
        slot.1 = c.to_lowercase();
    }
    let body = d.to_json();
    let d = MotifDef::from_json(&body).map_err(bad)?;
    let path = crate::library::save_new(&dir, name, &body)?;
    if let Err(e) = motifs::register(d) { let _ = std::fs::remove_file(&path); return Err((500, e)); }
    Ok(obj(vec![("name", s(name)), ("path", s(&path.display().to_string())), ("warnings", J::Arr(motifs::lint(name).iter().map(|w| s(w)).collect()))]))
}

fn drop_motif(req: &J) -> R {
    crate::library::drop_mine(text(req, "name"))?;
    Ok(obj(vec![("ok", J::Bool(true))]))
}
fn rename_motif(req: &J) -> R {
    let (name, to) = (text(req, "name"), text(req, "to"));
    if name == to { return Ok(obj(vec![("name", s(to))])); }
    let lib: Vec<_> = motifs::library().into_iter().filter(|m| m.name != name).filter_map(|m| motifs::find(&m.name)).collect();
    check_name(to, "名字", &lib)?;
    let path = crate::library::rename_mine(name, to)?;
    Ok(obj(vec![("name", s(to)), ("path", s(&path.display().to_string()))]))
}

pub fn route(path: &str, req: &J) -> Option<R> {
    Some(match path { "/api/photo/cut" => cut(req), "/api/photo/build" => build(req), "/api/photo/save" => save(req), "/api/photo/drop" => drop_motif(req), "/api/photo/rename" => rename_motif(req), "/api/motif" => motif(req), _ => return None })
}
