#[path = "../../geom-snap/tests/common/mod.rs"]
mod common;
use common::*;
use draft::{Draft, Opts};
use ink_core::{json, Element, LayerRole, Origin, RenderPurpose, SceneObject};

/// 每组笔迹之间停 3 秒
fn ink(groups: &[Vec<Vec<P>>]) -> String {
    let (mut id, mut t, mut out) = (0, 0, vec![]);
    for g in groups {
        for s in g {
            id += 1;
            let pts: Vec<String> = s.iter().enumerate().map(|(i, p)| format!(r#"{{"x":{:.2},"y":{:.2},"t":{},"pressure":0.5}}"#, p.0, p.1, t + i * 4)).collect();
            out.push(format!(r#"{{"id":{},"tool":"pen","points":[{}]}}"#, id, pts.join(",")));
            t += s.len() * 4 + 150;
        }
        t += 3000;
    }
    format!(r#"{{"viewport":[0,0,1000,600],"strokes":[{}]}}"#, out.join(","))
}
fn rect(x: f64, y: f64, w: f64, h: f64) -> Vec<P> { loop_of(&[(x, y), (x + w, y), (x + w, y + h), (x, y + h)], 0.0, 1.0) }
fn circ(x: f64, y: f64, r: f64) -> Vec<P> { ell((x, y), r, r, 0.0, 0.0, 360.0) }

fn scene() -> Draft {
    let hill: Vec<P> = (0..80).map(|i| { let t = i as f64 / 79.0; (600.0 + 340.0 * t, 440.0 - 200.0 * (t * 3.14159).sin().powf(1.5) - 25.0 * (t * 9.4).sin().max(-0.3)) }).collect();
    Draft::parse(&ink(&[
        vec![seg(&[(20.0, 452.0), (980.0, 448.0)])],
        vec![rect(100.0, 250.0, 90.0, 195.0)],
        vec![rect(280.0, 270.0, 200.0, 176.0)],
        vec![hill],
    ])).unwrap()
}
fn part() -> Draft {
    Draft::parse(&ink(&[vec![rect(200.0, 150.0, 600.0, 300.0), circ(350.0, 300.0, 50.0), circ(650.0, 304.0, 52.0)]])).unwrap()
}
fn gid(d: &Draft, prim: &str) -> String { d.groups.iter().find(|g| g.prims.iter().any(|&i| d.prims[i].id == prim)).unwrap().id.clone() }
fn obj<'a>(r: &'a draft::Outcome, n: &str) -> &'a SceneObject { &r.doc.objects[&r.doc.object_by_name(n).unwrap_or_else(|| panic!("no {}", n))] }
fn bb(r: &draft::Outcome, n: &str) -> ink_core::BBox { commands::compose::visual_bbox(&obj(r, n).element) }
fn run(d: &Draft, plan: &str) -> draft::Outcome { draft::run(d, plan, &Opts::default()).unwrap() }

#[test]
fn draft_is_deterministic_and_described() {
    let d = scene();
    assert_eq!(d, scene());
    assert_eq!(d.prims.len(), 4);
    assert_eq!(d.groups.len(), 4, "{}", d.summary().0);
    assert_eq!(d.prims[0].sources, vec![1]);
    let j = json::parse(&d.to_json()).unwrap();
    assert_eq!(j.get("prims").unwrap().arr().unwrap().len(), 4);
    assert!(d.preview_svg().contains(">g1<") && d.preview_svg().contains("p2"));
    assert!(d.candidates.iter().any(|c| c.kind == "on" && c.b == d.prims[0].id || c.kind == "on" && c.b == gid(&d, "p1")), "{}", d.summary().0);
    assert!(Draft::parse(r#"{"strokes":[]}"#).is_err());
}

#[test]
fn long_summaries_are_trimmed_and_say_so() {
    let many: Vec<Vec<Vec<P>>> = (0..150).map(|i| vec![circ(30.0 + (i % 20) as f64 * 48.0, 30.0 + (i / 20) as f64 * 70.0, 12.0)]).collect();
    let d = Draft::parse(&ink(&many)).unwrap();
    let (s, note) = d.summary();
    assert!(s.len() <= draft::SUMMARY_BUDGET + 200, "{}", s.len());
    assert!(note.is_some());
}

#[test]
fn plan_compiles_mixed_uses_with_provenance() {
    let d = scene();
    let plan = format!(r##"{{"items":[
        {{"use":["p1"],"as":"guide","name":"地面"}},
        {{"use":["{}"],"as":"place","name":"人","motif":"阿里巴巴"}},
        {{"use":["p3"],"as":"keep","name":"箱","text":"箱"}},
        {{"use":["p4"],"as":"trace","name":"山","close":"bottom","paint":{{"fill":"#8a9bb0"}},"layer":"background",
          "details":[{{"shape":"ellipse","box":[0.4,0.6,0.5,0.8],"paint":{{"fill":"#fff"}}}}]}}],
        "relations":[{{"rel":"on","a":"人","b":"地面"}}]}}"##, gid(&d, "p2"));
    let r = run(&d, &plan);
    assert!(r.check.failures.is_empty(), "{:?}", r.check.failures);
    let man = obj(&r, "人");
    assert_eq!(man.source_strokes, vec![2]);
    assert_eq!(man.origin, Origin::ModelGuess);
    assert_eq!(r.doc.role_of(&r.doc.objects[&man.supersedes[0]].layer), LayerRole::Seed);
    assert_eq!(r.doc.objects[&man.supersedes[0]].source_strokes, vec![2]);
    let b = bb(&r, "人");
    assert!((b.max_y - 450.0).abs() < 2.0 && ((b.min_x + b.max_x) / 2.0 - 145.0).abs() < 5.0, "{:?}", b);
    assert_eq!(obj(&r, "箱").origin, Origin::Geometric);
    assert_eq!(r.doc.role_of(&obj(&r, "地面").layer), LayerRole::Guide);
    let hill = obj(&r, "山");
    assert_eq!(r.doc.role_of(&hill.layer), LayerRole::Background);
    assert!(matches!(hill.element, Element::CubicPath { closed: true, .. }));
    let vis = r.doc.visible_objects(RenderPurpose::Delivery);
    assert!(vis.iter().any(|o| matches!(&o.element, Element::Text { content, .. } if content == "箱")));
    assert!(vis.iter().all(|o| o.id != 0));
    assert_eq!(r.check.coverage, 1.0);
    // 编译出的批次可独立回放
    let mut again = draft::seed(&d).unwrap().0;
    commands::Executor { actor: "x".into() }.apply(&mut again, &commands::Batch::from_json(&r.batch).unwrap()).unwrap();
    assert_eq!(again.objects.len(), r.doc.objects.len());
}

#[test]
fn unmentioned_prims_stay_and_bad_plans_explain_themselves() {
    let d = scene();
    let r = run(&d, r#"{"items":[{"use":["p2"],"as":"ignore","why":"误触"}]}"#);
    assert_eq!(r.doc.visible_objects(RenderPurpose::Delivery).len(), 3);
    assert_eq!(r.check.unmentioned, vec!["p1", "p3", "p4"]);
    let err = |p: &str| draft::run(&d, p, &Opts::default()).err().unwrap();
    assert!(err(r#"{"items":[{"use":["p9"],"as":"keep"}]}"#).contains("p9"));
    assert!(err(r#"{"items":[{"use":["p2"],"as":"keep"},{"use":["p2"],"as":"keep"}]}"#).contains("p2"));
    assert!(err(r#"{"items":[{"use":["p2"],"as":"place","motif":"独角兽"}]}"#).contains("独角兽"));
    assert!(err(r#"{"items":[],"extra":[{"name":"日","motif":"太阳","h":50}]}"#).contains("日"));
}

#[test]
fn extras_and_inline_motifs() {
    let d = scene();
    let r = run(&d, r#"{"motifs":[{"name":"测试石碑","class":"prop","parts":[{"polygon":[[0.3,0.1],[0.7,0.1],[0.7,0.97],[0.3,0.97]],"slot":"body"}]}],
      "items":[{"use":["p2"],"as":"place","name":"碑","motif":"测试石碑"}],
      "extra":[{"name":"日","motif":"太阳","h":60}],
      "relations":[{"rel":"above","a":"日","b":"碑","gap":40}]}"#);
    assert!(bb(&r, "日").max_y < bb(&r, "碑").min_y);
}

#[test]
fn merged_strokes_trace_into_one_outline() {
    let d = Draft::parse(&ink(&[vec![seg(&[(100.0, 400.0), (130.0, 200.0)]), seg(&[(600.0, 100.0), (100.0, 100.0)]).into_iter().map(|p| (p.0 * 0.5 + 80.0, p.1)).collect(),
        seg(&[(450.0, 150.0), (420.0, 400.0)])]])).unwrap();
    let r = run(&d, r##"{"items":[{"use":["p1","p2","p3"],"as":"trace","name":"屋","close":"direct","merge":"hull","paint":{"fill":"#aa8844"}}]}"##);
    let b = bb(&r, "屋");
    assert!(b.width() > 340.0 && b.height() > 290.0, "{:?}", b);
    assert_eq!(obj(&r, "屋").source_strokes, vec![1, 2, 3]);
}

#[test]
fn offline_reader_assigns_by_direction_and_pins() {
    let d = scene();
    let r = draft::run_offline(&d, &Opts { intent: "右边是阿里巴巴，左边是毛驴".into(), ..Default::default() }).unwrap();
    assert!((bb(&r, "毛驴").center().0 - 145.0).abs() < 10.0);
    assert!((bb(&r, "阿里巴巴").center().0 - 380.0).abs() < 10.0);
    let opts = Opts { pins: vec![(gid(&d, "p2"), "兔子".into()), ("p3".into(), "keep:板".into())], ..Default::default() };
    let r = draft::run_offline(&d, &opts).unwrap();
    assert_eq!(obj(&r, "兔子").origin, Origin::UserSpecified);
    assert!(matches!(obj(&r, "板").element, Element::Rect { .. }));
    assert_eq!(r.check.coverage, 1.0);
    // 模型给的解释不能推翻用户钉死的
    let r = draft::run(&d, &format!(r#"{{"items":[{{"use":["{}"],"as":"ignore","why":"x"}}]}}"#, gid(&d, "p2")), &opts).unwrap();
    bb(&r, "兔子");
}

#[test]
fn engineering_constraints_and_dimensions() {
    let d = part();
    assert_eq!(d.groups.len(), 1);
    let c = |k: &str| d.candidates.iter().find(|c| c.kind == k).unwrap_or_else(|| panic!("{} in {}", k, d.summary().0)).id.clone();
    let plan = format!(r#"{{"items":[{{"use":["p1"],"as":"keep","name":"板"}},{{"use":["p2"],"as":"keep","name":"孔1"}},{{"use":["p3"],"as":"keep","name":"孔2"}}],
      "accept":["{}","{}"],"scale":{{"of":"板","dim":"w","value":120,"unit":"mm"}},"dims":[{{"of":"孔1","dim":"d","value":20.4}}]}}"#, c("equal_radius"), c("center_h"));
    let r = run(&d, &plan);
    assert!(r.check.failures.is_empty(), "{:?}", r.check.failures);
    let (a, b) = (bb(&r, "孔1"), bb(&r, "孔2"));
    assert!((a.width() - 102.0).abs() < 0.5 && (b.width() - 102.0).abs() < 0.5, "{:?} {:?}", a, b);
    assert!((a.center().1 - b.center().1).abs() < 0.6);
    assert!((r.doc.parameters.params["mm_per_px"].0 - 0.2).abs() < 1e-3);
    assert!(r.doc.relations.len() >= 2);
    assert!(r.doc.visible_objects(RenderPurpose::Delivery).iter().any(|o| matches!(&o.element, Element::Text { content, .. } if content.contains("120"))));
}

#[test]
fn line_constraints_go_through_the_solver() {
    let d = Draft::parse(&ink(&[vec![seg(&[(100.0, 300.0), (400.0, 200.0)])], vec![seg(&[(160.0, 480.0), (440.0, 360.0)])]])).unwrap();
    let c = d.candidates.iter().find(|c| c.kind == "parallel").expect("parallel");
    let r = run(&d, &format!(r#"{{"items":[{{"use":["p1"],"as":"keep","name":"a"}},{{"use":["p2"],"as":"keep","name":"b"}}],"accept":["{}"],
        "relations":[{{"rel":"equal_length","a":"a","b":"b"}}]}}"#, c.id));
    let v = |n| match obj(&r, n).element { Element::Line { from, to } => (to.0 - from.0, to.1 - from.1), ref e => panic!("{:?}", e) };
    let (u, w) = (v("a"), v("b"));
    let (lu, lw) = (u.0.hypot(u.1), w.0.hypot(w.1));
    assert!(((u.0 * w.1 - u.1 * w.0) / (lu * lw)).abs() < 1e-3 && (lu - lw).abs() < 0.5, "{:?} {:?}", u, w);
    let e = draft::run(&d, r#"{"items":[{"use":["p1"],"as":"keep","name":"a"}],"relations":[{"rel":"length","a":"p1.e3","value":3}]}"#, &Opts::default()).err().unwrap();
    assert!(e.contains("p1.e3"), "{}", e);
}

#[test]
fn polygon_edges_can_be_constrained() {
    let d = Draft::parse(&ink(&[vec![loop_of(&[(200., 150.), (420., 150.), (420., 300.), (600., 300.), (600., 450.), (200., 450.)], 0.0, 1.0)]])).unwrap();
    let r = run(&d, r#"{"items":[{"use":["p1"],"as":"keep","name":"L"}],"scale":{"of":"L","dim":"w","value":400,"unit":"mm"},
      "dims":[{"of":"p1.e1","dim":"len","value":0}]}"#.replace("0}", "210}").as_str());
    assert!(!r.check.failures.iter().any(|f| f.contains("约束")));
    assert!(matches!(obj(&r, "L").element, Element::CubicPath { .. }));
}

#[test]
fn drifting_away_from_the_sketch_fails() {
    let d = scene();
    let base = r#""items":[{"use":["p2"],"as":"place","name":"人","motif":"阿里巴巴"},{"use":["p3"],"as":"place","name":"驴","motif":"毛驴"}]"#;
    let fail = |rel: &str| run(&d, &format!("{{{},\"relations\":[{}]}}", base, rel)).check.failures.join("|");
    assert!(fail(r#"{"rel":"set","a":"人","prop":"cx","value":700}"#).contains("人"));
    assert!(fail(r#"{"rel":"set","a":"人","prop":"h","value":60}"#).contains("尺寸"));
    assert!(fail(r#"{"rel":"right_of","a":"人","b":"驴"}"#).contains("顺序"));
    let r = run(&d, r#"{"items":[{"use":["p4"],"as":"trace","name":"山","through":[[0,0],[0.5,1],[1,0]]}]}"#);
    assert!(r.check.failures.iter().any(|f| f.contains("轮廓")), "{:?}", r.check.failures);
}

#[test]
fn user_given_dimension_may_exceed_tolerance() {
    let d = part();
    let plan = r#"{"items":[{"use":["p1"],"as":"keep","name":"板"},{"use":["p2"],"as":"keep","name":"孔"}],
      "scale":{"of":"板","dim":"w","value":120,"unit":"mm"},"dims":[{"of":"孔","dim":"d","value":30}]}"#;
    assert!(!run(&d, plan).check.failures.is_empty());
    let r = draft::run(&d, plan, &Opts { intent: "板宽 120mm，左孔直径 30".into(), ..Default::default() }).unwrap();
    assert!(r.check.failures.is_empty(), "{:?}", r.check.failures);
    assert!(!r.check.relaxed.is_empty());
}

#[test]
fn interactions_follow_sketch_sides() {
    let d = scene();
    let r = run(&d, r#"{"items":[{"use":["p3"],"as":"place","name":"人","motif":"阿里巴巴"},{"use":["p2"],"as":"place","name":"驴","motif":"毛驴"}],
      "relations":[{"rel":"lead","a":"人","b":"驴"}]}"#);
    assert!(bb(&r, "驴").center().0 < bb(&r, "人").center().0);
    assert!(!r.check.relaxed.is_empty());
}

#[test]
fn slender_characters_keep_their_sketched_height() {
    let d = scene();
    let r = run(&d, r#"{"items":[{"use":["p2"],"as":"place","name":"人","motif":"阿里巴巴"}]}"#);
    assert!((bb(&r, "人").height() - 195.0).abs() < 12.0, "{:?}", bb(&r, "人"));
}

#[test]
fn qualified_ids_and_repeated_relations_are_tolerated() {
    let d = part();
    assert_eq!(d.select("g1.p2").unwrap(), vec![1]);
    assert!(d.select("g1.p9").is_err());
    let r = run(&d, r#"{"items":[{"use":["g1.p2"],"as":"keep","name":"a"},{"use":["p3"],"as":"keep","name":"b"}],
      "relations":[{"rel":"center_h","a":"a","b":"b"},{"rel":"center_h","a":"p3","b":"a"}]}"#);
    assert_eq!(r.doc.relations.iter().filter(|x| x.tag.starts_with("center_h")).count(), 1);
}

#[test]
fn every_candidate_can_be_accepted_without_panicking() {
    let d = Draft::parse(include_str!("../../../examples/draft/meadow.ink.json")).unwrap();
    for c in &d.candidates { let _ = draft::run(&d, &format!(r#"{{"items":[],"accept":["{}"]}}"#, c.id), &Opts::default()); }
    assert!(draft::run(&part(), r#"{"items":[],"relations":[{"rel":"inside","a":"p1"}]}"#, &Opts::default()).is_err());
}

#[test]
fn distant_interactions_keep_the_sketched_spacing() {
    let d = Draft::parse(&ink(&[vec![rect(100.0, 300.0, 80.0, 200.0)], vec![rect(560.0, 300.0, 80.0, 200.0)], vec![rect(760.0, 240.0, 120.0, 100.0)]])).unwrap();
    let items = r#""items":[{"use":"p1","as":"place","name":"A","motif":"阿里巴巴"},{"use":"p2","as":"place","name":"B","motif":"阿里巴巴"},{"use":"p3","as":"keep","name":"牌"}]"#;
    for (k, b) in [("look_at", "B"), ("face", "B"), ("point_at", "B"), ("chase", "B"), ("look_at", "牌"), ("point_at", "牌")] {
        let r = run(&d, &format!(r#"{{{},"relations":[{{"rel":"{}","a":"A","b":"{}"}}]}}"#, items, k, b));
        assert!(r.check.failures.is_empty(), "{} {}: {:?}", k, b, r.check.failures);
        assert!((bb(&r, "A").center().0 - 140.0).abs() < 8.0, "{} {:?}", k, bb(&r, "A"));
        assert!((bb(&r, "B").center().0 - 600.0).abs() < 8.0, "{} {:?}", k, bb(&r, "B"));
    }
    run(&d, &format!(r#"{{{},"relations":[{{"rel":"sit_on","a":"A","b":"牌"}}]}}"#, items));
}

#[test]
fn inline_motifs_cannot_overwrite_existing_ones() {
    let d = scene();
    let def = r#"{"name":"回归测试碑","class":"prop","parts":[{"polygon":[[0.3,0.1],[0.7,0.1],[0.7,0.97],[0.3,0.97]],"slot":"body"}]}"#;
    let plan = format!(r#"{{"motifs":[{}],"items":[{{"use":"p2","as":"place","motif":"回归测试碑"}}]}}"#, def);
    let r = run(&d, &plan);
    motifs::register(motifs::MotifDef::from_json(&r.doc.motif_defs[0].1).unwrap()).unwrap();
    // 同一份解释单可以再次回放
    let again = draft::run(&d, &r.plan, &Opts::default());
    let clash = draft::run(&d, r#"{"motifs":[{"name":"回归测试碑","base":"毛驴"}],"items":[]}"#, &Opts::default());
    motifs::restore_user("回归测试碑", None);
    assert!(again.is_ok(), "{:?}", again.err());
    assert!(clash.err().is_some_and(|e| e.contains("回归测试碑")));
}

#[test]
fn width_and_height_dimensions_rescale_round_shapes() {
    let d = Draft::parse(&ink(&[vec![circ(150.0, 300.0, 50.0)], vec![ell((450.0, 300.0), 100.0, 50.0, 0.0, 0.0, 360.0)],
        vec![ell((800.0, 300.0), 100.0, 50.0, 90.0, 0.0, 360.0)], vec![rect(300.0, 450.0, 300.0, 100.0)]])).unwrap();
    let r = run(&d, r#"{"items":[],"dims":[{"of":"p1","dim":"h","value":120},{"of":"p2","dim":"w","value":240},{"of":"p3","dim":"w","value":130},{"of":"p4.e2","dim":"len","value":80}]}"#);
    for (n, w, h) in [("p1", 120.0, 120.0), ("p2", 240.0, 100.0), ("p3", 130.0, 200.0), ("p4", 300.0, 80.0)] {
        let b = bb(&r, n);
        assert!((b.width() - w).abs() < 1.0 && (b.height() - h).abs() < 1.0, "{} {:?}", n, b);
    }
}

#[test]
fn tilted_ellipses_are_laid_out_by_their_true_extent() {
    let d = Draft::parse(&ink(&[vec![ell((650.0, 250.0), 150.0, 50.0, 75.0, 0.0, 360.0)], vec![rect(100.0, 300.0, 350.0, 98.0)]])).unwrap();
    let want = d.prims[0].bbox;
    let r = run(&d, r#"{"items":[{"use":"p1","as":"keep","name":"石"},{"use":"p2","as":"keep","name":"台"}],"relations":[{"rel":"set","a":"石","prop":"bottom","value":400}]}"#);
    let Element::Ellipse { center, semi_major, semi_minor, rotation } = obj(&r, "石").element else { panic!() };
    let half = (semi_major * rotation.sin()).hypot(semi_minor * rotation.cos());
    assert!((center.1 + half - 400.0).abs() < 0.5 && (center.0 - 650.0).abs() < 1.0, "{:?} {:?}", center, want);
}

#[test]
fn a_dimension_survives_equalizing_relations() {
    let d = Draft::parse(&ink(&(0..4).map(|i| vec![rect(50.0 + 200.0 * i as f64, 200.0, 100.0, 100.0)]).collect::<Vec<_>>())).unwrap();
    let opts = Opts { intent: "宽 140".into(), ..Default::default() };
    for prop in ["w", "size"] {
        let r = draft::run(&d, &format!(r#"{{"items":[],"dims":[{{"of":"p3","dim":"w","value":140}}],"relations":[{{"rel":"same","items":["p1","p2","p3","p4"],"prop":"{}"}}]}}"#, prop), &opts).unwrap();
        if prop == "w" { assert!(r.check.failures.is_empty(), "{:?}", r.check.failures); }
        for n in ["p1", "p2", "p3", "p4"] { assert!((bb(&r, n).width() - 140.0).abs() < 0.5, "{} {:?}", n, bb(&r, n)); }
    }
    let p = part();
    let r = run(&p, r#"{"items":[],"dims":[{"of":"p1","dim":"h","value":290}],"relations":[{"rel":"center_in","a":"p2","b":"p1"}]}"#);
    assert!((bb(&r, "p1").center().1 - 300.0).abs() < 1.0 && (bb(&r, "p2").center().0 - 500.0).abs() < 1.0, "{:?}", bb(&r, "p1"));
}

#[test]
fn spoken_and_fullwidth_dimensions_count_as_user_given() {
    let d = part();
    let plan = r#"{"items":[{"use":["p1"],"as":"keep","name":"板"},{"use":["p2"],"as":"keep","name":"孔"}],
      "scale":{"of":"板","dim":"w","value":120,"unit":"mm"},"dims":[{"of":"孔","dim":"d","value":30}]}"#;
    let with = |t: &str| draft::run(&d, plan, &Opts { intent: t.into(), ..Default::default() }).unwrap().check;
    for t in ["板宽一百二十毫米，左孔直径三十", "板宽120，左孔直径是三十毫米", "孔径改为三十", "孔直径：３０毫米"] {
        let c = with(t);
        assert!(c.ok(), "{} {:?}", t, c.failures);
    }
    for t in ["板宽120，三十个人", "板宽120，左孔直径三十二"] { assert!(!with(t).ok(), "{}", t); }
    let n = |t| draft::numbers::spoken(t);
    assert_eq!(n("宽一百五"), vec![150.0]);
    assert_eq!(n("长度二百零五，高十二点五"), vec![205.0, 12.5]);
    assert_eq!(n("两米半高，一米二宽"), vec![2.5, 1.2]);
    assert_eq!(n("改成三千二"), vec![3200.0]);
    assert_eq!(n("八十乘六十毫米"), vec![80.0, 60.0]);
    assert_eq!(n("尺寸为两千"), vec![2000.0]);
    assert!(n("一个人站在三座山前，一样高，十分高兴，统一").is_empty(), "{:?}", n("一个人站在三座山前，一样高，十分高兴，统一"));
}

#[test]
fn sketched_ridges_are_traced_instead_of_templated() {
    let d = scene();
    let plan = r#"{"items":[{"use":["p1"],"as":"keep","name":"地面"},{"use":["p4"],"as":"place","name":"远方","motif":"大山","layer":"background"}],
      "relations":[{"rel":"on","a":"远方","b":"地面"}]}"#;
    let opts = Opts { intent: "一座山".into(), ..Default::default() };
    let (fixed, notes) = draft::compile::trace_terrain(&d, plan, &opts);
    assert_eq!(notes.len(), 1, "{:?}", notes);
    let r = draft::run(&d, &fixed, &opts).unwrap();
    assert!(matches!(obj(&r, "远方").element, Element::CubicPath { closed: true, .. }), "{:?}", obj(&r, "远方").element);
    assert!(r.check.ok() && r.check.missed.is_empty(), "{:?}", r.check);
    assert!((bb(&r, "远方").width() - 340.0).abs() < 5.0);
    // 明示用模板、方框占位、角色占位都照旧
    let keep = Opts { intent: "用大山模板".into(), ..Default::default() };
    assert!(draft::compile::trace_terrain(&d, plan, &keep).1.is_empty());
    assert!(draft::compile::trace_terrain(&d, &plan.replace("p4", "p3"), &opts).1.is_empty());
    assert!(draft::compile::trace_terrain(&d, &plan.replace("大山", "毛驴"), &opts).1.is_empty());
    let r = draft::run_offline(&d, &opts).unwrap();
    assert!(matches!(obj(&r, "大山").element, Element::CubicPath { closed: true, .. }));
}

#[test]
fn equal_length_between_rect_edges() {
    let d = Draft::parse(&ink(&[vec![rect(100.0, 200.0, 200.0, 100.0)], vec![rect(500.0, 200.0, 208.0, 100.0)]])).unwrap();
    let items = r#""items":[{"use":["p1"],"as":"keep","name":"a"},{"use":["p2"],"as":"keep","name":"b"}],"relations":[{"rel":"equal_length","a":"a.e1","b":"b.e1"}]"#;
    let r = run(&d, &format!("{{{}}}", items));
    assert!((bb(&r, "a").width() - 204.0).abs() < 0.5 && (bb(&r, "b").width() - 204.0).abs() < 0.5, "{:?}", bb(&r, "a"));
    let r = run(&d, &format!(r#"{{{},"dims":[{{"of":"b","dim":"w","value":210}}]}}"#, items));
    assert!((bb(&r, "a").width() - 210.0).abs() < 0.5);
    let r = run(&d, &format!("{{{}}}", items.replace("b.e1", "a.e3")));
    assert!((bb(&r, "a").width() - 200.0).abs() < 0.5);
}

#[test]
fn small_wobbly_ellipses_are_not_polygons() {
    let d = Draft::parse(include_str!("../../../examples/draft/meadow.ink.json")).unwrap();
    assert_eq!(d.prims[7].fit.shape.kind(), "ellipse");
}
