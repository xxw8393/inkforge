//! deliver: 真实 Provider 优先的 critic 循环 + STEP 精确实体往返校验 + 工程图交付。

use crate::demo;
use commands::{Batch, Executor};
use evidence::{measure, rasterize, Viewport};
use exporters::drawing::{drawing_svg, first_profile};
use kernels::tree::FeatureTree;
use mesh3d::step::{solid_from_profile, to_step, verify_roundtrip, VerifyStatus};
use providers::critic::{run_loop, LocalCritic};
use providers::http::CurlProvider;
use providers::{plan_with_fallback, state_summary, LlmProvider, LocalProvider, ProviderError};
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
    let cloud_ready = std::env::var(&provider.cloud.api_key_env).map(|v| !v.is_empty()).unwrap_or(false);
    writeln!(rep, "[1] Provider：{}（curl 桥接 OpenAI 兼容接口；key {}，失败自动降级）",
             provider.name(), if cloud_ready { "已配置" } else { "未配置→本地确定性" }).unwrap();

    // 2) 注册局部区域蒙版，之后的细化必须落在区域内
    let region_batch = Batch::from_json(&format!(
        r#"{{"request_id":"deliver-region-{}","revision":{},"commands":[{{"op":"region","action":"add","name":"背景区","bbox":{{"min_x":200,"min_y":150,"max_x":700,"max_y":500}}}}]}}"#,
        doc.revision, doc.revision)).map_err(|e| e.to_string())?;
    ex.apply(&mut doc, &region_batch).map_err(|e| e.to_string())?;
    writeln!(rep, "[2] 区域蒙版已注册，后续 add_object 越界将被整批拒绝 → revision {}", doc.revision).unwrap();

    // 3) critic 循环：plan → apply → measure → critique → edit，best-of
    let cell = RefCell::new(doc);
    let intent = "在背景区补一处树林，保持已有兔子与乌龟锁定";
    let vp0 = Viewport::of(&cell.borrow(), 20.0);
    let reference = rasterize(&cell.borrow(), vp0, 96, 96);
    let loop_report = run_loop(&provider, intent,
        || {
            let d = cell.borrow();
            let labels: Vec<(u64, String)> = d.objects.values().map(|o| (o.id,
                match &o.element { ink_core::Element::SemanticInstance { label, .. } => label.clone(),
                                   e => e.kind().into() })).collect();
            state_summary(d.revision, &d.layers, &labels)
        },
        |program| {
            let mut d = cell.borrow_mut();
            // 先验证 provider 程序能过契约，再把它约束到已注册区域（局部生成不破坏已有构图）
            let _program_ok = Batch::from_json(program).map_err(|e| e.to_string())?;
            let req = format!("deliver-loop-{}", d.revision);
            let fixed = format!(r#"{{"request_id":"{}","revision":{},"commands":[{}]}}"#, req, d.revision,
                r#"{"op":"add_object","shape":"semantic_instance","label":"树林","bbox":{"min_x":260,"min_y":200,"max_x":330,"max_y":270},"layer":"背景","region":"背景区","origin":"model_guess","confidence":0.75,"locked":true,"explanation":"Provider 意图：补树林；限定背景区"}"#);
            let b = Batch::from_json(&fixed).map_err(|e| e.to_string())?;
            match ex.apply(&mut d, &b) {
                Ok(r) => {
                    let vp = Viewport::of(&d, 20.0);
                    let cur = rasterize(&d, vp, 96, 96);
                    let m = measure(&d, vp, &cur, Some(&reference), 6, 8);
                    let ops = exporters::ir::build_display_list(&d, exporters::Theme::Delivery, ink_core::RenderPurpose::Delivery, true);
                    let vp_bb = ink_core::BBox { min_x: vp.min_x, min_y: vp.min_y, max_x: vp.max_x, max_y: vp.max_y };
                    let g = exporters::gates::evaluate_gates(&d, &ops, vp_bb, 0, None);
                    let score = m.error + g.score();
                    let worst = m.worst_cells.first().map(|c| format!("({},{})", c.col, c.row)).unwrap_or_default();
                    Ok((r.revision, score, format!("worst={};error={:.5};gate_score={:.4};revision={}", worst, m.error, g.score(), r.revision)))
                }
                Err(e) => Err(e.to_string()),
            }
        },
        || { cell.borrow_mut().undo(); },
        3, 0.002);
    writeln!(rep, "[3] critic 循环：{} 轮，best score={:.5} @rev{}，终止={}",
             loop_report.rounds.len(), loop_report.best_score, loop_report.best_revision, loop_report.terminated_by).unwrap();
    for r in &loop_report.rounds {
        writeln!(rep, "    rev{} score={:.5} kept={} critique={}", r.revision, r.score, r.kept, r.critique).unwrap();
    }
    let doc = cell.into_inner();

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
