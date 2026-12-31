//! draft / refine：手绘 → 草图底稿 → 解释单 → 成品，带偏离检查与重试。

use draft::{Check, Draft, Opts, Outcome};
use ink_core::{Element, RenderPurpose};
use providers::http::CurlProvider;
use providers::prompts::build_refine_user_prompt;

pub const ROUNDS: usize = 3;

pub struct Refined {
    pub out: Outcome,
    pub ok: bool,
    pub log: Vec<String>,
}

/// 给模型（或外部 agent）看的底稿与可用模板
pub fn state(d: &Draft, opts: &Opts) -> Result<String, String> {
    let pins = draft::compile::pinned(d, opts)?;
    let (sum, note) = d.summary();
    let mut s = format!("草图底稿：\n{}", sum);
    if let Some(n) = note { s += &format!("（{}）\n", n); }
    if !pins.is_empty() {
        s += "用户已钉死：\n";
        for (id, n, what) in &pins { s += &format!("  {} → 名字「{}」，{}\n", id, n, what); }
    }
    let all: Vec<String> = motifs::library().into_iter().map(|m| m.name).collect();
    s += &format!("可用模板：{}\n", all.join("、"));
    let focus: String = pins.iter().map(|p| p.2.clone()).chain([opts.intent.clone()]).collect::<Vec<_>>().join("，");
    let recalled = providers::recall_motifs(&focus, 8);
    if !recalled.is_empty() { s += &format!("可能用到的模板细节：{}\n", recalled.join("；")); }
    Ok(s)
}

fn name_of(o: &Outcome, id: u64) -> String { o.doc.names.iter().find(|(_, &v)| v == id).map(|(k, _)| k.clone()).unwrap_or(format!("#{}", id)) }

/// 原有硬门禁。草图里两笔本来就套在一起的重复只提示。
fn gates(o: &mut Outcome) {
    let vp = evidence::Viewport::of(&o.doc, 20.0);
    let bb = ink_core::BBox { min_x: vp.min_x, min_y: vp.min_y, max_x: vp.max_x, max_y: vp.max_y };
    let ops = exporters::ir::build_display_list(&o.doc, exporters::Theme::Delivery, RenderPurpose::Delivery, true);
    let g = exporters::gates::evaluate_gates(&o.doc, &ops, bb, 0, None);
    for f in &g.failures {
        if !f.starts_with("duplicate_iou") { o.check.failures.push(format!("门禁未通过：{}", f)); }
    }
    if g.duplicate_iou_count == 0 { return; }
    let vis = o.doc.visible_objects(RenderPurpose::Delivery);
    let area = |b: &ink_core::BBox| b.width() * b.height();
    for (i, a) in vis.iter().enumerate() { for b in &vis[i + 1..] {
        let same = match (&a.element, &b.element) {
            (Element::SemanticInstance { label: x, .. }, Element::SemanticInstance { label: y, .. }) => x == y,
            (Element::Rect { .. }, Element::Rect { .. }) | (Element::Ellipse { .. }, Element::Ellipse { .. }) | (Element::Triangle { .. }, Element::Triangle { .. }) => true,
            _ => false,
        };
        if !same || a.layer != b.layer { continue; }
        let boxf = |e: &Element| match e { Element::SemanticInstance { bbox, .. } => *bbox, e => commands::compose::visual_bbox(e) };
        let (p, q) = (boxf(&a.element), boxf(&b.element));
        let inter = (p.max_x.min(q.max_x) - p.min_x.max(q.min_x)).max(0.0) * (p.max_y.min(q.max_y) - p.min_y.max(q.min_y)).max(0.0);
        if inter / (area(&p) + area(&q) - inter).max(1e-9) <= 0.65 { continue; }
        let what = format!("{} 与 {} 几乎重叠", name_of(o, a.id), name_of(o, b.id));
        let own = !a.source_strokes.is_empty() && !b.source_strokes.is_empty() && !a.source_strokes.iter().any(|s| b.source_strokes.contains(s));
        if own { o.check.warnings.push(format!("{}（来自草图里不同的笔画，保留）", what)); } else { o.check.failures.push(format!("门禁未通过：{}", what)); }
    } }
}

