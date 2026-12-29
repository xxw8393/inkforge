mod common;
use common::*;
use geom_snap::fit::{self, Shape};

fn kind(v: &[P]) -> &'static str { fit::recognize(v, 1.0).map(|f| f.shape.kind()).unwrap_or("none") }

const RECT: [P; 4] = [(100.0, 100.0), (300.0, 104.0), (296.0, 220.0), (103.0, 218.0)];

#[test]
fn recognizes_common_hand_drawn_shapes() {
    let mut r = Rng(7);
    let cases: Vec<(&str, Vec<P>)> = vec![
        ("line", seg(&[(100.0, 100.0), (300.0, 105.0)])),
        ("rect", loop_of(&RECT, 0.0, 1.0)),
        ("rect", loop_of(&RECT, 0.0, 1.08)),
        ("rect", loop_of(&RECT, 0.13, 1.01)),
        ("rect", loop_of(&RECT, 0.4, 0.95)),
        ("rect", loop_of(&[(15., 0.), (185., 0.), (200., 15.), (200., 105.), (185., 120.), (15., 120.), (0., 105.), (0., 15.)], 0.0, 1.0)),
        ("circle", ell((200.0, 200.0), 80.0, 80.0, 0.0, 0.0, 360.0)),
        ("circle", ell((200.0, 200.0), 80.0, 80.0, 0.0, 30.0, 400.0)),
        ("ellipse", ell((200.0, 200.0), 120.0, 60.0, 0.0, 0.0, 360.0)),
        ("ellipse", ell((200.0, 200.0), 100.0, 60.0, 40.0, 0.0, 360.0)),
        ("arc", ell((200.0, 200.0), 100.0, 100.0, 0.0, 0.0, 180.0)),
        ("triangle", loop_of(&[(100., 100.), (300., 100.), (200., 260.)], 0.2, 1.0)),
        ("polygon", loop_of(&[(0., 0.), (100., 0.), (100., 100.), (200., 100.), (200., 200.), (0., 200.)], 0.05, 1.0)),
        ("polyline", seg(&[(0.0, 0.0), (0.0, 150.0), (150.0, 150.0)])),
        ("curve", (0..100).map(|i| { let t = i as f64 / 99.0; (t * 300.0, 50.0 * (t * 6.283).sin()) }).collect()),
    ];
    let bad: Vec<String> = cases.iter().enumerate().filter_map(|(i, (want, v))| {
        let got = kind(&wobble(v, 1.2, &mut r));
        (got != *want).then(|| format!("#{i} want {want} got {got}"))
    }).collect();
    assert!(bad.is_empty(), "{:?}", bad);
}

#[test]
fn tall_ellipse_keeps_its_orientation() {
    let f = fit::recognize(&ell((200.0, 200.0), 50.0, 100.0, 0.0, 0.0, 360.0), 1.0).expect("fit");
    let b = fit::bbox(&f.shape.outline());
    assert!((b[3] - b[1] - 200.0).abs() < 8.0 && (b[2] - b[0] - 100.0).abs() < 8.0, "{:?}", b);
    let f = fit::recognize(&ell((200.0, 200.0), 100.0, 50.0, 35.0, 0.0, 360.0), 1.0).unwrap();
    match f.shape { Shape::Ellipse { rot, .. } => assert!((rot.to_degrees() - 35.0).abs() < 4.0), s => panic!("{:?}", s) }
}

#[test]
fn nearly_level_line_is_exactly_level_and_keeps_direction() {
    match fit::recognize(&seg(&[(300.0, 104.0), (100.0, 100.0)]), 1.0).expect("fit").shape {
        Shape::Line { a, b } => { assert_eq!(a.1, b.1); assert!(a.0 > b.0, "保留笔向"); }
        s => panic!("{:?}", s),
    }
}

