//! deliver: 真实 Provider 优先的 critic 循环 + STEP 精确实体往返校验 + 工程图交付。

use crate::demo;
use commands::{Batch, Executor};
use evidence::{measure, rasterize, Viewport};
use exporters::drawing::{drawing_svg, first_profile};
use kernels::tree::FeatureTree;
use mesh3d::step::{solid_from_profile, to_step, verify_roundtrip, VerifyStatus};
use providers::critic::{repair_score, run_loop, LocalCritic, RepairSignals};
use providers::http::CurlProvider;
use providers::flywheel::{to_dpo_jsonl, to_sft_jsonl, EvalRecord};
use providers::{plan_with_fallback, recall_motifs, state_summary_with_recall, LlmProvider, LocalProvider, ProviderError};
use std::cell::RefCell;
use std::fmt::Write as _;

/// 真实模型优先、离线降级兜底的组合 provider。
struct DeliveryProvider { cloud: CurlProvider, local: LocalProvider, critic: LocalCritic }

impl LlmProvider for DeliveryProvider {
    fn name(&self) -> &str { "delivery-hybrid" }
    fn plan(&self, intent: &str, state: &str) -> Result<String, ProviderError> {
        match self.cloud.plan(intent, state) {
            Ok(p) => Ok(p),
            Err(_) => self.local.plan(intent, state),
        }
    }
    fn critique(&self, evidence: &str, intent: &str) -> Result<String, ProviderError> {
        match self.cloud.critique(evidence, intent) {
            Ok(c) => Ok(c),
            Err(_) => self.critic.critique(evidence, intent),
        }
    }
}

