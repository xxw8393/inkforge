//! schema: `commands::Batch` 的固化 JSON Schema，供本地模型（Ollama / omlx / vLLM / llama.cpp）
//! 做 Constrained Decoding / Structured Output，把语法与字段错误率压到 0。

/// 支持的结构化输出模式（通过环境变量 `INKFORGE_SCHEMA_MODE` 切换）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SchemaMode {
    /// 不附加 response_format（兼容极简 OpenAI 代理）。
    None,
    /// `{"type":"json_object"}`（Ollama / omlx 通用默认，保证输出合法 JSON）。
    JsonObject,
    /// `{"type":"json_schema","json_schema":{...}}`（严格按 Batch schema 约束）。
    JsonSchema,
}

impl SchemaMode {
    pub fn from_env() -> Self {
        match std::env::var("INKFORGE_SCHEMA_MODE")
            .unwrap_or_default()
            .to_ascii_lowercase()
            .as_str()
        {
            "none" | "off" | "0" => Self::None,
            "json_schema" | "schema" | "strict" => Self::JsonSchema,
            _ => Self::JsonObject,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::None => "none",
            Self::JsonObject => "json_object",
            Self::JsonSchema => "json_schema",
        }
    }

    /// 构造 OpenAI 兼容 `chat/completions` 请求体里的 `response_format` 片段（含前导逗号）。
    pub fn response_format_field(&self) -> String {
        match self {
            Self::None => String::new(),
            Self::JsonObject => r#","response_format":{"type":"json_object"}"#.into(),
            Self::JsonSchema => format!(
                r#","response_format":{{"type":"json_schema","json_schema":{{"name":"inkforge_batch","strict":false,"schema":{}}}}}"#,
                BATCH_JSON_SCHEMA
            ),
        }
    }
}

/// `commands::Batch` 的精简规范 JSON Schema（覆盖全部 11 种 op，零外部依赖内嵌）。
pub const BATCH_JSON_SCHEMA: &str = r#"{
  "type": "object",
  "required": ["request_id", "revision", "commands"],
  "properties": {
    "request_id": { "type": "string", "minLength": 1 },
    "revision": { "type": "integer", "minimum": 0 },
    "commands": {
      "type": "array",
      "maxItems": 256,
      "items": {
        "type": "object",
        "required": ["op"],
        "properties": {
          "op": {
            "type": "string",
            "enum": [
              "viewport",
              "layer",
              "param",
              "region",
              "replace_region",
              "add_object",
              "object",
              "compose",
              "relation",
              "relayout",
              "define_motif"
            ]
          },
          "layer": { "type": "string" },
          "region": { "type": "string" },
          "origin": { "type": "string", "enum": ["geometric", "model_guess", "user_specified"] },
          "confidence": { "type": "number", "minimum": 0, "maximum": 1 },
          "locked": { "type": "boolean" },
          "explanation": { "type": "string" }
        }
      }
    }
  }
}"#;

#[cfg(test)]
mod tests {
    use super::*;
    use commands::json::parse;

    #[test]
    fn batch_schema_is_valid_json() {
        let j = parse(BATCH_JSON_SCHEMA).expect("BATCH_JSON_SCHEMA must be valid JSON");
        assert_eq!(j.get("type").and_then(|x| x.str()), Some("object"));
        assert!(j.get("required").and_then(|x| x.arr()).is_some());
    }

    #[test]
    fn response_format_fields_are_valid() {
        assert_eq!(SchemaMode::None.response_format_field(), "");
        let obj = SchemaMode::JsonObject.response_format_field();
        assert!(obj.contains("json_object"));
        let sc = SchemaMode::JsonSchema.response_format_field();
        assert!(sc.contains("inkforge_batch"));
        let wrapped = format!("{{{}}}", sc.trim_start_matches(','));
        assert!(parse(&wrapped).is_ok());
    }
}
