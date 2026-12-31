//! inkforge studio：本地画布服务的接口。
use ink_core::json::{self, J};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};

struct Srv { child: Child, addr: String, dir: std::path::PathBuf }
impl Drop for Srv { fn drop(&mut self) { let _ = self.child.kill(); let _ = self.child.wait(); let _ = std::fs::remove_dir_all(&self.dir); } }

fn spawn(dir: &std::path::Path, ep: &str) -> Srv {
    let mut child = Command::new(env!("CARGO_BIN_EXE_inkforge")).args(["studio", "--port", "0", "--no-open"])
        .env("INKFORGE_OUT", dir).env("INKFORGE_MOTIF_DIR", dir.join("lib")).env_remove("INKFORGE_MOTIF_SAVE").env("INKFORGE_ENDPOINT", ep).env_remove("INKFORGE_MODEL")
        .stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    let mut srv = Srv { child, addr: String::new(), dir: dir.to_path_buf() };
    while out.read_line(&mut line).unwrap() > 0 {
        if let Some(a) = line.split("http://").nth(1) { srv.addr = a.trim().trim_end_matches('/').into(); return srv; }
    }
    panic!("服务没有启动：{}", line);
}

fn start(n: &str) -> Srv { start_ep(n, "http://127.0.0.1:9/v1/chat/completions") }
fn start_ep(n: &str, ep: &str) -> Srv {
    let dir = std::env::temp_dir().join(format!("inkforge-studio-{}-{}", n, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    spawn(&dir, ep)
}
fn raw(s: &Srv, req: &str) -> (u16, String) {
    let (c, _, b) = rawb(s, req);
    (c, String::from_utf8_lossy(&b).into())
}
fn rawb(s: &Srv, req: &str) -> (u16, String, Vec<u8>) {
    let mut c = TcpStream::connect(&s.addr).unwrap();
    c.write_all(req.as_bytes()).unwrap();
    let mut buf = vec![];
    c.read_to_end(&mut buf).unwrap();
    let i = buf.windows(4).position(|w| w == b"\r\n\r\n").expect("响应没有头");
    let head = String::from_utf8_lossy(&buf[..i]);
    let code = head[9..12].parse().unwrap();
    let ty = head.lines().find(|l| l.to_lowercase().starts_with("content-type:")).unwrap_or("").to_string();
    (code, ty, buf[i + 4..].to_vec())
}
fn get(s: &Srv, p: &str) -> (u16, String) { raw(s, &format!("GET {} HTTP/1.1\r\nHost: {}\r\n\r\n", p, s.addr)) }
fn getb(s: &Srv, p: &str) -> (u16, String, Vec<u8>) { rawb(s, &format!("GET {} HTTP/1.1\r\nHost: {}\r\n\r\n", p, s.addr)) }
fn post(s: &Srv, p: &str, body: &str) -> (u16, J) {
    let (c, b) = raw(s, &format!("POST {} HTTP/1.1\r\nHost: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}", p, s.addr, body.len(), body));
    (c, json::parse(&b).unwrap_or_else(|e| panic!("{} {}", e, b)))
}
fn st<'a>(j: &'a J, k: &str) -> &'a str { j.get(k).and_then(|x| x.str()).unwrap_or_else(|| panic!("缺 {}", k)) }
fn arr<'a>(j: &'a J, k: &str) -> &'a [J] { j.get(k).and_then(|x| x.arr()).unwrap_or_else(|| panic!("缺 {}", k)) }

const INK: &str = include_str!("../../../examples/draft/meadow.ink.json");

