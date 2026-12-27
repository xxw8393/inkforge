//! 真实大模型 provider：OpenAI 兼容 chat/completions 接口，经 curl 子进程桥接。
//! 零外部 crate、零 FFI；超时由 curl --max-time 强制，失败一律降级。

use crate::{LlmProvider, ProviderError};
use commands::json::{parse, quote, J};
use std::process::Command;

pub const SYSTEM_PROMPT: &str = r#"你是 inkforge 的 CAD/绘制编排器。只输出一个 JSON 命令批次，不要解释、不要 markdown 代码围栏。
格式：{"request_id":"唯一字符串","revision":当前revision,"commands":[...]}
可用 op：
- add_object: 带 shape(line/rect/ellipse/triangle/polyline/text/semantic_instance)、几何字段、layer、origin(geometric/model_guess/user_specified)、confidence(0..1)、locked、explanation
- object: 带 id、action(transform/update/duplicate/delete/lock/rename) 及对应字段
- param: 带 name、value、min、max、unit
- layer: 带 action(add/rename/delete)、name/from/to
- region: 带 action(add/delete)、name、bbox{min_x,min_y,max_x,max_y}
约束：一次最多 256 条；已有对象默认锁定不得改动；新增对象必须落到已存在的 layer；
若在指定区域细化，add_object 可带 "region":"名称"，其包围盒必须落在该区域内。
revision 必须与给定 state 摘要一致。模型推测的 origin 必须写 model_guess。"#;

#[derive(Clone, Debug)]
pub struct CurlProvider {
    pub endpoint: String,      // 例如 https://api.openai.com/v1/chat/completions
    pub model: String,
    pub api_key_env: String,   // 从环境变量读 key，不落盘
    pub timeout_secs: u64,
}

impl Default for CurlProvider {
    fn default() -> Self {
        CurlProvider {
            endpoint: std::env::var("INKFORGE_ENDPOINT")
                .unwrap_or_else(|_| "https://api.openai.com/v1/chat/completions".into()),
            model: std::env::var("INKFORGE_MODEL").unwrap_or_else(|_| "gpt-4o-mini".into()),
            api_key_env: std::env::var("INKFORGE_KEY_ENV").unwrap_or_else(|_| "OPENAI_API_KEY".into()),
            timeout_secs: 20,
        }
    }
}

fn escape(s: &str) -> String { quote(s).trim_matches('"').to_string() }

impl LlmProvider for CurlProvider {
    fn name(&self) -> &str { "http-llm" }

    fn plan(&self, intent: &str, state: &str) -> Result<String, ProviderError> {
        let key = std::env::var(&self.api_key_env).unwrap_or_default();
        if key.is_empty() { return Err(ProviderError::Unavailable); }
        let body = format!(
            r#"{{"model":"{}","temperature":0.2,"messages":[{{"role":"system","content":"{}"}},{{"role":"user","content":"{}"}}]}}"#,
            escape(&self.model), escape(SYSTEM_PROMPT),
            escape(&format!("当前场景：{}\n用户意图：{}\n只输出 JSON 命令批次。", state, intent)));
        let tmp = format!("/data/workspace/inkforge/.provider-body-{}.json", std::process::id());
        std::fs::write(&tmp, &body).map_err(|e| ProviderError::BadOutput(e.to_string()))?;
        let out = Command::new("curl")
            .args(["-sS", "--max-time", &self.timeout_secs.to_string(),
                   "-H", "Content-Type: application/json",
                   "-H", &format!("Authorization: Bearer {}", key),
                   "-X", "POST", "--data-binary", &format!("@{}", tmp),
                   &self.endpoint])
            .output();
        let _ = std::fs::remove_file(&tmp);
        let out = match out { Ok(o) if o.status.success() => o, _ => return Err(ProviderError::Timeout) };
        let text = String::from_utf8_lossy(&out.stdout);
        let j = parse(&text).map_err(|e| ProviderError::BadOutput(e))?;
        let content = j.get("choices").and_then(|c| c.arr()).and_then(|a| a.first())
            .and_then(|c| c.get("message")).and_then(|m| m.get("content"))
            .and_then(|c| c.str()).ok_or_else(|| ProviderError::BadOutput("响应无 content".into()))?;
        Ok(strip_fence(content))
    }

    fn critique(&self, evidence: &str, intent: &str) -> Result<String, ProviderError> {
        let key = std::env::var(&self.api_key_env).unwrap_or_default();
        if key.is_empty() { return Err(ProviderError::Unavailable); }
        let body = format!(
            r#"{{"model":"{}","temperature":0.2,"messages":[{{"role":"system","content":"你是严谨的绘图审阅者。用一句中文指出最该改的一处，并给出可执行的修正意图。不要输出 JSON。"}},{{"role":"user","content":"{}"}}]}}"#,
            escape(&self.model), escape(&format!("原意图：{}\n证据报告：{}", intent, evidence)));
        let tmp = format!("/data/workspace/inkforge/.provider-critique-{}.json", std::process::id());
        std::fs::write(&tmp, &body).map_err(|e| ProviderError::BadOutput(e.to_string()))?;
        let out = Command::new("curl")
            .args(["-sS", "--max-time", &self.timeout_secs.to_string(),
                   "-H", "Content-Type: application/json",
                   "-H", &format!("Authorization: Bearer {}", key),
                   "-X", "POST", "--data-binary", &format!("@{}", tmp), &self.endpoint])
            .output();
        let _ = std::fs::remove_file(&tmp);
        let out = match out { Ok(o) if o.status.success() => o, _ => return Err(ProviderError::Timeout) };
        let text = String::from_utf8_lossy(&out.stdout);
        let j: J = parse(&text).map_err(|e| ProviderError::BadOutput(e))?;
        j.get("choices").and_then(|c| c.arr()).and_then(|a| a.first())
            .and_then(|c| c.get("message")).and_then(|m| m.get("content"))
            .and_then(|c| c.str()).map(|s| s.to_string())
            .ok_or_else(|| ProviderError::BadOutput("响应无 content".into()))
    }
}

/// 去掉模型常见的 ```json ... ``` 围栏，取出首个 JSON 对象。
pub fn strip_fence(s: &str) -> String {
    let t = s.trim();
    let t = t.strip_prefix("```json").or_else(|| t.strip_prefix("```")).unwrap_or(t);
    let t = t.trim_end_matches("```").trim();
    if let (Some(a), Some(b)) = (t.find('{'), t.rfind('}')) {
        if b > a { return t[a..=b].to_string(); }
    }
    t.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn strips_markdown_fence() {
        assert_eq!(strip_fence("```json\n{\"a\":1}\n```"), "{\"a\":1}");
        assert_eq!(strip_fence("   {\"b\":2}   "), "{\"b\":2}");
    }
    #[test]
    fn extract_content_from_response() {
        let j = parse(r#"{"choices":[{"message":{"content":"{\"revision\":0}"}}]}"#).unwrap();
        let c = j.get("choices").and_then(|x| x.arr()).and_then(|a| a.first())
            .and_then(|x| x.get("message")).and_then(|m| m.get("content")).and_then(|x| x.str());
        assert_eq!(c, Some("{\"revision\":0}"));
    }
}
