//! inkforge CLI —— 可控 AI 辅助绘制软件的可运行内核（P0–P3 骨架）
//!
//!   inkforge demo      完整链路演示：粗糙手绘 → 零模型规整 → 原子提交 → Provider 细化 → 导出
//!   inkforge validate  固定测试集：召回率 / 规整度 / 误纠正率 / 热路径 p95
//!   inkforge run FILE  把大模型 / MCP agent 产出的命令批次喂进执行器
//!
//! 零模型、零 FFI、零网络、纯 Rust 单二进制。

mod canvas;
mod displaylist;
mod flow;
mod library;
mod part;
mod photo;
mod pipeline;
mod refine;
mod repl;
mod serve;
mod studio;

use commands::{Batch, ContractError, Executor};
use geom_snap::{classify, SnapOptions};
use grouping::group_bursts;
use ink_core::{Document, Element, Origin, Point, Stroke, Tool};
use providers::{plan_with_fallback, state_summary, FileProvider, LlmProvider, LocalProvider};
use recognizers::Router;
use std::time::{Duration, Instant};

fn stroke(id: u64, pts: Vec<(f64, f64, u64)>) -> Stroke {
    Stroke { id, tool: Tool::Pen,
        points: pts.into_iter().map(|(x, y, t)| Point::new(x, y, t, 1.0)).collect() }
}

/// 内置「粗糙手绘种子」：抖动直线、歪方块、近圆、随手画的兔子轮廓。
fn seed_strokes() -> Vec<Stroke> {
    let mut v = vec![
        stroke(1, vec![(10., 10., 0), (40., 11.2, 12), (70., 9.4, 24), (100., 10.5, 36)]),
        stroke(2, vec![(140., 20., 100), (222., 22., 112), (220., 98., 124),
                       (141., 100., 136), (140., 20., 148)]),
        stroke(3, vec![(300., 60., 200), (340., 61., 210), (380., 59., 220)]),
    ];
    // 一个歪扭的圆（兔子身体轮廓的起点）
    let mut body = Vec::new();
    for i in 0..64 {
        let a = i as f64 / 64.0 * 2.0 * std::f64::consts::PI;
        let jitter = if i % 9 == 0 { 1.8 } else { 0.0 };
        body.push((420. + (48. + jitter) * a.cos(), 90. + 46. * a.sin(), 300 + i as u64));
    }
    v.push(stroke(4, body));
    v
}

fn make_batch(request_id: &str, revision: u64, cmds: &[String]) -> Batch {
    Batch::from_json(&format!(r#"{{"request_id":"{}","revision":{},"commands":[{}]}}"#,
                              request_id, revision, cmds.join(","))).unwrap()
}

