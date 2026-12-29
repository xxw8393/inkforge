//! inkforge draft / refine 端到端：三份样例草图。
use ink_core::json::{self, J};
use std::path::PathBuf;
use std::process::{Command, Output};

fn root() -> PathBuf { PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/draft") }
fn tmp(n: &str) -> PathBuf { let d = std::env::temp_dir().join(format!("inkforge-it-{}-{}", n, std::process::id())); let _ = std::fs::remove_dir_all(&d); d }

fn cli(out: &PathBuf, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_inkforge")).args(args).env("INKFORGE_OUT", out)
        .env("INKFORGE_ENDPOINT", "http://127.0.0.1:9/v1/chat/completions").env_remove("INKFORGE_MODEL").output().unwrap()
}
fn path(f: &str) -> String { root().join(f).display().to_string() }
fn read(out: &PathBuf, f: &str) -> String { std::fs::read_to_string(out.join(f)).unwrap_or_else(|_| panic!("缺 {}", f)) }
fn ok(o: &Output) -> String { assert!(o.status.success(), "{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)); String::from_utf8_lossy(&o.stdout).into() }

/// 用同一份解释单在进程内重建，便于断言几何
fn replay(name: &str) -> (draft::Draft, draft::Outcome) {
    let dir = tmp(name);
    let (ink, plan) = (path(&format!("{}.ink.json", name)), path(&format!("{}.plan.json", name)));
    ok(&cli(&dir, &["refine", &ink, "--plan", &plan]));
    for f in ["draft.json", "draft-preview.svg", "plan.json", "refine-batch.json", "refined.svg", "refined.dxf", "refined.png", "refined-scene.json", "refine-report.txt"] {
        assert!(dir.join(f).exists(), "缺 {}", f);
    }
    let d = draft::Draft::parse(&std::fs::read_to_string(ink).unwrap()).unwrap();
    // plan.json 可再次回放，结果逐字节一致
    let again = tmp(&format!("{}2", name));
    ok(&cli(&again, &["refine", &path(&format!("{}.ink.json", name)), "--plan", &dir.join("plan.json").display().to_string()]));
    assert_eq!(read(&dir, "refined.svg"), read(&again, "refined.svg"));
    let r = draft::run(&d, &std::fs::read_to_string(plan).unwrap(), &Default::default()).unwrap();
    assert!(r.check.failures.is_empty(), "{:?}", r.check.failures);
    assert!(r.check.unmentioned.is_empty(), "{:?}", r.check.unmentioned);
    let scene: J = json::parse(&read(&dir, "refined-scene.json")).unwrap();
    assert!(scene.obj().is_some());
    let _ = (std::fs::remove_dir_all(dir), std::fs::remove_dir_all(again));
    (d, r)
}
fn ob<'a>(r: &'a draft::Outcome, n: &str) -> &'a ink_core::SceneObject { &r.doc.objects[&r.doc.object_by_name(n).unwrap_or_else(|| panic!("没有 {}", n))] }
fn bb(r: &draft::Outcome, n: &str) -> ink_core::BBox { commands::compose::visual_bbox(&ob(r, n).element) }

#[test]
fn draft_command_prints_numbered_summary() {
    let dir = tmp("draft");
    let s = ok(&cli(&dir, &["draft", &path("meadow.ink.json")]));
    assert!(s.contains("g1") && s.contains("p1"), "{}", s);
    assert!(dir.join("draft.json").exists() && dir.join("draft-preview.svg").exists());
}

#[test]
fn e2e_illustration() {
    let (d, r) = replay("meadow");
    assert_eq!(d.groups.len(), 4, "{}", d.summary().0);
    let (man, donkey, hill) = (bb(&r, "人"), bb(&r, "驴"), bb(&r, "山"));
    assert!(man.center().0 < donkey.center().0 && donkey.center().0 < hill.center().0);
    assert!((man.max_y - 500.0).abs() < 3.0 && (donkey.max_y - 500.0).abs() < 3.0, "{:?} {:?}", man, donkey);
    assert!((man.center().0 - 150.0).abs() < 8.0 && (hill.min_y - 150.0).abs() < 10.0);
    assert_eq!(ob(&r, "人").source_strokes, vec![2, 3, 4, 5]);
    assert_eq!(ob(&r, "驴").source_strokes, vec![6, 7, 8, 9, 10]);
    assert_eq!(ob(&r, "山").source_strokes, vec![11]);
}

#[test]
fn e2e_plate_with_holes() {
    let (_, r) = replay("plate");
    let (a, b, plate) = (bb(&r, "左孔"), bb(&r, "右孔"), bb(&r, "板"));
    let k = 150.0 / plate.width();
    assert!((r.doc.parameters.params["mm_per_px"].0 - k).abs() < 1e-6);
    assert!((a.width() * k - 25.0).abs() < 0.1 && (b.width() - a.width()).abs() < 0.2);
    assert!((a.center().1 - b.center().1).abs() < 0.5);
    for (n, id) in [("板", 1), ("左孔", 2), ("右孔", 3), ("小孔", 4), ("槽", 5)] { assert_eq!(ob(&r, n).source_strokes, vec![id]); }
    assert!(matches!(ob(&r, "槽").element, ink_core::Element::Rect { .. }));
    let tags: Vec<&str> = r.doc.relations.iter().map(|x| x.tag.as_str()).collect();
    assert!(tags.iter().any(|t| t.starts_with("equal_radius")) && tags.iter().any(|t| t.starts_with("center_h")), "{:?}", tags);
}

#[test]
fn e2e_mixed_character_on_exact_platform() {
    let (_, r) = replay("platform");
    let (p, man, chest) = (bb(&r, "平台"), bb(&r, "人"), bb(&r, "箱"));
    assert!((p.width() - 640.0).abs() < 6.0 && (p.min_y - 400.0).abs() < 4.0, "{:?}", p);
    assert!((man.max_y - p.min_y).abs() < 0.5 && (chest.max_y - p.min_y).abs() < 0.5);
    assert!(man.center().0 < chest.center().0);
    assert!((bb(&r, "孔1").center().1 - bb(&r, "孔2").center().1).abs() < 0.5);
    assert_eq!(ob(&r, "平台").origin, ink_core::Origin::Geometric);
    assert_eq!(ob(&r, "平台").source_strokes, vec![1]);
    assert_eq!(ob(&r, "箱").source_strokes, vec![8]);
}

#[test]
fn offline_and_unreachable_model_both_degrade() {
    let dir = tmp("off");
    let ink = path("meadow.ink.json");
    ok(&cli(&dir, &["refine", &ink, "--offline", "--intent", "左边是阿里巴巴，右边是毛驴"]));
    assert!(read(&dir, "plan.json").contains("毛驴"));
    ok(&cli(&dir, &["refine", &ink, "--intent", "左边是阿里巴巴"]));
    let rep = read(&dir, "refine-report.txt");
    assert!(rep.contains("降级"), "{}", rep);
    assert!(!cli(&dir, &["refine", &ink, "--offline", "--label", "g9=毛驴"]).status.success());
    ok(&cli(&dir, &["refine", &ink, "--offline", "--label", "p1=guide:地"]));
    assert!(read(&dir, "refined-scene.json").contains("UserSpecified") || read(&dir, "refined-scene.json").contains("user_specified"));
}

#[test]
fn failing_fixed_plan_reports_and_exits_nonzero() {
    let dir = tmp("bad");
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("bad.json");
    std::fs::write(&f, r#"{"items":[{"use":"p1","as":"keep","name":"地"}],"relations":[{"rel":"set","a":"地","prop":"top","value":100}]}"#).unwrap();
    let o = cli(&dir, &["refine", &path("meadow.ink.json"), "--plan", f.to_str().unwrap()]);
    assert!(!o.status.success());
    assert!(read(&dir, "refine-report.txt").contains("偏离"));
}

#[test]
fn refine_prompt_is_exportable() {
    let s = ok(&cli(&tmp("p"), &["prompt", "refine"]));
    for k in ["keep", "place", "trace", "guide", "ignore", "accept"] { assert!(s.contains(k)); }
}

#[test]
fn only_passing_runs_save_motifs() {
    let dir = tmp("save");
    let lib = dir.join("lib");
    std::fs::create_dir_all(&lib).unwrap();
    let f = dir.join("p.json");
    let go = |y: u32| {
        std::fs::write(&f, format!(r#"{{"motifs":[{{"name":"保存测试驴","base":"毛驴"}}],"items":[{{"use":"p1","as":"keep","name":"地"}}],"relations":[{{"rel":"set","a":"地","prop":"top","value":{}}}]}}"#, y)).unwrap();
        Command::new(env!("CARGO_BIN_EXE_inkforge")).args(["refine", &path("meadow.ink.json"), "--plan", f.to_str().unwrap()])
            .env("INKFORGE_OUT", &dir).env("INKFORGE_MOTIF_DIR", &lib).env_remove("INKFORGE_MOTIF_SAVE").output().unwrap()
    };
    assert!(!go(100).status.success());
    assert_eq!(std::fs::read_dir(&lib).unwrap().count(), 0);
    ok(&go(500));
    assert_eq!(std::fs::read_dir(&lib).unwrap().count(), 1);
    ok(&go(500));
    let _ = std::fs::remove_dir_all(dir);
}
