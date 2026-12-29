//! critic 循环：plan → apply → measure → critique → edit，修订版绑定，best-of 提交。
//! 形状对齐「可追溯生成过程」：程序、证据、审阅都关联同一 revision。

use crate::{LlmProvider, ProviderError};

#[derive(Clone, Debug)]
pub struct Round {
    pub revision: u64,
    pub program: String,      // 本轮真正被执行的命令批次
    pub score: f64,           // 越小越好（误差评分）
    pub critique: String,
    pub kept: bool,
}

#[derive(Clone, Debug)]
pub struct LoopReport {
    pub rounds: Vec<Round>,
    pub best_revision: u64,
    pub best_score: f64,
    pub terminated_by: String,
    /// 被契约拒绝的程序及原因（不计入 rounds，但必须可见）
    pub rejections: Vec<String>,
    /// 与 rejections 一一对应的原程序文本，用于诊断模型输出
    pub rejected_programs: Vec<String>,
}

/// 编排器不直接碰 Document：通过回调把"程序文本"交给执行器，并取回评分。
/// 这样 providers crate 不依赖场景内核，契约边界干净。
pub fn run_loop<P: LlmProvider>(
    provider: &P,
    intent: &str,
    mut state_summary: impl FnMut() -> String,
    mut apply: impl FnMut(&str) -> Result<(u64, f64, String), String>,
    mut undo: impl FnMut(),
    max_rounds: usize,
    threshold: f64,
) -> LoopReport {
    let mut report = LoopReport { rounds: Vec::new(), best_revision: 0, best_score: f64::MAX,
                                  terminated_by: "round-limit".into(), rejections: Vec::new(),
                                  rejected_programs: Vec::new() };
    let mut hint = String::new();
    for r in 0..max_rounds {
        let state = state_summary();
        let ask = if hint.is_empty() { intent.to_string() }
                  else { format!("{}；上一轮审阅意见：{}", intent, hint) };
        let program = match provider.plan(&ask, &state) {
            Ok(p) => p,
            Err(e) => { report.terminated_by = format!("provider-unavailable:{:?}", e); break; }
        };
        let (revision, score, evidence) = match apply(&program) {
            Ok(v) => v,
            Err(e) => {
                report.rejections.push(e.clone());
                report.rejected_programs.push(program.clone());
                let patch = error_to_patch(&e);
                hint = format!("批次被契约拒绝：{}；可执行修复：{}", e, patch);
                continue;
            }
        };
        let critique = provider.critique(&evidence, intent)
            .unwrap_or_else(|_| format!("误差 {:.5}，最差单元需复核", score));
        let better = score < report.best_score;
        if better {
            report.best_score = score;
            report.best_revision = revision;
        }
        report.rounds.push(Round {
            revision, program: program.clone(), score,
            critique: critique.clone(), kept: better,
        });
        // 证据绑定到产生它的 revision：本轮审阅只用于下一轮修订
        hint = critique;
        if score <= threshold { report.terminated_by = "threshold".into(); break; }
        if !better { undo(); } // 没变好就退回，下一轮在新的 revision 上重试
        let _ = r;
    }
    report
}

/// 修复评分的可行动信号：意图 / 比例 / 接触 / 规格是主项，网格误差只作辅证。
#[derive(Clone, Copy, Debug)]
pub struct RepairSignals {
    pub intent_miss: f64,
    pub scale_miss: f64,
    pub contact_miss: f64,
    pub spec_miss: f64,
    pub aesthetic: f64,
    pub grid: f64,
    pub gates: f64,
}

/// 越小越好。主项是意图落地、真实比例、接触遮挡、规格/自检；网格亮度差只作低权重辅证。
pub fn repair_score(s: &RepairSignals) -> f64 {
    1.2 * s.intent_miss + 1.0 * s.scale_miss + 1.0 * s.contact_miss + 0.8 * s.spec_miss
        + 0.5 * (1.0 - s.aesthetic) + s.gates + 0.15 * s.grid
}

/// 本地确定性 critic：读 measure 报告，给出可执行的中文修正意图。
/// 模型不可用时仍能维持循环不空转。
pub struct LocalCritic;

