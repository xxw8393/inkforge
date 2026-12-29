use ink_core::json::J;
use partcad::geom::*;
use partcad::j::*;
use partcad::{model, views as vw};
use vw::{Mark, View};

fn f(j: &J, k: &str) -> f64 { field(j, k).parse().unwrap_or(f64::NAN) }
fn near(a: f64, b: f64, t: f64) { assert!((a - b).abs() <= t, "{} vs {}", a, b); }
/// 毫米形状放到像素里
fn view(name: &str, outer: Ring, holes: Vec<Ring>, marks: Vec<Ring>, k: f64) -> View {
    let m = |r: &Ring| -> Ring { r.iter().map(|&p| add((100.0, 80.0), mul(p, 1.0 / k))).collect() };
    View { name: name.into(), outer: m(&outer), holes: holes.iter().map(m).collect(), marks: marks.iter().map(|r| Mark { ring: m(r), dark: true }).collect(), k: Some(k) }
}
fn turn90(mut v: View) -> View { v.map(|(x, y)| (-y, x)); v }
fn feats<'a>(p: &'a J, kind: &str) -> Vec<&'a J> { arr(p, "features").iter().filter(|f| txt(f, "kind") == kind).collect() }

#[test]
fn plate_six_views() {
    // 80×50，底层 8，上面 x=20..60、y=10..40 再凸 6。一个通孔，一个只在上面的盲孔，一个前后贯通的侧孔
    let top = view("top", rect(0.0, 0.0, 80.0, 50.0), vec![circle((10.0, 25.0), 3.0)], vec![circle((40.0, 25.0), 4.0)], 0.2);
    let bottom = view("bottom", rect(0.0, 0.0, 80.0, 50.0), vec![circle((70.0, 25.0), 3.0)], vec![], 0.25);
    let tee = vec![(0.0, 0.0), (80.0, 0.0), (80.0, 8.0), (60.0, 8.0), (60.0, 14.0), (20.0, 14.0), (20.0, 8.0), (0.0, 8.0)];
    let front = view("front", tee.clone(), vec![], vec![circle((40.0, 4.0), 1.5)], 0.2);
    let back = view("back", tee, vec![], vec![circle((40.0, 4.0), 1.5)], 0.2);
    let side = vec![(0.0, 0.0), (50.0, 0.0), (50.0, 8.0), (40.0, 8.0), (40.0, 14.0), (10.0, 14.0), (10.0, 8.0), (0.0, 8.0)];
    let right = turn90(view("right", side.clone(), vec![], vec![], 0.3));
    let left = view("left", side, vec![], vec![], 0.3);
    let (p, notes) = vw::fuse(&[top, bottom, front, back, right, left], "auto").unwrap();
    assert_eq!(p.get("calibrated").unwrap().bool(), Some(true));
    let b = p.get("body").unwrap();
    near(f(b, "w"), 80.0, 0.5); near(f(b, "h"), 50.0, 0.5); near(f(b, "t"), 8.0, 0.3);
    let bs = feats(&p, "boss");
    assert_eq!(bs.len(), 1, "{} {:?}", p.dump(), notes);
    near(f(bs[0], "w"), 40.0, 1.0); near(f(bs[0], "h"), 30.0, 1.0); near(f(bs[0], "rise"), 6.0, 0.4);
    let hs = feats(&p, "hole");
    assert_eq!(hs.len(), 2, "{}", p.dump());
    assert_eq!(hs.iter().filter(|h| f(h, "depth") > 0.0).count(), 1);
    let sd = feats(&p, "cross");
    assert_eq!(sd.len(), 1, "{}", p.dump());
    near(f(sd[0], "x"), 40.0, 0.6); near(f(sd[0], "z"), 4.0, 0.3);
    assert!(f(sd[0], "depth").is_nan());
    let r = model::build(&p).unwrap();
    assert!(r.blockers().is_empty(), "{:?}", r.blockers());
}

#[test]
fn two_views_share_scale() {
    let top = view("top", circle((0.0, 0.0), 20.0), vec![], vec![], 0.1);
    let mut front = view("front", rect(0.0, 0.0, 40.0, 6.0), vec![], vec![], 0.4);
    front.k = None;
    let (p, _) = vw::fuse(&[top.clone(), turn90(front)], "plate").unwrap();
    near(f(p.get("body").unwrap(), "t"), 6.0, 0.2);
    assert!(vw::fuse(&[top], "auto").is_err());
}

#[test]
fn turned_from_views() {
    let prof = vec![(-20.0, 0.0), (20.0, 0.0), (20.0, 10.0), (10.0, 10.0), (10.0, 50.0), (-10.0, 50.0), (-10.0, 10.0), (-20.0, 10.0)];
    let top = view("top", circle((0.0, 0.0), 20.0), vec![circle((0.0, 0.0), 4.0)], vec![], 0.2);
    let (p, _) = vw::fuse(&[view("front", prof.clone(), vec![], vec![], 0.2), turn90(view("left", prof, vec![], vec![], 0.2)), top], "auto").unwrap();
    let b = p.get("body").unwrap();
    assert_eq!(txt(b, "kind"), "turned", "{}", p.dump());
    near(f(b, "bore"), 8.0, 0.3);
    assert_eq!(arr(b, "segs").len(), 2);
    model::build(&p).unwrap();
}