pub fn run(out: &str) -> Result<(), String> {
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let mut rep = String::from("inkforge deliver 报告（真实 Provider 优先 / 精确实体 / 工程图）\n==================================================\n");

    // 1) 起步场景：手绘种子 + 零模型规整 + 语义实例（复用 demo 链路）
    let mut doc = demo(out)?;
    let ex = Executor { actor: "deliver".into() };
    let provider = DeliveryProvider { cloud: CurlProvider::default(), local: LocalProvider, critic: LocalCritic };
    let c = &provider.cloud;
    writeln!(rep, "[1] Provider：{}（curl 桥接 OpenAI 兼容接口，失败自动降级）；后端 {} {} → {}",
             provider.name(), c.backend, c.endpoint,
             if c.ready() { format!("模型 {}", c.model) } else { "未就绪→本地确定性".into() }).unwrap();

    // 2) 注册局部区域蒙版，之后的细化必须落在区域内
    let region_batch = Batch::from_json(&format!(
        r#"{{"request_id":"deliver-region-{}","revision":{},"commands":[{{"op":"region","action":"add","name":"背景区","bbox":{{"min_x":200,"min_y":150,"max_x":700,"max_y":500}}}}]}}"#,
        doc.revision, doc.revision)).map_err(|e| e.to_string())?;
    ex.apply(&mut doc, &region_batch).map_err(|e| e.to_string())?;
    let locked_out = lock_outside_region(&mut doc, &ex, "背景区")?;
    writeln!(rep, "[2] 区域蒙版已注册，后续 add_object 越界将被整批拒绝 → revision {}；区域外锁定 {} 个对象", doc.revision, locked_out).unwrap();

    // 3) critic 循环：plan → apply → measure → critique → edit，best-of
    // 评审只看本次意图新画的对象；原有内容（演示种子、用户已画的）只当承托面和背景
    let preexisting = doc.objects.keys().copied().max().unwrap_or(0);
    let cell = RefCell::new(doc);
    let intent_owned = std::env::var("INKFORGE_INTENT").unwrap_or_else(|_| "在背景区补一处树林".into());
    let intent = intent_owned.as_str();
    // 意图里的关键点规格卡由引擎逐点核对，不依赖模型是否照抄
    let card = motifs::parse_spec_card(intent);
    let spec_log = RefCell::new(Vec::<String>::new());
    let vp0 = Viewport::of(&cell.borrow(), 20.0);
    let reference = rasterize(&cell.borrow(), vp0, 96, 96);
    let loop_report = run_loop(&provider, intent,
        || {
            let d = cell.borrow();
            let labels: Vec<(u64, String)> = d.objects.values().map(|o| (o.id,
                match &o.element { ink_core::Element::SemanticInstance { label, .. } => label.clone(),
                                   e => e.kind().into() })).collect();
            let regions: Vec<(String, (f64, f64, f64, f64))> = d.regions.iter()
                .map(|(n, b)| (n.clone(), (b.min_x, b.min_y, b.max_x, b.max_y))).collect();
            let mut parts: Vec<&str> = d.names.keys().map(|s| s.as_str()).collect();
            parts.sort();
            let user: Vec<String> = motifs::library().into_iter().filter(|s| !s.builtin).map(|s| s.name).collect();
            critic_state(d.revision, &d.layers, &labels, &regions, intent, &parts, &user)
        },
        |program| {
            let mut d = cell.borrow_mut();
            // 执行 provider 产出的原程序；越界、版本错、关系冲突都由契约整批拒绝并回传给下一轮
            let b = Batch::from_json(program).map_err(|e| e.to_string())?;
            match ex.apply(&mut d, &b) {
                Ok(r) => {
                    let vp = Viewport::of(&d, 20.0);
                    let cur = rasterize(&d, vp, 96, 96);
                    let m = measure(&d, vp, &cur, Some(&reference), 6, 8);
                    let ops = exporters::ir::build_display_list(&d, exporters::Theme::Delivery, ink_core::RenderPurpose::Delivery, true);
                    let vp_bb = ink_core::BBox { min_x: vp.min_x, min_y: vp.min_y, max_x: vp.max_x, max_y: vp.max_y };
                    let g = exporters::gates::evaluate_gates(&d, &ops, vp_bb, 0, None);
                    #[cfg(feature = "skia")]
                    let pixels = render::skia::render_ir_rgba(&ops, vp, &render::RenderOptions { width: 240, height: 160, ..Default::default() }).ok();
                    #[cfg(not(feature = "skia"))]
                    let pixels: Option<Vec<u8>> = None;
                    let focus: Vec<u64> = d.objects.keys().copied().filter(|id| *id > preexisting).collect();
                    let a = exporters::aesthetics::evaluate_focus(&d, &ops, vp_bb, pixels.as_deref().map(|p| (p, 240, 160)), &focus);
                    let worst = m.worst_cells.first().map(|c| format!("({},{})", c.col, c.row)).unwrap_or_default();
                    let mut lint: Vec<String> = r.notes.iter().filter_map(|n| n.strip_prefix("模板自检：").or_else(|| n.strip_prefix("无模板（画成虚线占位）："))).map(String::from).collect();
                    if let Some(card) = &card {
                        for name in r.notes.iter().filter_map(|n| n.strip_prefix("define_motif：")).filter_map(|n| n.split('（').next()) {
                            if motifs::find(name).is_some_and(|d| d.spec.is_some()) { continue; }
                            let Some(rows) = motifs::check_spec(name, card) else { continue };
                            spec_log.borrow_mut().push(motifs::spec_report(name, card.tol, &rows));
                            let bad: Vec<String> = rows.iter().filter(|x| !x.dev.is_some_and(|d| d <= card.tol))
                                .map(|x| format!("{}.{} 应过 ({},{})", x.slot, x.name, x.at[0], x.at[1])).collect();
                            if !bad.is_empty() { lint.push(format!("「{}」规格卡未命中：{}；原样写进该槽位 through", name, bad.join("、"))); }
                            else if let Some(path) = motifs::spec_path_misses(name, card) { lint.push(path); }
                        }
                    }
                    let focus_labels: Vec<String> = d.objects.values().filter(|o| o.id > preexisting).filter_map(|o| match &o.element {
                        ink_core::Element::SemanticInstance { label, .. } => Some(label.clone()), _ => None }).collect();
                    let unled = lead_miss(&d, intent, &focus);
                    let signals = RepairSignals {
                        intent_miss: (intent_miss(intent, &focus_labels) + if unled.is_some() { 0.5 } else { 0.0 }).min(1.0),
                        scale_miss: scale_miss(&d, &focus),
                        contact_miss: (1.0 - a.get("grounding").unwrap_or(1.0)).clamp(0.0, 1.0),
                        spec_miss: if lint.is_empty() { 0.0 } else { 1.0 },
                        aesthetic: a.total, grid: m.error, gates: g.score(),
                    };
                    let score = repair_score(&signals);
                    let advice: Vec<&str> = unled.iter().chain(lint.iter()).map(|s| s.as_str()).chain(a.advice.iter().map(|s| s.as_str())).collect();
                    let gates = if g.score() == 0.0 { "全部通过(扣分0)".to_string() }
                                else { format!("扣分{:.4}:{}", g.score(), g.failures.join("/")) };
                    Ok((r.revision, score, format!("worst={};error={:.5};grid={:.5};intent={:.3};scale={:.3};contact={:.3};spec={:.3};gates={};aesthetic={:.3};advice={};revision={}",
                        worst, m.error, signals.grid, signals.intent_miss, signals.scale_miss, signals.contact_miss, signals.spec_miss, gates, a.total, advice.join("|"), r.revision)))
                }
                Err(e) => Err(e.to_string()),
            }
        },
        || { cell.borrow_mut().undo(); },
        3, 0.002);
    let best = if loop_report.rounds.is_empty() { "无有效轮次".to_string() }
               else { format!("best score={:.5} @rev{}", loop_report.best_score, loop_report.best_revision) };
    writeln!(rep, "[3] critic 循环：{} 轮，{}，终止={}", loop_report.rounds.len(), best, loop_report.terminated_by).unwrap();
    for r in &loop_report.rounds {
        writeln!(rep, "    rev{} score={:.5} kept={} critique={}", r.revision, r.score, r.kept, r.critique).unwrap();
    }
    for e in &loop_report.rejections {
        writeln!(rep, "    契约拒绝：{}", e).unwrap();
    }
    for s in spec_log.borrow().iter() { writeln!(rep, "    规格卡核对：{}", s).unwrap(); }
    let programs: String = loop_report.rounds.iter().map(|r| format!("# rev{} kept={}\n{}\n", r.revision, r.kept, r.program))
        .chain(loop_report.rejections.iter().zip(&loop_report.rejected_programs).map(|(e, p)| format!("# 拒绝：{}\n{}\n", e, p)))
        .collect();
    std::fs::write(format!("{}/deliver-programs.txt", out), programs).map_err(|e| e.to_string())?;
    let recalled = recall_motifs(intent, 5);
    let records = flywheel_records(intent, &recalled, &loop_report);
    std::fs::write(format!("{}/deliver-sft.jsonl", out), to_sft_jsonl(&records)).map_err(|e| e.to_string())?;
    std::fs::write(format!("{}/deliver-dpo.jsonl", out), to_dpo_jsonl(&records)).map_err(|e| e.to_string())?;
    writeln!(rep, "    飞轮导出：deliver-sft.jsonl / deliver-dpo.jsonl（{} 条记录）", records.len()).unwrap();
    let doc = cell.into_inner();
    for p in crate::library::save_changed(crate::library::save_dir().as_deref(), &[], &doc.motif_defs) {
        writeln!(rep, "    模型画出的新模板已存入模板库：{}", p).unwrap();
    }

    // 4) 精确实体 STEP + 导出后读回核对体积与拓扑
    let profile = first_profile(&doc).ok_or("场景无闭合轮廓")?;
    let mut tree = FeatureTree::from_document(&doc, "thickness");
    let rb = tree.rebuild();
    let depth = tree.extrude_depth(&rb.evaluated).unwrap_or(10.4);
    let solid = solid_from_profile(&profile, depth, "inkforge_part");
    let step_text = to_step(&solid);
    std::fs::write(format!("{}/model.step", out), &step_text).map_err(|e| e.to_string())?;
    let v = verify_roundtrip(&step_text, solid.volume(), solid.faces.len());
    writeln!(rep, "[4] STEP AP203：{} 解析面，{} 字节；读回 faces={} shell={} solid={}，体积 {:.2} vs {:.2}，相对误差 {:.2e} → {:?}",
             solid.faces.len(), step_text.len(), v.faces, v.closed_shells, v.solids,
             v.readback_volume, v.expected_volume, v.relative_error, v.status).unwrap();
    if v.status != VerifyStatus::Pass { return Err("STEP 往返校验未通过".into()); }

    // 5) 工程图（三视图 + 标注 + 标题栏）
    std::fs::write(format!("{}/engineering-drawing.svg", out),
                   drawing_svg(&doc, &profile, depth, "支架基座")).map_err(|e| e.to_string())?;
    writeln!(rep, "[5] 工程图：四视图 + 尺寸标注 + 标题栏 → engineering-drawing.svg").unwrap();

    // 6) 场景与审计一并归档
    std::fs::write(format!("{}/deliver-scene.json", out), exporters::scene_json(&doc)).map_err(|e| e.to_string())?;
    writeln!(rep, "[6] 归档：revision={}，对象 {}，图层 {}，区域 {}，审计 {} 条",
             doc.revision, doc.objects.len(), doc.layers.len(), doc.regions.len(), doc.audit.len()).unwrap();

    // 7) 降级链路自检
    struct Dead;
    impl LlmProvider for Dead {
        fn name(&self) -> &str { "dead" }
        fn plan(&self, _: &str, _: &str) -> Result<String, ProviderError> { Err(ProviderError::Timeout) }
    }
    let (txt, tag) = plan_with_fallback(&Dead, &LocalProvider, "加个乌龟", "revision=0;layers=[];objects=[]");
    writeln!(rep, "[7] 降级自检：来源={}，批次可解析={}", tag, Batch::from_json(&txt).is_ok()).unwrap();

    std::fs::write(format!("{}/deliver-report.txt", out), &rep).map_err(|e| e.to_string())?;
    print!("{}", rep);
    Ok(())
}

