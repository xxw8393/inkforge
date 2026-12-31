//! library: 模板库目录（`*.json` 模板，不用重新编译就能加）。
//! 两层目录，启动时按顺序整目录注册（后加载的同名模板覆盖先加载的）：
//! 1. 工程预置 `motifs/`：随仓库提交的一批模板（`INKFORGE_PRESET_DIR` 可改）；
//! 2. 用户库：`INKFORGE_MOTIF_DIR`，否则 `~/.inkforge/motifs`（Windows 用 USERPROFILE），跨工程长期复用。
//! `define_motif` / 矢量化产出的模板落盘到用户库（`INKFORGE_MOTIF_SAVE=0` 关闭）。

use commands::json::quote;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// 模板名 → 来源（preset / user），供模板库列表标注。
fn sources() -> &'static Mutex<HashMap<String, &'static str>> {
    static S: std::sync::OnceLock<Mutex<HashMap<String, &'static str>>> = std::sync::OnceLock::new();
    S.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 工程预置目录：`INKFORGE_PRESET_DIR` > 当前目录 `motifs/` > 本仓库根的 `motifs/`。
pub fn preset_dir() -> Option<PathBuf> {
    if let Ok(d) = std::env::var("INKFORGE_PRESET_DIR") {
        return (!d.trim().is_empty()).then(|| PathBuf::from(d));
    }
    let cwd = PathBuf::from("motifs");
    if cwd.is_dir() { return Some(cwd); }
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../motifs");
    repo.is_dir().then_some(repo)
}

pub fn dir() -> Option<PathBuf> {
    if let Ok(d) = std::env::var("INKFORGE_MOTIF_DIR") {
        if !d.trim().is_empty() { return Some(PathBuf::from(d)); }
    }
    let home = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")).ok()?;
    Some(Path::new(&home).join(".inkforge").join("motifs"))
}

/// 落盘目录；`INKFORGE_MOTIF_SAVE=0` 时不落盘。
pub fn save_dir() -> Option<PathBuf> {
    if std::env::var("INKFORGE_MOTIF_SAVE").is_ok_and(|v| v == "0") { return None; }
    dir()
}

/// 成品目录：预置目录下的 `成品/`（不参与启动加载，是展开后的独立定义 + 缩略图）。
pub fn baked_dir() -> Option<PathBuf> { preset_dir().map(|d| d.join("成品")) }

fn preset_names(dir: &Path) -> Result<Vec<String>, String> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir).map_err(|e| format!("{}: {}", dir.display(), e))?
        .flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json")).collect();
    files.sort();
    files.iter().map(|p| std::fs::read_to_string(p).map_err(|e| e.to_string())
        .and_then(|t| motifs::MotifDef::from_json(&t)).map(|d| d.name).map_err(|e| format!("{}: {}", p.display(), e))).collect()
}

/// 烘焙成品：预置目录里每个模板展开成独立 JSON（`成品/名字.json`，不依赖 base，拿去就能用）+ 缩略图（`名字.png`），
/// 再出总览 `总览.png` 与人和动物（≤3 米）按标称身高同比例的 `同比例.png`。派生模板本来就是确定性展开（不调模型），成品是给人看、给别处直接用的那份。
pub fn bake(out: &Path) -> Result<Vec<String>, String> {
    let dir = preset_dir().ok_or("找不到工程预置目录 motifs/")?;
    let names = preset_names(&dir)?;
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let o = out.to_string_lossy().to_string();
    let mut written = Vec::new();
    for n in &names {
        let flat = motifs::flatten(n).ok_or_else(|| format!("「{}」无法解析", n))?;
        let file = out.join(format!("{}.json", motifs::file_stem(n)));
        std::fs::write(&file, flat.to_json() + "\n").map_err(|e| e.to_string())?;
        written.push(file.to_string_lossy().to_string());
        written.push(preview(std::slice::from_ref(n), &o, n, false)?.0);
    }
    written.push(preview(&names, &o, "总览", false)?.0);
    let living: Vec<String> = names.iter().filter(|n| motifs::height_of(n).is_some_and(|h| h <= 3.0)).cloned().collect();
    if living.len() > 1 { written.push(preview(&living, &o, "同比例", true)?.0); }
    Ok(written)
}