#[test]
fn draw_label_and_generate() {
    let s = start("flow");
    assert!(s.addr.starts_with("127.0.0.1:"));
    let (c, page) = get(&s, "/");
    assert!(c == 200 && page.contains("<canvas"));
    let info = json::parse(&get(&s, "/api/info").1).unwrap();
    assert!(arr(&info, "motifs").iter().any(|m| st(m, "name") == "毛驴"));
    assert_eq!(arr(&info, "samples").len(), 3);
    assert_eq!(info.get("model").unwrap().get("ready").unwrap().bool(), Some(false));

    let (c, d) = post(&s, "/api/draft", &format!(r#"{{"ink":{}}}"#, INK));
    assert_eq!(c, 200);
    assert_eq!(arr(&d, "groups").len(), 4);
    assert_eq!(arr(&arr(&d, "groups")[0], "strokes"), &(2..6).map(|i| J::Num(i as f64)).collect::<Vec<_>>()[..]);

    let body = format!(r#"{{"ink":{},"intent":"右边是一座山","labels":[{{"strokes":[2,3,4,5],"value":"兔子"}}]}}"#, INK);
    let (c, r) = post(&s, "/api/refine", &body);
    assert_eq!(c, 200, "{}", r.dump().chars().take(300).collect::<String>());
    assert_eq!(r.get("ok").unwrap().bool(), Some(true));
    assert!(st(&r, "svg").contains("<svg") && !st(&r, "dxf").is_empty());
    let o = arr(&r, "objects").iter().find(|o| st(o, "name") == "兔子").expect("兔子");
    assert_eq!(st(o, "how"), "place");
    assert_eq!(o.get("pinned").unwrap().bool(), Some(true));
    // 两次生成各存一处，且留有原始笔迹和标注
    let (_, r2) = post(&s, "/api/refine", &body);
    assert_ne!(st(&r, "dir"), st(&r2, "dir"));
    for f in ["ink.json", "request.json", "plan.json", "refined.png"] { assert!(std::path::Path::new(st(&r, "dir")).join(f).exists(), "{}", f); }
    // 标注过的笔画都没了就略过
    let (c, r) = post(&s, "/api/refine", &format!(r#"{{"ink":{},"offline":true,"labels":[{{"strokes":[99],"value":"兔子"}}]}}"#, INK));
    assert_eq!((c, arr(&r, "objects").iter().any(|o| st(o, "name") == "兔子")), (200, false));
}

#[test]
fn rejects_bad_and_foreign_requests() {
    let s = start("bad");
    assert_eq!(get(&s, "/../Cargo.toml").0, 404);
    let (c, e) = post(&s, "/api/draft", r#"{"ink":{"strokes":[]}}"#);
    assert!(c == 400 && st(&e, "error").contains("笔画"));
    let (c, e) = post(&s, "/api/refine", &format!(r#"{{"ink":{},"offline":true,"labels":[{{"strokes":[2],"value":"不存在的东西"}}]}}"#, INK));
    assert!(c == 400 && st(&e, "error").contains("不存在的东西"), "{}", e.dump());
    assert_eq!(raw(&s, "GET / HTTP/1.1\r\nHost: evil.example\r\n\r\n").0, 403);
    assert_eq!(raw(&s, &format!("POST /api/draft HTTP/1.1\r\nHost: {}\r\nOrigin: http://evil.example\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n{{}}", s.addr)).0, 403);
    assert_eq!(raw(&s, &format!("POST /api/draft HTTP/1.1\r\nHost: {}\r\nContent-Type: text/plain\r\nContent-Length: 2\r\n\r\n{{}}", s.addr)).0, 415);
    assert_eq!(raw(&s, &format!("POST /api/draft HTTP/1.1\r\nHost: {}\r\nContent-Type: application/json\r\nContent-Length: 999999999\r\n\r\n", s.addr)).0, 413);
    assert_eq!(get(&s, "/").0, 200);
}

fn b64(v: &[u8]) -> String {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut o = String::new();
    for c in v.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 { o.push(if i <= c.len() { T[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' }); }
    }
    o
}

#[test]
fn photo_becomes_reusable_motif() {
    let s = start("photo");
    let n = 120;
    let mut px = vec![];
    for y in 0..n { for x in 0..n {
        px.extend(if (30..90).contains(&x) && (20..100).contains(&y) { if y < 50 { [40, 80, 200, 255] } else { [220, 60, 40, 255] } } else { [235, 235, 230, 255] });
    } }
    let (c, cut) = post(&s, "/api/photo/cut", &format!(r#"{{"w":120,"h":120,"mode":"plain","rgba":"{}"}}"#, b64(&px)));
    assert_eq!(c, 200, "{}", cut.dump().chars().take(200).collect::<String>());
    assert_eq!((st(&cut, "source"), arr(&cut, "subjects").len()), ("plain", 1));
    let id = st(&cut, "id");
    let (c, b) = post(&s, "/api/photo/build", &format!(r#"{{"id":"{}","colors":3,"simplify":0.5}}"#, id));
    assert_eq!(c, 200, "{}", b.dump());
    assert_eq!(arr(&b, "colors").len(), 2);
    assert!(st(&b, "svg").contains("<svg"));
    assert!(!s.dir.join("lib").exists(), "预览不落盘");

    let save = |name: &str, more: &str| post(&s, "/api/photo/save", &format!(r##"{{"draft":"{}","name":"{}","class":"prop","faces":"right","height":0.8,"palette":{{"primary":"#11aa55"}}{}}}"##, st(&b, "draft"), name, more));
    assert_eq!(save("毛驴", "").0, 409, "不能顶替已有模板");
    assert_eq!(save("箱", "").0, 400, "单字名容易误匹配");
    assert_eq!(save("keep", "").0, 400);
    assert_eq!(save("测试(箱)", "").0, 400);
    assert_eq!(save("测试木箱", r#","aliases":["毛驴"]"#).0, 409, "别名也不能抢已有模板");
    let (c, r) = save("测试木箱", r#","aliases":["红蓝箱"]"#);
    assert_eq!(c, 200, "{}", r.dump());
    assert_eq!(save("测试木箱", "").0, 409);
    let file = std::fs::read_to_string(st(&r, "path")).unwrap().to_lowercase();
    assert!(file.contains("#11aa55") && file.contains("红蓝箱"));
    assert!(get(&s, "/api/info").1.contains("测试木箱") && !get(&s, "/api/info").1.contains("preview"));

    let (c, m) = post(&s, "/api/motif", r#"{"label":"测试木箱(mirror=1, primary=#ff00ff)"}"#);
    assert_eq!(c, 200, "{}", m.dump());
    assert!(st(&m, "svg").to_lowercase().contains("#ff00ff"));
    let (c, r) = post(&s, "/api/refine", &format!(r#"{{"ink":{},"offline":true,"labels":[{{"strokes":[2,3,4,5],"value":"测试木箱(mirror=1, rotate=15)"}}]}}"#, INK));
    assert_eq!(c, 200);
    assert_eq!(r.get("ok").unwrap().bool(), Some(true), "{}", st(&r, "report"));
    assert!(arr(&r, "objects").iter().any(|o| st(o, "motif").contains("测试木箱")), "{}", st(&r, "report"));

    // 手动把蒙版擦空要报清楚的错
    assert_eq!(post(&s, "/api/photo/build", &format!(r#"{{"id":"{}","mask":"{}"}}"#, id, b64(&vec![0; n * n]))).0, 400);
    assert_eq!(post(&s, "/api/photo/cut", r#"{"w":99999,"h":99999,"rgba":"AAAA"}"#).0, 400);
    assert_eq!(post(&s, "/api/photo/build", r#"{"id":"nope"}"#).0, 410);
}

#[test]
fn refine_png_is_the_kernel_file() {
    let s = start("png");
    let (c, r) = post(&s, "/api/refine", &format!(r#"{{"ink":{},"offline":true,"intent":"草地"}}"#, INK));
    assert_eq!(c, 200, "{}", r.dump().chars().take(200).collect::<String>());
    let dir = st(&r, "dir");
    let disk = std::fs::read(std::path::Path::new(dir).join("refined.png")).unwrap();
    assert!(disk.starts_with(b"\x89PNG"), "内核应写出 PNG");
    let q = dir.replace(' ', "%20");
    let (c, ty, body) = getb(&s, &format!("/api/refine.png?dir={}", q));
    assert_eq!(c, 200, "{}", String::from_utf8_lossy(&body));
    assert!(ty.to_lowercase().contains("image/png"), "{}", ty);
    assert_eq!(body, disk, "下载的 PNG 必须和内核 refined.png 逐字节相同");
    assert_eq!(getb(&s, "/api/refine.png?dir=/etc").0, 403);
    assert_eq!(getb(&s, &format!("/api/refine.png?dir={}/../Cargo.toml", q)).0, 403);
}

#[test]
fn user_motif_can_be_renamed_and_deleted() {
    let s = start("motif-edit");
    let n = 120;
    let mut px = vec![];
    for y in 0..n { for x in 0..n {
        px.extend(if (30..90).contains(&x) && (20..100).contains(&y) { [40, 80, 200, 255] } else { [235, 235, 230, 255] });
    } }
    let (_, cut) = post(&s, "/api/photo/cut", &format!(r#"{{"w":120,"h":120,"mode":"plain","rgba":"{}"}}"#, b64(&px)));
    let (_, b) = post(&s, "/api/photo/build", &format!(r#"{{"id":"{}","colors":3,"simplify":0.5}}"#, st(&cut, "id")));
    let (c, r) = post(&s, "/api/photo/save", &format!(r#"{{"draft":"{}","name":"测试木箱","class":"prop","faces":"right"}}"#, st(&b, "draft")));
    assert_eq!(c, 200, "{}", r.dump());
    assert_eq!(post(&s, "/api/photo/rename", r#"{"name":"毛驴","to":"我的毛驴"}"#).0, 403, "内置模板不能改名");
    assert_eq!(post(&s, "/api/photo/drop", r#"{"name":"毛驴"}"#).0, 403, "内置模板不能删除");
    assert_eq!(post(&s, "/api/photo/rename", r#"{"name":"测试木箱","to":"毛驴"}"#).0, 409);
    let (c, r) = post(&s, "/api/photo/rename", r#"{"name":"测试木箱","to":"测试木匣"}"#);
    assert_eq!(c, 200, "{}", r.dump());
    assert!(!get(&s, "/api/info").1.contains("测试木箱") && get(&s, "/api/info").1.contains("测试木匣"));
    assert_eq!(post(&s, "/api/motif", r#"{"label":"测试木匣"}"#).0, 200);
    assert_eq!(post(&s, "/api/motif", r#"{"label":"测试木箱"}"#).0, 404);
    assert!(!s.dir.join("lib").join("测试木箱.json").exists() && s.dir.join("lib").join("测试木匣.json").exists());
    let (c, r) = post(&s, "/api/photo/drop", r#"{"name":"测试木匣"}"#);
    assert_eq!(c, 200, "{}", r.dump());
    assert!(!get(&s, "/api/info").1.contains("测试木匣"));
    assert_eq!(post(&s, "/api/motif", r#"{"label":"测试木匣"}"#).0, 404);
    assert!(!s.dir.join("lib").join("测试木匣.json").exists());
}

fn hang() -> (String, std::sync::Arc<std::sync::atomic::AtomicBool>) {
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, Ordering};
    let hit = std::sync::Arc::new(AtomicBool::new(false));
    let flag = hit.clone();
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/v1/chat/completions", l.local_addr().unwrap());
    std::thread::spawn(move || for c in l.incoming() {
        let mut c = c.unwrap();
        let mut r = BufReader::new(c.try_clone().unwrap());
        let (mut line, mut len) = (String::new(), 0);
        r.read_line(&mut line).unwrap();
        let models = line.starts_with("GET");
        loop { let mut h = String::new(); r.read_line(&mut h).unwrap(); if h.trim().is_empty() { break; }
            if let Some(v) = h.to_lowercase().strip_prefix("content-length:") { len = v.trim().parse().unwrap(); } if h.contains("100-continue") { let _ = c.write_all(b"HTTP/1.1 100 Continue\r\n\r\n"); } }
        let mut b = vec![0; len]; let _ = r.read_exact(&mut b);
        if !models { flag.store(true, Ordering::SeqCst); std::thread::sleep(std::time::Duration::from_secs(30)); }
        let out = if models { r#"{"data":[{"id":"fake"}]}"# } else { r#"{"choices":[{"message":{"content":"{}"}}]}"# };
        let _ = write!(c, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", out.len(), out);
    });
    (url, hit)
}

#[test]
fn generate_can_be_cancelled() {
    let (ep, hit) = hang();
    let s = start_ep("cancel", &ep);
    let body = format!(r#"{{"ink":{},"intent":"草地"}}"#, INK);
    let addr = s.addr.clone();
    let t = std::thread::spawn(move || {
        let mut c = TcpStream::connect(&addr).unwrap();
        let req = format!("POST /api/refine HTTP/1.1\r\nHost: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}", addr, body.len(), body);
        c.write_all(req.as_bytes()).unwrap();
        let mut r = String::new();
        let _ = c.read_to_string(&mut r);
        r
    });
    let t0 = std::time::Instant::now();
    while !hit.load(std::sync::atomic::Ordering::SeqCst) {
        assert!(t0.elapsed() < std::time::Duration::from_secs(8), "模型请求没有发出");
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    let (c, r) = post(&s, "/api/refine/cancel", "{}");
    assert_eq!(c, 200, "{}", r.dump());
    let resp = t.join().unwrap();
    assert!(t0.elapsed() < std::time::Duration::from_secs(8), "取消后生成没有及时停下：{}", t0.elapsed().as_secs());
    assert!(resp.contains("已取消") || resp.contains("409"), "{}", resp.chars().take(200).collect::<String>());
    let (c, r) = post(&s, "/api/refine", &format!(r#"{{"ink":{},"offline":true,"intent":"草地"}}"#, INK));
    assert_eq!(c, 200, "取消后应能马上再生成：{}", r.dump().chars().take(200).collect::<String>());
}