#[test]
fn bracket_from_views() {
    // 从前面看是 L：底 60，竖边在左边高 40，厚 5，宽 30
    let l = vec![(0.0, 0.0), (60.0, 0.0), (60.0, 5.0), (5.0, 5.0), (5.0, 40.0), (0.0, 40.0)];
    let front = view("front", l, vec![], vec![], 0.2);
    let top = view("top", rect(0.0, 0.0, 60.0, 30.0), vec![circle((40.0, 15.0), 3.0)], vec![], 0.2);
    let left = view("left", rect(0.0, 0.0, 30.0, 40.0), vec![circle((15.0, 28.0), 2.5)], vec![], 0.2);
    let (p, notes) = vw::fuse(&[front, top, left], "auto").unwrap();
    let b = p.get("body").unwrap();
    assert_eq!(txt(b, "kind"), "bracket", "{} {:?}", p.dump(), notes);
    near(f(b, "w"), 30.0, 0.5); near(f(b, "t"), 5.0, 0.3);
    let hs = feats(&p, "hole");
    assert_eq!(hs.len(), 2, "{} {:?}", p.dump(), notes);
    let on_big = hs.iter().find(|h| f(h, "d") > 5.5).unwrap();
    let k = arr(b, "flanges").iter().find(|k| txt(k, "id") == txt(on_big, "on")).unwrap();
    near(f(k, "len"), 60.0, 0.5);
    model::build(&p).unwrap();
}

#[test]
fn side_holes_and_lower_boss() {
    let j = ink_core::json::parse(r#"{"calibrated":true,"body":{"kind":"plate","w":"40","h":"30","t":"20"},"features":[{"id":"f1","kind":"cross","on":"front","x":"10","z":"10","d":"6"},{"id":"f2","kind":"cross","on":"right","x":"15","z":"10","d":"4","depth":"10"}]}"#).unwrap();
    let r = model::build(&j).unwrap();
    near(r.volume, 40.0 * 30.0 * 20.0 - std::f64::consts::PI * (9.0 * 30.0 + 4.0 * 10.0), 40.0);
    assert!(r.faces.iter().any(|f| f.id == "front" && f.lateral));
}

#[test]
fn coin_and_part_in_photo() {
    // 左边是圆盘零件，右边是硬币，零件上有个暗色盲孔
    let (w, h) = (400usize, 300usize);
    let mut px = vec![];
    for y in 0..h { for x in 0..w {
        let p = (x as f64 + 0.5, y as f64 + 0.5);
        let c: [u8; 3] = if dist(p, (120.0, 150.0)) < 90.0 {
            if dist(p, (150.0, 150.0)) < 12.0 { [25, 30, 40] } else { [70, 130, 200] }
        } else if dist(p, (310.0, 200.0)) < 40.0 { [150, 150, 155] } else { [235, 232, 225] };
        px.extend([c[0], c[1], c[2], 255]);
    } }
    let plain: Vec<u8> = vw::plain(&px, w, h);
    // 只有硬币旁边有非圆主体时自动认定
    let a = vw::inspect(&px, None, &plain, w, h, None).unwrap();
    assert!(a.coin.is_none() && a.coins.len() == 2, "{:?} {:?}", a.coin, a.coins);
    let a = vw::inspect(&px, None, &plain, w, h, Some((305.0, 195.0))).unwrap();
    let c = a.coin.unwrap();
    near(c.d, 80.0, 2.5); assert!(dist(c.c, (310.0, 200.0)) < 2.0);
    assert_eq!(a.mask[150 * w + 120], 1); assert_eq!(a.mask[200 * w + 310], 0);
    let (sh, marks) = vw::trace(&px, &a.mask, w, h, 0.6, true).unwrap();
    assert!(sh.holes.is_empty());
    assert_eq!(marks.len(), 1);
    assert!(marks[0].dark);
}

#[test]
fn nut_and_lying_shaft() {
    // 六角螺母：对边 17，高 8
    let c = 17.0 / 3f64.sqrt();
    let (p, _) = vw::fuse(&[view("top", hex((0.0, 0.0), 17.0), vec![circle((0.0, 0.0), 4.2)], vec![], 0.1), view("front", rect(-c, 0.0, 2.0 * c, 8.0), vec![], vec![], 0.1)], "auto").unwrap();
    let b = p.get("body").unwrap();
    assert_eq!(txt(&arr(b, "segs")[0], "shape"), "hex", "{}", p.dump()); near(f(&arr(b, "segs")[0], "d"), 17.0, 0.3); near(f(b, "bore"), 8.4, 0.3);
    // 横放的台阶轴，端面从左看
    let prof = vec![(0.0, -15.0), (10.0, -15.0), (10.0, -8.0), (60.0, -8.0), (60.0, 8.0), (10.0, 8.0), (10.0, 15.0), (0.0, 15.0)];
    let (p, _) = vw::fuse(&[view("front", prof, vec![], vec![], 0.2), view("left", circle((0.0, 0.0), 15.0), vec![], vec![circle((0.0, 0.0), 3.0)], 0.2)], "auto").unwrap();
    let s = arr(p.get("body").unwrap(), "segs");
    near(f(&s[0], "d"), 30.0, 0.4); near(f(&s[1], "len"), 50.0, 0.5);
    assert_eq!(txt(feats(&p, "hole")[0], "side"), "bottom");
}

#[test]
fn missing_top_and_mismatch() {
    let (p, notes) = vw::fuse(&[view("front", rect(0.0, 0.0, 50.0, 20.0), vec![], vec![], 0.2), view("right", rect(0.0, 0.0, 30.0, 24.0), vec![], vec![], 0.2)], "plate").unwrap();
    near(f(p.get("body").unwrap(), "h"), 30.0, 0.3);
    assert!(notes.iter().any(|n| n.contains("对不上")) && notes.iter().any(|n| n.contains("俯视")), "{:?}", notes);
}