/// 意图里提到但没落实的主体或动作
fn soft(o: &Outcome, intent: &str) -> Vec<String> {
    let mut v: Vec<String> = o.check.missed.iter().filter(|m| motifs::class(m) != Some(motifs::Class::Terrain))
        .map(|m| format!("意图提到「{}」但没用上；确属该主体就选一个组用 place，草图里没有就用 extra", m)).collect();
    let mut wants = motifs::tether::act_intents(intent);
    if let Some((a, b)) = motifs::tether::lead_intent(intent) { wants.push(("lead", a, b)); }
    let is = |id: u64, want: &str| matches!(&o.doc.objects[&id].element, Element::SemanticInstance { label, .. } if motifs::resolve(label).is_some_and(|r| r.name == want));
    let (th, acts) = (motifs::tether::tethers(&o.doc), motifs::tether::acts(&o.doc));
    for (k, a, b) in wants {
        let done = match k { "look_at" => true, "lead" | "hold" => th.iter().any(|t| t.lead == (k == "lead") && is(t.holder, &a)), _ => acts.iter().any(|x| x.kind == k && is(x.a, &a)) };
        if !done { v.push(format!("意图里 {} 和 {} 之间有互动，疑似缺少关系 {{\"rel\":\"{}\",\"a\":…,\"b\":…}}", a, b, k)); }
    }
    v
}

fn with_defs<T>(defs: &[(String, String)], f: &mut impl FnMut() -> T) -> T {
    let prev: Vec<_> = defs.iter().map(|(n, j)| {
        let p = (n.clone(), motifs::user_def(n));
        if let Ok(def) = motifs::MotifDef::from_json(j) { let _ = motifs::register(def); }
        p
    }).collect();
    let r = f();
    for (n, p) in prev.into_iter().rev() { motifs::restore_user(&n, p); }
    r
}

/// 选定结果后把随解释单带来的模板留在本进程
pub fn adopt(o: &Outcome) {
    for (_, j) in &o.doc.motif_defs { if let Ok(def) = motifs::MotifDef::from_json(j) { let _ = motifs::register(def); } }
}

fn attempt(d: &Draft, plan: &str, opts: &Opts) -> Result<(Outcome, Vec<String>), String> {
    let mut o = draft::run(d, plan, opts)?;
    let defs = o.doc.motif_defs.clone();
    let s = with_defs(&defs, &mut || { gates(&mut o); soft(&o, &opts.intent) });
    o.check.score -= 5.0 * s.len() as f64;
    Ok((o, s))
}

fn fallback(d: &Draft, mut log: Vec<String>) -> Result<Refined, String> {
    log.push("没有合格的解释，改为输出规整后的草图".into());
    Ok(Refined { out: draft::compile::plain(d)?, ok: false, log })
}

pub fn from_plan(d: &Draft, plan: &str, opts: &Opts) -> Result<Refined, String> {
    draft::compile::pinned(d, opts)?;
    let (mut o, s) = attempt(d, plan, opts)?;
    o.check.warnings.extend(s);
    Ok(Refined { ok: o.check.ok(), out: o, log: vec!["解释来源：给定的解释单".into()] })
}

pub fn offline(d: &Draft, opts: &Opts, mut log: Vec<String>) -> Result<Refined, String> {
    draft::compile::pinned(d, opts)?;
    log.push("解释来源：本地解释器".into());
    let mut o = draft::run_offline(d, opts)?;
    gates(&mut o);
    Ok(Refined { ok: o.check.ok(), out: o, log })
}