impl LlmProvider for LocalCritic {
    fn name(&self) -> &str { "local-critic" }
    fn plan(&self, _intent: &str, _state: &str) -> Result<String, ProviderError> {
        Err(ProviderError::Unavailable)
    }
    fn critique(&self, evidence: &str, _intent: &str) -> Result<String, ProviderError> {
        let field = |k: &str| evidence.split(&format!("{}=", k)).nth(1).and_then(|s| s.split(';').next()).unwrap_or("");
        let advice: Vec<&str> = field("advice").split('|').filter(|s| !s.is_empty()).take(2).collect();
        if !advice.is_empty() {
            return Ok(format!("视觉评估 {}：{}", field("aesthetic"), advice.join("；")));
        }
        let intent = field("intent");
        let scale = field("scale");
        let contact = field("contact");
        let spec = field("spec");
        let miss = [("意图", intent), ("比例", scale), ("接触", contact), ("规格", spec)]
            .into_iter().filter(|(_, v)| v.parse::<f64>().unwrap_or(0.0) > 0.05)
            .map(|(k, v)| format!("{}未落地({})", k, v)).collect::<Vec<_>>();
        if !miss.is_empty() {
            return Ok(format!("优先修正：{}。网格误差只作辅证，不要为了网格改已经站住的构图", miss.join("、")));
        }
        Ok("主项已站住。网格亮度差只是辅证，不要为了网格去改已经成立的接触、比例和意图对象".into())
    }
}

