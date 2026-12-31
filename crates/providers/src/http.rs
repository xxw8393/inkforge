//! 真实大模型 provider：OpenAI 兼容 chat/completions 接口，经 curl 子进程桥接。
//! 零外部 crate、零 FFI；超时由 curl --max-time 强制，失败一律降级。

use crate::prompts::{
    build_critique_user_prompt, build_plan_user_prompt, CRITIQUE_SYSTEM_PROMPT, PLAN_SYSTEM_PROMPT,
};
use crate::schema::SchemaMode;
use crate::{LlmProvider, ProviderError};
use commands::json::{parse, quote, J};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

static REFINE_CANCEL: AtomicBool = AtomicBool::new(false);
static REFINE_PID: Mutex<Option<u32>> = Mutex::new(None);

/// 开始一次可取消的画布生成。只影响 `refine` 请求，零件补全不受影响。
pub fn begin_refine() { REFINE_CANCEL.store(false, Ordering::SeqCst); }
pub fn refine_cancelled() -> bool { REFINE_CANCEL.load(Ordering::SeqCst) }
pub fn cancel_refine() {
    REFINE_CANCEL.store(true, Ordering::SeqCst);
    if let Some(pid) = *REFINE_PID.lock().unwrap_or_else(|e| e.into_inner()) {
        let _ = Command::new("kill").args(["-TERM", &pid.to_string()]).status();
    }
}

pub const SYSTEM_PROMPT: &str = PLAN_SYSTEM_PROMPT;

#[derive(Clone, Debug)]
pub struct CurlProvider {
    pub endpoint: String,
    pub model: String,
    /// 运行时解析出的 key（环境变量或本机 omlx 配置），不写入仓库；空串表示端点无需鉴权
    pub api_key: String,
    pub timeout_secs: u64,
    /// 默认后端说明，用于报告（如 "omlx" / "ollama" / "env"）
    pub backend: &'static str,
    /// 结构化输出模式（默认 json_object，可通过 INKFORGE_SCHEMA_MODE=json_schema|none 覆盖）
    pub schema_mode: SchemaMode,
}

const OMLX_PORT: u16 = 8000;
const OLLAMA_PORT: u16 = 11434;

/// 平台默认后端：macOS 走 omlx（端口与 key 取自 ~/.omlx/settings.json），其余平台走 Ollama（无鉴权）。
pub fn platform_default(os: &str, omlx_settings: Option<&str>) -> (&'static str, String, String) {
    if os == "macos" {
        let cfg = omlx_settings.and_then(|t| parse(t).ok());
        let port = cfg.as_ref().and_then(|c| c.get("server")).and_then(|s| s.get("port")).and_then(|p| p.num())
            .map(|p| p as u16).unwrap_or(OMLX_PORT);
        let key = cfg.as_ref().and_then(|c| c.get("auth")).and_then(|a| a.get("api_key")).and_then(|k| k.str())
            .unwrap_or("").to_string();
        ("omlx", format!("http://127.0.0.1:{}/v1/chat/completions", port), key)
    } else {
        ("ollama", format!("http://127.0.0.1:{}/v1/chat/completions", OLLAMA_PORT), String::new())
    }
}

/// 从 /v1/models 响应里挑第一个对话模型：跳过 omlx 标注的音频 / 嵌入模型与名字含 embed / asr / tts 的模型。
pub fn pick_chat_model(models_json: &str) -> Option<String> {
    let j = parse(models_json).ok()?;
    j.get("data")?.arr()?.iter().find_map(|m| {
        let id = m.get("id")?.str()?;
        let ty = m.get("model_type").and_then(|t| t.str()).unwrap_or("llm");
        let lid = id.to_lowercase();
        let chat = matches!(ty, "llm" | "vlm" | "chat") && !["embed", "asr", "tts", "whisper"].iter().any(|k| lid.contains(k));
        chat.then(|| id.to_string())
    })
}

fn env(k: &str) -> Option<String> { std::env::var(k).ok().filter(|v| !v.trim().is_empty()) }

impl Default for CurlProvider {
    /// 解析顺序：环境变量（INKFORGE_ENDPOINT / INKFORGE_MODEL / INKFORGE_API_KEY 或 INKFORGE_KEY_ENV 指向的变量 /
    /// INKFORGE_TIMEOUT）优先，否则用平台默认后端并向其 /v1/models 自动发现模型。
    fn default() -> Self {
        let omlx = env("HOME").and_then(|h| std::fs::read_to_string(format!("{}/.omlx/settings.json", h)).ok());
        let (backend, endpoint, key) = platform_default(std::env::consts::OS, omlx.as_deref());
        let custom = env("INKFORGE_ENDPOINT");
        let endpoint = custom.clone().unwrap_or(endpoint);
        let api_key = env("INKFORGE_API_KEY")
            .or_else(|| env("INKFORGE_KEY_ENV").and_then(|k| env(&k)))
            .unwrap_or(if custom.is_some() { String::new() } else { key });
        let mut p = CurlProvider {
            endpoint, model: String::new(), api_key,
            timeout_secs: env("INKFORGE_TIMEOUT").and_then(|t| t.parse().ok()).unwrap_or(180),
            backend: if custom.is_some() { "env" } else { backend },
            schema_mode: SchemaMode::from_env(),
        };
        p.model = env("INKFORGE_MODEL").or_else(|| p.discover_model()).unwrap_or_default();
        p
    }
}