/// 用户没提任何数值时，去掉模型自作主张的尺寸
fn drop_invented(plan: &str, intent: &str) -> (String, bool) {
    // 编号 g2、p3 里的数字不算尺寸
    let digit = intent.chars().any(|c| ('０'..='９').contains(&c)) || intent.split(|c: char| !c.is_ascii_alphanumeric()).any(|w| {
        let id = w.len() > 1 && w.starts_with(['g', 'p', 'c', 'e']) && w[1..].bytes().all(|b| b.is_ascii_digit());
        !id && w.bytes().any(|b| b.is_ascii_digit())
    });
    let numeric = digit || !draft::numbers::spoken(intent).is_empty() || ["mm", "cm", "尺寸", "比例尺", "毫米", "厘米", "寸", "半米", "米半"].iter().any(|k| intent.contains(k));
    let Ok(ink_core::json::J::Obj(mut kv)) = ink_core::json::parse(plan) else { return (plan.into(), false) };
    if numeric { return (plan.into(), false); }
    let n = kv.len();
    kv.retain(|(k, _)| k != "scale" && k != "dims");
    (ink_core::json::J::Obj(kv.clone()).dump(), kv.len() != n)
}

/// 每轮都从同一份底稿重来。`ask` 收 User Prompt，返回解释单。
pub fn with_model(d: &Draft, opts: &Opts, mut ask: impl FnMut(&str) -> Result<String, String>) -> Result<Refined, String> {
    let st = state(d, opts)?;
    let mut log = vec![];
    let mut feedback: Option<String> = None;
    let mut best: Option<Outcome> = None;
    for round in 1..=ROUNDS {
        if providers::http::refine_cancelled() { return Err("已取消".into()); }
        let plan = match ask(&build_refine_user_prompt(&st, &opts.intent, feedback.as_deref())) {
            Ok(p) => p,
            Err(e) if e.contains("Cancelled") || e.contains("已取消") => return Err("已取消".into()),
            Err(e) => {
                log.push(format!("第 {} 轮：模型调用失败（{}）", round, e));
                if round == 1 { log.push("降级".into()); return offline(d, opts, log); }
                break;
            }
        };
        let (plan, cut) = drop_invented(&plan, &opts.intent);
        if cut { log.push(format!("第 {} 轮：意图里没有尺寸，去掉模型自行添加的 scale/dims", round)); }
        let shown: String = plan.chars().take(6000).collect();
        let (traced, notes) = draft::compile::trace_terrain(d, &plan, opts);
        let swapped = if notes.is_empty() { None } else { attempt(d, &traced, opts).ok().filter(|x| x.0.check.ok()) };
        let result = match swapped {
            Some(x) => { log.push(format!("第 {} 轮：{}", round, notes.join("；"))); Ok(x) }
            None => attempt(d, &plan, opts),
        };
        match result {
            Err(e) => {
                log.push(format!("第 {} 轮：解释单被拒绝：{}", round, e));
                feedback = Some(format!("上一轮解释单：{}\n被拒绝的原因：{}\n请修正后重新给出完整解释单。", shown, e));
            }
            Ok((mut o, s)) if o.check.ok() => {
                log.push(format!("第 {} 轮：通过，得分 {}", round, o.check.score));
                o.check.warnings.extend(s.clone());
                let retry = !s.is_empty() && best.is_none() && round < ROUNDS;
                if best.as_ref().map_or(true, |b| o.check.score >= b.check.score) { best = Some(o); }
                if !retry { break; }
                log.push(format!("    再问一次：{}", s.join("；")));
                feedback = Some(format!("上一轮解释单：{}\n已可用，但请核对：{}\n在此基础上补全，重新给出完整解释单；核对后认为不需要就原样返回。", shown, s.join("；")));
            }
            Ok((o, _)) => {
                log.push(format!("第 {} 轮：解释单不合格（得分 {}）：{}", round, o.check.score, o.check.failures.join("；")));
                feedback = Some(format!("上一轮解释单：{}\n问题：{}\n请修正后重新给出完整解释单。偏离太大时删掉引起移动或缩放的关系，through 画得不像就去掉 through。", shown, o.check.failures.join("\n- ")));
            }
        }
    }
    match best { Some(out) => Ok(Refined { out, ok: true, log }), None => fallback(d, log) }
}