/// 依次注册工程预置目录与用户库目录里的全部模板；坏文件只告警不中断。返回注册数。
pub fn load() -> usize {
    let mut total = 0;
    for (d, src) in [(preset_dir(), "preset"), (dir(), "user")] {
        let Some(d) = d else { continue };
        let (n, errs) = motifs::load_dir(&d);
        for e in errs { eprintln!("模板库跳过 {}", e); }
        if let Ok(rd) = std::fs::read_dir(&d) {
            let mut m = sources().lock().unwrap();
            for e in rd.flatten() {
                if let Ok(def) = std::fs::read_to_string(e.path()).map_err(|e| e.to_string()).and_then(|t| motifs::MotifDef::from_json(&t)) {
                    m.insert(def.name, src);
                }
            }
        }
        total += n;
    }
    total
}

pub fn save_json(dir: &Path, name: &str, json: &str) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("创建模板库目录失败 {}：{}", dir.display(), e))?;
    let p = dir.join(format!("{}.json", motifs::file_stem(name)));
    std::fs::write(&p, json).map_err(|e| format!("写模板失败 {}：{}", p.display(), e))?;
    Ok(p)
}

pub fn is_mine(name: &str) -> bool { !motifs::is_builtin(name) && sources().lock().unwrap().get(name) == Some(&"user") }

fn user_file(name: &str) -> Option<PathBuf> {
    let dir = save_dir()?;
    let p = dir.join(format!("{}.json", motifs::file_stem(name)));
    p.is_file().then_some(p)
}

fn reload_preset(name: &str) {
    let Some(dir) = preset_dir() else { return };
    let p = dir.join(format!("{}.json", motifs::file_stem(name)));
    if let Ok(t) = std::fs::read_to_string(&p) {
        if let Ok(def) = motifs::MotifDef::from_json(&t) {
            let _ = motifs::register(def);
            sources().lock().unwrap().insert(name.to_string(), "preset");
        }
    }
}

/// 删除用户库里的素材。内置和预置不能删；若用户文件盖住了预置，删完后恢复预置。
pub fn drop_mine(name: &str) -> Result<(), (u16, String)> {
    if motifs::is_builtin(name) { return Err((403, format!("「{}」是内置模板，不能删除", name))); }
    if !is_mine(name) { return Err((403, format!("「{}」不是你的素材，不能删除", name))); }
    let path = user_file(name).ok_or((404, format!("没有素材「{}」", name)))?;
    std::fs::remove_file(&path).map_err(|e| (500, format!("删不掉素材文件：{}", e)))?;
    motifs::restore_user(name, None);
    sources().lock().unwrap().remove(name);
    reload_preset(name);
    Ok(())
}

/// 给用户素材改名。新名字走与保存相同的占用检查。
pub fn rename_mine(name: &str, to: &str) -> Result<PathBuf, (u16, String)> {
    if motifs::is_builtin(name) { return Err((403, format!("「{}」是内置模板，不能改名", name))); }
    if !is_mine(name) { return Err((403, format!("「{}」不是你的素材，不能改名", name))); }
    let path = user_file(name).ok_or((404, format!("没有素材「{}」", name)))?;
    let mut def = motifs::MotifDef::from_json(&std::fs::read_to_string(&path).map_err(|e| (500, e.to_string()))?).map_err(|e| (400, e))?;
    let dir = save_dir().ok_or((400, "模板保存已关闭（INKFORGE_MOTIF_SAVE=0）".into()))?;
    def.name = to.into();
    if def.keywords.first().map(|k| k == name).unwrap_or(false) { def.keywords[0] = to.into(); }
    else if !def.keywords.iter().any(|k| k == to) { def.keywords.insert(0, to.into()); }
    def.keywords.retain(|k| k != name);
    let body = def.to_json();
    let dest = save_new(&dir, to, &body)?;
    if let Err(e) = motifs::register(def) { let _ = std::fs::remove_file(&dest); return Err((500, e)); }
    let _ = std::fs::remove_file(&path);
    motifs::restore_user(name, None);
    sources().lock().unwrap().remove(name);
    reload_preset(name);
    Ok(dest)
}

