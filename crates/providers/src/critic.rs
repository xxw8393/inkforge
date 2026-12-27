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
                                  terminated_by: "round-limit".into() };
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
            Err(e) => { hint = format!("批次被契约拒绝：{}", e); continue; }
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

/// 本地确定性 critic：读 measure 报告，给出可执行的中文修正意图。
/// 模型不可用时仍能维持循环不空转。
pub struct LocalCritic;

impl LlmProvider for LocalCritic {
    fn name(&self) -> &str { "local-critic" }
    fn plan(&self, _intent: &str, _state: &str) -> Result<String, ProviderError> {
        Err(ProviderError::Unavailable)
    }
    fn critique(&self, evidence: &str, _intent: &str) -> Result<String, ProviderError> {
        let worst = evidence.split("worst=").nth(1).and_then(|s| s.split(';').next()).unwrap_or("未知");
        Ok(format!("误差仍偏高，优先修正最差网格单元 {} 附近的构图，保持其余对象锁定", worst))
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
}