pub fn auto(d: &Draft, opts: &Opts) -> Result<Refined, String> {
    draft::compile::pinned(d, opts)?;
    let p = CurlProvider::default();
    if !p.ready() { return offline(d, opts, vec![format!("模型服务 {} 未就绪，降级", p.backend)]); }
    eprintln!("正在请模型 {} 解释草图…", p.model);
    let mut r = with_model(d, opts, |u| p.refine(u).map_err(|e| match e { providers::ProviderError::Cancelled => "已取消".into(), e => format!("{:?}", e).chars().take(300).collect() }))?;
    r.log.insert(0, format!("解释来源：模型 {}", p.model));
    Ok(r)
}

pub fn report(d: &Draft, opts: &Opts, r: &Refined) -> String {
    let (o, c) = (&r.out, &r.out.check);
    let mut s = format!("inkforge refine 报告\n结果：{}\n意图：{}\n底稿：{} 笔 → {} 图元 / {} 组 / {} 候选关系\n",
        if r.ok { "通过" } else { "未通过" }, if opts.intent.is_empty() { "（无）" } else { &opts.intent }, d.strokes.len(), d.prims.len(), d.groups.len(), d.candidates.len());
    for l in &r.log { s += &format!("{}\n", l); }
    if let (_, Some(n)) = d.summary() { s += &n; s += "\n"; }
    if !d.dropped.is_empty() { s += &format!("过小而略去的笔画：{:?}\n", d.dropped); }
    s += &format!("得分 {}，覆盖率 {:.0}%\n对象：\n", c.score, c.coverage * 100.0);
    let mut shown: Vec<_> = o.doc.objects.values().filter(|x| o.doc.role_of(&x.layer) != ink_core::LayerRole::Seed && !(x.layer == "annotation" && matches!(x.element, Element::Text { .. }))).collect();
    shown.sort_by_key(|x| x.id);
    for x in shown {
        let b = commands::compose::visual_bbox(&x.element);
        let what = match &x.element { Element::SemanticInstance { label, .. } => label.clone(), e => e.kind().into() };
        s += &format!("  {}  {}  [{}]  [{:.0},{:.0},{:.0},{:.0}]  {:?}  笔画{:?}  {}\n", name_of(o, x.id), what, x.layer, b.min_x, b.min_y, b.max_x, b.max_y, x.origin, x.source_strokes, x.explanation.trim_start_matches("草图细化："));
    }
    for rel in o.doc.relations.iter().filter(|r| r.tag.contains('#')) { s += &format!("关系：{}\n", rel.json); }
    for (k, v) in &o.doc.parameters.params { s += &format!("参数：{} = {:.5}\n", k, v.0); }
    let un = if c.unmentioned.is_empty() { vec![] } else { vec![c.unmentioned.join("、")] };
    for (t, v) in [("未通过", &c.failures), ("放宽", &c.relaxed), ("未被解释、原样保留", &un), ("提示", &c.warnings), ("备注", &o.notes)] {
        for x in v { s += &format!("{}：{}\n", t, x); }
    }
    s
}

pub fn check_json(c: &Check) -> String {
    let l = |v: &[String]| format!("[{}]", v.iter().map(|x| ink_core::json::quote(x)).collect::<Vec<_>>().join(","));
    format!("{{\"score\":{},\"coverage\":{:.3},\"failures\":{},\"warnings\":{},\"relaxed\":{},\"unmentioned\":{},\"missed\":{}}}", c.score, c.coverage, l(&c.failures), l(&c.warnings), l(&c.relaxed), l(&c.unmentioned), l(&c.missed))
}

fn put(out: &str, f: &str, t: &str) -> Result<(), String> { std::fs::write(format!("{}/{}", out, f), t).map_err(|e| e.to_string()) }