/// critic 规划用的场景摘要：带意图召回的模板规格。
pub fn critic_state(revision: u64, layers: &[String], labels: &[(u64, String)],
                    regions: &[(String, (f64, f64, f64, f64))], intent: &str,
                    parts: &[&str], user_motifs: &[String]) -> String {
    format!("{};parts=[{}];motifs=[{}]",
        state_summary_with_recall(revision, layers, labels, regions, intent),
        parts.join(","), user_motifs.join(","))
}

/// 意图要求「牵着」而画面里没有对应的 lead 关系时，给出补救写法。
fn lead_miss(d: &ink_core::Document, intent: &str, focus: &[u64]) -> Option<String> {
    let (a, b) = match motifs::tether::lead_intent(intent) { Some(p) => p, None => return act_miss(d, intent, focus) };
    let is = |id: u64, want: &str| matches!(&d.objects[&id].element, ink_core::Element::SemanticInstance { label, .. }
        if motifs::resolve(label).is_some_and(|r| r.name == want));
    let done = motifs::tether::tethers(d).iter().any(|t| t.lead && is(t.holder, &a));
    if done { return act_miss(d, intent, focus); }
    let name = |want: &str| focus.iter().copied().find(|&id| is(id, want))
        .and_then(|id| d.names.iter().find(|(_, &v)| v == id).map(|(n, _)| n.clone())).unwrap_or(want.to_string());
    let (x, y) = (name(&a), name(&b));
    Some(format!("意图要求{}牵着{}，画面里没有缰绳连接：用 relayout 列出 {} 和 {}，加关系 lead(a={}, b={})", a, b, x, y, x, y))
}

