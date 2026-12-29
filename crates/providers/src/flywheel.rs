//! flywheel: 本地模型评测飞轮与 IR 偏好数据导出。
//!
//! 收集 `(prompt, recall_motifs, fail_ir, errors, fixed_ir, passed)` 记录，
//! 直接导出为 SFT / DPO JSONL，用于本地小模型轻量微调。

#[derive(Clone, Debug, PartialEq)]
pub struct EvalRecord {
    pub id: String,
    pub prompt: String,
    pub recall_motifs: Vec<String>,
    pub fail_ir: Option<String>,
    pub errors: Vec<String>,
    pub fixed_ir: String,
    pub passed: bool,
}

fn json_esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out
}

/// 导出通过校验的样本为 SFT JSONL。
pub fn to_sft_jsonl(records: &[EvalRecord]) -> String {
    let mut out = String::new();
    for r in records.iter().filter(|r| r.passed) {
        let motifs = r.recall_motifs.join(", ");
        let user = if motifs.is_empty() {
            r.prompt.clone()
        } else {
            format!("{}\n[recall_motifs]: {motifs}", r.prompt)
        };
        out.push_str(&format!(
            "{{\"id\":\"{}\",\"prompt\":\"{}\",\"completion\":\"{}\"}}\n",
            json_esc(&r.id),
            json_esc(&user),
            json_esc(&r.fixed_ir)
        ));
    }
    out
}

/// 导出“修复前失败 vs 修复后通过”的偏好对为 DPO JSONL。
pub fn to_dpo_jsonl(records: &[EvalRecord]) -> String {
    let mut out = String::new();
    for r in records.iter().filter(|r| r.passed && r.fail_ir.is_some()) {
        let rejected = r.fail_ir.as_deref().unwrap_or_default();
        out.push_str(&format!(
            "{{\"id\":\"{}\",\"prompt\":\"{}\",\"chosen\":\"{}\",\"rejected\":\"{}\"}}\n",
            json_esc(&r.id),
            json_esc(&r.prompt),
            json_esc(&r.fixed_ir),
            json_esc(rejected)
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exports_sft_and_dpo_jsonl() {
        let recs = vec![
            EvalRecord {
                id: "case_1".into(),
                prompt: "画一个带螺栓孔的法兰盘".into(),
                recall_motifs: vec!["法兰盘".into(), "六角螺栓".into()],
                fail_ir: Some("{\"ops\":[]}".into()),
                errors: vec!["missing bore".into()],
                fixed_ir: "{\"ops\":[{\"id\":1}]}".into(),
                passed: true,
            },
            EvalRecord {
                id: "case_2".into(),
                prompt: "未通过样本".into(),
                recall_motifs: vec![],
                fail_ir: None,
                errors: vec!["overlap".into()],
                fixed_ir: "{\"ops\":[]}".into(),
                passed: false,
            },
        ];
        let sft = to_sft_jsonl(&recs);
        assert!(sft.contains("case_1") && !sft.contains("case_2"));
        let dpo = to_dpo_jsonl(&recs);
        assert!(dpo.contains("\"chosen\"") && dpo.contains("\"rejected\""));
    }
}