pub fn write_draft(d: &Draft, out: &str) -> Result<(), String> {
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    put(out, "draft.json", &d.to_json())?;
    put(out, "draft-preview.svg", &d.preview_svg())
}

/// 写出全部产物，返回 PNG 路径
pub fn write(d: &Draft, opts: &Opts, r: &Refined, out: &str) -> Result<String, String> {
    write_draft(d, out)?;
    let o = &r.out;
    adopt(o);
    for (f, t) in [("plan.json", o.plan.clone()), ("refine-batch.json", o.batch.clone()), ("refined.svg", exporters::svg(&o.doc)),
        ("refined.dxf", exporters::dxf(&o.doc)), ("refined-scene.json", exporters::scene_json(&o.doc)), ("refine-report.txt", report(d, opts, r))] { put(out, f, &t)?; }
    let vp = evidence::Viewport::of(&o.doc, 20.0);
    let (w, h) = (vp.max_x - vp.min_x, vp.max_y - vp.min_y);
    let k = 1200.0 / w.max(h);
    // 有 resvg 时走 SVG，文字标注才画得出来
    let png = crate::library::render_png(&o.doc, ((w * k) as u32).max(64), ((h * k) as u32).max(64), vp)?;
    let f = format!("{}/refined.png", out);
    std::fs::write(&f, png).map_err(|e| e.to_string())?;
    Ok(f)
}

fn load(p: Option<&String>, usage: &str) -> Result<Draft, String> {
    let p = p.filter(|p| !matches!(p.as_str(), "-h" | "--help")).ok_or(usage)?;
    Draft::parse(&std::fs::read_to_string(p).map_err(|e| format!("{}：{}", p, e))?)
}

pub fn cmd_draft(args: &[String], out: &str) -> Result<(), String> {
    let d = load(args.first(), "用法: inkforge draft <ink.json>")?;
    write_draft(&d, out)?;
    let (s, note) = d.summary();
    print!("{}", s);
    if let Some(n) = note { println!("{}", n); }
    println!("→ {}/draft.json、{}/draft-preview.svg", out, out);
    Ok(())
}

const USAGE: &str = "用法: inkforge refine <ink.json> [--intent \"意图\"] [--label g2=毛驴] [--label g3=keep:板] [--plan plan.json | --offline]";

