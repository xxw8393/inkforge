use ink_core::json::{self, J};
use partcad::model::{self, Built};

fn b(s: &str) -> Built { let r = model::build(&json::parse(s).unwrap()).unwrap_or_else(|e| panic!("{} {}", e, s)); r.mesh.check().unwrap(); r }
fn e(s: &str) -> String { model::build(&json::parse(s).unwrap()).err().expect("应当出错") }
fn close(a: f64, b: f64) { assert!((a - b).abs() <= b.abs() * 0.006, "{} vs {}", a, b); }
const PI: f64 = std::f64::consts::PI;
fn plate(f: &str) -> String { format!(r#"{{"version":1,"calibrated":true,"printer":{{"fit":0}},"params":[{{"name":"板宽","v":"80"}}],"body":{{"kind":"plate","shape":"rect","w":"板宽","h":"40","t":"6"}},"features":[{}]}}"#, f) }

#[test]
fn plates() {
    close(b(&plate("")).volume, 19200.0);
    close(b(&plate(r#"{"id":"f1","kind":"hole","x":"10","y":10,"d":"5","nx":"2","ny":"2","dx":"板宽-20","dy":"20"}"#)).volume, 19200.0 - 4.0 * PI * 6.25 * 6.0);
    close(b(&plate(r#"{"id":"f1","kind":"hole","x":"10","y":"10","d":"5","depth":"3","mirror":"x"}"#)).volume, 19200.0 - 2.0 * PI * 6.25 * 3.0);
    close(b(&plate(r#"{"id":"f1","kind":"boss","shape":"rect","x":"40","y":"20","w":"20","h":"10","rise":"4"},{"id":"f2","kind":"hole","x":"40","y":"20","d":"4","depth":"5"}"#)).volume, 19200.0 + 800.0 - PI * 4.0 * 5.0);
    // 沉头孔
    let r = b(&plate(r#"{"id":"f1","kind":"hole","x":"40","y":"20","spec":"M4","head":"sink"}"#));
    assert!(r.volume < 19200.0 - PI * 4.5 * 4.5 / 4.0 * 6.0 && r.mesh.steps == 0);
    assert!(r.parts.len() == 1 && r.mesh.tag.contains(&1));
    close(b(&plate(r#"{"id":"f1","kind":"hole","x":"40","y":"20","d":"5","off":true}"#)).volume, 19200.0);
    assert!(e(&plate(r#"{"id":"f1","kind":"hole","x":"40","y":"没有","d":"5"}"#)).contains("没有"));
    assert!(e(&plate(r#"{"id":"f1","kind":"cut","shape":"poly","x":"0","y":"0","pts":[[0,0],[10,10],[10,0],[0,10]]}"#)).contains("f1"));
}

#[test]
fn checks_and_gates() {
    let r = b(&plate(r#"{"id":"f1","kind":"hole","x":"2.8","y":"20","d":"5"}"#));
    assert!(r.issues.iter().any(|i| i.on == "f1" && i.msg.contains("边缘")), "{:?}", r.issues);
    assert!(r.blockers().is_empty());
    let r = b(&plate(r#"{"id":"f1","kind":"cut","shape":"rect","x":"40","y":"20","w":"4","h":"60"}"#));
    assert!(!r.blockers().is_empty());
    let r = b(r#"{"version":1,"body":{"kind":"plate","shape":"circle","d":"30","t":"3"},"meta":{"body.t":{"src":"model","why":"估计"}}}"#);
    assert_eq!(r.blockers().len(), 2);
    assert!(e(r#"{"version":1,"params":[{"name":"a","v":"b"},{"name":"b","v":"a"}],"body":{"kind":"plate","shape":"circle","d":"3","t":"3"}}"#).contains("循环"));
}

#[test]
fn turned() {
    let t = |f: &str| format!(r#"{{"version":1,"calibrated":true,"body":{{"kind":"turned","segs":[{{"id":"s1","len":"10","d":"30"}},{{"id":"s2","len":"10","d":"20","d2":"10"}}]}},"features":[{}]}}"#, f);
    let base = PI * 2250.0 + PI * 10.0 / 3.0 * 175.0;
    close(b(&t("")).volume, base);
    let cone = b(&t(r#"{"id":"f1","kind":"hole","x":"0","y":"0","d":"6"}"#));
    close(cone.volume, base - PI * 9.0 * 20.0);
    assert_eq!(cone.mesh.steps, 0);
    close(b(&t(r#"{"id":"f1","kind":"groove","at":"4","w":"2","depth":"2"}"#)).volume, base - PI * (225.0 - 169.0) * 2.0);
    close(b(&t(r#"{"id":"f1","kind":"hole","x":"12","y":"0","d":"3","side":"bottom","depth":"5","n":"6"}"#)).volume, base - 6.0 * PI * 2.25 * 5.0);
    b(r#"{"version":1,"body":{"kind":"turned","segs":[{"id":"s1","len":"6","d":"13","shape":"hex"},{"id":"s2","len":"20","d":"8"}]}}"#);
    b(r#"{"version":1,"body":{"kind":"turned","segs":[{"id":"s1","len":"20","d":"20","d2":"0"}]}}"#);
}

#[test]
fn brackets() {
    let t = |g: &str, bend: i32, f: &str| format!(r#"{{"version":1,"calibrated":true,"body":{{"kind":"bracket","w":"20","t":"4","gusset":"{}","flanges":[{{"id":"k1","len":"50","bend":"{}"}},{{"id":"k2","len":"30","bend":"-90"}},{{"id":"k3","len":"40"}}]}},"features":[{}]}}"#, g, bend, f);
    // L 形：长度按外侧量
    let l = |f: &str, g: i32| b(&format!(r#"{{"version":1,"calibrated":true,"body":{{"kind":"bracket","w":"20","t":"4","gusset":"{}","flanges":[{{"id":"k1","len":"50","bend":"90"}},{{"id":"k2","len":"30"}}]}},"features":[{}]}}"#, g, f));
    let r = l("", 0);
    close(r.volume, (200.0 + 120.0 - 16.0) * 20.0);
    let bx = r.mesh.bounds();
    close(bx[3] - bx[0], 50.0); close(bx[5] - bx[2], 30.0); close(bx[4] - bx[1], 20.0);
    close(l(r#"{"id":"f1","kind":"hole","on":"k2","x":"18","y":"10","d":"6"}"#, 0).volume, r.volume - PI * 36.0);
    close(l("", 6).volume, r.volume + 18.0 * 20.0);
    close(l(r#"{"id":"f1","kind":"rib","on":"k1","y":"10","w":"3","len":"15"}"#, 0).volume, r.volume + 112.5 * 3.0);
    l(r#"{"id":"f1","kind":"rib","on":"k1","y":"1.5","w":"3","len":"15"},{"id":"f2","kind":"hole","on":"k1","x":"10","y":"10","d":"5","depth":"2"}"#, 3);
    for a in [90, -90, 45, -30, 120] {
        let r = b(&t("2", a, r#"{"id":"f1","kind":"rib","on":"k2","y":"10","w":"3","len":"6"},{"id":"f2","kind":"slot","on":"k3","x":"22","y":"10","l":"14","w":"5"}"#));
        assert_eq!(r.mesh.shells(), 1);
    }
}

#[test]
fn examples_build() {
    for (n, j) in model::examples() { let r = model::build(&j).unwrap_or_else(|e| panic!("{} {}", n, e)); assert!(r.blockers().is_empty(), "{} {:?}", n, r.blockers()); assert!(matches!(j, J::Obj(_))); }
}

#[test]
fn random_turned_and_brackets() {
    let mut s = 11u64;
    let mut r = |a: f64, b: f64| { s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); a + (b - a) * ((s >> 33) as f64 / 2147483648.0) };
    let (mut ok, mut e1) = (0, vec![]);
    for i in 0..40 {
        let bend = if i % 3 == 0 { 90.0 } else if i % 3 == 1 { -90.0 } else { r(40.0, 130.0).round() };
        let b2 = if i % 2 == 0 { bend } else { -bend };
        let j = format!(r#"{{"body":{{"kind":"bracket","w":"{:.1}","t":"{:.1}","gusset":"{}","flanges":[{{"id":"k1","len":"60","bend":"{}"}},{{"id":"k2","len":"60","bend":"{}"}},{{"id":"k3","len":"40"}}]}},
            "features":[{{"id":"f1","kind":"hole","on":"k2","x":"30","y":"10","spec":"M3","head":"sink"}},{{"id":"f2","kind":"{}","on":"k1","y":"10","w":"3","len":"8","x":"15","d":"5"}}]}}"#,
            r(20.0, 40.0), r(4.0, 6.0), i % 4, bend, b2, if i % 2 == 0 { "rib" } else { "hole" });
        match partcad::model::build(&ink_core::json::parse(&j).unwrap()) { Ok(_) => ok += 1, Err(e) => e1.push(e) }
        let j = format!(r#"{{"body":{{"kind":"turned","bore":"4","segs":[{{"id":"s1","len":"8","d":"{:.1}"}},{{"id":"s2","len":"6","d":"30","d2":"{:.1}","shape":"{}"}},{{"id":"s3","len":"10","d":"16"}}]}},"features":[{{"id":"f1","kind":"groove","at":"{:.1}","w":"2","depth":"1"}},{{"id":"f2","kind":"hole","x":"{:.1}","y":"0","d":"3","n":"4","depth":"5"}}]}}"#,
            r(36.0, 50.0), r(16.0, 30.0), "", r(8.0, 20.0), r(12.0, 17.0));
        match partcad::model::build(&ink_core::json::parse(&j).unwrap()) { Ok(_) => ok += 1, Err(e) => e1.push(e) }
    }
    assert!(ok >= 76, "{} {:?}", ok, e1);
}