/// Error-to-Patch：将契约拒绝原因或 HardGate 失败项翻译成小模型可直接执行的最小补丁建议。
pub fn error_to_patch(err: &str) -> String {
    let mut patches: Vec<&'static str> = Vec::new();
    let e = err.to_ascii_lowercase();
    if e.contains("stalerevision") || e.contains("revision") {
        patches.push("将顶层 revision 改为 state 摘要里的当前值后重发");
    }
    if e.contains("toomanycommands") {
        patches.push("把 commands 拆成每批 ≤ 80 条按顺序分批提交");
    }
    if e.contains("relationbroken") || e.contains("conflict") {
        patches.push("改用 relayout 传入新关系重算，或先用 relation delete 删除冲突 tag；勿用 transform 硬挪");
    }
    if e.contains("layer") && (e.contains("not found") || e.contains("不存在") || e.contains("default")) {
        patches.push("先发 layer add 声明显式图层（role=foreground/background/annotation），不要写入 default");
    }
    if e.contains("wcag") {
        patches.push("将文字 fill 改为深色 #0f172a 或在 annotation 层增加高对比衬底框");
    }
    if e.contains("text_collision") {
        patches.push("调整冲突文字位置或加大 compose 的 min_gap，避免重叠");
    }
    if e.contains("duplicate_iou") {
        patches.push("不要叠画同类对象；改用 override_slot 替换槽位或 replace_region 清空区域");
    }
    if e.contains("seed_leak") {
        patches.push("将参考草稿移到 role=seed 或 role=guide 图层");
    }
    if e.contains("aspect_distortion") {
        patches.push("删除等比模板上的显式 aspect，改用 true_scale 且只约束 h 或 w");
    }
    if e.contains("downgrade") {
        patches.push("将折线近似与非标样式替换为 cubic_path 与显式 paint 字段");
    }
    if patches.is_empty() {
        "按报错字段修正最小 JSON 补丁，不要重写已锁定的无关对象".into()
    } else {
        patches.join("；")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Fake { scores: Vec<f64>, i: std::cell::RefCell<usize> }
    impl LlmProvider for Fake {
        fn name(&self) -> &str { "fake" }
        fn plan(&self, _: &str, s: &str) -> Result<String, ProviderError> {
            Ok(format!("program@{}", s))
        }
        fn critique(&self, e: &str, _: &str) -> Result<String, ProviderError> { Ok(format!("fix:{}", e)) }
    }
    #[test]
    fn keeps_best_and_binds_revision() {
        let f = Fake { scores: vec![0.9, 0.4, 0.7], i: std::cell::RefCell::new(0) };
        let rev = std::cell::Cell::new(0u64);
        let r = run_loop(&f, "加座山", || format!("rev{}", rev.get()),
            |_| { let i = *f.i.borrow(); *f.i.borrow_mut() += 1;
                  let n = rev.get() + 1; rev.set(n);
                  Ok((n, f.scores[i], format!("worst=({},{})", i, i))) },
            || { rev.set(rev.get() - 1); }, 3, 0.35);
        assert_eq!(r.rounds.len(), 3);
        assert_eq!(r.best_score, 0.4);
        assert!(r.rounds[1].kept);
        assert!(!r.rounds[2].kept);
        assert_eq!(r.rounds[0].revision, 1);
    }
    #[test]
    fn stops_at_threshold() {
        struct One;
        impl LlmProvider for One {
            fn name(&self) -> &str { "one" }
            fn plan(&self, _: &str, _: &str) -> Result<String, ProviderError> { Ok("p".into()) }
        }
        let r = run_loop(&One, "x", || "s".into(), |_| Ok((1, 0.01, "worst=(0,0)".into())), || {}, 5, 0.05);
        assert_eq!(r.terminated_by, "threshold");
        assert_eq!(r.rounds.len(), 1);
    }
    #[test]
    fn local_critic_prefers_aesthetic_advice() {
        let c = LocalCritic;
        let with = c.critique("worst=(1,2);aesthetic=0.610;advice=树林 悬空：脚下没有承托面|主体偏小|画面过碎;revision=3", "x").unwrap();
        assert!(with.contains("0.610") && with.contains("树林 悬空") && with.contains("主体偏小") && !with.contains("画面过碎"), "{}", with);
        let without = c.critique("worst=(1,2);aesthetic=1.000;advice=;grid=0.120;revision=3", "x").unwrap();
        assert!(!without.contains("优先修正最差网格"), "{}", without);
        assert!(without.contains("辅证") || without.contains("不要为了网格"), "{}", without);
    }

    #[test]
    fn repair_score_prefers_actionable_misses_over_grid_error() {
        let grounded = RepairSignals { intent_miss: 0.0, scale_miss: 0.0, contact_miss: 0.0, spec_miss: 0.0, aesthetic: 0.95, grid: 0.18, gates: 0.0 };
        let floating = RepairSignals { intent_miss: 0.0, scale_miss: 0.4, contact_miss: 1.0, spec_miss: 0.0, aesthetic: 0.90, grid: 0.04, gates: 0.0 };
        assert!(repair_score(&grounded) < repair_score(&floating), "站住且比例对的画面，即使网格误差更大，也应优于悬空且比例错的画面");
        let missing = RepairSignals { intent_miss: 1.0, ..grounded };
        assert!(repair_score(&missing) > repair_score(&grounded));
    }
    #[test]
    fn rejected_programs_are_reported_and_fed_back() {
        struct Echo;
        impl LlmProvider for Echo {
            fn name(&self) -> &str { "echo" }
            fn plan(&self, intent: &str, _: &str) -> Result<String, ProviderError> { Ok(intent.into()) }
        }
        let seen = std::cell::RefCell::new(Vec::new());
        let r = run_loop(&Echo, "画", || "s".into(),
            |p| { seen.borrow_mut().push(p.to_string()); Err("StaleRevision".into()) }, || {}, 2, 0.0);
        assert_eq!(r.rejections, vec!["StaleRevision".to_string(); 2]);
        assert!(seen.borrow()[1].contains("批次被契约拒绝：StaleRevision"), "拒绝原因回灌下一轮意图");
        assert!(seen.borrow()[1].contains("可执行修复："), "应附带 Error-to-Patch 修复建议");
    }
    #[test]
    fn error_to_patch_maps_rejections_and_gates() {
        assert!(error_to_patch("StaleRevision { expected: 2, got: 1 }").contains("revision"));
        assert!(error_to_patch("RelationBroken: on(马,地面)").contains("relayout"));
        assert!(error_to_patch("wcag_contrast=3.95").contains("#0f172a"));
        assert!(error_to_patch("duplicate_iou=2").contains("override_slot"));
        assert!(error_to_patch("TooManyCommands").contains("80"));
    }
}
