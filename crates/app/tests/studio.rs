//! inkforge studio：本地画布服务的接口。
use ink_core::json::{self, J};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};

struct Srv { child: Child, addr: String, dir: std::path::PathBuf }
impl Drop for Srv { fn drop(&mut self) { let _ = self.child.kill(); let _ = self.child.wait(); let _ = std::fs::remove_dir_all(&self.dir); } }

fn start(n: &str) -> Srv {
    let dir = std::env::temp_dir().join(format!("inkforge-studio-{}-{}", n, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut child = Command::new(env!("CARGO_BIN_EXE_inkforge")).args(["studio", "--port", "0", "--no-open"])
        .env("INKFORGE_OUT", &dir).env("INKFORGE_MOTIF_DIR", dir.join("lib")).env_remove("INKFORGE_MOTIF_SAVE").env("INKFORGE_ENDPOINT", "http://127.0.0.1:9/v1/chat/completions").env_remove("INKFORGE_MODEL")
        .stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    let mut srv = Srv { child, addr: String::new(), dir };
    while out.read_line(&mut line).unwrap() > 0 {
        if let Some(a) = line.split("http://").nth(1) { srv.addr = a.trim().trim_end_matches('/').into(); return srv; }
    }
    panic!("服务没有启动：{}", line);
}

fn raw(s: &Srv, req: &str) -> (u16, String) {
    let mut c = TcpStream::connect(&s.addr).unwrap();
    c.write_all(req.as_bytes()).unwrap();
    let mut r = String::new();
    c.read_to_string(&mut r).unwrap();
    (r[9..12].parse().unwrap(), r.split("\r\n\r\n").nth(1).unwrap().into())
}
fn get(s: &Srv, p: &str) -> (u16, String) { raw(s, &format!("GET {} HTTP/1.1\r\nHost: {}\r\n\r\n", p, s.addr)) }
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
