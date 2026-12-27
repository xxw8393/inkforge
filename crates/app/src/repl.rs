//! repl: 可控绘制的交互循环（CLI 版画布）。
//! 自然语言意图 → Provider 插件 → 契约校验 → 原子批次 → 证据回看 → 人确认/撤销。

use crate::sketch_from_file;
use commands::{Batch, Executor};
use evidence::{measure, rasterize, EvidenceStore, Viewport};
use ink_core::Document;
use providers::{plan_with_fallback, state_summary, LocalProvider, LlmProvider};
use std::io::{self, BufRead, Write};

struct CloudProvider;
impl LlmProvider for CloudProvider {
    fn name(&self) -> &str { "cloud-llm" }
    fn plan(&self, _intent: &str, _state: &str) -> Result<String, providers::ProviderError> {
        // 真实接入点：这里可换成 HTTP 调用 / MCP 客户端；未配置时返回不可用，走降级
        Err(providers::ProviderError::Unavailable)
    }
}

pub fn run(out: &str) -> Result<(), String> {
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let mut doc = Document::new();
    let ex = Executor { actor: "interactive".into() };
    let mut store = EvidenceStore::default();
    println!("inkforge 交互画布（零模型热路径 + 可降级 Provider）");
    println!("命令：undo / show / evidence / export / sketch <ink.json> / batch <cmds.json> / exit");
    println!("其余输入视为自然语言意图，例如：加个兔子、加大山和树林\n");
    let stdin = io::stdin();
    loop {
        print!("inkforge[rev{}]> ", doc.revision);
        io::stdout().flush().ok();
        let mut line = String::new();
        if stdin.lock().read_line(&mut line).unwrap_or(0) == 0 { break; }
        let line = line.trim();
        if line.is_empty() { continue; }
        match line {
            "exit" | "quit" => break,
            "undo" => {
                if doc.undo() { println!("已撤销 → revision {}", doc.revision); }
                else { println!("没有可撤销的批次"); }
            }
            "show" => {
                let mut ids: Vec<_> = doc.objects.keys().copied().collect(); ids.sort_unstable();
                for id in ids { let o = &doc.objects[&id];
                    println!("#{} {} layer={} origin={:?} conf={:.2} locked={} | {}",
                             id, o.element.kind(), o.layer, o.origin, o.confidence, o.locked, o.explanation);
                }
                println!("共 {} 个对象，{} 图层，{} 条审计", doc.objects.len(), doc.layers.len(), doc.audit.len());
            }
            "evidence" => {
                let vp = Viewport::of(&doc, 20.0);
                let r = rasterize(&doc, vp, 64, 64);
                let m = measure(&doc, vp, &r, None, 6, 8);
                store.record(&doc, "manual-check", &m, (6, 8));
                println!("error={:.5} 主色 bins={} 采样点={} 扫描段={} 证据条数={}",
                         m.error, m.palette.len(), m.sample_points.len(), m.scan.len(), store.records.len());
            }
            "export" => {
                std::fs::write(format!("{}/repl-drawing.svg", out), exporters::svg(&doc)).map_err(|e| e.to_string())?;
                std::fs::write(format!("{}/repl-drawing.dxf", out), exporters::dxf(&doc)).map_err(|e| e.to_string())?;
                std::fs::write(format!("{}/repl-scene.json", out), exporters::scene_json(&doc)).map_err(|e| e.to_string())?;
                println!("已导出 SVG / DXF / scene.json 到 {}", out);
            }
            _ if line.starts_with("sketch ") => {
                let p = line[7..].trim();
                let n = sketch_from_file(&mut doc, &ex, p)?;
                println!("手绘规整完成：新增 {} 个几何确定图元 → revision {}", n, doc.revision);
            }
            _ if line.starts_with("batch ") => {
                let p = line[6..].trim();
                let text = std::fs::read_to_string(p).map_err(|e| e.to_string())?;
                let b = Batch::from_json(&text).map_err(|e| e.to_string())?;
                match ex.apply(&mut doc, &b) {
                    Ok(r) => println!("批次执行：revision={} 新增 {} 含模型推测={}", r.revision, r.changed_objects.len(), r.escalated),
                    Err(e) => println!("批次被契约拒绝（状态不变）：{}", e),
                }
            }
            _ => {
                let labels: Vec<(u64, String)> = doc.objects.values()
                    .map(|o| (o.id, match &o.element {
                        ink_core::Element::SemanticInstance { label, .. } => label.clone(),
                        e => e.kind().into(),
                    })).collect();
                let state = state_summary(doc.revision, &doc.layers, &labels);
                let (text, tag) = plan_with_fallback(&CloudProvider, &LocalProvider, line, &state);
                if text.is_empty() { println!("未命中本地模板，状态不变（可试试：加个兔子 / 加大山和树林）"); continue; }
                let b = match Batch::from_json(&text) { Ok(b) => b, Err(e) => { println!("Provider 输出未过契约：{}", e); continue; } };
                // 补一个 revision 正确的批次（本地 provider 已按 state 填好）
                match ex.apply(&mut doc, &b) {
                    Ok(r) => println!("[{}] 提交 revision={} 新增 {} 对象", tag, r.revision, r.changed_objects.len()),
                    Err(e) => println!("[{}] 契约拒绝（状态不变）：{}", tag, e),
                }
            }
        }
    }
    println!("再见。最终 revision={}，对象 {} 个", doc.revision, doc.objects.len());
    Ok(())
}
