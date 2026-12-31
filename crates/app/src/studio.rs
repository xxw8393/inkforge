//! studio：本地画布服务，画完直接出图。只监听 127.0.0.1。

use crate::refine;
use draft::{Draft, Opts};
use ink_core::json::{self, J};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const PAGE: &str = include_str!("studio.html");
const PHOTO_JS: &str = include_str!("studio_photo.js");
const MAX_BODY: usize = 8 << 20;
const MAX_CUT: usize = 12 << 20;
const MAX_STROKES: usize = 300;
const USAGE: &str = "用法: inkforge studio [--port 8737] [--no-open]";

const SAMPLES: [(&str, &str, &str); 3] = [
    ("草地", "阿里巴巴在左边，旁边一头低头吃草的毛驴，右边远处是一座山", include_str!("../../../examples/draft/meadow.ink.json")),
    ("安装板", "一块安装板，板宽150mm，左右两个大孔直径25mm、等高等径且左右对称，中间小孔居中，左下是一个槽", include_str!("../../../examples/draft/plate.ink.json")),
    ("平台", "阿里巴巴站在带两个孔的钢平台上，指着右边的宝箱，平台保持精确几何，两个孔对齐", include_str!("../../../examples/draft/platform.ink.json")),
];

struct App { out: String, port: u16, busy: Mutex<()> }

fn obj(kv: Vec<(&str, J)>) -> J { J::Obj(kv.into_iter().map(|(k, v)| (k.to_string(), v)).collect()) }
fn s(x: &str) -> J { J::Str(x.into()) }
fn arr<'a>(j: &'a J, k: &str) -> &'a [J] { j.get(k).and_then(|x| x.arr()).unwrap_or(&[]) }
fn text<'a>(j: &'a J, k: &str) -> &'a str { j.get(k).and_then(|x| x.str()).unwrap_or("") }
fn ids(v: &[u64]) -> J { J::Arr(v.iter().map(|&i| J::Num(i as f64)).collect()) }
fn bbox(b: [f64; 4]) -> J { J::Arr(b.iter().map(|&x| J::Num((x * 10.0).round() / 10.0)).collect()) }
fn list(v: &[String]) -> J { J::Arr(v.iter().map(|x| s(x)).collect()) }

fn class_name(m: &str) -> &'static str {
    use motifs::Class::*;
    match motifs::class(m) { Some(Character) => "角色", Some(Prop) => "物品", Some(Terrain) => "地形", Some(Floating) => "空中", Some(Diagram) => "图表", None => "其他" }
}

fn info() -> J {
    let p = providers::http::CurlProvider::default();
    let ms = motifs::library().into_iter().filter(|m| !m.name.starts_with("__inkforge_preview_")).map(|m| obj(vec![("name", s(&m.name)), ("class", s(class_name(&m.name))), ("mine", J::Bool(crate::library::is_mine(&m.name)))])).collect();
    let samples = SAMPLES.iter().map(|(n, i, ink)| obj(vec![("name", s(n)), ("intent", s(i)), ("ink", json::parse(ink).unwrap_or(J::Null))])).collect();
    obj(vec![("motifs", J::Arr(ms)), ("samples", J::Arr(samples)),
        ("model", obj(vec![("ready", J::Bool(p.ready())), ("name", s(&p.model)), ("backend", s(p.backend))]))])
}

fn read_draft(req: &J) -> Result<(Draft, String), String> {
    let ink = req.get("ink").ok_or("缺 ink")?;
    let n = arr(ink, "strokes").len();
    if n > MAX_STROKES { return Err(format!("已有 {} 笔，最多 {} 笔，请精简", n, MAX_STROKES)); }
    let t = ink.dump();
    Ok((Draft::parse(&t)?, t))
}

fn strokes_of(d: &Draft, v: &[usize]) -> Vec<u64> {
    let mut o: Vec<u64> = v.iter().flat_map(|&i| d.prims[i].sources.clone()).collect();
    o.sort();
    o
}

fn draft_json(d: &Draft) -> J {
    J::Arr(d.groups.iter().map(|g| obj(vec![
        ("id", s(&g.id)), ("bbox", bbox(g.bbox)), ("strokes", ids(&strokes_of(d, &g.prims))),
        ("parts", J::Arr(g.prims.iter().map(|&i| { let p = &d.prims[i];
            obj(vec![("id", s(&p.id)), ("kind", s(p.fit.shape.kind())), ("bbox", bbox(p.bbox)), ("strokes", ids(&p.sources))]) }).collect())),
    ])).collect())
}

/// 一组图元 → 尽可能短的引用
fn refs(d: &Draft, v: &[usize]) -> String {
    let mut out = vec![];
    for g in &d.groups {
        if g.prims.iter().all(|i| v.contains(i)) { out.push(g.id.clone()); }
        else { out.extend(g.prims.iter().filter(|i| v.contains(i)).map(|&i| d.prims[i].id.clone())); }
    }
    out.join("+")
}