/// 只新建，不覆盖已有文件
pub fn save_new(dir: &Path, name: &str, json: &str) -> Result<PathBuf, (u16, String)> {
    use std::io::Write;
    let io = |e: std::io::Error| (500, format!("写模板失败：{}", e));
    std::fs::create_dir_all(dir).map_err(io)?;
    let p = dir.join(format!("{}.json", motifs::file_stem(name)));
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&p)
        .map_err(|e| if e.kind() == std::io::ErrorKind::AlreadyExists { (409, format!("模板库里已有「{}」的文件，换一个名字", name)) } else { io(e) })?;
    if let Err(e) = f.write_all(json.as_bytes()) { let _ = std::fs::remove_file(&p); return Err(io(e)); }
    sources().lock().unwrap().insert(name.to_string(), "user");
    Ok(p)
}

/// 单个模板的 SVG，内容居中
pub fn svg_of(label: &str) -> Result<String, String> {
    let c = motifs::content_bbox(label, &motifs::Frame { x0: 0.0, y0: 0.0, x1: 1.0, y1: 1.0 }).unwrap_or([0.0, 0.0, 1.0, 1.0]);
    let (w, h) = ((c[2] - c[0]).max(1e-3), (c[3] - c[1]).max(1e-3));
    let s = 200.0 / w.max(h);
    let (x, y) = (120.0 - (c[0] + w / 2.0) * s, 116.0 - (c[1] + h / 2.0) * s);
    let batch = format!("{{\"request_id\":\"motif-preview\",\"revision\":0,\"commands\":[{{\"op\":\"viewport\",\"bbox\":[0,0,240,240]}},{{\"op\":\"layer\",\"action\":\"hide\",\"name\":\"default\"}},{{\"op\":\"layer\",\"action\":\"add\",\"name\":\"预览\",\"role\":\"foreground\"}},{{\"op\":\"add_object\",\"shape\":\"semantic_instance\",\"label\":{},\"bbox\":{{\"min_x\":{},\"min_y\":{},\"max_x\":{},\"max_y\":{}}},\"layer\":\"预览\",\"origin\":\"user_specified\",\"confidence\":1,\"locked\":false,\"explanation\":\"模板预览\"}}]}}", quote(label), x, y, x + s, y + s);
    let mut doc = ink_core::Document::new();
    let b = commands::Batch::from_json(&batch).map_err(|e| e.to_string())?;
    commands::Executor { actor: "motif-preview".into() }.apply(&mut doc, &b).map_err(|e| e.to_string())?;
    Ok(exporters::svg(&doc))
}

/// 把 `after` 里相对 `before` 新增或改动的模板落盘，返回写出的路径。
pub fn save_changed(dir: Option<&Path>, before: &[(String, String)], after: &[(String, String)]) -> Vec<String> {
    let Some(dir) = dir else { return Vec::new() };
    after.iter().filter(|e| !before.contains(e)).filter_map(|(n, j)| match save_json(dir, n, j) {
        Ok(p) => Some(p.display().to_string()),
        Err(e) => { eprintln!("{}", e); None }
    }).collect()
}

/// 模板库摘要 JSON：`[{name, builtin, class, faces, slots, poses}]`。
pub fn list_json() -> String {
    let items: Vec<String> = motifs::library().iter().map(|s| {
        let arr = |v: &[String]| v.iter().map(|x| quote(x)).collect::<Vec<_>>().join(",");
        let src = if s.builtin { "builtin" } else { sources().lock().unwrap().get(&s.name).copied().unwrap_or("document") };
        format!("{{\"name\":{},\"builtin\":{},\"source\":\"{}\",\"class\":\"{}\",\"faces\":\"{}\",\"slots\":[{}],\"poses\":[{}]}}",
            quote(&s.name), s.builtin, src, motifs::class_name(s.class),
            match s.faces { motifs::Facing::Right => "right", motifs::Facing::Left => "left", motifs::Facing::Front => "front" },
            arr(&s.slots), arr(&s.poses))
    }).collect();
    format!("[{}]", items.join(","))
}

/// 参考图 PNG → 模板（注册 + 可选落盘）。返回（模板，落盘路径）。
#[cfg(feature = "skia")]
pub fn vectorize(png: &str, name: &str, opt: &motifs::trace::TraceOptions, save: Option<&Path>)
    -> Result<(motifs::MotifDef, Option<PathBuf>), String> {
    if motifs::is_builtin(name) { return Err(format!("「{}」是内置模板名，换个名字", name)); }
    let (rgba, w, h) = render::skia::load_png_rgba(png)?;
    let def = motifs::trace::trace(&rgba, w, h, name, opt)?;
    motifs::register(def.clone())?;
    let path = match save { Some(d) => Some(save_json(d, name, &def.to_json())?), None => None };
    Ok((def, path))
}

