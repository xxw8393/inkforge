//! 零件工作台接口。
use ink_core::json::{self, J};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};

struct Srv { child: Child, addr: String, dir: std::path::PathBuf, wipe: bool }
impl Drop for Srv { fn drop(&mut self) { let _ = self.child.kill(); let _ = self.child.wait(); if self.wipe { let _ = std::fs::remove_dir_all(&self.dir); } } }

fn spawn(dir: &std::path::Path, ep: &str) -> Srv {
    let mut child = Command::new(env!("CARGO_BIN_EXE_inkforge")).args(["studio", "--port", "0", "--no-open"])
        .env("INKFORGE_OUT", dir).env("INKFORGE_MOTIF_DIR", dir.join("lib")).env_remove("INKFORGE_MOTIF_SAVE").env("INKFORGE_ENDPOINT", ep).env_remove("INKFORGE_MODEL")
        .stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    let mut srv = Srv { child, addr: String::new(), dir: dir.to_path_buf(), wipe: true };
    while out.read_line(&mut line).unwrap() > 0 {
        if let Some(a) = line.split("http://").nth(1) { srv.addr = a.trim().trim_end_matches('/').into(); return srv; }
    }
    panic!("服务没有启动：{}", line);
}

fn start(n: &str, ep: &str) -> Srv {
    let dir = std::env::temp_dir().join(format!("inkforge-studio-{}-{}", n, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    spawn(&dir, ep)
}
fn bounce(s: &mut Srv, ep: &str) {
    let _ = s.child.kill();
    let _ = s.child.wait();
    s.wipe = false;
    let dir = s.dir.clone();
    *s = spawn(&dir, ep);
}

fn raw(s: &Srv, req: &str) -> (u16, String) {
    let (c, b) = rawb(s, req);
    (c, String::from_utf8_lossy(&b).into())
}
fn rawb(s: &Srv, req: &str) -> (u16, Vec<u8>) {
    let mut c = TcpStream::connect(&s.addr).unwrap();
    c.write_all(req.as_bytes()).unwrap();
    let mut buf = vec![];
    c.read_to_end(&mut buf).unwrap();
    let i = buf.windows(4).position(|w| w == b"\r\n\r\n").expect("响应没有头");
    (String::from_utf8_lossy(&buf[..i])[9..12].parse().unwrap(), buf[i + 4..].to_vec())
}
fn get(s: &Srv, p: &str) -> (u16, String) { raw(s, &format!("GET {} HTTP/1.1\r\nHost: {}\r\n\r\n", p, s.addr)) }
fn getb(s: &Srv, p: &str) -> (u16, Vec<u8>) { rawb(s, &format!("GET {} HTTP/1.1\r\nHost: {}\r\n\r\n", p, s.addr)) }
fn post(s: &Srv, p: &str, body: &str) -> (u16, J) {
    let (c, b) = raw(s, &format!("POST {} HTTP/1.1\r\nHost: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}", p, s.addr, body.len(), body));
    (c, json::parse(&b).unwrap_or_else(|e| panic!("{} {}", e, b)))
}
fn st<'a>(j: &'a J, k: &str) -> &'a str { j.get(k).and_then(|x| x.str()).unwrap_or_else(|| panic!("缺 {}", k)) }
fn arr<'a>(j: &'a J, k: &str) -> &'a [J] { j.get(k).and_then(|x| x.arr()).unwrap_or_else(|| panic!("缺 {}", k)) }
use std::net::TcpListener;