/// 标注跟着笔画走，增删笔画导致重新编号也不串
fn pins(d: &Draft, req: &J) -> Vec<(String, String)> {
    let mut taken = vec![];
    let mut out = vec![];
    for l in arr(req, "labels").iter().rev() {
        let val = text(l, "value").trim();
        let src: Vec<u64> = arr(l, "strokes").iter().filter_map(|x| x.num()).map(|x| x as u64).collect();
        let v: Vec<usize> = (0..d.prims.len()).filter(|i| !taken.contains(i) && d.prims[*i].sources.iter().any(|x| src.contains(x))).collect();
        if v.is_empty() || val.is_empty() { continue; }
        out.push((refs(d, &v), val.to_string()));
        taken.extend(v);
    }
    out.reverse();
    out
}

fn objects(d: &Draft, o: &draft::Outcome, ok: bool) -> J {
    let Ok(plan) = json::parse(&o.plan) else { return J::Arr(vec![]) };
    J::Arr(arr(&plan, "items").iter().filter_map(|it| {
        let mut v: Vec<usize> = vec![];
        for r in arr(it, "use").iter().filter_map(|x| x.str()) { for i in d.select(r).ok()? { if !v.contains(&i) { v.push(i); } } }
        let name = text(it, "name");
        let shown = o.doc.object_by_name(name).map(|id| { let b = commands::compose::visual_bbox(&o.doc.objects[&id].element); [b.min_x, b.min_y, b.max_x, b.max_y] });
        let motif = o.doc.object_by_name(name).and_then(|id| match &o.doc.objects[&id].element { ink_core::Element::SemanticInstance { label, .. } => Some(label.clone()), _ => None });
        Some(obj(vec![("name", s(name)), ("how", s(if ok { text(it, "as") } else { "keep" })), ("motif", s(motif.as_deref().unwrap_or(""))),
            ("pinned", J::Bool(it.get("pinned").and_then(|x| x.bool()) == Some(true))),
            ("strokes", ids(&strokes_of(d, &v))), ("bbox", bbox(shown.unwrap_or(d.bounds(&v)))), ("seed", bbox(d.bounds(&v)))]))
    }).collect())
}

fn run_dir(out: &str) -> Result<String, String> {
    let base = format!("{}/studio", out);
    std::fs::create_dir_all(&base).map_err(|e| e.to_string())?;
    let t = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let mut k = 0;
    loop {
        let dir = if k == 0 { format!("{}/{}", base, t) } else { format!("{}/{}-{}", base, t, k) };
        match std::fs::create_dir(&dir) { Ok(()) => return Ok(dir), Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => k += 1, Err(e) => return Err(e.to_string()) }
    }
}

fn generate(app: &App, req: &J) -> Result<J, (u16, String)> {
    let bad = |e: String| (400, e);
    let (d, ink) = read_draft(req).map_err(bad)?;
    let opts = Opts { intent: text(req, "intent").trim().chars().take(2000).collect(), pins: pins(&d, req) };
    let local = req.get("offline").and_then(|x| x.bool()) == Some(true);
    let _guard = app.busy.try_lock().or_else(|e| match e { std::sync::TryLockError::Poisoned(p) => Ok(p.into_inner()), _ => Err((409, "上一张图还在生成，请稍候".to_string())) })?;
    providers::http::begin_refine();
    let r = if local { refine::offline(&d, &opts, vec![]) } else { refine::auto(&d, &opts) }.map_err(|e| if e.contains("已取消") { (409, e) } else { bad(e) })?;
    if providers::http::refine_cancelled() { return Err((409, "已取消".into())); }
    let io = |e: String| (500, format!("写出失败：{}", e));
    let dir = run_dir(&app.out).map_err(io)?;
    refine::write(&d, &opts, &r, &dir).map_err(io)?;
    let meta = obj(vec![("intent", s(&opts.intent)), ("offline", J::Bool(local)), ("ok", J::Bool(r.ok)),
        ("labels", J::Arr(opts.pins.iter().map(|(k, v)| obj(vec![("ref", s(k)), ("value", s(v))])).collect()))]);
    std::fs::write(format!("{}/ink.json", dir), ink).map_err(|e| io(e.to_string()))?;
    std::fs::write(format!("{}/request.json", dir), meta.dump()).map_err(|e| io(e.to_string()))?;
    if r.ok { crate::library::save_changed(crate::library::save_dir().as_deref(), &[], &r.out.doc.motif_defs); }
    let c = &r.out.check;
    let src = if r.log.iter().any(|l| l.contains("本地解释器")) { "local" } else { "model" };
    let mut why = c.failures.clone();
    if !r.ok && why.is_empty() { why = r.log.iter().rev().find(|l| l.contains("拒绝") || l.contains("不合格") || l.contains("失败")).cloned().into_iter().collect(); }
    Ok(obj(vec![("ok", J::Bool(r.ok)), ("source", s(src)), ("score", J::Num(c.score)), ("failures", list(&why)), ("warnings", list(&c.warnings)),
        ("unmentioned", J::Num(c.unmentioned.len() as f64)), ("log", list(&r.log)),
        ("svg", s(&exporters::svg(&r.out.doc))), ("dxf", s(&exporters::dxf(&r.out.doc))),
        ("objects", objects(&d, &r.out, r.ok)), ("groups", draft_json(&d)), ("report", s(&refine::report(&d, &opts, &r))), ("dir", s(&dir))]))
}