#[cfg(not(feature = "skia"))]
pub fn vectorize(_png: &str, _name: &str, _opt: &motifs::trace::TraceOptions, _save: Option<&Path>)
    -> Result<(motifs::MotifDef, Option<PathBuf>), String> {
    Err("矢量化需要读 PNG：用 --features skia（或 full）构建".into())
}

/// 模板预览：多个 label 并排渲染成一张 PNG（每格 240² + 标签文字），并给出每个 label 的参数与结构自检。
/// `true_scale`：按模板标称身高（米）同一比例尺画，最高者占满格高——看出马比驴大、孩子比大人矮。
/// 返回（文件路径，提示列表）。
pub fn preview(labels: &[String], out_dir: &str, name: &str, true_scale: bool) -> Result<(String, Vec<String>), String> {
    if labels.is_empty() { return Err("至少给一个 label".into()); }
    if labels.len() > 24 { return Err("一次最多预览 24 个".into()); }
    let cols = labels.len().min(6);
    let rows = labels.len().div_ceil(cols);
    let (cell, gap, text_h) = (240.0, 24.0, 34.0);
    let (w, h) = (cols as f64 * (cell + gap) + gap, rows as f64 * (cell + text_h + gap) + gap);
    let mut cmds = vec![
        format!("{{\"op\":\"viewport\",\"bbox\":[0,0,{},{}]}}", w, h),
        "{\"op\":\"layer\",\"action\":\"hide\",\"name\":\"default\"}".to_string(),
        "{\"op\":\"layer\",\"action\":\"add\",\"name\":\"预览\",\"role\":\"foreground\"}".to_string(),
        "{\"op\":\"layer\",\"action\":\"add\",\"name\":\"标注\",\"role\":\"annotation\"}".to_string(),
    ];
    let mut notes = Vec::new();
    let heights: Vec<Option<f64>> = labels.iter().map(|l| motifs::posed_height(l)).collect();
    if true_scale {
        let missing: Vec<&str> = labels.iter().zip(&heights).filter(|(_, h)| h.is_none()).map(|(l, _)| l.as_str()).collect();
        if !missing.is_empty() { notes.push(format!("true_scale：{} 没有标称身高，按格子填满画", missing.join("、"))); }
    }
    let hmax = heights.iter().flatten().cloned().fold(0.0, f64::max);
    for (i, label) in labels.iter().enumerate() {
        let (x, y) = (gap + (i % cols) as f64 * (cell + gap), gap + (i / cols) as f64 * (cell + text_h + gap));
        let (fx, fy, fs) = match heights[i] {
            Some(h) if true_scale && hmax > 0.0 => scale_cell(label, x, y, cell, cell * h / hmax),
            _ => fit_cell(label, x, y, cell),
        };
        cmds.push(format!("{{\"op\":\"add_object\",\"shape\":\"semantic_instance\",\"label\":{},\"bbox\":{{\"min_x\":{},\"min_y\":{},\"max_x\":{},\"max_y\":{}}},\"layer\":\"预览\",\"origin\":\"user_specified\",\"confidence\":1,\"locked\":false,\"explanation\":\"模板预览\"}}",
            quote(label), fx, fy, fx + fs, fy + fs));
        cmds.push(format!("{{\"op\":\"add_object\",\"shape\":\"text\",\"content\":{},\"x\":{},\"y\":{},\"size\":14,\"layer\":\"标注\",\"origin\":\"user_specified\",\"confidence\":1,\"locked\":false,\"explanation\":\"label\"}}",
            quote(label), x, y + cell + 22.0));
        if motifs::is_placeholder(label) { notes.push(format!("「{}」无模板（虚线占位）", label)); continue; }
        notes.extend(motifs::check_params(label));
        let (base, _) = motifs::split_label(label);
        notes.extend(motifs::lint(base));
        if let Some(sp) = motifs::find(base).and_then(|d| d.spec.clone()) {
            if let Some(rows) = motifs::check_spec(base, &sp) { notes.push(motifs::spec_report(base, sp.tol, &rows)); }
        }
    }
    let mut seen = std::collections::HashSet::new();
    notes.retain(|n| seen.insert(n.clone()));
    let batch = format!("{{\"request_id\":\"motif-preview\",\"revision\":0,\"commands\":[{}]}}", cmds.join(","));
    let mut doc = ink_core::Document::new();
    let b = commands::Batch::from_json(&batch).map_err(|e| e.to_string())?;
    commands::Executor { actor: "motif-preview".into() }.apply(&mut doc, &b).map_err(|e| e.to_string())?;
    let (pw, ph) = (w.round() as u32, h.round() as u32);
    let png = render_png(&doc, pw, ph, evidence::Viewport { min_x: 0.0, min_y: 0.0, max_x: w, max_y: h })?;
    std::fs::create_dir_all(out_dir).map_err(|e| e.to_string())?;
    let file = format!("{}/{}.png", out_dir, motifs::file_stem(name));
    std::fs::write(&file, png).map_err(|e| e.to_string())?;
    Ok((file, notes))
}

