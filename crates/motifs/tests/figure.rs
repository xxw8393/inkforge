use motifs::{check_params, content_bbox, Frame, Part};

fn parts(l: &str) -> Vec<Part> {
    assert!(check_params(l).is_empty(), "{}：{:?}", l, check_params(l));
    motifs::unit_parts(l).unwrap_or_else(|| panic!("没有模板 {}", l)).1
}
fn bbox(ps: &[Part], slot: Option<&str>) -> [f64; 4] {
    let sel: Vec<Part> = ps.iter().filter(|p| slot.is_none_or(|s| p.slot.as_deref() == Some(s))).cloned().collect();
    let segs = motifs::to_segments(&sel);
    assert!(!segs.is_empty(), "缺槽位 {:?}", slot);
    segs.iter().flat_map(|(a, b)| [*a, *b]).fold([9.0, 9.0, -9.0, -9.0], |b: [f64; 4], (x, y)| [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)])
}
fn mid(b: [f64; 4]) -> [f64; 2] { [(b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0] }
fn h(b: [f64; 4]) -> f64 { b[3] - b[1] }
fn w(b: [f64; 4]) -> f64 { b[2] - b[0] }

#[test]
fn rig_turns_the_figure_and_bends_joints() {
    let front = parts("阿里巴巴");
    for v in ["three_quarter", "side", "back"] {
        let p = parts(&format!("阿里巴巴(view={})", v));
        for s in ["robe", "head", "turban", "forearm_r", "thigh_r", "shin_r", "hand_r", "foot_r"] { bbox(&p, Some(s)); }
        assert!((h(bbox(&p, None)) - h(bbox(&front, None))).abs() < 0.06, "{} 身高不变", v);
    }
    let side = parts("阿里巴巴(view=side)");
    assert!(w(bbox(&side, Some("robe"))) < 0.75 * w(bbox(&front, Some("robe"))));
    assert!(mid(bbox(&side, Some("beard")))[0] > mid(bbox(&side, Some("head")))[0], "侧脸朝右");
    let left = parts("阿里巴巴(视角=侧面,facing=left)");
    assert!(mid(bbox(&left, Some("beard")))[0] < mid(bbox(&left, Some("head")))[0]);
    assert!(!parts("阿里巴巴(view=back)").iter().any(|p| matches!(p.slot.as_deref(), Some("eyes" | "mouth"))));
    let bent = parts("阿里巴巴(view=side,arm_r=90,elbow_r=80)");
    assert!(mid(bbox(&bent, Some("forearm_r")))[1] < mid(bbox(&bent, Some("arm_r")))[1], "屈肘后前臂向上");
}

#[test]
fn action_library_keeps_feet_down_and_scale_honest() {
    let stand = bbox(&parts("阿里巴巴"), None);
    for a in ["stand", "sit", "kneel", "crouch", "run", "bow", "lie", "fight", "carry", "shoulder", "ride", "lean", "hug", "reach", "point", "look_back_lead"] {
        let l = format!("大盗(pose={})", a);
        let b = bbox(&parts(&l), None);
        assert!((b[3] - stand[3]).abs() < 0.03, "{} 落地 {:?}", a, b);
        let real = motifs::posed_height(&l).unwrap();
        assert!((real / h(b) - 1.85 / h(stand)).abs() < 0.05, "{} 按站立身高换算", a);
    }
    assert_eq!(motifs::posed_height("阿里巴巴(pose=walk)"), Some(1.85));
    assert!(h(bbox(&parts("阿里巴巴(pose=sit)"), None)) < 0.85 * h(stand));
    let lie = bbox(&parts("阿里巴巴(姿态=躺)"), None);
    assert!(w(lie) > h(lie));
}

#[test]
fn faces_hands_and_outfits_are_composable() {
    let base = parts("阿里巴巴");
    let only_face = parts("阿里巴巴(expr=angry)");
    assert_eq!(bbox(&only_face, Some("robe")), bbox(&base, Some("robe")), "只换表情不动身体");
    for kv in ["expr=happy", "表情=悲", "expr=surprised", "expr=scared", "expr=sleep", "face=round", "face=long", "face=square",
        "hair=short", "hair=long", "hair=bun", "hair=bald", "facial=none", "facial=goatee", "facial=beard",
        "hat=none", "hat=turban", "hat=cap", "hat=helmet", "hat=hood", "outfit=tunic", "outfit=dress", "outfit=armor", "outfit=vest",
        "build=fat", "build=thin", "build=old", "gesture=open", "gesture=point", "gesture=fist"] {
        assert!(parts(&format!("阿里巴巴({})", kv)) != base, "{}", kv);
        let other = if kv == "facial=beard" { "阿里巴巴(view=side,facial=none)" } else { "阿里巴巴(view=side)" };
        assert!(parts(&format!("阿里巴巴(view=side,{})", kv)) != parts(other), "侧面 {}", kv);
    }
    assert!(!check_params("阿里巴巴(expr=nope)").is_empty());
    assert!(!check_params("毛驴(expr=happy)").is_empty());
    let def = motifs::MotifDef::from_json(r#"{"name":"测试驼背翁","base":"阿里巴巴","figure":{"build":"old","outfit":"tunic"}}"#).unwrap();
    assert_eq!(motifs::MotifDef::from_json(&def.to_json()).unwrap(), def);
    motifs::register(def).unwrap();
    assert_ne!(parts("测试驼背翁"), base);
    let mut flat = motifs::flatten("测试驼背翁").unwrap();
    flat.name = "测试驼背翁成品".into();
    motifs::register(flat).unwrap();
    for q in ["", "(view=side,pose=sit)"] { assert_eq!(parts(&format!("测试驼背翁{}", q)), parts(&format!("测试驼背翁成品{}", q))); }
}

#[test]
fn crowd_varies_each_member() {
    let one = bbox(&parts("大盗"), None);
    let c = bbox(&parts("大盗(crowd=12)"), None);
    assert!(w(c) > 4.0 * w(one));
    assert_ne!(parts("大盗(crowd=5,seed=1)"), parts("大盗(crowd=5,seed=2)"));
    assert!(content_bbox("大盗(crowd=40)", &Frame { x0: 0.0, y0: 0.0, x1: 100.0, y1: 100.0 }).is_some());
}

#[test]
fn handheld_props_carry_grip_points() {
    for n in ["油灯", "长剑", "斧头", "柴捆", "钱袋", "手杖", "火把", "盾牌"] {
        parts(n);
        assert!(motifs::height_of(n).is_some_and(|h| h < 1.8), "{}", n);
        assert!(motifs::ports_of(n).iter().any(|(p, _, _)| p == "grip"), "{}", n);
        assert!(motifs::lint(n).is_empty(), "{:?}", motifs::lint(n));
    }
    for n in ["木凳", "木桌"] { assert!(motifs::lint(n).is_empty() && !motifs::is_placeholder(n), "{:?}", motifs::lint(n)); }
}

#[test]
fn custom_and_traced_figures_can_be_rigged() {
    let def = motifs::MotifDef::from_json(r##"{"name":"测试纸片偶","class":"character","fit":"contain","rig":"human","parts":[
        {"ellipse":[0.5,0.15,0.1,0.1],"ink":"skin"},{"d":"M 0.35 0.24 L 0.65 0.24 L 0.65 0.98 L 0.35 0.98 Z","ink":"accent"}]}"##).unwrap();
    motifs::register(def).unwrap();
    assert!(parts("测试纸片偶(pose=sit)").iter().any(|p| p.slot.as_deref() == Some("thigh_r")));
    let s = 96u32;
    let mut img = vec![0u8; (s * s * 4) as usize];
    for y in 0..s { for x in 0..s {
        let i = ((y * s + x) * 4) as usize;
        let (dx, dy) = (x as f64 - 48.0, y as f64 - 20.0);
        if dx * dx + dy * dy < 100.0 { img[i..i + 4].copy_from_slice(&[220, 160, 110, 255]); }
        if (36..60).contains(&x) && (28..90).contains(&y) { img[i..i + 4].copy_from_slice(&[40, 80, 180, 255]); }
    } }
    let t = motifs::trace::trace(&img, s, s, "测试描人", &motifs::trace::TraceOptions { colors: 2, human: true, ..Default::default() }).unwrap();
    assert!(t.parts.iter().any(|p| p.part.slot.as_deref() == Some("head")));
    motifs::register(t).unwrap();
    parts("测试描人(view=side,pose=walk)");
}
