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

/// `commands::Batch` 的规范 JSON Schema：覆盖全部 op，并约束 compose 部件/关系与 define_motif 模板结构。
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
          "explanation": { "type": "string" },
          "parts": {
            "type": "array",
            "items": {
              "type": "object",
              "required": ["name"],
              "properties": {
                "name": { "type": "string", "minLength": 1 },
                "shape": { "type": "string", "enum": ["rect", "ellipse", "motif", "text", "path", "poly", "line"] },
                "label": { "type": "string" },
                "content": { "type": "string" },
                "d": { "type": "string" },
                "w": { "type": "number" },
                "h": { "type": "number" },
                "aspect": { "type": "number" },
                "hint": { "type": "array", "minItems": 4, "maxItems": 4, "items": { "type": "number" } },
                "layer": { "type": "string" },
                "z_order": { "type": "integer" },
                "locked": { "type": "boolean" },
                "explanation": { "type": "string" }
              }
            }
          },
          "relations": {
            "type": "array",
            "items": {
              "type": "object",
              "required": ["rel"],
              "properties": {
                "rel": {
                  "type": "string",
                  "enum": [
                    "on", "left_of", "right_of", "above", "below", "align", "same", "ratio", "set", "range",
                    "attach", "inside", "center_in", "aspect", "distribute", "front", "lead", "hold", "true_scale",
                    "ride", "sit_on", "lean_on", "in", "face", "look_at", "point_at", "give", "hug", "chase", "confront",
                    "concentric", "center_distance", "equal_radius", "tangent", "center_h", "center_v",
                    "symmetric", "snap"
                  ]
                },
                "a": { "type": "string" },
                "b": { "type": "string" },
                "a_port": { "type": "string" },
                "b_port": { "type": "string" },
                "dist": { "type": "number" },
                "hand": { "type": "string" },
                "item": { "type": "string" },
                "at": { "type": "array", "items": { "type": "number" } },
                "side": { "type": "string", "enum": ["left", "right"] },
                "occlusion": { "type": "string", "enum": ["behind", "grip", "front"] },
                "axis": {},
                "gap": { "type": "number" },
                "min_gap": { "type": "number" },
                "items": { "type": "array", "items": { "type": "string" } },
                "prop": { "type": "string" },
                "edge": { "type": "string" },
                "k": { "type": "number" },
                "value": { "type": "number" },
                "margin": { "type": "number" },
                "ratio": { "type": "number" }
              }
            }
          },
          "motif": {
            "type": "object",
            "required": ["name"],
            "properties": {
              "name": { "type": "string", "minLength": 1 },
              "match": { "type": "array", "items": { "type": "string" } },
              "base": { "type": "string" },
              "fit": { "type": "string", "enum": ["contain", "stretch"] },
              "class": { "type": "string" },
              "faces": { "type": "string" },
              "height": { "type": "number" },
              "auto_shade": { "type": "boolean" },
              "palette": { "type": "object" },
              "parts": {
                "type": "array",
                "items": { "type": "object" }
              },
              "ports": { "type": "object" },
              "joints": { "type": "object" },
              "poses": { "type": "object" },
              "figure": { "type": "object" },
              "rig": { "type": "string" }
            }
          }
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

    #[test]
    fn schema_constrains_compose_parts_relations_and_define_motif() {
        let j = parse(BATCH_JSON_SCHEMA).unwrap();
        let items = j.get("properties").and_then(|p| p.get("commands")).and_then(|c| c.get("items")).unwrap();
        let props = items.get("properties").unwrap();
        let parts = props.get("parts").expect("compose.parts 必须进 schema");
        assert_eq!(parts.get("type").and_then(|x| x.str()), Some("array"));
        let rels = props.get("relations").expect("compose.relations 必须进 schema");
        let rel_enum = rels.get("items").and_then(|i| i.get("properties")).and_then(|p| p.get("rel"))
            .and_then(|r| r.get("enum")).and_then(|e| e.arr()).unwrap();
        let names: Vec<&str> = rel_enum.iter().filter_map(|x| x.str()).collect();
        for need in ["ride", "sit_on", "give", "in", "confront", "on", "lead", "hold", "true_scale", "snap", "concentric", "tangent"] {
            assert!(names.contains(&need), "关系 {} 不在 schema：{:?}", need, names);
        }
        assert!(props.get("motif").is_some(), "define_motif.motif 必须进 schema");
    }
}