fn escape(s: &str) -> String { quote(s).trim_matches('"').to_string() }

impl CurlProvider {
    /// 请模型写一份草图解释单
    pub fn refine(&self, user: &str) -> Result<String, ProviderError> {
        self.chat(crate::prompts::REFINE_SYSTEM_PROMPT, user, "refine").map(|c| strip_fence(&c))
    }

    /// 自定义提示词要一份 JSON；`image` 是可选的 data URL
    pub fn ask_json(&self, system: &str, user: &str, image: Option<&str>) -> Result<String, ProviderError> {
        let content = match image {
            Some(u) => format!(r#"[{{"type":"image_url","image_url":{{"url":"{}"}}}},{{"type":"text","text":"{}"}}]"#, escape(u), escape(user)),
            None => format!("\"{}\"", escape(user)),
        };
        self.send(system, &content, "part").map(|c| strip_fence(&c))
    }

    /// 端点与模型都已就绪（模型名为空说明服务没起来或没有可用对话模型）。
    pub fn ready(&self) -> bool { !self.model.is_empty() }

    fn auth_args(&self) -> Vec<String> {
        if self.api_key.is_empty() { Vec::new() } else { vec!["-H".into(), format!("Authorization: Bearer {}", self.api_key)] }
    }

    fn discover_model(&self) -> Option<String> {
        let url = self.endpoint.replace("/chat/completions", "/models");
        let out = Command::new("curl").args(["-sS", "--max-time", "3"]).args(self.auth_args()).arg(&url).output().ok()?;
        if !out.status.success() { return None; }
        pick_chat_model(&String::from_utf8_lossy(&out.stdout))
    }

    fn chat(&self, system: &str, user: &str, tag: &str) -> Result<String, ProviderError> {
        self.send(system, &format!("\"{}\"", escape(user)), tag)
    }

    fn send(&self, system: &str, content: &str, tag: &str) -> Result<String, ProviderError> {
        if !self.ready() { return Err(ProviderError::Unavailable); }
        let fmt_field = match tag {
            "plan" => self.schema_mode.response_format_field(),
            // 解释单与命令批次结构不同，严格模式也只约束为 JSON 对象
            "refine" | "part" if self.schema_mode != SchemaMode::None => SchemaMode::JsonObject.response_format_field(),
            _ => String::new(),
        };
        let body = format!(
            r#"{{"model":"{}","temperature":0.2,"stream":false{},"messages":[{{"role":"system","content":"{}"}},{{"role":"user","content":{}}}]}}"#,
            escape(&self.model), fmt_field, escape(system), content);
        let tmp = std::env::temp_dir().join(format!("inkforge-provider-{}-{}.json", tag, std::process::id()));
        std::fs::write(&tmp, &body).map_err(|e| ProviderError::BadOutput(e.to_string()))?;
        let mut cmd = Command::new("curl");
        cmd.args(["-sS", "--max-time", &self.timeout_secs.to_string(), "-H", "Content-Type: application/json"])
            .args(self.auth_args())
            .args(["-X", "POST", "--data-binary", &format!("@{}", tmp.display()), &self.endpoint])
            .stdout(Stdio::piped()).stderr(Stdio::piped());
        let watch = tag == "refine";
        if watch && refine_cancelled() { let _ = std::fs::remove_file(&tmp); return Err(ProviderError::Cancelled); }
        let mut child = match cmd.spawn() { Ok(c) => c, Err(_) => { let _ = std::fs::remove_file(&tmp); return Err(ProviderError::Timeout); } };
        if watch { *REFINE_PID.lock().unwrap_or_else(|e| e.into_inner()) = Some(child.id()); }
        let status = loop {
            if watch && refine_cancelled() { let _ = child.kill(); let _ = child.wait(); if watch { *REFINE_PID.lock().unwrap_or_else(|e| e.into_inner()) = None; } let _ = std::fs::remove_file(&tmp); return Err(ProviderError::Cancelled); }
            match child.try_wait() {
                Ok(Some(st)) => break st,
                Ok(None) => std::thread::sleep(Duration::from_millis(40)),
                Err(_) => { let _ = child.kill(); let _ = std::fs::remove_file(&tmp); if watch { *REFINE_PID.lock().unwrap_or_else(|e| e.into_inner()) = None; } return Err(ProviderError::Timeout); }
            }
        };
        if watch { *REFINE_PID.lock().unwrap_or_else(|e| e.into_inner()) = None; }
        let mut stdout = Vec::new();
        if let Some(mut o) = child.stdout.take() { let _ = std::io::Read::read_to_end(&mut o, &mut stdout); }
        if let Some(mut e) = child.stderr.take() { let mut sink = Vec::new(); let _ = std::io::Read::read_to_end(&mut e, &mut sink); }
        let _ = std::fs::remove_file(&tmp);
        if watch && refine_cancelled() { return Err(ProviderError::Cancelled); }
        if !status.success() { return Err(ProviderError::Timeout); }
        let out = std::process::Output { status, stdout, stderr: vec![] };
        let text = String::from_utf8_lossy(&out.stdout);
        let j: J = parse(&text).map_err(ProviderError::BadOutput)?;
        let content = j.get("choices").and_then(|c| c.arr()).and_then(|a| a.first())
            .and_then(|c| c.get("message")).and_then(|m| m.get("content")).and_then(|c| c.str())
            .ok_or_else(|| ProviderError::BadOutput(format!("响应无 content：{}", text.chars().take(200).collect::<String>())))?;
        Ok(strip_think(content))
    }
}

impl LlmProvider for CurlProvider {
    fn name(&self) -> &str { "http-llm" }

