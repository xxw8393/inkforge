use ink_core::json::J;
use partcad::geom::*;
use partcad::j::*;
use partcad::{model, ops, recognize as rc};

fn raster(rings: &[Ring]) -> (Vec<u8>, Vec<u8>, usize, usize) {
    let (w, h) = (500, 400);
    let (mut px, mut m) = (vec![], vec![]);
    for y in 0..h { for x in 0..w {
        // 输入是 y 向上的图，超采样得到抗锯齿边
        let mut k = 0;
        for (a, b) in [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)] { let p = (x as f64 + a, (h - y) as f64 - b); if rings.iter().filter(|r| inside(p, r)).count() % 2 == 1 { k += 1; } }
        let v = (230 - 45 * k) as u8;
        px.extend([v, v, v, 255]);
        // 模拟自动抠图把孔填上
        m.push(inside((x as f64 + 0.5, (h - y) as f64 - 0.5), &rings[0]) as u8);
    } }
    (px, m, w, h)
}
fn f(j: &J, k: &str) -> f64 { field(j, k).parse().unwrap() }
fn near(a: f64, b: f64, t: f64) { assert!((a - b).abs() <= t, "{} vs {}", a, b); }

#[test]
fn plate_from_photo() {
    let outer = fillet(&rect(-150.0, -100.0, 300.0, 200.0), &[20.0; 4], false).0;
    let mut rs = vec![outer, circle((-110.0, -60.0), 15.0), circle((110.0, -60.0), 15.5), slot((0.0, 30.0), 100.0, 30.0, 0.0)];
    rs = rs.iter().map(|r| place(r, (250.0, 200.0), 0.2)).collect();
    let (px, m, w, h) = raster(&rs);
    let sh = rc::from_mask(&px, &m, w, h).unwrap();
    assert_eq!(sh.holes.len(), 3);
    let mut p = rc::to_part(&sh, "plate", 0.5).unwrap();
    let b = &p.get("body").unwrap().clone();
    let fi = arr(&p, "features").iter().position(|x| txt(x, "kind") == "hole").unwrap();
    if let Some(J::Arr(v)) = get_mut(&mut p, "features") { set(&mut v[fi], "d", s("15.6")); }
    assert_eq!(txt(b, "shape"), "rect", "{}", b.dump());
    near(f(b, "w"), 150.0, 1.0); near(f(b, "h"), 100.0, 1.0); near(f(b, "r"), 10.0, 1.5);
    let fs = arr(&p, "features");
    assert_eq!(fs.iter().filter(|x| txt(x, "kind") == "hole").count(), 2);
    assert_eq!(fs.iter().filter(|x| txt(x, "kind") == "slot").count(), 1);
    model::build(&p).unwrap();
    let hints = ops::suggest(&p);
    assert!(hints.iter().any(|x| txt(x, "title").contains("相同直径")), "{:?}", hints.iter().map(|x| x.dump()).collect::<Vec<_>>());
    let mut q = p.clone();
    for h in &hints { q = ops::apply(&q, arr(h, "ops"), "tidy").0; }
    let r = model::build(&q).unwrap();
    assert!(r.issues.iter().any(|i| i.on == "scale"));
    let c = ops::rescale(&q, 2.0).unwrap();
    near(f(c.get("body").unwrap(), "w"), f(q.get("body").unwrap(), "w") * 2.0, 0.05);
    near(f(c.get("body").unwrap(), "t"), f(b, "t"), 1e-9);
}

#[test]
fn sketch_shapes() {
    let disc = rc::Shapes::sketch(vec![rc::Stroke { pts: circle((100.0, 100.0), 80.0), closed: true }, rc::Stroke { pts: circle((100.0, 100.0), 20.0), closed: true }]);
    let p = rc::to_part(&disc, "plate", 0.5).unwrap();
    near(f(p.get("body").unwrap(), "d"), 80.0, 0.5); near(f(&arr(&p, "features")[0], "x"), 40.0, 0.5);
    let l = rc::Shapes::sketch(vec![rc::Stroke { pts: vec![(0.0, 0.0), (200.0, 0.0), (200.0, 80.0), (80.0, 80.0), (80.0, 200.0), (0.0, 200.0)], closed: true },
        rc::Stroke { pts: rect(110.0, 20.0, 60.0, 40.0), closed: true }]);
    let p = rc::to_part(&l, "plate", 0.5).unwrap();
    assert_eq!(arr(p.get("body").unwrap(), "pts").len(), 6);
    assert_eq!(txt(&arr(&p, "features")[0], "shape"), "rect");
    model::build(&p).unwrap();
}