fn b64(v: &[u8]) -> String {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut o = String::new();
    for c in v.chunks(3) { let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 { o.push(if i <= c.len() { T[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' }); } }
    o
}
fn req(p: &J, more: &str) -> String { format!(r#"{{"part":{}{}}}"#, p.dump(), more) }

#[test]
fn sketch_to_stl_without_model() {
    let s = start("p1", "http://127.0.0.1:9/v1/chat/completions");
    let (c, page) = get(&s, "/part");
    assert!(c == 200 && page.contains("<canvas") && !page.contains("//@@"));
    let info = json::parse(&get(&s, "/api/part/info").1).unwrap();
    assert_eq!(arr(&info, "examples").len(), 5);
    let ink = include_str!("../../../examples/draft/plate.ink.json");
    let (c, r) = post(&s, "/api/part/recognize", &format!(r#"{{"ink":{}}}"#, ink));
    assert_eq!(c, 200, "{}", r.dump());
    let p = r.get("part").unwrap().clone();
    assert_eq!(st(p.get("body").unwrap(), "kind"), "plate");
    assert_eq!(post(&s, "/api/part/export", &req(&p, "")).0, 400);
    let (c, r) = post(&s, "/api/part/scale", &req(&p, r#","from":100,"to":150"#));
    assert_eq!(c, 200, "{}", r.dump());
    let p = r.get("part").unwrap().clone();
    let (_, r) = post(&s, "/api/part/build", &req(&p, ""));
    assert!(!st(&r, "pos").is_empty() && arr(&r, "faces").len() == 5 && arr(&r, "faces")[1].get("lateral").unwrap().bool() == Some(true));
    let (c, e) = post(&s, "/api/part/build", r#"{"part":{"body":{"kind":"plate"}}}"#);
    assert!(c == 400 && !st(&e, "error").is_empty());
    let (c, a) = post(&s, "/api/part/assist", &req(&p, ""));
    assert_eq!((c, st(&a, "source")), (200, "rules"));
    assert_eq!(post(&s, "/api/part/assist", &req(&p, r#","ask":"x""#)).0, 503);
    let (c, e) = post(&s, "/api/part/export", &req(&p, ""));
    assert_eq!(c, 200, "{}", e.dump().chars().take(200).collect::<String>());
    for f in ["part.json", "part.stl", "preview.png", "report.md"] { assert!(std::path::Path::new(st(&e, "dir")).join(f).exists(), "{}", f); }

    assert_eq!(post(&s, "/api/part/save", r#"{"part":{"name":"../x","body":{"kind":"plate","w":"10","h":"10","t":"2"}}}"#).0, 400);
    assert_eq!(post(&s, "/api/part/save", &req(&p, r#","name":"我的板""#)).0, 200);
    assert_eq!(post(&s, "/api/part/save", &req(&p, r#","name":"我的板""#)).0, 409);
    let info = json::parse(&get(&s, "/api/part/info").1).unwrap();
    assert_eq!(arr(&info, "templates").len(), 1);

    // 命令行直接出 STL
    let out = s.dir.join("x.stl");
    let o = Command::new(env!("CARGO_BIN_EXE_inkforge")).args(["part", &format!("{}/part.json", st(&e, "dir")), "--out"]).arg(&out).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(std::fs::metadata(out).unwrap().len() > 84);
}

#[test]
fn photo_to_shapes() {
    let s = start("p2", "http://127.0.0.1:9/v1/chat/completions");
    let (w, h) = (200, 150);
    let (mut rgb, mut m) = (vec![], vec![]);
    for y in 0..h { for x in 0..w {
        let body = (40..160).contains(&x) && (35..115).contains(&y);
        let hole = ((x as f64 - 100.0).powi(2) + (y as f64 - 75.0).powi(2)) < 144.0;
        rgb.extend([if body && !hole { 40 } else { 220 }; 3]); m.push(body as u8);
    } }
    let (c, r) = post(&s, "/api/part/cut", &format!(r#"{{"w":{},"h":{},"mode":"plain","rgb":"{}"}}"#, w, h, b64(&rgb)));
    assert_eq!(c, 200);
    let (c, sh) = post(&s, "/api/part/trace", &format!(r#"{{"id":"{}","mask":"{}"}}"#, st(&r, "id"), b64(&m)));
    assert_eq!(c, 200, "{}", sh.dump());
    let shapes = sh.get("shapes").unwrap();
    assert_eq!(arr(shapes, "holes").len(), 1);
    let (c, r) = post(&s, "/api/part/recognize", &format!(r#"{{"shapes":{},"quad":[0,0,200,0,200,150,0,150],"qw":100,"qh":75}}"#, shapes.dump()));
    assert_eq!(c, 200, "{}", r.dump());
    let p = r.get("part").unwrap();
    assert_eq!(p.get("calibrated").unwrap().bool(), Some(true));
    let bw: f64 = st(p.get("body").unwrap(), "w").parse().unwrap();
    assert!((bw - 60.0).abs() < 1.0, "{}", bw);
}

/// 假模型：不收图片，只回固定的建议
fn fake() -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/v1/chat/completions", l.local_addr().unwrap());
    std::thread::spawn(move || for c in l.incoming() {
        let mut c = c.unwrap();
        let mut r = BufReader::new(c.try_clone().unwrap());
        let (mut line, mut len) = (String::new(), 0);
        r.read_line(&mut line).unwrap();
        let models = line.starts_with("GET");
        loop { let mut h = String::new(); r.read_line(&mut h).unwrap(); if h.trim().is_empty() { break; }
            if let Some(v) = h.to_lowercase().strip_prefix("content-length:") { len = v.trim().parse().unwrap(); } if h.contains("100-continue") { c.write_all(b"HTTP/1.1 100 Continue\r\n\r\n").unwrap(); } }
        let mut b = vec![0; len]; r.read_exact(&mut b).unwrap();
        let b = String::from_utf8(b).unwrap();
        let out = if models { r#"{"data":[{"id":"fake"}]}"#.to_string() } else if b.contains("image_url") { r#"{"error":"no vision"}"#.into() } else {
            let content = r#"{"summary":"一块板","ops":[{"op":"set","path":"body.t","v":8,"why":"结实些"},{"op":"set","path":"nope.x","v":1},{"op":"add","f":{"kind":"hole","x":20,"y":25,"spec":"M3"},"why":"示意图"}],"name":"测试板"}"#;
            format!(r#"{{"choices":[{{"message":{{"content":{}}}}}]}}"#, J::Str(content.into()).dump())
        };
        let _ = write!(c, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", out.len(), out);
    });
    url
}

#[test]
fn model_assist_falls_back_to_text() {
    let s = start("p3", &fake());
    let info = json::parse(&get(&s, "/api/part/info").1).unwrap();
    let p = arr(&info, "examples")[0].get("part").unwrap().clone();
    let (c, a) = post(&s, "/api/part/assist", &req(&p, r#","image":"data:image/jpeg;base64,AAAA""#));
    assert_eq!(c, 200, "{}", a.dump());
    assert_eq!(st(&a, "source"), "model");
    assert_eq!(a.get("vision").unwrap().bool(), Some(false));
    assert_eq!((arr(&a, "done").len(), arr(&a, "dropped").len()), (2, 1));
    let q = a.get("part").unwrap();
    assert_eq!(post(&s, "/api/part/export", &req(q, "")).0, 400);
    let (_, q) = post(&s, "/api/part/confirm", &req(q, ""));
    assert_eq!(post(&s, "/api/part/export", &req(q.get("part").unwrap(), "")).0, 200);
}

#[test]
fn photos_with_coin_fuse() {
    let s = start("p4", "http://127.0.0.1:9/v1/chat/completions");
    assert!(get(&s, "/").1.contains("href=\"/views\""));
    let (c, page) = get(&s, "/views");
    assert!(c == 200 && page.contains("vGrid") && !page.contains("//@@"));
    let (w, h) = (320, 240);
    // 2 像素 = 1 毫米，硬币直径 25
    let shot = |ph: i32| {
        let mut rgb = vec![];
        for y in 0..h { for x in 0..w {
            let body = (30..150).contains(&x) && (60..60 + ph).contains(&y);
            let coin = ((x as f64 - 240.0).powi(2) + (y as f64 - 120.0).powi(2)) < 625.0;
            rgb.extend(if body { [60, 90, 160] } else if coin { [120, 120, 120] } else { [230, 230, 225] });
        } }
        let (c, r) = post(&s, "/api/part/cut", &format!(r#"{{"w":{},"h":{},"mode":"plain","views":true,"rgb":"{}"}}"#, w, h, b64(&rgb)));
        assert_eq!(c, 200, "{}", r.dump());
        st(&r, "id").to_string()
    };
    let (a, b) = (shot(80), shot(30));
    let _ = (shot(20), shot(20));
    let (c, ta) = post(&s, "/api/part/look", &format!(r#"{{"id":"{}"}}"#, a));
    assert_eq!(c, 200, "{}", ta.dump());
    let d = ta.get("coin").unwrap().arr().unwrap()[2].num().unwrap();
    assert!((d - 50.0).abs() < 2.0, "{}", d);
    let (_, tb) = post(&s, "/api/part/look", &format!(r#"{{"id":"{}","coin":"off"}}"#, b));
    assert!(tb.get("coin").unwrap().arr().is_none());
    let (c, tb) = post(&s, "/api/part/look", &format!(r#"{{"id":"{}","at":[240,120]}}"#, b));
    assert_eq!(c, 200);
    let (c, _) = post(&s, "/api/part/look", &format!(r#"{{"id":"{}","at":[5,230]}}"#, b));
    assert_eq!(c, 400);
    let v = |n: &str, t: &J, more: &str| format!(r#"{{"name":"{}","shapes":{},"k":0.5{}}}"#, n, t.get("shapes").unwrap().dump(), more);
    let (c, r) = post(&s, "/api/part/fuse", &format!(r#"{{"views":[{},{}]}}"#, v("top", &ta, ""), v("front", &tb, r#","q":0"#)));
    assert_eq!(c, 200, "{}", r.dump());
    let body = r.get("part").unwrap().get("body").unwrap();
    let g = |k: &str| st(body, k).parse::<f64>().unwrap();
    assert!((g("w") - 60.0).abs() < 1.5 && (g("h") - 40.0).abs() < 1.5 && (g("t") - 15.0).abs() < 1.5, "{}", body.dump());
    assert!(r.get("turns").unwrap().get("front").is_some());
    assert_eq!(post(&s, "/api/part/fuse", &format!(r#"{{"views":[{}]}}"#, v("top", &ta, ""))).0, 400);
}

#[test]
fn views_and_part_source_survive_restart() {
    let ep = "http://127.0.0.1:9/v1/chat/completions";
    let mut s = start("sess", ep);
    let (w, h) = (320, 240);
    let mut rgb = vec![];
    for y in 0..h { for x in 0..w {
        let body = (30..150).contains(&x) && (60..140).contains(&y);
        let coin = ((x as f64 - 240.0).powi(2) + (y as f64 - 120.0).powi(2)) < 625.0;
        rgb.extend(if body { [60, 90, 160] } else if coin { [120, 120, 120] } else { [230, 230, 225] });
    } }
    let (c, cut) = post(&s, "/api/part/cut", &format!(r#"{{"w":{},"h":{},"mode":"plain","views":true,"rgb":"{}"}}"#, w, h, b64(&rgb)));
    assert_eq!(c, 200, "{}", cut.dump());
    let id = st(&cut, "id").to_string();
    let (c, look) = post(&s, "/api/part/look", &format!(r#"{{"id":"{}"}}"#, id));
    assert_eq!(c, 200, "{}", look.dump());
    let (c, png) = getb(&s, &format!("/api/part/shot.png?id={}", id));
    assert_eq!(c, 200);
    assert!(png.starts_with(b"\x89PNG"));
    let state = format!(r#"{{"op":"save","state":{{"mm":25,"faces":{{"top":{{"id":"{}"}}}}}}}}"#, id);
    assert_eq!(post(&s, "/api/part/views", &state).0, 200);
    bounce(&mut s, ep);
    let (c, look2) = post(&s, "/api/part/look", &format!(r#"{{"id":"{}"}}"#, id));
    assert_eq!(c, 200, "重启后六面照片还应能识别：{}", look2.dump());
    assert_eq!(look2.get("shapes").unwrap().dump(), look.get("shapes").unwrap().dump());
    let (c, loaded) = post(&s, "/api/part/views", r#"{"op":"load"}"#);
    assert_eq!(c, 200, "{}", loaded.dump());
    assert_eq!(st(loaded.get("state").unwrap().get("faces").unwrap().get("top").unwrap(), "id"), id);
    let (c, png2) = getb(&s, &format!("/api/part/shot.png?id={}", id));
    assert_eq!((c, png2.starts_with(b"\x89PNG")), (200, true));

    let (c, pcut) = post(&s, "/api/part/cut", &format!(r#"{{"w":{},"h":{},"mode":"plain","rgb":"{}"}}"#, w, h, b64(&rgb)));
    assert_eq!(c, 200);
    assert_eq!(post(&s, "/api/part/src", &format!(r#"{{"id":"{}"}}"#, st(&pcut, "id"))).0, 200);
    let (c, src) = getb(&s, "/api/part/src.png");
    assert_eq!(c, 200);
    assert!(src.starts_with(b"\x89PNG"));
    bounce(&mut s, ep);
    let (c, src2) = getb(&s, "/api/part/src.png");
    assert_eq!(c, 200, "重启后零件原图还应在");
    assert_eq!(src2, src);
    assert_eq!(post(&s, "/api/part/views", r#"{"op":"clear"}"#).0, 200);
    let (_, loaded) = post(&s, "/api/part/views", r#"{"op":"load"}"#);
    assert!(loaded.get("state").map(|x| *x == J::Null || x.get("faces").and_then(|f| f.obj()).map(|o| o.is_empty()).unwrap_or(true)).unwrap_or(true));
}

#[test]
fn part_template_can_be_renamed_and_deleted() {
    let s = start("tpl", "http://127.0.0.1:9/v1/chat/completions");
    let info = json::parse(&get(&s, "/api/part/info").1).unwrap();
    let p = arr(&info, "examples")[0].get("part").unwrap().clone();
    let (_, q) = post(&s, "/api/part/confirm", &req(&p, ""));
    let p = q.get("part").unwrap().clone();
    assert_eq!(post(&s, "/api/part/save", &req(&p, r#","name":"我的板""#)).0, 200);
    assert_eq!(post(&s, "/api/part/rename", r#"{"name":"我的板","to":"../x"}"#).0, 400);
    let (c, r) = post(&s, "/api/part/rename", r#"{"name":"我的板","to":"车间板"}"#);
    assert_eq!(c, 200, "{}", r.dump());
    let info = json::parse(&get(&s, "/api/part/info").1).unwrap();
    assert_eq!(arr(&info, "templates").len(), 1);
    assert_eq!(st(&arr(&info, "templates")[0], "name"), "车间板");
    assert!(!s.dir.join("parts/templates/我的板.json").exists() && s.dir.join("parts/templates/车间板.json").exists());
    assert_eq!(post(&s, "/api/part/drop", r#"{"name":"车间板"}"#).0, 200);
    let info = json::parse(&get(&s, "/api/part/info").1).unwrap();
    assert_eq!(arr(&info, "templates").len(), 0);
    assert_eq!(post(&s, "/api/part/drop", r#"{"name":"车间板"}"#).0, 404);
}