/// 意图里的拿、骑、坐、追等互动没有落实成关系时，给出补救写法。
fn act_miss(d: &ink_core::Document, intent: &str, focus: &[u64]) -> Option<String> {
    let mut wants = motifs::tether::act_intents(intent);
    wants.retain(|w| w.0 != "look_at");
    if wants.is_empty() { return None; }
    let is = |id: u64, want: &str| d.objects.get(&id).is_some_and(|o| matches!(&o.element, ink_core::Element::SemanticInstance { label, .. }
        if motifs::resolve(label).is_some_and(|r| r.name == want)));
    let name = |want: &str| focus.iter().copied().find(|&id| is(id, want))
        .and_then(|id| d.names.iter().find(|(_, &v)| v == id).map(|(n, _)| n.clone())).unwrap_or(want.to_string());
    let (tethers, acts) = (motifs::tether::tethers(d), motifs::tether::acts(d));
    let misses: Vec<String> = wants.into_iter().filter(|(k, a, _)| match *k {
            "hold" => !tethers.iter().any(|t| !t.lead && is(t.holder, a)),
            k => !acts.iter().any(|x| x.kind == k && is(x.a, a)),
        }).map(|(k, a, b)| { let (x, y) = (name(&a), name(&b)); format!("意图里{}与{}的互动未落实：用 relayout 列出 {} 和 {}，加关系 {}(a={}, b={})", a, b, x, y, k, x, y) }).collect();
    (!misses.is_empty()).then(|| misses.join("；"))
}