#[test]
fn turned_and_bracket() {
    // 竖放的台阶轴
    let t = rc::Shapes::sketch(vec![rc::Stroke { pts: vec![(60.0, 0.0), (140.0, 0.0), (140.0, 40.0), (120.0, 40.0), (120.0, 200.0), (80.0, 200.0), (80.0, 40.0), (60.0, 40.0)], closed: true }]);
    let p = rc::to_part(&t, "turned", 0.5).unwrap();
    let s = arr(p.get("body").unwrap(), "segs");
    assert_eq!(s.len(), 2, "{}", p.dump());
    near(f(&s[0], "d"), 40.0, 1.0); near(f(&s[1], "len"), 80.0, 1.5);
    model::build(&p).unwrap();
    for st in [rc::Stroke { pts: vec![(200.0, 0.0), (0.0, 0.0), (0.0, 120.0)], closed: false },
               rc::Stroke { pts: vec![(0.0, 0.0), (200.0, 0.0), (200.0, 16.0), (16.0, 16.0), (16.0, 120.0), (0.0, 120.0)], closed: true }] {
        let p = rc::to_part(&rc::Shapes::sketch(vec![st]), "bracket", 0.5).unwrap();
        let k = arr(p.get("body").unwrap(), "flanges");
        assert_eq!(k.len(), 2, "{}", p.dump());
        near(f(&k[0], "len"), 100.0, 2.0); near(f(&k[1], "len"), 60.0, 2.0); near(f(&k[0], "bend").abs(), 90.0, 1.0);
        let b = model::build(&p).unwrap();
        assert_eq!(b.faces.len(), 2);
    }
}

#[test]
fn model_ops_respect_locks() {
    let mut p = model::examples().remove(0).1;
    p = ops::apply(&p, &[ink_core::json::parse(r#"{"op":"set","path":"body.t","v":"6"}"#).unwrap()], "user").0;
    let o = ink_core::json::parse(r#"[{"op":"set","path":"body.t","v":"9"},{"op":"set","path":"body.r","v":"3","why":"常见"},{"op":"add","f":{"kind":"hole","x":"20","y":"25","spec":"M3"}},{"op":"set","path":"f2.d","v":"-4"},{"op":"del","id":"f2"}]"#).unwrap();
    let (q, done, drop) = ops::apply(&p, o.arr().unwrap(), "model");
    assert_eq!((done.len(), drop.len()), (2, 3), "{:?}", drop);
    assert_eq!(field(q.get("body").unwrap(), "t"), "6");
    assert_eq!(arr(&q, "features").len(), 3);
    assert!(!model::build(&q).unwrap().blockers().is_empty());
    assert_eq!(arr(&ops::apply(&q, &o.arr().unwrap()[4..], "edit").0, "features").len(), 2);
}

#[test]
fn freehand_and_perspective() {
    let mut seed = 7u32;
    let mut rnd = || { seed = seed.wrapping_mul(1664525).wrapping_add(1013904223); (seed >> 8) as f64 / 16777216.0 - 0.5 };
    let mut draw = |r: Vec<P>, closed: bool| { let mut v = r.clone(); if closed { v.push(r[0]); } let mut o = geom_snap::fit::resample(&v, 90); for p in &mut o { p.0 += rnd() * 2.0; p.1 += rnd() * 2.0; } o };
    let a = draw(rect(50.0, 50.0, 300.0, 200.0), true);
    let b = draw(circle((100.0, 100.0), 18.0), true);
    let c = draw(circle((300.0, 100.0), 20.0), true);
    let p = rc::to_part(&rc::Shapes::freehand(vec![a, b, c]), "auto", 0.25).unwrap();
    assert_eq!(txt(p.get("body").unwrap(), "shape"), "rect", "{}", p.dump());
    let fs = arr(&p, "features");
    assert_eq!(fs.len(), 2, "{}", p.dump());
    assert_eq!(field(&fs[0], "d"), field(&fs[1], "d"));
    let l = draw(vec![(300.0, 50.0), (100.0, 52.0), (102.0, 200.0)], false);
    let p = rc::to_part(&rc::Shapes::freehand(vec![l]), "auto", 0.25).unwrap();
    assert_eq!(txt(p.get("body").unwrap(), "kind"), "bracket");
    // 照片里的 L 形截面和台阶轴
    let (px, m, w, h) = raster(&[vec![(50.0, 50.0), (400.0, 50.0), (400.0, 80.0), (80.0, 80.0), (80.0, 300.0), (50.0, 300.0)]]);
    let p = rc::to_part(&rc::from_mask(&px, &m, w, h).unwrap(), "auto", 0.5).unwrap();
    assert_eq!(txt(p.get("body").unwrap(), "kind"), "bracket", "{}", p.dump());
    let (px, m, w, h) = raster(&[vec![(50.0, 150.0), (350.0, 150.0), (350.0, 160.0), (450.0, 170.0), (450.0, 230.0), (350.0, 240.0), (350.0, 250.0), (50.0, 250.0)]]);
    let p = rc::to_part(&rc::from_mask(&px, &m, w, h).unwrap(), "turned", 0.5).unwrap();
    assert_eq!(arr(p.get("body").unwrap(), "segs").len(), 2, "{}", p.dump());
    let hm = rc::homography([(10.0, 10.0), (210.0, 20.0), (190.0, 120.0), (30.0, 110.0)], 80.0, 40.0).unwrap();
    let q = rc::warp(&hm, (190.0, 120.0));
    near(q.0, 80.0, 1e-6); near(q.1, 40.0, 1e-6);
}