fn cmd_for_element(e: &Element, expl: &str, layer: &str) -> String {
    let (shape, rest) = match e {
        Element::Line { from, to } => ("line", format!(r#""from":[{:.3},{:.3}],"to":[{:.3},{:.3}]"#, from.0, from.1, to.0, to.1)),
        Element::Rect { corners } => ("rect", format!(r#""corners":[{}]"#,
            corners.iter().map(|(x, y)| format!("[{:.3},{:.3}]", x, y)).collect::<Vec<_>>().join(","))),
        Element::Ellipse { center, semi_major, semi_minor, rotation } =>
            ("ellipse", format!(r#""center":[{:.3},{:.3}],"semi_major":{:.3},"semi_minor":{:.3},"rotation":{:.3}"#,
                                center.0, center.1, semi_major, semi_minor, rotation)),
        Element::Triangle { vertices } => ("triangle", format!(r#""vertices":[{}]"#,
            vertices.iter().map(|(x, y)| format!("[{:.3},{:.3}]", x, y)).collect::<Vec<_>>().join(","))),
        Element::Polyline { points } => ("polyline", format!(r#""points":[{}]"#,
            points.iter().map(|(x, y)| format!("[{:.3},{:.3}]", x, y)).collect::<Vec<_>>().join(","))),
        Element::CubicPath { d, closed } => ("cubic_path", format!(r#""d":{},"closed":{}"#,
            commands::json::quote(d), if *closed { "true" } else { "false" })),
        Element::Text { content, x, y, size } =>
            ("text", format!(r#""content":"{}","x":{:.3},"y":{:.3},"size":{:.3}"#, content, x, y, size)),
        Element::SemanticInstance { label, bbox, locked } =>
            ("semantic_instance", format!(r#""label":"{}","bbox":{{"min_x":{:.3},"min_y":{:.3},"max_x":{:.3},"max_y":{:.3}}},"locked":{}"#,
                                          label, bbox.min_x, bbox.min_y, bbox.max_x, bbox.max_y, locked)),
    };
    format!(r#"{{"op":"add_object","shape":"{}",{},"layer":"{}","origin":"geometric","confidence":1.0,"explanation":"{}"}}"#,
            shape, rest, layer, expl.replace('"', "'"))
}

fn labels(doc: &Document) -> Vec<(u64, String)> {
    let mut v: Vec<_> = doc.objects.values().map(|o| (o.id,
        match &o.element {
            Element::SemanticInstance { label, .. } => label.clone(),
            e => e.kind().to_string(),
        })).collect();
    v.sort_by_key(|x| x.0); v
}

pub fn demo(out: &str) -> Result<Document, String> {
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let mut report = String::from("inkforge demo 报告\n===================\n");
    let mut doc = Document::new();
    let ex = Executor { actor: "geometric-hotpath".into() };

    // --- 阶段 1：手绘种子入库（原始笔迹永不丢） ---
    let strokes = seed_strokes();
    for s in &strokes { doc.ink.insert(s.id, s.clone()); }
    let groups = group_bursts(&strokes, grouping::IDLE_MS);
    report.push_str(&format!("[1] 手绘种子：{} 笔画 → {} 笔画组（停顿判定 {}ms）\n",
                             strokes.len(), groups.len(), grouping::IDLE_MS));

    // --- 阶段 2：零模型热路径（几何规整 + 路由） ---
    let router = Router::default();
    let t0 = Instant::now();
    let (cands, escalate) = router.route(&strokes);
    let hot = t0.elapsed();
    report.push_str(&format!("[2] 零模型规整：{} 图元，耗时 {:?}，升级冷路径={}\n", cands.len(), hot, escalate));
    let cmds: Vec<String> = cands.iter().map(|c| cmd_for_element(&c.value, &c.explanation, "default")).collect();
    if cmds.is_empty() { return Err("几何规整未产出任何图元".into()); }
    let b1 = make_batch("seed-geometric-1", 0, &cmds);
    let r1 = ex.apply(&mut doc, &b1).map_err(|e| e.to_string())?;
    report.push_str(&format!("    原子提交 revision={}，新增对象 {}\n", r1.revision, r1.changed_objects.len()));
    // 回填 source_strokes，保持「可证明」
    for (i, id) in r1.changed_objects.iter().enumerate() {
        if let Some(o) = doc.objects.get_mut(id) { o.source_strokes = vec![(i + 1) as u64]; }
    }

    // --- 阶段 3：Provider 插件（冷路径）逐步细化 ---
    let summary = state_summary(doc.revision, &doc.layers, &labels(&doc));
    // 先加一个背景图层与两只语义实例，并锁定
    let b2 = make_batch("user-semantic-2", doc.revision, &[
        r#"{"op":"layer","action":"add","name":"背景"}"#.into(),
        r#"{"op":"add_object","shape":"semantic_instance","label":"兔子","bbox":{"min_x":380,"min_y":30,"max_x":480,"max_y":140},"layer":"default","origin":"user_specified","confidence":1.0,"locked":true,"explanation":"用户手绘起点 + 用户点名"}"#.into(),
        r#"{"op":"add_object","shape":"semantic_instance","label":"乌龟","bbox":{"min_x":120,"min_y":150,"max_x":220,"max_y":230},"layer":"default","origin":"user_specified","confidence":1.0,"locked":true,"explanation":"用户手绘起点 + 用户点名"}"#.into(),
    ]);
    ex.apply(&mut doc, &b2).map_err(|e| e.to_string())?;
    report.push_str(&format!("[3] 语义实例与图层：revision={}，兔子/乌龟已锁定\n", doc.revision));

    // Provider 输出命令批次（降级到本地确定性实现，模拟真实 Provider 的输出契约）
    struct DemoProvider;
    impl LlmProvider for DemoProvider {
        fn name(&self) -> &str { "demo-cloud-llm" }
        fn plan(&self, _intent: &str, _state: &str) -> Result<String, providers::ProviderError> {
            // 真实实现里这里是一次模型/MCP 调用；本骨架刻意让它超时以演示降级
            Err(providers::ProviderError::Timeout)
        }
    }
    let intent = "在兔子后面加大山和树林，保持已有对象不动";
    let summary2 = state_summary(doc.revision, &doc.layers, &labels(&doc));
    let (plan_text, tag) = plan_with_fallback(&DemoProvider, &LocalProvider, intent, &summary2);
    report.push_str(&format!("[4] Provider 规划：来源={}（模型调用超时 → 静默降级，核心绘制不断）\n", tag));
    let b3 = Batch::from_json(&plan_text).map_err(|e| e.to_string())?;
    // 把大山/树林放到「背景」层，体现局部、可控
    let mut fixed: Vec<String> = Vec::new();
    for c in &b3.commands {
        if let commands::Command::AddObject { element: Element::SemanticInstance { label, bbox, .. }, .. } = c {
            fixed.push(format!(
                r#"{{"op":"add_object","shape":"semantic_instance","label":"{}","bbox":{{"min_x":{:.3},"min_y":{:.3},"max_x":{:.3},"max_y":{:.3}}},"layer":"背景","origin":"model_guess","confidence":0.8,"locked":true,"explanation":"Provider 推测：{}；落到指定图层"}}"#,
                label, bbox.min_x - 60.0, bbox.min_y + 160.0, bbox.max_x + 260.0, bbox.max_y + 260.0, intent));
        }
    }
    let b3 = make_batch("provider-refine-3", b3.revision, &fixed);
    let r3 = ex.apply(&mut doc, &b3).map_err(|e| e.to_string())?;
    report.push_str(&format!("    细化提交 revision={}，新增 {} 个背景实例，含模型推测={}\n",
                             r3.revision, r3.changed_objects.len(), r3.escalated));

    // --- 阶段 5：可控性验证（锁定闸 + 过期 revision） ---
    let rabbit = labels(&doc).iter().find(|(_, l)| l == "兔子").map(|(id, _)| *id).unwrap();
    let attack = make_batch("must-be-rejected", doc.revision, &[
        format!(r#"{{"op":"object","id":{},"action":"transform","dx":50,"dy":0}}"#, rabbit)]);
    let rejected = ex.apply(&mut doc, &attack);
    report.push_str(&format!("[5] 锁定闸：移动已锁定兔子 → {:?}\n", rejected));
    assert!(matches!(rejected, Err(ContractError::ObjectLocked(id)) if id == rabbit));

    // --- 阶段 6：导出（成品 + 过程产物） ---
    std::fs::write(format!("{}/drawing.svg", out), exporters::svg(&doc)).map_err(|e| e.to_string())?;
    std::fs::write(format!("{}/drawing.dxf", out), exporters::dxf(&doc)).map_err(|e| e.to_string())?;
    std::fs::write(format!("{}/scene.json", out), exporters::scene_json(&doc)).map_err(|e| e.to_string())?;
    report.push_str(&format!("[6] 导出：drawing.svg / drawing.dxf / scene.json；对象 {} 个，图层 {} 个，审计 {} 条\n",
                             doc.objects.len(), doc.layers.len(), doc.audit.len()));
    report.push_str(&format!("    来源分布：几何确定 {} / 模型推测 {} / 用户指定 {}\n",
        doc.objects.values().filter(|o| o.origin == Origin::Geometric).count(),
        doc.objects.values().filter(|o| o.origin == Origin::ModelGuess).count(),
        doc.objects.values().filter(|o| o.origin == Origin::UserSpecified).count()));
    let _ = summary;
    std::fs::write(format!("{}/demo-report.txt", out), &report).map_err(|e| e.to_string())?;
    print!("{}", report);
    Ok(doc)
}

/// 从 HTML 画布导出的 Ink JSON 读笔迹 → 零模型规整 → 原子批次提交。
pub fn sketch_from_file(doc: &mut Document, ex: &Executor, path: &str) -> Result<usize, String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    sketch_from_text(doc, ex, &text)
}

pub fn sketch_from_text(doc: &mut Document, ex: &Executor, text: &str) -> Result<usize, String> {
    let root = commands::json::parse(text).map_err(|e| e.to_string())?;
    let arr = root.get("strokes").and_then(|j| j.arr()).ok_or("缺 strokes")?;
    let mut strokes: Vec<Stroke> = Vec::new();
    for (k, s) in arr.iter().enumerate() {
        let pts = s.get("points").and_then(|j| j.arr()).ok_or("缺 points")?;
        let v: Vec<Point> = pts.iter().map(|p| {
            let g = |n: &str| p.get(n).and_then(|x| x.num()).unwrap_or(0.0);
            Point::new(g("x"), g("y"), g("t") as u64, g("pressure") as f32)
        }).collect();
        if v.len() < 2 { continue; }
        let id = s.get("id").and_then(|x| x.num()).unwrap_or(k as f64 + 1.0) as u64;
        strokes.push(Stroke { id, points: v, tool: Tool::Pen });
    }
    if strokes.is_empty() { return Err("没有有效笔画".into()); }
    for s in &strokes { doc.ink.insert(s.id, s.clone()); }
    let router = Router::default();
    let (cands, escalate) = router.route(&strokes);
    if cands.is_empty() { return Err("几何规整未产出图元".into()); }
    let cmds: Vec<String> = cands.iter()
        .map(|c| cmd_for_element(&c.value, &c.explanation, "default")).collect();
    let b = make_batch(&format!("sketch-{}", doc.revision), doc.revision, &cmds);
    let r = ex.apply(doc, &b).map_err(|e| e.to_string())?;
    for (i, id) in r.changed_objects.iter().enumerate() {
        if let Some(o) = doc.objects.get_mut(id) { o.source_strokes = vec![(i + 1) as u64]; }
    }
    eprintln!("冷路径升级={}", escalate); // 绝不写到 stdout：serve 模式下 stdout 是 JSON-RPC 通道
    Ok(r.changed_objects.len())
}

/// 固定测试集：几何规整的召回率、规整度、误纠正率与热路径 p95。
fn validate(out: &str) -> Result<(), String> {
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let opt = SnapOptions::default();
    let mut cases: Vec<(&str, Vec<Point>, &str)> = Vec::new();
    // (期望类型, 笔迹, 描述)
    for k in 0..20 {
        let y = k as f64 * 3.0;
        cases.push(("line", (0..6).map(|i| Point::new(i as f64 * 20.0, y + (i % 3) as f64 * 0.6, i as u64, 1.0)).collect(), "抖动直线"));
    }
    for k in 0..20 {
        let x = 200.0 + k as f64 * 5.0;
        cases.push(("rect", vec![
            Point::new(x, x, 0, 1.0), Point::new(x + 80., x + 1.8, 10, 1.0),
            Point::new(x + 79., x + 78., 20, 1.0), Point::new(x + 1., x + 80., 30, 1.0),
            Point::new(x, x, 40, 1.0)], "歪方块"));
    }
    for k in 0..20 {
        let mut v = Vec::new();
        for i in 0..64 {
            let a = i as f64 / 64.0 * 2.0 * std::f64::consts::PI;
            let j = if (i + k) % 8 == 0 { 1.4 } else { 0.0 };
            v.push(Point::new(400. + k as f64 + (45. + j) * a.cos(), 300. + 45. * a.sin(), i as u64, 1.0));
        }
        cases.push(("ellipse", v, "近圆"));
    }
    // 负样本：涂鸦不应被"纠正"成规则图元（误纠正率）
    for k in 0..20 {
        let mut v = Vec::new();
        for i in 0..40 {
            let t = i as f64 / 40.0;
            v.push(Point::new(600. + k as f64 * 2.0 + t * 120.,
                              500. + (t * 17.0).sin() * 25.0 + (t * 7.0).cos() * 15.0, i as u64, 1.0));
        }
        cases.push(("scribble", v, "涂鸦负样本"));
    }

    let mut hit = 0usize; let mut expected = 0usize;
    let mut false_correct = 0usize; let mut negative = 0usize;
    let mut ortho_ok = 0usize; let mut line_total = 0usize;
    let mut times: Vec<Duration> = Vec::new();
    for (want, pts, _desc) in &cases {
        let t = Instant::now();
        let fit = classify(pts, &opt);
        times.push(t.elapsed());
        if *want == "scribble" {
            negative += 1;
            if let Some(f) = &fit {
                if !matches!(f.element, Element::Polyline { .. }) { false_correct += 1; }
            }
            continue;
        }
        expected += 1;
        if let Some(f) = &fit {
            let kind = f.element.kind();
            if kind == *want || (*want == "rect" && kind == "rect") { hit += 1; }
            if let Element::Line { from, to } = f.element {
                line_total += 1;
                if (from.1 - to.1).abs() < 1e-6 || (from.0 - to.0).abs() < 1e-6 { ortho_ok += 1; }
            }
        }
    }
    times.sort();
    let p95 = times[(times.len() * 95 / 100).min(times.len() - 1)];
    let recall = hit as f64 / expected as f64;
    let regularity = if line_total > 0 { ortho_ok as f64 / line_total as f64 } else { 0.0 };
    let false_rate = false_correct as f64 / negative as f64;
    let report = format!(concat!(
        "{{\n",
        "  \"cases\": {},\n",
        "  \"recall\": {:.4},\n",
        "  \"regularity\": {:.4},\n",
        "  \"false_correction_rate\": {:.4},\n",
        "  \"hot_path_p95_ms\": {:.4},\n",
        "  \"gate_recall_ge_0.90\": {},\n",
        "  \"gate_regularity_ge_0.95\": {},\n",
        "  \"gate_false_le_0.10\": {},\n",
        "  \"gate_p95_le_16ms\": {},\n",
        "  \"PASS\": {}\n",
        "}}\n"),
        cases.len(), recall, regularity, false_rate, p95.as_secs_f64() * 1000.0,
        recall >= 0.90, regularity >= 0.95, false_rate <= 0.10, p95.as_secs_f64() <= 0.016,
        recall >= 0.90 && regularity >= 0.95 && false_rate <= 0.10 && p95.as_secs_f64() <= 0.016);
    std::fs::write(format!("{}/validation.json", out), &report).map_err(|e| e.to_string())?;
    print!("{}", report);
    Ok(())
}

fn run_batch(path: &str) -> Result<(), String> {
    let p = FileProvider { path: path.into() };
    let text = p.plan("", "").map_err(|e| e.to_string())?;
    let b = Batch::from_json(&text).map_err(|e| e.to_string())?;
    let mut doc = Document::new();
    let ex = Executor { actor: "provider".into() };
    let r = ex.apply(&mut doc, &b).map_err(|e| e.to_string())?;
    println!("provider 批次执行成功：revision={}，新增 {} 个对象", r.revision, r.changed_objects.len());
    println!("{}", exporters::scene_json(&doc));
    Ok(())
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let out_owned = std::env::var("INKFORGE_OUT").unwrap_or_else(|_| "output".into());
    let out = out_owned.as_str();
    library::load();
    let r: Result<(), String> = match args.get(1).map(|s| s.as_str()) {
        Some("motifs") => {
            match args.get(2) {
                Some(n) => match motifs::find(n) {
                    Some(d) => println!("{}", d.to_json()),
                    None => return Err(format!("模板库里没有「{}」", n)),
                },
                None => println!("{}", library::list_json()),
            }
            Ok(())
        }
        Some("preview") => {
            let labels: Vec<String> = args[2..].iter().filter(|a| !a.starts_with("--")).cloned().collect();
            let name = args.iter().position(|a| a == "--name").and_then(|i| args.get(i + 1)).cloned().unwrap_or_else(|| "motif-preview".into());
            let labels: Vec<String> = labels.into_iter().filter(|l| *l != name).collect();
            let (file, notes) = library::preview(&labels, out, &name, args.iter().any(|a| a == "--true-scale"))?;
            println!("预览：{}", file);
            for n in notes { println!("  {}", n); }
            Ok(())
        }
        Some("bake") => {
            let out = args.iter().position(|a| a == "--out").and_then(|i| args.get(i + 1)).map(std::path::PathBuf::from)
                .or_else(library::baked_dir).ok_or("找不到工程预置目录 motifs/")?;
            let files = library::bake(&out)?;
            println!("成品 {} 个文件 → {}", files.len(), out.display());
            Ok(())
        }
        Some("vectorize") => match (args.get(2), args.get(3)) {
            (Some(png), Some(name)) => {
                let flag = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).map(|s| s.as_str());
                let class = if args.iter().any(|a| a == "--human") { Some("human") } else { flag("--class") };
                let opt = library::trace_options(flag("--colors").and_then(|s| s.parse().ok()), class, flag("--faces"),
                    args.iter().any(|a| a == "--no-shadow").then_some(false))?;
                let (def, path) = library::vectorize(png, name, &opt, library::save_dir().as_deref())?;
                println!("矢量化完成：「{}」{} 个部件{}", def.name, def.parts.len(),
                    path.map(|p| format!("，已存入模板库 {}", p.display())).unwrap_or_default());
                println!("{}", def.to_json());
                Ok(())
            }
            _ => Err("用法: inkforge vectorize <参考图.png> <模板名> [--colors N] [--class prop|character|human|...] [--human] [--faces right|left|front] [--no-shadow]".into()),
        },
        Some("demo") => demo(out).map(|_| ()),
        Some("validate") => validate(out),
        Some("pipeline") => pipeline::run(out),
        Some("deliver") => flow::run(out),
        Some("draft") => refine::cmd_draft(&args[2..], out),
        Some("refine") => refine::cmd_refine(&args[2..], out),
        Some("repl") => repl::run(out),
        Some("serve") => serve::run(),
        Some("prompt") => {
            let kind = args.get(2).map(|s| s.as_str()).unwrap_or("manifest");
            if kind == "manifest" {
                println!("{}", providers::prompts::prompt_manifest_json());
                Ok(())
            } else if let Some(text) = providers::prompts::get_prompt(kind) {
                println!("{}", text);
                Ok(())
            } else {
                Err(format!("用法: inkforge prompt [manifest|plan|critique|repair|refine]（未知: {}）", kind))
            }
        }
        Some("gesture") => match args.get(2) {
            Some(p) => {
                let text = std::fs::read_to_string(p).map_err(|e| e.to_string())?;
                let root = commands::json::parse(&text).map_err(|e| e.to_string())?;
                let g = recognizers::gesture::GestureRecognizer::default();
                let arr = root.get("strokes").and_then(|x| x.arr()).ok_or("缺 strokes")?;
                for (k, s) in arr.iter().enumerate() {
                    let pts: Vec<Point> = s.get("points").and_then(|x| x.arr()).unwrap_or(&[])
                        .iter().map(|q| {
                            let f = |n: &str| q.get(n).and_then(|v| v.num()).unwrap_or(0.0);
                            Point::new(f("x"), f("y"), f("t") as u64, f("pressure") as f32)
                        }).collect();
                    let cs = g.recognize(&pts);
                    println!("笔画 {}: {:?}", k + 1, cs.iter().map(|c| format!("{} {:.3}", c.name, c.score)).collect::<Vec<_>>());
                }
                Ok(())
            }
            None => Err("用法: inkforge gesture <ink.json>".into()),
        },
        Some("part") => part::run(&args[2..], out),
        Some("studio") => studio::run(&args[2..], out),
        Some("canvas") => {
            let p = format!("{}/canvas.html", out);
            std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
            canvas::write(&p).map_err(|e| e.to_string())?;
            println!("已生成手绘画布：{}\n在浏览器打开，画完导出 ink.json，然后执行 inkforge refine <ink.json> --intent \"…\"（只做规整用 inkforge sketch；边画边出图用 inkforge studio）", p);
            Ok(())
        }
        Some("sketch") => match args.get(2) {
            Some(p) => {
                let mut doc = Document::new();
                let ex = Executor { actor: "geometric-hotpath".into() };
                let n = sketch_from_file(&mut doc, &ex, p)?;
                println!("新增 {} 个几何确定图元 → revision {}", n, doc.revision);
                std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
                std::fs::write(format!("{}/sketch.svg", out), exporters::svg(&doc)).map_err(|e| e.to_string())?;
                std::fs::write(format!("{}/sketch-scene.json", out), exporters::scene_json(&doc)).map_err(|e| e.to_string())?;
                Ok(())
            }
            None => Err("用法: inkforge sketch <ink.json>".into()),
        },
        Some("displaylist") => match args.get(2) {
            Some(p) => {
                let text = std::fs::read_to_string(p).map_err(|e| e.to_string())?;
                let (batch, rep) = displaylist::to_batch(&text)?;
                let b = Batch::from_json(&batch).map_err(|e| e.to_string())?;
                let mut doc = Document::new();
                let ex = Executor { actor: "canvas-displaylist".into() };
                let r = ex.apply(&mut doc, &b).map_err(|e| e.to_string())?;
                std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
                std::fs::write(format!("{}/displaylist-batch.json", out), &batch).map_err(|e| e.to_string())?;
                std::fs::write(format!("{}/displaylist-scene.json", out), exporters::scene_json(&doc)).map_err(|e| e.to_string())?;
                std::fs::write(format!("{}/displaylist.svg", out), exporters::svg(&doc)).map_err(|e| e.to_string())?;
                println!("DisplayList IR → 命令批次：revision={}，{} 个对象，降级总计={} (lossless={})",
                    r.revision, r.changed_objects.len(), rep.total(), rep.is_lossless());
                println!("降级报告 {}", displaylist::report_json(&rep));
                Ok(())
            }
            None => Err("用法: inkforge displaylist <display-list.json>".into()),
        },
        Some("hull") => {
            use mesh3d::loft::{loft_hull_mesh, mesh_to_brep, topology_check, HullSpec};
            let name = args.get(2).map(|s| s.as_str()).unwrap_or("lifeboat_hull_loft");
            let spec = HullSpec { name: name.into(), ..HullSpec::default() };
            let mesh = loft_hull_mesh(&spec);
            let topo = topology_check(&mesh);
            if !topo.watertight {
                return Err(format!("船壳放样拓扑未通过水密校验: {}", topo.to_json()));
            }
            let brep = mesh_to_brep(&mesh, &spec.name);
            let step_text = mesh3d::step::to_step(&brep);
            let v = mesh3d::step::verify_roundtrip(&step_text, brep.volume(), brep.faces.len());
            std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
            std::fs::write(format!("{}/{}.step", out, spec.name), &step_text).map_err(|e| e.to_string())?;
            std::fs::write(format!("{}/{}.stl", out, spec.name), mesh3d::stl_ascii(&mesh, &spec.name)).map_err(|e| e.to_string())?;
            std::fs::write(format!("{}/{}.obj", out, spec.name), mesh3d::obj(&mesh)).map_err(|e| e.to_string())?;
            let _ = mesh3d::write_orbit(&mesh, &format!("{}/{}-iso.ppm", out, spec.name), 640, 420, -0.78, 0.50);
            let _ = mesh3d::write_orbit(&mesh, &format!("{}/{}-front.ppm", out, spec.name), 640, 420, -std::f64::consts::FRAC_PI_2, 0.0);
            let _ = mesh3d::write_orbit(&mesh, &format!("{}/{}-top.ppm", out, spec.name), 640, 420, -std::f64::consts::FRAC_PI_2, 1.50);
            println!("3D 放样船壳导出成功：{}", spec.name);
            println!("拓扑校验 {}", topo.to_json());
            println!("STEP 回读 {:?} | faces={} | volume={:.2} | rel_err={:.2e} | bytes={}",
                v.status, v.faces, v.readback_volume, v.relative_error, step_text.len());
            Ok(())
        }
        Some("run") => match args.get(2) {
            Some(p) => run_batch(p),
            None => Err("用法: inkforge run <batch.json>".into()),
        },
        Some("render") => {
            // 可选：inkforge render <ink.json> [宽 高]；不给 ink 则用内置演示场景
            let mut doc = Document::new();
            let ex = Executor { actor: "render".into() };
            if let Some(p) = args.get(2) { sketch_from_file(&mut doc, &ex, p)?; }
            else {
                let b = Batch::from_json(r#"{"request_id":"render-demo","revision":0,"commands":[
                    {"op":"add_object","shape":"rect","corners":[[0,0],[100,0],[100,80],[0,80]]},
                    {"op":"add_object","shape":"ellipse","center":[150,40],"semi_major":30,"semi_minor":20,"rotation":0},
                    {"op":"add_object","shape":"line","from":[0,100],"to":[180,100]}]}"#).map_err(|e| e.to_string())?;
                ex.apply(&mut doc, &b).map_err(|e| e.to_string())?;
            }
            let w = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(512u32);
            let h = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(512u32);
            let opts = render::RenderOptions { width: w, height: h, ..render::RenderOptions::default() };
            let (name, bytes, backend) = render::render_to_file(&doc, &opts, out, "render")?;
            let (ok, _) = render::determinism_check(&doc, &opts)?;
            println!("渲染完成：{}（{} 字节），后端={}，渲染闭环确定性={}", name, bytes, backend, ok);
            Ok(())
        },
        _ => {
            println!("inkforge {} — 可控 AI 辅助绘制内核\n\
                      零模型热路径 + 可降级 Provider + 证据/约束/3D + 精确实体交付 + MCP + 可插拔渲染\n\
                      渲染后端：{}（--features skia 开高质量后端）\n\n\
                      用法:\n  inkforge studio [--port N] [--no-open]  打开本地画布（/part 是零件工作台，/views 是六面照片建模）\n  inkforge part FILE [--out X.stl] [--kind plate|turned|bracket] [--size 毫米]  零件或草图生成 STL\n  \
                      inkforge canvas      生成自包含 HTML 手绘画布\n  \
                      inkforge sketch FILE 画布导出的 Ink JSON → 零模型规整\n  \
                      inkforge draft FILE  笔迹 → 带编号的草图底稿与预览\n  \
                      inkforge refine FILE [--intent 意图] [--label g2=毛驴] [--plan FILE | --offline]  以草图为底子生成成品\n  \
                      inkforge gesture FILE $1 单笔手势识别（零模型模板匹配）\n  \
                      inkforge demo        端到端演示（种子→规整→提交→细化→导出）\n  \
                      inkforge pipeline    P4 证据 / P5 约束与特征树 / P6 3D 挤出\n  \
                      inkforge deliver     critic 循环 / STEP 往返校验 / 工程图\n  \
                      inkforge serve       MCP 风格 stdio JSON-RPC 服务\n  \
                      inkforge render [FILE] [W H]  渲染为 PNG（默认零依赖后端）\n  \
                      inkforge validate   固定测试集门禁\n  \
                      inkforge repl       交互画布\n  \
                      inkforge run FILE   执行外部 provider 产出的命令批次\n  \
                      inkforge motifs [NAME]  模板库摘要 / 单个模板 JSON\n  \
                      inkforge vectorize PNG NAME  参考图矢量化为新模板（需 skia；--human 识别四肢并绑定人体骨架）\n  \
                      inkforge preview LABEL... [--true-scale]  模板并排预览（如 \"毛驴(pose=head_down)\"；--true-scale 按标称身高同比例）\n  \
                      inkforge bake [--out DIR]  预置模板烘焙成品：独立 JSON + 缩略图 + 同比例总览（默认 motifs/成品/）\n  \
                      inkforge hull [NAME]  水密放样船壳 → STEP / STL / OBJ + orbit 视图（默认 lifeboat_hull_loft）\n  \
                      inkforge displaylist FILE  画布导出的 DisplayList IR → 命令批次（含降级报告）",
                env!("CARGO_PKG_VERSION"), render::active_backend_name());
            Ok(())
        }
    };
    if let Err(e) = &r { eprintln!("错误: {}", e); }
    r
}