#[test]
fn sparse_input_and_tiny_marks() {
    assert_eq!(kind(&[(140., 20.), (222., 22.), (220., 98.), (141., 100.), (140., 20.)]), "rect");
    assert_eq!(kind(&[(0., 0.), (300., 0.)]), "line");
    assert!(fit::recognize(&[(0., 0.), (0.2, 0.1)], 5.0).is_none());
}

#[test]
fn synthetic_benchmark_meets_recall_and_false_positive_gates() {
    let mut r = Rng(42);
    let (mut hit, mut total) = (0, 0);
    let mut miss = std::collections::BTreeMap::<String, i32>::new();
    for _ in 0..20 {
        let (w, h) = (r.r(120.0, 260.0), r.r(80.0, 200.0));
        let (s, span, rot) = (r.r(0.0, 1.0), r.r(0.94, 1.1), r.r(0.0, 360.0));
        let c = (300.0, 300.0);
        let amp = w.max(h).hypot(w.min(h)) * r.r(0.004, 0.014);
        let tilt = if r.f() < 0.5 { r.r(-3.0, 3.0) } else { r.r(15.0, 70.0) };
        let rect = rotate(&[(0., 0.), (w, 0.), (w, h), (0., h)], tilt);
        let tri = rotate(&[(0., h), (w, h), (w * r.r(0.2, 0.8), 0.0)], tilt);
        let l = rotate(&[(0., 0.), (w * 0.45, 0.), (w * 0.45, h * 0.5), (w, h * 0.5), (w, h), (0., h)], tilt);
        let house = rotate(&[(0., h), (0., h * 0.45), (w / 2.0, 0.), (w, h * 0.45), (w, h)], 0.0);
        let set = vec![
            ("line", rotate(&seg(&[(0., 0.), (w, 0.)]), rot)),
            ("rect", loop_of(&rect, s, span)),
            ("triangle", loop_of(&tri, s, span)),
            ("polygon", loop_of(&l, s, span)),
            ("polygon", loop_of(&house, s, span)),
            ("circle", ell(c, w / 2.0, w / 2.0, 0.0, rot, span * 360.0)),
            ("ellipse", ell(c, 130.0, 130.0 * r.r(0.4, 0.7), rot, rot, span * 360.0)),
            ("arc", ell(c, 100.0, 100.0, 0.0, rot, r.r(80.0, 240.0))),
            ("polyline", rotate(&seg(&[(0., 0.), (0., h), (w, h), (w, h * 1.8)]), tilt)),
        ];
        for (want, v) in set {
            let got = kind(&wobble(&v, amp, &mut r));
            total += 1;
            if got == want { hit += 1 } else { *miss.entry(format!("{}->{}", want, got)).or_default() += 1 }
        }
    }
    let recall = hit as f64 / total as f64;
    let mut wrong = 0;
    for _ in 0..40 { let s = scribble(&mut r); if kind(&s) != "curve" { wrong += 1; } }
    assert!(recall >= 0.90, "recall {} {:?}", recall, miss);
    assert!(wrong <= 4, "误判 {}/40", wrong);
}

#[test]
fn joins_strokes_into_one_shape_and_merges_redraws() {
    let v = [(100., 100.), (300., 100.), (300., 220.), (100., 220.)];
    let sides: Vec<(u64, Vec<P>)> = (0..4).map(|i| (i as u64 + 1, seg(&[v[i], v[(i + 1) % 4]]))).collect();
    let out = fit::assemble(&sides, 1.0);
    assert_eq!(out.len(), 1, "{:?}", out);
    assert_eq!(out[0].fit.shape.kind(), "rect");
    assert_eq!(out[0].sources, vec![1, 2, 3, 4]);

    let redraw = vec![(1, seg(&[(100., 100.), (400., 160.)])), (2, seg(&[(398., 161.), (102., 102.)]))];
    let out = fit::assemble(&redraw, 1.0);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].sources, vec![1, 2]);

    let gap = vec![(1, seg(&[(100., 100.), (250., 100.)])), (2, seg(&[(258., 101.), (400., 100.)]))];
    assert_eq!(fit::assemble(&gap, 1.0).len(), 1);

    // 各自独立的折角笔画不乱串
    let tri_in_box = vec![(1, loop_of(&v, 0.0, 1.0)), (2, seg(&[(300., 160.), (450., 160.)]))];
    assert_eq!(fit::assemble(&tri_in_box, 1.0).len(), 2);
}