/// 让实际画出的内容高 = `px`，底边落在格子底、水平居中（太宽则整体缩回格宽）。
fn scale_cell(label: &str, x: f64, y: f64, cell: f64, px: f64) -> (f64, f64, f64) {
    let Some(c) = motifs::content_bbox(label, &motifs::Frame { x0: 0.0, y0: 0.0, x1: 1.0, y1: 1.0 }) else { return fit_cell(label, x, y, cell) };
    let s = (px / (c[3] - c[1]).max(1e-9)).min(cell / (c[2] - c[0]).max(1e-9));
    (x + (cell - (c[2] - c[0]) * s) / 2.0 - c[0] * s, y + cell - c[3] * s, s)
}

/// 姿态/变换可能把内容甩出单位框：按实际画出范围缩进格子，底边对齐、水平居中。
fn fit_cell(label: &str, x: f64, y: f64, cell: f64) -> (f64, f64, f64) {
    let Some(c) = motifs::content_bbox(label, &motifs::Frame { x0: 0.0, y0: 0.0, x1: cell, y1: cell }) else { return (x, y, cell) };
    if c[0] >= 0.0 && c[1] >= 0.0 && c[2] <= cell && c[3] <= cell { return (x, y, cell); }
    let s = (cell / (c[2] - c[0]).max(c[3] - c[1]).max(1e-9)).min(1.0);
    (x + (cell - (c[2] - c[0]) * s) / 2.0 - c[0] * s, y + cell - c[3] * s, cell * s)
}

#[cfg(feature = "resvg")]
pub(crate) fn render_png(doc: &ink_core::Document, w: u32, h: u32, vp: evidence::Viewport) -> Result<Vec<u8>, String> {
    let rgba = render::resvg::render_svg_text(&exporters::svg(doc), w, h, &vp)?;
    render::resvg::encode_png(&rgba, w, h)
}

#[cfg(not(feature = "resvg"))]
pub(crate) fn render_png(doc: &ink_core::Document, w: u32, h: u32, vp: evidence::Viewport) -> Result<Vec<u8>, String> {
    match render::backend().render(doc, vp, &render::RenderOptions { width: w, height: h, ..Default::default() })? {
        render::RenderOutput::Png(b) => Ok(b),
        render::RenderOutput::Ppm(_) => Err("当前渲染后端不出 PNG：用 --features resvg（或 full）构建".into()),
    }
}

