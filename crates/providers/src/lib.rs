//! providers: 大模型对接作为可插拔插件。
//! Provider 只产出「程序 / 命令批次文本」，绝不直接写场景状态。
//! 全部实现都允许失败：调用方负责超时、降级、来源标记。

pub mod critic;
pub mod http;
pub mod localgen;
pub mod prompts;

#[derive(Clone, Debug, PartialEq)]
pub enum ProviderError { Unavailable, Timeout, BadOutput(String) }

impl std::fmt::Display for ProviderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, "{:?}", self) }
}
impl std::error::Error for ProviderError {}

/// 与 Recognizer 平级：Recognizer 出「这是什么」，Provider 出「接下来执行什么」。
pub trait LlmProvider {
    fn name(&self) -> &str;
    /// intent: 自然语言意图；state: 当前场景摘要（参数表、图层、对象 id/标签、revision）
    /// 返回：命令批次 JSON 文本（由 commands::Batch::from_json 校验执行）
    fn plan(&self, intent: &str, state: &str) -> Result<String, ProviderError>;
    /// 可选：拿渲染/measure 证据做 critic，返回修订意图
    fn critique(&self, _evidence: &str, _intent: &str) -> Result<String, ProviderError> {
        Err(ProviderError::Unavailable)
    }
}

/// 降级实现：离线 / 未配 key / 预算耗尽时的确定性本地 provider。
/// 它不调用任何模型，只按意图里的关键词产出受约束的命令模板。
pub struct LocalProvider;

impl LlmProvider for LocalProvider {
    fn name(&self) -> &str { "local-deterministic" }
    fn plan(&self, intent: &str, state: &str) -> Result<String, ProviderError> {
        let rev = extract_revision(state);
        let mut cmds: Vec<String> = Vec::new();
        let mut req = String::from("local-");
        req.push_str(&format!("{}", rev));
        let mut seen: Vec<&str> = Vec::new();
        for kw in ["兔子", "乌龟", "大山", "树林", "山", "树"] {
            if intent.contains(kw) {
                let label = if kw == "山" { "大山" } else if kw == "树" { "树林" } else { kw };
                if seen.contains(&label) { continue; }
                seen.push(label);
                cmds.push(format!(
                    r#"{{"op":"add_object","shape":"semantic_instance","label":"{}","bbox":{{"min_x":0,"min_y":0,"max_x":40,"max_y":40}},"layer":"default","origin":"user_specified","confidence":1.0,"locked":true,"explanation":"用户语言意图：{}"}}"#,
                    label, label));
                req.push('-'); req.push_str(label);
            }
        }
        if cmds.is_empty() { return Err(ProviderError::BadOutput("意图未命中本地模板".into())); }
        Ok(format!(r#"{{"request_id":"{}","revision":{},"commands":[{}]}}"#,
                   req, rev, cmds.join(",")))
    }
}

fn extract_revision(state: &str) -> u64 {
    // state 摘要格式："revision=N;layers=...;objects=..."
    state.split(';').find_map(|p| {
        let mut kv = p.splitn(2, '=');
        if kv.next() == Some("revision") { kv.next()?.parse().ok() } else { None }
    }).unwrap_or(0)
}

/// 文件 provider：把外部大模型 / MCP agent 产出的命令批次文件当作插件输入。
pub struct FileProvider { pub path: String }

impl LlmProvider for FileProvider {
    fn name(&self) -> &str { "file" }
    fn plan(&self, _intent: &str, _state: &str) -> Result<String, ProviderError> {
        std::fs::read_to_string(&self.path).map_err(|e| ProviderError::BadOutput(e.to_string()))
    }
}

/// 带降级的调用封装：模型不在热路径，失败即回落，永不阻塞绘制。
pub fn plan_with_fallback<P: LlmProvider>(primary: &P, fallback: &LocalProvider,
                                          intent: &str, state: &str) -> (String, &'static str) {
    match primary.plan(intent, state) {
        Ok(s) => (s, "provider"),
        Err(_) => match fallback.plan(intent, state) {
            Ok(s) => (s, "degraded-local"),
            Err(_) => (String::new(), "no-op"),
        },
    }
}

/// 场景摘要：只给模型当前决策要的那一小块，避免整张图撑爆上下文。
pub fn state_summary(revision: u64, layers: &[String], labels: &[(u64, String)]) -> String {
    format!("revision={};layers=[{}];objects=[{}]", revision, layers.join(","),
            labels.iter().map(|(id, l)| format!("{}:{}", id, l)).collect::<Vec<_>>().join(","))
}

/// 带区域蒙版坐标的摘要，供局部生成 provider 使用。
pub fn state_summary_ex(revision: u64, layers: &[String], labels: &[(u64, String)],
                        regions: &[(String, (f64, f64, f64, f64))]) -> String {
    format!("{};regions=[{}]", state_summary(revision, layers, labels),
            regions.iter().map(|(n, (a, b, c, d))| format!("{}:{},{},{},{}", n, a, b, c, d))
                .collect::<Vec<_>>().join(";"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_provider_is_deterministic_and_degradable() {
        let p = LocalProvider;
        let s = state_summary(2, &["default".into()], &[]);
        let a = p.plan("画个兔子，再加大山和树林", &s).unwrap();
        let b = p.plan("画个兔子，再加大山和树林", &s).unwrap();
        assert_eq!(a, b);
        assert!(a.contains("\"revision\":2"));
        assert!(a.contains("兔子"));
    }
    #[test]
    fn fallback_never_blocks() {
        struct Dead;
        impl LlmProvider for Dead {
            fn name(&self) -> &str { "dead" }
            fn plan(&self, _: &str, _: &str) -> Result<String, ProviderError> { Err(ProviderError::Timeout) }
        }
        let (out, tag) = plan_with_fallback(&Dead, &LocalProvider, "加个乌龟", "revision=0;layers=[];objects=[]");
        assert_eq!(tag, "degraded-local");
        assert!(out.contains("乌龟"));
    }
}