#[test]
fn fitted_corners_do_not_shoot_past_the_ink() {
    let k: [P; 8] = [(590., 496.), (650., 380.), (700., 300.), (745., 330.), (790., 210.), (840., 150.), (890., 280.), (950., 496.)];
    let g = |i: isize| k[i.clamp(0, 7) as usize];
    let cr = |a: f64, b: f64, c: f64, d: f64, t: f64| 0.5 * (2.0 * b + (c - a) * t + (2.0 * a - 5.0 * b + 4.0 * c - d) * t * t + (3.0 * b - a - 3.0 * c + d) * t * t * t);
    let v: Vec<P> = (0..=98).map(|n| { let (i, t) = (n / 14, (n % 14) as f64 / 14.0);
        (cr(g(i - 1).0, g(i).0, g(i + 1).0, g(i + 2).0, t), cr(g(i - 1).1, g(i).1, g(i + 1).1, g(i + 2).1, t)) }).collect();
    let f = fit::recognize(&v, 1.0).unwrap();
    let top = f.shape.bbox()[1];
    assert!(fit::bbox(&v)[1] - top < 25.0, "{:?}", f.shape);
}

#[test]
fn tolerates_gaps_and_overshoot_in_multi_stroke_loops() {
    // 四笔画方框：角上留缝、出头各约对角线的 6%
    let sides = vec![
        (1, seg(&[(85., 100.), (290., 100.)])),
        (2, seg(&[(300., 112.), (300., 315.)])),
        (3, seg(&[(292., 302.), (112., 300.)])),
        (4, seg(&[(100., 310.), (100., 90.)])),
    ];
    let out = fit::assemble(&sides, 1.0);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].fit.shape.kind(), "rect");
    // 并排的两条线和开口的 U 仍各自独立
    let apart = vec![(1, seg(&[(0., 0.), (200., 0.)])), (2, seg(&[(0., 30.), (200., 30.)]))];
    assert_eq!(fit::assemble(&apart, 1.0).len(), 2);
    let u = vec![(1, seg(&[(0., 0.), (0., 200.), (100., 200.)])), (2, seg(&[(112., 200.), (200., 200.), (200., 0.)]))];
    assert_eq!(fit::assemble(&u, 1.0).len(), 2);
}

#[test]
fn regular_hexagon_is_a_polygon_and_round_shapes_stay_round() {
    let hex: Vec<P> = (0..6).map(|i| { let t = (i as f64 * 60.0).to_radians(); (300. + 100. * t.cos(), 300. + 100. * t.sin()) }).collect();
    assert_eq!(kind(&wobble(&loop_of(&hex, 0.1, 1.0), 1.0, &mut Rng(3))), "polygon");
    for i in 0..20 {
        let mut r = Rng(100 + i);
        let v = wobble(&ell((300., 300.), 100., 90., i as f64 * 9.0, i as f64 * 17.0, 360.0), 3.5, &mut r);
        assert!(["circle", "ellipse"].contains(&kind(&v)), "{i} {}", kind(&v));
    }
}

#[test]
fn triangle_started_at_a_sharp_corner_is_closed() {
    for t in [[(320., 300.), (100., 300.), (150., 150.)], [(420., 300.), (100., 120.), (110., 340.)], [(460., 300.), (200., 120.), (180., 320.)]] {
        for (off, k) in [(0.0, 1.0), (0.0, 0.975), (0.01, 0.995)] { assert_eq!(kind(&loop_of(&t, off, k)), "triangle", "{:?} {} {}", t, off, k); }
    }
}
