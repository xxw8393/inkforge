//! 真实大模型 provider：OpenAI 兼容 chat/completions 接口，经 curl 子进程桥接。
//! 零外部 crate、零 FFI；超时由 curl --max-time 强制，失败一律降级。

use crate::prompts::{
    build_critique_user_prompt, build_plan_user_prompt, CRITIQUE_SYSTEM_PROMPT, PLAN_SYSTEM_PROMPT,
};
use crate::{LlmProvider, ProviderError};
use commands::json::{parse, quote, J};
use std::process::Command;

pub const SYSTEM_PROMPT: &str = PLAN_SYSTEM_PROMPT;

#[derive(Clone, Debug)]
pub struct CurlProvider {
    pub endpoint: String,      // 例如 https://api.openai.com/v1/chat/completions 或离线本地 Ollama http://127.0.0.1:11434/v1/chat/completions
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
        let user_msg = build_plan_user_prompt(state, intent, None);
        let body = format!(
            r#"{{"model":"{}","temperature":0.2,"messages":[{{"role":"system","content":"{}"}},{{"role":"user","content":"{}"}}]}}"#,
            escape(&self.model), escape(PLAN_SYSTEM_PROMPT), escape(&user_msg));
        let tmp = std::env::temp_dir().join(format!("inkforge-provider-body-{}.json", std::process::id()));
        std::fs::write(&tmp, &body).map_err(|e| ProviderError::BadOutput(e.to_string()))?;
        let out = Command::new("curl")
            .args(["-sS", "--max-time", &self.timeout_secs.to_string(),
                   "-H", "Content-Type: application/json",
                   "-H", &format!("Authorization: Bearer {}", key),
                   "-X", "POST", "--data-binary", &format!("@{}", tmp.display()),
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
        let user_msg = build_critique_user_prompt(intent, evidence, None);
        let body = format!(
            r#"{{"model":"{}","temperature":0.2,"messages":[{{"role":"system","content":"{}"}},{{"role":"user","content":"{}"}}]}}"#,
            escape(&self.model), escape(CRITIQUE_SYSTEM_PROMPT), escape(&user_msg));
        let tmp = std::env::temp_dir().join(format!("inkforge-provider-critique-{}.json", std::process::id()));
        std::fs::write(&tmp, &body).map_err(|e| ProviderError::BadOutput(e.to_string()))?;
        let out = Command::new("curl")
            .args(["-sS", "--max-time", &self.timeout_secs.to_string(),
                   "-H", "Content-Type: application/json",
                   "-H", &format!("Authorization: Bearer {}", key),
                   "-X", "POST", "--data-binary", &format!("@{}", tmp.display()), &self.endpoint])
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