struct Req { method: String, path: String, query: String, headers: Vec<(String, String)>, body: Vec<u8> }
impl Req { fn h(&self, k: &str) -> Option<&str> { self.headers.iter().find(|h| h.0 == k).map(|h| h.1.as_str()) } }
type Resp = (u16, &'static str, Vec<u8>);

fn fail(c: u16, e: &str) -> Resp { (c, "application/json", obj(vec![("error", s(e))]).dump().into_bytes()) }
fn data(j: J) -> Resp { (200, "application/json", j.dump().into_bytes()) }
fn png(b: Vec<u8>) -> Resp { (200, "image/png", b) }

fn qget(q: &str, key: &str) -> String {
    for p in q.split('&') {
        let (k, v) = p.split_once('=').unwrap_or((p, ""));
        if k == key { return urldecode(v); }
    }
    String::new()
}
fn urldecode(s: &str) -> String {
    let b = s.as_bytes();
    let mut o = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let h = |c: u8| (c as char).to_digit(16);
            if let (Some(a), Some(c)) = (h(b[i + 1]), h(b[i + 2])) { o.push((a * 16 + c) as u8); i += 3; continue; }
        }
        o.push(if b[i] == b'+' { b' ' } else { b[i] });
        i += 1;
    }
    String::from_utf8_lossy(&o).into_owned()
}
fn under(root: &std::path::Path, p: &std::path::Path) -> bool {
    let (Ok(r), Ok(c)) = (root.canonicalize(), p.canonicalize()) else { return false };
    c.starts_with(&r)
}
fn refine_png(app: &App, dir: &str) -> Resp {
    if dir.is_empty() { return fail(400, "缺 dir"); }
    let root = std::path::Path::new(&app.out).join("studio");
    let p = std::path::Path::new(dir);
    if !under(&root, p) { return fail(403, "只能下载这次画布生成的图"); }
    match std::fs::read(p.join("refined.png")) { Ok(b) => png(b), Err(_) => fail(404, "没有这张图") }
}

fn read_req(c: &TcpStream, port: u16) -> Result<Req, Resp> {
    let bad = || fail(400, "请求格式不对");
    let mut r = BufReader::new(c.take((MAX_CUT + 16384 + 1) as u64));
    let mut lines = vec![];
    let mut used = 0;
    loop {
        let mut l = String::new();
        let n = (&mut r).take(8192).read_line(&mut l).map_err(|_| bad())?;
        used += n;
        if n == 0 || used > 16384 || !l.ends_with('\n') { return Err(bad()); }
        let l = l.trim_end().to_string();
        if l.is_empty() { break; }
        lines.push(l);
    }
    let mut first = lines.first().ok_or_else(bad)?.split(' ');
    let method = first.next().unwrap_or("").to_string();
    let rawp = first.next().ok_or_else(bad)?;
    let (path, query) = rawp.split_once('?').map(|(p, q)| (p.to_string(), q.to_string())).unwrap_or((rawp.to_string(), String::new()));
    let headers = lines[1..].iter().filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim().to_lowercase(), v.trim().to_string())).collect();
    let mut q = Req { method, path, query, headers, body: vec![] };
    // 挡住其他网页跨站调用和 DNS 重绑定
    let own = [format!("127.0.0.1:{}", port), format!("localhost:{}", port)];
    if !q.h("host").is_some_and(|h| own.iter().any(|o| o == h)) { return Err(fail(403, "只接受本机访问")); }
    if q.h("origin").is_some_and(|h| !own.iter().any(|o| h == format!("http://{}", o))) { return Err(fail(403, "拒绝来自其他页面的请求")); }
    if q.method == "POST" {
        if !q.h("content-type").is_some_and(|t| t.starts_with("application/json")) { return Err(fail(415, "需要 application/json")); }
        let n: usize = q.h("content-length").and_then(|x| x.parse().ok()).ok_or_else(bad)?;
        if n > if q.path == "/api/part/cut" || q.path == "/api/part/src" { MAX_CUT } else { MAX_BODY } { return Err(fail(413, "内容太大")); }
        q.body = vec![0; n];
        r.read_exact(&mut q.body).map_err(|_| bad())?;
    }
    Ok(q)
}