/// 从 `k=v` 风格参数组装矢量化选项。
pub fn trace_options(colors: Option<usize>, class: Option<&str>, faces: Option<&str>, shadow: Option<bool>)
    -> Result<motifs::trace::TraceOptions, String> {
    let mut o = motifs::trace::TraceOptions::default();
    if let Some(c) = colors { o.colors = c; }
    if class == Some("human") { o.human = true; o.class = motifs::Class::Character; }
    else if let Some(c) = class { o.class = motifs::Class::parse(c)?; }
    if let Some(f) = faces { o.faces = motifs::Facing::parse(f)?; }
    if let Some(s) = shadow { o.shadow = s; }
    Ok(o)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_changed_writes_only_new_or_edited_defs() {
        let d = std::env::temp_dir().join(format!("inkforge-lib-{}", std::process::id()));
        let before = vec![("甲".to_string(), "{\"a\":1}".to_string())];
        let after = vec![("甲".to_string(), "{\"a\":1}".to_string()), ("乙/丙".to_string(), "{\"b\":2}".to_string())];
        let paths = save_changed(Some(&d), &before, &after);
        assert_eq!(paths.len(), 1);
        assert!(paths[0].ends_with("乙_丙.json"));
        assert_eq!(std::fs::read_to_string(&paths[0]).unwrap(), "{\"b\":2}");
        assert!(save_changed(None, &before, &after).is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn preset_templates_all_load_and_pass_lint() {
        let d = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../motifs");
        let files = std::fs::read_dir(&d).unwrap().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "json")).count();
        assert!(files >= 10, "工程预置至少 10 个模板，实际 {}", files);
        let (n, errs) = motifs::load_dir(&d);
        assert!(errs.is_empty(), "{:?}", errs);
        assert_eq!(n, files);
        for e in std::fs::read_dir(&d).unwrap().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "json")) {
            let def = motifs::MotifDef::from_json(&std::fs::read_to_string(e.path()).unwrap()).unwrap();
            assert!(motifs::lint(&def.name).is_empty(), "{}：{:?}", def.name, motifs::lint(&def.name));
            assert!(motifs::unknown_transform_slots(&def.name).is_empty(), "{}", def.name);
            assert!(!motifs::is_placeholder(&def.name));
        }
        assert_eq!(motifs::resolve("骆驼").unwrap().name, "骆驼");
        assert_eq!(motifs::resolve("毛驴").unwrap().name, "毛驴", "预置模板不能抢走内置模板的名字");
    }

    #[test]
    fn baked_presets_are_up_to_date_and_render_identically() {
        let d = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../motifs");
        let (_, errs) = motifs::load_dir(&d);
        assert!(errs.is_empty(), "{:?}", errs);
        let baked = d.join("成品");
        for n in preset_names(&d).unwrap() {
            let stem = motifs::file_stem(&n);
            let flat = motifs::flatten(&n).unwrap();
            let on_disk = std::fs::read_to_string(baked.join(format!("{}.json", stem)))
                .unwrap_or_else(|_| panic!("缺成品 {}.json：运行 inkforge bake", stem));
            assert_eq!(on_disk, flat.to_json() + "\n", "「{}」成品过期：预置改了，运行 inkforge bake 重新烘焙", n);
            assert!(baked.join(format!("{}.png", stem)).is_file(), "缺缩略图 {}.png：运行 inkforge bake", stem);
            // 成品独立可用：不依赖 base，展开后基础造型与每个姿态的部件逐个相同
            let mut copy = motifs::MotifDef::from_json(&on_disk).unwrap();
            assert!(copy.base.is_none());
            copy.name = format!("成品校验{}", n);
            copy.keywords = vec![copy.name.clone()];
            motifs::register(copy.clone()).unwrap();
            let poses: Vec<String> = motifs::resolve(&n).unwrap().poses.iter().map(|(k, _)| k.clone()).collect();
            for pose in std::iter::once(String::new()).chain(poses) {
                let label = |m: &str| if pose.is_empty() { m.to_string() } else { format!("{}(pose={})", m, pose) };
                assert_eq!(motifs::unit_parts(&label(&n)).unwrap().1, motifs::unit_parts(&label(&copy.name)).unwrap().1, "「{}」{}", n, pose);
            }
            assert_eq!(motifs::height_of(&n), motifs::height_of(&copy.name));
        }
        assert!(baked.join("总览.png").is_file() && baked.join("同比例.png").is_file());
    }

    #[test]
    fn library_lists_builtins_with_slots_and_poses() {
        let j = list_json();
        assert!(j.contains("\"name\":\"毛驴\""));
        assert!(j.contains("\"walk\""));
        assert!(j.contains("\"saddle\""));
        assert!(trace_options(Some(4), Some("character"), Some("left"), Some(false)).is_ok());
        assert!(trace_options(None, Some("animal"), None, None).is_err());
        assert!(trace_options(None, Some("human"), None, None).is_ok_and(|o| o.human), "class=human 绑定人体骨架");
    }
}