    fn plan(&self, intent: &str, state: &str) -> Result<String, ProviderError> {
        self.chat(PLAN_SYSTEM_PROMPT, &build_plan_user_prompt(state, intent, None), "plan").map(|c| strip_fence(&c))
    }

    fn critique(&self, evidence: &str, intent: &str) -> Result<String, ProviderError> {
        self.chat(CRITIQUE_SYSTEM_PROMPT, &build_critique_user_prompt(intent, evidence, None), "critique")
    }
}

/// 去掉推理模型输出的 <think>…</think> 段（Qwen3 等），避免其中的花括号干扰 JSON 截取。
pub fn strip_think(s: &str) -> String {
    match (s.find("<think>"), s.rfind("</think>")) {
        (Some(a), Some(b)) if b > a => format!("{}{}", &s[..a], &s[b + "</think>".len()..]).trim().to_string(),
        (None, Some(b)) => s[b + "</think>".len()..].trim().to_string(),
        _ => s.trim().to_string(),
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
    fn platform_defaults_pick_omlx_on_mac_and_ollama_elsewhere() {
        let cfg = r#"{"server":{"host":"127.0.0.1","port":8123},"auth":{"api_key":"k1"}}"#;
        let (b, e, k) = platform_default("macos", Some(cfg));
        assert_eq!((b, e.as_str(), k.as_str()), ("omlx", "http://127.0.0.1:8123/v1/chat/completions", "k1"));
        let (_, e, k) = platform_default("macos", None);
        assert_eq!((e.as_str(), k.as_str()), ("http://127.0.0.1:8000/v1/chat/completions", ""));
        for os in ["windows", "linux"] {
            let (b, e, k) = platform_default(os, Some(cfg));
            assert_eq!((b, e.as_str(), k.as_str()), ("ollama", "http://127.0.0.1:11434/v1/chat/completions", ""));
        }
    }
    #[test]
    fn picks_first_chat_model_skipping_audio_and_embeddings() {
        let omlx = r#"{"data":[{"id":"mlx-community--Qwen3-ASR-1.7B-8bit","model_type":"audio_stt"},
            {"id":"x--Qwen3-TTS","model_type":"audio_tts"},{"id":"q--Qwen3.8-27B","model_type":"vlm"}]}"#;
        assert_eq!(pick_chat_model(omlx).as_deref(), Some("q--Qwen3.8-27B"));
        let ollama = r#"{"object":"list","data":[{"id":"nomic-embed-text:latest"},{"id":"qwen3:14b"}]}"#;
        assert_eq!(pick_chat_model(ollama).as_deref(), Some("qwen3:14b"));
        assert_eq!(pick_chat_model(r#"{"data":[]}"#), None);
    }
    #[test]
    fn strips_reasoning_block_before_json() {
        assert_eq!(strip_fence(&strip_think("<think>先想 {a} 再说</think>\n{\"revision\":1}")), "{\"revision\":1}");
        assert_eq!(strip_think("{\"b\":2}"), "{\"b\":2}");
    }
    #[test]
    fn extract_content_from_response() {
        let j = parse(r#"{"choices":[{"message":{"content":"{\"revision\":0}"}}]}"#).unwrap();
        let c = j.get("choices").and_then(|x| x.arr()).and_then(|a| a.first())
            .and_then(|x| x.get("message")).and_then(|m| m.get("content")).and_then(|x| x.str());
        assert_eq!(c, Some("{\"revision\":0}"));
    }
}