fn intent_miss(intent: &str, labels: &[String]) -> f64 {
    let want = motifs::mentioned(intent);
    if want.is_empty() { return 0.0; }
    let hit = want.iter().filter(|w| labels.iter().any(|l| {
        let base = motifs::split_label(l).0;
        base == w.as_str() || motifs::resolve(l).is_some_and(|r| r.name == **w)
    })).count();
    1.0 - hit as f64 / want.len() as f64
}

fn scale_miss(doc: &ink_core::Document, focus: &[u64]) -> f64 {
    let mut sized: Vec<(f64, f64)> = Vec::new();
    for id in focus {
        let Some(o) = doc.objects.get(id) else { continue };
        let ink_core::Element::SemanticInstance { label, bbox, .. } = &o.element else { continue };
        let Some(h) = motifs::posed_height(label) else { continue };
        let f = motifs::Frame { x0: bbox.min_x, y0: bbox.min_y, x1: bbox.max_x, y1: bbox.max_y };
        let Some(c) = motifs::content_bbox(label, &f) else { continue };
        sized.push((h, (c[3] - c[1]).max(1e-6)));
    }
    if sized.len() < 2 { return 0.0; }
    let mut worst: f64 = 0.0;
    for i in 0..sized.len() {
        for j in i + 1..sized.len() {
            let expect = sized[i].0 / sized[j].0;
            let got = sized[i].1 / sized[j].1;
            worst = worst.max(((got / expect) - 1.0).abs());
        }
    }
    worst.min(1.0)
}

