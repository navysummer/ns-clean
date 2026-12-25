//! 大模型接口适配：按接口格式拼装请求、鉴权头与响应解析。
//! 纯函数集中在此，便于单元测试；网络请求在 main.rs 中发起。

use serde_json::Value;

#[derive(Clone, PartialEq, Debug)]
pub enum LlmFormat {
    OpenAiChat,
    OpenAiResponse,
    AnthropicMessages,
}

impl LlmFormat {
    pub fn label(&self) -> &'static str {
        match self {
            LlmFormat::OpenAiChat => "OpenAI Chat",
            LlmFormat::OpenAiResponse => "OpenAI Responses",
            LlmFormat::AnthropicMessages => "Anthropic Messages",
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            LlmFormat::OpenAiChat => "openai_chat",
            LlmFormat::OpenAiResponse => "openai_responses",
            LlmFormat::AnthropicMessages => "anthropic_messages",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s {
            "openai_responses" => LlmFormat::OpenAiResponse,
            "anthropic_messages" => LlmFormat::AnthropicMessages,
            _ => LlmFormat::OpenAiChat,
        }
    }

    /// 对话接口地址：兼容用户只填到 `/v1` 或直接粘贴完整端点。
    pub fn endpoint(&self, base_url: &str) -> String {
        let base = base_url.trim().trim_end_matches('/');
        let suffix = match self {
            LlmFormat::OpenAiChat => "/chat/completions",
            LlmFormat::OpenAiResponse => "/responses",
            LlmFormat::AnthropicMessages => "/messages",
        };
        if base.ends_with(suffix) {
            base.to_string()
        } else {
            format!("{base}{suffix}")
        }
    }

    pub fn models_endpoint(base_url: &str) -> String {
        let base = base_url.trim().trim_end_matches('/');
        if base.ends_with("/models") {
            base.to_string()
        } else {
            format!("{base}/models")
        }
    }
}

/// 给请求加上鉴权头：Anthropic 用 x-api-key + anthropic-version，其余用 Bearer。
pub fn apply_auth(
    req: reqwest::RequestBuilder,
    format: &LlmFormat,
    api_key: &str,
) -> reqwest::RequestBuilder {
    let key = api_key.trim();
    match format {
        LlmFormat::AnthropicMessages => {
            let req = req.header("anthropic-version", "2023-06-01");
            if key.is_empty() {
                req
            } else {
                req.header("x-api-key", key)
            }
        }
        _ => {
            if key.is_empty() {
                req
            } else {
                req.header("Authorization", format!("Bearer {key}"))
            }
        }
    }
}

pub fn build_request(model: &str, prompt: &str, format: &LlmFormat) -> Value {
    match format {
        LlmFormat::OpenAiChat => serde_json::json!({
            "model": model,
            "messages": [{"role": "user", "content": prompt}],
            "max_tokens": 1024,
        }),
        LlmFormat::OpenAiResponse => serde_json::json!({
            "model": model,
            "input": prompt,
            "max_output_tokens": 1024,
        }),
        LlmFormat::AnthropicMessages => serde_json::json!({
            "model": model,
            "max_tokens": 1024,
            "messages": [{"role": "user", "content": prompt}],
        }),
    }
}

fn text_from_content(content: &Value) -> String {
    if let Some(s) = content.as_str() {
        return s.to_string();
    }
    if let Some(parts) = content.as_array() {
        let mut out = String::new();
        for part in parts {
            if let Some(s) = part.as_str() {
                out.push_str(s);
            } else if let Some(s) = part.get("text").and_then(|v| v.as_str()) {
                out.push_str(s);
            }
        }
        return out;
    }
    String::new()
}

pub fn extract_content(json: &Value, format: &LlmFormat) -> String {
    let content = match format {
        LlmFormat::OpenAiChat => json
            .get("choices")
            .and_then(|c| c.as_array())
            .and_then(|a| a.first())
            .and_then(|c| c.get("message"))
            .and_then(|m| m.get("content"))
            .map(text_from_content)
            .unwrap_or_default(),
        LlmFormat::OpenAiResponse => {
            let mut text = json
                .get("output_text")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .unwrap_or_default();
            if text.is_empty()
                && let Some(output) = json.get("output").and_then(|v| v.as_array())
            {
                for item in output {
                    if let Some(parts) = item.get("content").and_then(|v| v.as_array()) {
                        for part in parts {
                            if let Some(s) = part.get("text").and_then(|v| v.as_str()) {
                                text.push_str(s);
                            }
                        }
                    }
                }
            }
            if text.is_empty() {
                // 部分兼容网关在 Responses 格式下仍返回 Chat 结构
                json.get("choices")
                    .and_then(|c| c.as_array())
                    .and_then(|a| a.first())
                    .and_then(|c| c.get("message"))
                    .and_then(|m| m.get("content"))
                    .map(text_from_content)
                    .unwrap_or_default()
            } else {
                text
            }
        }
        LlmFormat::AnthropicMessages => json
            .get("content")
            .and_then(|c| c.as_array())
            .map(|parts| {
                let mut out = String::new();
                for part in parts {
                    if let Some(s) = part.get("text").and_then(|v| v.as_str()) {
                        out.push_str(s);
                    }
                }
                out
            })
            .unwrap_or_default(),
    };
    let trimmed = content.trim();
    if trimmed.is_empty() {
        "（无内容）".to_string()
    } else {
        trimmed.to_string()
    }
}