fn route(app: &App, q: &Req) -> Resp {
    crate::part::bind_out(&app.out);
    if q.method == "GET" {
        return match q.path.as_str() {
            "/" => (200, "text/html", PAGE.replacen("//@@PHOTO@@", PHOTO_JS, 1).into_bytes()),
            "/api/info" => data(info()),
            "/part" | "/views" => (200, "text/html", crate::part::PAGE.replacen("//@@JS@@", crate::part::JS, 1).into_bytes()),
            "/api/part/info" => data(crate::part::info(&app.out)),
            "/api/refine.png" => refine_png(app, &qget(&q.query, "dir")),
            "/api/part/shot.png" => match crate::part::shot_png_of(&qget(&q.query, "id")) { Ok(b) => png(b), Err((c, e)) => fail(c, &e) },
            "/api/part/src.png" => match crate::part::src_png() { Ok(b) => png(b), Err((c, e)) => fail(c, &e) },
            _ => fail(404, "没有这个地址"),
        };
    }
    if q.method != "POST" || !matches!(q.path.as_str(), "/api/draft" | "/api/refine" | "/api/refine/cancel" | "/api/motif" | "/api/photo/cut" | "/api/photo/build" | "/api/photo/save" | "/api/photo/drop" | "/api/photo/rename") && !crate::part::known(&q.path) { return fail(404, "没有这个地址"); }
    let req = match std::str::from_utf8(&q.body).map_err(|e| e.to_string()).and_then(json::parse) { Ok(j) => j, Err(e) => return fail(400, &e) };
    if q.path == "/api/refine/cancel" { providers::http::cancel_refine(); return data(obj(vec![("ok", J::Bool(true))])); }
    let r = if let Some(r) = crate::photo::route(&q.path, &req).or_else(|| crate::part::route(&q.path, &app.out, &req)) { r }
        else if q.path == "/api/draft" { read_draft(&req).map(|(d, _)| obj(vec![("groups", draft_json(&d)), ("dropped", ids(&d.dropped))])).map_err(|e| (400, e)) }
        else { generate(app, &req) };
    match r { Ok(j) => data(j), Err((c, e)) => fail(c, &e) }
}

fn handle(app: &App, mut c: TcpStream) {
    let _ = c.set_read_timeout(Some(Duration::from_secs(15)));
    let _ = c.set_write_timeout(Some(Duration::from_secs(60)));
    let (code, ty, body) = match read_req(&c, app.port) {
        Err(r) => r,
        Ok(q) => std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| route(app, &q))).unwrap_or_else(|_| fail(500, "处理时出错，换一种输入再试")),
    };
    let head = format!("HTTP/1.1 {} {}\r\nContent-Type: {}; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nX-Frame-Options: DENY\r\nContent-Security-Policy: default-src 'self'; img-src 'self' blob: data:; style-src 'unsafe-inline'; script-src 'unsafe-inline'; frame-ancestors 'none'\r\nConnection: close\r\n\r\n",
        code, if code == 200 { "OK" } else { "Error" }, ty, body.len());
    let _ = c.write_all(head.as_bytes()).and_then(|_| c.write_all(&body));
}

pub fn run(args: &[String], out: &str) -> Result<(), String> {
    let (mut port, mut open) = (None, true);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--port" => port = Some(it.next().and_then(|p| p.parse::<u16>().ok()).ok_or(USAGE)?),
            "--no-open" => open = false,
            _ => return Err(USAGE.into()),
        }
    }
    let l = match port {
        Some(p) => TcpListener::bind(("127.0.0.1", p)),
        None => TcpListener::bind(("127.0.0.1", 8737)).or_else(|_| TcpListener::bind(("127.0.0.1", 0))),
    }.map_err(|e| format!("无法监听端口：{}", e))?;
    let port = l.local_addr().map_err(|e| e.to_string())?.port();
    crate::part::bind_out(out);
    let app = Arc::new(App { out: out.into(), port, busy: Mutex::new(()) });
    let url = format!("http://127.0.0.1:{}/", port);
    println!("结果保存在 {}/studio，按 Ctrl-C 停止\n画布地址：{}", out, url);
    let _ = std::io::stdout().flush();
    if open {
        let cmd = if cfg!(target_os = "macos") { "open" } else if cfg!(windows) { "explorer" } else { "xdg-open" };
        let _ = std::process::Command::new(cmd).arg(&url).spawn();
    }
    for c in l.incoming().flatten() {
        let app = app.clone();
        std::thread::spawn(move || handle(&app, c));
    }
    Ok(())
}