fn lock_outside_region(doc: &mut ink_core::Document, ex: &Executor, region: &str) -> Result<usize, String> {
    let bb = *doc.regions.get(region).ok_or_else(|| format!("未知区域 {}", region))?;
    let ops = exporters::ir::build_display_list(doc, exporters::Theme::Delivery, ink_core::RenderPurpose::Delivery, false);
    let sel = exporters::region_edit::partition_by_region(&ops, bb);
    let mut ids: Vec<u64> = sel.locked_ids.into_iter()
        .filter(|id| sel.editable_ids.binary_search(id).is_err())
        .filter(|id| doc.objects.get(id).is_some_and(|o| !o.locked))
        .collect();
    ids.sort_unstable();
    ids.dedup();
    if ids.is_empty() { return Ok(0); }
    let cmds: Vec<String> = ids.iter().map(|id| format!(r#"{{"op":"object","id":{},"action":"lock","locked":true}}"#, id)).collect();
    let batch = Batch::from_json(&format!(
        r#"{{"request_id":"deliver-lock-{}","revision":{},"commands":[{}]}}"#,
        doc.revision, doc.revision, cmds.join(","))).map_err(|e| e.to_string())?;
    ex.apply(doc, &batch).map_err(|e| e.to_string())?;
    Ok(ids.len())
}

fn flywheel_records(intent: &str, recalled: &[String], loop_report: &providers::critic::LoopReport) -> Vec<EvalRecord> {
    let mut out = Vec::new();
    let fail = loop_report.rejected_programs.first().cloned()
        .or_else(|| loop_report.rounds.iter().find(|r| !r.kept).map(|r| r.program.clone()));
    for r in &loop_report.rounds {
        out.push(EvalRecord {
            id: format!("rev{}", r.revision),
            prompt: intent.to_string(),
            recall_motifs: recalled.to_vec(),
            fail_ir: if r.kept { fail.clone() } else { Some(r.program.clone()) },
            errors: if r.kept { Vec::new() } else { vec![r.critique.clone()] },
            fixed_ir: r.program.clone(),
            passed: r.kept,
        });
    }
    for (i, (err, prog)) in loop_report.rejections.iter().zip(&loop_report.rejected_programs).enumerate() {
        let fixed = loop_report.rounds.iter().rev().find(|r| r.kept).map(|r| r.program.clone()).unwrap_or_default();
        out.push(EvalRecord {
            id: format!("reject{}", i),
            prompt: intent.to_string(),
            recall_motifs: recalled.to_vec(),
            fail_ir: Some(prog.clone()),
            errors: vec![err.clone()],
            fixed_ir: fixed.clone(),
            passed: !fixed.is_empty(),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lead_verb_in_intent_is_a_checkable_fact() {
        let mut d = ink_core::Document::new();
        let ex = Executor { actor: "t".into() };
        let run = |d: &mut ink_core::Document, cmds: &str| ex.apply(d, &Batch::from_json(&format!(
            r#"{{"request_id":"r{}","revision":{},"commands":{}}}"#, d.revision, d.revision, cmds)).unwrap()).unwrap();
        run(&mut d, r#"[{"op":"compose","parts":[{"name":"人","shape":"motif","label":"阿里巴巴","h":180},{"name":"驴","shape":"motif","label":"毛驴","h":170}],
            "relations":[{"rel":"right_of","a":"驴","b":"人","min_gap":200}]}]"#);
        let focus: Vec<u64> = d.objects.keys().copied().collect();
        let intent = "画阿里巴巴牵着一头毛驴，站在地上";
        let miss = lead_miss(&d, intent, &focus).expect("没牵上应报缺");
        assert!(miss.contains("lead(a=人, b=驴)"), "{}", miss);
        assert!(lead_miss(&d, "牵强的阿里巴巴和毛驴", &focus).is_none());
        run(&mut d, r#"[{"op":"relayout","parts":["人","驴"],"relations":[{"rel":"lead","a":"人","b":"驴"}]}]"#);
        assert!(lead_miss(&d, intent, &focus).is_none());
        let ride = "阿里巴巴骑着毛驴";
        assert!(lead_miss(&d, ride, &focus).is_some_and(|m| m.contains("ride(a=人, b=驴)")));
        assert!(lead_miss(&d, "阿里巴巴手持长剑", &focus).is_some_and(|m| m.contains("hold(a=人")));
        run(&mut d, r#"[{"op":"relation","action":"delete","part":"驴"},{"op":"relayout","parts":["人","驴"],"relations":[{"rel":"ride","a":"人","b":"驴"}]}]"#);
        assert!(lead_miss(&d, ride, &focus).is_none());
    }

    #[test]
    fn critic_state_includes_recalled_motifs_for_the_intent() {
        let s = critic_state(1, &["背景".into()], &[], &[], "画法兰盘", &[], &[]);
        assert!(s.contains("recalled_motifs=["), "{}", s);
        assert!(s.contains("法兰盘"), "{}", s);
    }

    #[test]
    fn flywheel_records_keep_rejected_programs_as_dpo_pairs() {
        let report = providers::critic::LoopReport {
            rounds: vec![providers::critic::Round {
                revision: 2, program: "{\"ok\":true}".into(), score: 0.0, critique: "好".into(), kept: true,
            }],
            best_revision: 2, best_score: 0.0, terminated_by: "threshold".into(),
            rejections: vec!["越界".into()],
            rejected_programs: vec!["{\"bad\":true}".into()],
        };
        let recs = flywheel_records("补树林", &["树林".into()], &report);
        let dpo = to_dpo_jsonl(&recs);
        assert!(dpo.contains("rejected") && dpo.contains("bad"), "{}", dpo);
        assert!(!to_sft_jsonl(&recs).is_empty());
    }
}