pub fn cmd_refine(args: &[String], out: &str) -> Result<(), String> {
    let d = load(args.first(), USAGE)?;
    let (mut opts, mut plan, mut local) = (Opts::default(), None, false);
    let mut it = args[1..].iter();
    while let Some(a) = it.next() {
        let mut val = || it.next().cloned().ok_or(format!("{} 后面缺值\n{}", a, USAGE));
        match a.as_str() {
            "--intent" => opts.intent = val()?,
            "--plan" => plan = Some(val()?),
            "--offline" => local = true,
            "--label" => { let v = val()?; let (k, x) = v.split_once('=').filter(|(_, x)| !x.trim().is_empty()).ok_or(format!("--label 应写作 g2=毛驴，收到 {}", v))?; opts.pins.push((k.trim().into(), x.trim().into())); }
            o => return Err(format!("未知参数 {}\n{}", o, USAGE)),
        }
    }
    let r = match plan {
        Some(p) => from_plan(&d, &std::fs::read_to_string(&p).map_err(|e| format!("{}：{}", p, e))?, &opts)?,
        None if local => offline(&d, &opts, vec![])?,
        None => auto(&d, &opts)?,
    };
    let png = write(&d, &opts, &r, out)?;
    print!("{}", report(&d, &opts, &r));
    if r.ok { for p in crate::library::save_changed(crate::library::save_dir().as_deref(), &[], &r.out.doc.motif_defs) { println!("新模板已存入：{}", p); } }
    println!("→ {}、{}/refined.svg", png, out);
    if r.ok { Ok(()) } else { Err(format!("细化未通过，详见 {}/refine-report.txt", out)) }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> Draft { Draft::parse(include_str!("../../../examples/draft/meadow.ink.json")).unwrap() }
    const GOOD: &str = include_str!("../../../examples/draft/meadow.plan.json");
    const DRIFT: &str = r#"{"items":[{"use":["g1"],"as":"place","name":"人","motif":"阿里巴巴"}],"relations":[{"rel":"set","a":"人","prop":"h","value":20}]}"#;

    #[test]
    fn retries_carry_feedback_and_stop_on_success() {
        let d = sample();
        let mut seen = vec![];
        let answers = ["{\"items\":[{\"use\":[\"g99\"],\"as\":\"keep\"}]}", DRIFT, GOOD];
        let r = with_model(&d, &Opts::default(), |u| { seen.push(u.to_string()); Ok(answers[seen.len() - 1].into()) }).unwrap();
        assert!(r.ok, "{:?}", r.log);
        assert!(seen[1].contains("g99") && seen[2].contains("尺寸"), "{:?}", r.log);
        assert!(r.out.doc.object_by_name("山").is_some());
    }

    #[test]
    fn exhausted_rounds_fall_back_to_the_plain_sketch() {
        let mut n = 0;
        let r = with_model(&sample(), &Opts::default(), |_| { n += 1; Ok(DRIFT.into()) }).unwrap();
        assert_eq!(n, ROUNDS);
        assert!(!r.ok && r.out.doc.object_by_name("人").is_none());
        assert!(r.log.join("").contains("尺寸"));
    }

    #[test]
    fn a_passing_round_survives_a_worse_retry() {
        let d = sample();
        let opts = Opts { intent: "阿里巴巴牵着毛驴".into(), ..Default::default() };
        let mut n = 0;
        let r = with_model(&d, &opts, |_| { n += 1; Ok(if n == 1 { GOOD } else { "oops" }.into()) }).unwrap();
        assert!(r.ok && n == ROUNDS, "{:?}", r.log);
        assert!(r.out.check.warnings.iter().any(|w| w.contains("lead")));
    }

    #[test]
    fn dead_model_degrades_to_local() {
        let r = with_model(&sample(), &Opts { intent: "左边是兔子".into(), ..Default::default() }, |_| Err("Timeout".into())).unwrap();
        assert!(r.ok && r.out.doc.object_by_name("兔子").is_some());
    }

    #[test]
    fn invented_dimensions_are_dropped() {
        let p = r#"{"items":[],"scale":{"of":"a","dim":"w","value":10}}"#;
        assert!(!drop_invented(p, "一个人").0.contains("scale"));
        assert!(drop_invented(p, "宽10").0.contains("scale"));
        for t in ["把 g12 画成树", "一个人，玉米地"] { assert!(drop_invented(p, t).1, "{}", t); }
        for t in ["宽三米", "g2 直径二十", "孔径一百", "wide150", "hole20mm", "宽１２", "孔改成二十五", "八十乘六十"] { assert!(!drop_invented(p, t).1, "{}", t); }
    }

    #[test]
    fn model_placed_mountain_follows_the_ink() {
        let plan = r#"{"items":[{"use":["g4"],"as":"place","name":"大山","motif":"大山","layer":"background"},{"use":["g3"],"as":"keep","name":"地面"}],"accept":["c1","c2","c3","c12","c13"]}"#;
        let r = with_model(&sample(), &Opts { intent: "右边远处是一座山".into(), ..Default::default() }, |_| Ok(plan.into())).unwrap();
        assert!(r.ok, "{:?}", r.log);
        let o = &r.out.doc.objects[&r.out.doc.object_by_name("大山").unwrap()];
        assert!(matches!(o.element, ink_core::Element::CubicPath { closed: true, .. }));
        assert!(r.log.join("").contains("描形"), "{:?}", r.log);
    }

    #[test]
    fn state_lists_pins_and_motifs() {
        let s = state(&sample(), &Opts { pins: vec![("g1".into(), "兔子".into())], ..Default::default() }).unwrap();
        assert!(s.contains("g1 → 名字「兔子」") && s.contains("可用模板"));
    }
}