pub fn extract_model_ids(json: &Value) -> Vec<String> {
    let items = json
        .get("data")
        .and_then(|d| d.as_array())
        .or_else(|| json.get("models").and_then(|d| d.as_array()))
        .or_else(|| json.as_array());
    let Some(items) = items else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in items {
        let id = item
            .get("id")
            .and_then(|v| v.as_str())
            .or_else(|| item.get("name").and_then(|v| v.as_str()));
        if let Some(id) = id {
            let id = id.trim();
            if !id.is_empty() && !out.iter().any(|x: &String| x == id) {
                out.push(id.to_string());
            }
        }
    }
    out
}

pub fn build_scan_prompt(scope: &str, roots_summary: &str) -> String {
    format!(
        "你是一个谨慎的系统清理助手。当前操作系统：{}。\n\
         用户选择的扫描范围：{}。\n\
         当前规则根摘要：{}。\n\n\
         请根据当前系统环境和该范围，给出简洁的扫描规则建议：\n\
         1. 应该重点扫描的文件类型和目录模式（不要超出所选范围）\n\
         2. 建议保留或需要用户再次确认的文件/目录\n\
         3. 风险分级建议\n\n\
         请用简洁的中文分点回复，直接给出建议。",
        std::env::consts::OS,
        if scope.trim().is_empty() { "默认规则根" } else { scope.trim() },
        if roots_summary.trim().is_empty() { "（无）" } else { roots_summary.trim() }
    )
}

pub fn build_clean_prompt(count: usize, bytes_label: &str, items: &[String]) -> String {
    let mut list = String::new();
    for (i, item) in items.iter().take(40).enumerate() {
        list.push_str(&format!("{}. {}\n", i + 1, item));
    }
    if items.len() > 40 {
        list.push_str(&format!("… 其余 {} 项\n", items.len() - 40));
    }
    format!(
        "你是一个谨慎的系统清理助手。用户准备清理以下 {} 个候选文件，合计 {}。\n\
         请逐项做安全复核，指出是否存在误删风险、需要保留或需要用户再次确认的项；\n\
         如果没有明显风险，也请明确说明。请用简洁的中文分点回复。\n\n\
         待清理清单：\n{}",
        count, bytes_label, list
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn endpoints_follow_format_and_avoid_double_suffix() {
        assert_eq!(LlmFormat::OpenAiChat.endpoint("https://api.x/v1/"), "https://api.x/v1/chat/completions");
        assert_eq!(LlmFormat::OpenAiResponse.endpoint("https://api.x/v1"), "https://api.x/v1/responses");
        assert_eq!(LlmFormat::AnthropicMessages.endpoint("https://api.x/v1"), "https://api.x/v1/messages");
        assert_eq!(LlmFormat::OpenAiChat.endpoint("https://api.x/v1/chat/completions"), "https://api.x/v1/chat/completions");
        assert_eq!(LlmFormat::models_endpoint("https://api.x/v1/"), "https://api.x/v1/models");
        assert_eq!(LlmFormat::models_endpoint("https://api.x/v1/models"), "https://api.x/v1/models");
    }

    #[test]
    fn request_bodies_match_format() {
        let chat = build_request("m", "hi", &LlmFormat::OpenAiChat);
        assert_eq!(chat["messages"][0]["content"], "hi");
        assert_eq!(chat["max_tokens"], 1024);

        let resp = build_request("m", "hi", &LlmFormat::OpenAiResponse);
        assert_eq!(resp["input"], "hi");
        assert_eq!(resp["max_output_tokens"], 1024);
        assert!(resp.get("messages").is_none());

        let anth = build_request("m", "hi", &LlmFormat::AnthropicMessages);
        assert_eq!(anth["messages"][0]["content"], "hi");
        assert_eq!(anth["max_tokens"], 1024);
    }

    #[test]
    fn extract_content_handles_all_formats() {
        let chat = json!({"choices": [{"message": {"content": "chat ok"}}]});
        assert_eq!(extract_content(&chat, &LlmFormat::OpenAiChat), "chat ok");

        let chat_parts = json!({"choices": [{"message": {"content": [{"type": "text", "text": "a"}, {"type": "text", "text": "b"}]}}]});
        assert_eq!(extract_content(&chat_parts, &LlmFormat::OpenAiChat), "ab");

        let resp_text = json!({"output_text": "resp ok"});
        assert_eq!(extract_content(&resp_text, &LlmFormat::OpenAiResponse), "resp ok");

        let resp_nested = json!({"output": [{"content": [{"type": "output_text", "text": "nested "}, {"type": "output_text", "text": "ok"}]}]});
        assert_eq!(extract_content(&resp_nested, &LlmFormat::OpenAiResponse), "nested ok");

        let anth = json!({"content": [{"type": "text", "text": "anth ok"}]});
        assert_eq!(extract_content(&anth, &LlmFormat::AnthropicMessages), "anth ok");

        assert_eq!(extract_content(&json!({}), &LlmFormat::OpenAiChat), "（无内容）");
    }

    #[test]
    fn extract_model_ids_supports_data_models_and_array() {
        let data = json!({"data": [{"id": "a"}, {"id": "b"}, {"id": "a"}]});
        assert_eq!(extract_model_ids(&data), vec!["a", "b"]);
        let models = json!({"models": [{"name": "x"}, {"id": "y"}]});
        assert_eq!(extract_model_ids(&models), vec!["x", "y"]);
        let arr = json!([{"id": "z"}]);
        assert_eq!(extract_model_ids(&arr), vec!["z"]);
        assert!(extract_model_ids(&json!({"error": "nope"})).is_empty());
    }

    #[test]
    fn format_string_roundtrip() {
        for f in [LlmFormat::OpenAiChat, LlmFormat::OpenAiResponse, LlmFormat::AnthropicMessages] {
            assert_eq!(LlmFormat::from_str(f.as_str()), f);
        }
        assert_eq!(LlmFormat::from_str("unknown"), LlmFormat::OpenAiChat);
    }
}
