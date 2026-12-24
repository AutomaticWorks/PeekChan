use std::time::{Duration, Instant};

use async_trait::async_trait;
use eventsource_stream::Eventsource;
use futures_util::StreamExt;
use reqwest::Client;
use serde_json::{json, Value};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::config::LlmProviderKind;
use crate::llm::openai_compat::{format_http_status_error, friendly_network_error};
use crate::llm::{
    infer_reasoning_support, infer_vision_support, ChatCompletionRequest, ChatRole,
    ConnectionTestResult, ContentPart, LlmError, LlmProvider, LlmStreamEvent, MessageContent,
    ModelInfo,
};

const ANTHROPIC_VERSION: &str = "2023-06-01";

pub struct AnthropicProvider {
    base_url: String,
    api_key: Option<String>,
    default_model: String,
    client: Client,
}

impl AnthropicProvider {
    pub fn new(base_url: String, api_key: Option<String>, default_model: String) -> Self {
        let client = crate::shared_http_client();

        Self {
            base_url: base_url.trim().trim_end_matches('/').to_string(),
            api_key,
            default_model,
            client,
        }
    }

    fn messages_url(&self) -> String {
        if self.base_url.ends_with("/messages") {
            self.base_url.clone()
        } else if self.base_url.ends_with("/v1") {
            format!("{}/messages", self.base_url)
        } else {
            format!("{}/v1/messages", self.base_url)
        }
    }

    fn models_url(&self) -> String {
        let base = self
            .base_url
            .strip_suffix("/messages")
            .unwrap_or(&self.base_url)
            .trim_end_matches('/');
        if base.ends_with("/v1") {
            format!("{}/models", base)
        } else {
            format!("{}/v1/models", base)
        }
    }

    fn curated_models() -> Vec<ModelInfo> {
        vec![
            ModelInfo {
                id: "claude-sonnet-4-5".to_string(),
                name: "Claude Sonnet 4.5".to_string(),
                supports_vision: true,
                supports_tools: true,
                supports_reasoning: true,
                context_length: Some(200_000),
                owned_by: Some("anthropic".to_string()),
            },
            ModelInfo {
                id: "claude-haiku-4-5".to_string(),
                name: "Claude Haiku 4.5 (Fast)".to_string(),
                supports_vision: true,
                supports_tools: true,
                supports_reasoning: false,
                context_length: Some(200_000),
                owned_by: Some("anthropic".to_string()),
            },
            ModelInfo {
                id: "claude-opus-4-1".to_string(),
                name: "Claude Opus 4.1".to_string(),
                supports_vision: true,
                supports_tools: true,
                supports_reasoning: true,
                context_length: Some(200_000),
                owned_by: Some("anthropic".to_string()),
            },
        ]
    }
}

#[async_trait]
impl LlmProvider for AnthropicProvider {
    async fn stream_chat(
        &self,
        request: ChatCompletionRequest,
        tx: mpsc::Sender<LlmStreamEvent>,
        cancel: CancellationToken,
    ) -> Result<(), LlmError> {
        let api_key = self
            .api_key
            .as_deref()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| LlmError::MissingApiKey("Anthropic".to_string()))?;

        let mut system_parts: Vec<String> = Vec::new();
        let mut messages: Vec<Value> = Vec::new();

        for msg in &request.messages {
            match msg.role {
                ChatRole::System => {
                    let t = msg.content.as_plain_text();
                    if !t.trim().is_empty() {
                        system_parts.push(t);
                    }
                }
                ChatRole::User => {
                    let content = match &msg.content {
                        MessageContent::Text(s) => Value::String(s.clone()),
                        MessageContent::Parts(parts) => Value::Array(
                            parts
                                .iter()
                                .map(|p| match p {
                                    ContentPart::Text { text } => json!({
                                        "type": "text",
                                        "text": text,
                                    }),
                                    ContentPart::ImageBase64 { media_type, data } => json!({
                                        "type": "image",
                                        "source": {
                                            "type": "base64",
                                            "media_type": media_type,
                                            "data": data,
                                        }
                                    }),
                                })
                                .collect(),
                        ),
                    };
                    messages.push(json!({ "role": "user", "content": content }));
                }
                ChatRole::Assistant => {
                    if msg.tool_calls.is_empty() {
                        messages.push(json!({
                            "role": "assistant",
                            "content": msg.content.as_plain_text(),
                        }));
                    } else {
                        let mut blocks: Vec<Value> = Vec::new();
                        let text = msg.content.as_plain_text();
                        if !text.is_empty() {
                            blocks.push(json!({ "type": "text", "text": text }));
                        }
                        for tc in &msg.tool_calls {
                            let input: Value = match serde_json::from_str(&tc.arguments) {
                                Ok(Value::Object(map)) => Value::Object(map),
                                _ => json!({}),
                            };
                            blocks.push(json!({
                                "type": "tool_use",
                                "id": tc.id,
                                "name": tc.name,
                                "input": input,
                            }));
                        }
                        messages.push(json!({ "role": "assistant", "content": blocks }));
                    }
                }
                ChatRole::Tool => {
                    let tool_content = match &msg.content {
                        MessageContent::Text(s) => Value::String(s.clone()),
                        MessageContent::Parts(parts) => Value::Array(
                            parts
                                .iter()
                                .map(|p| match p {
                                    ContentPart::Text { text } => json!({
                                        "type": "text",
                                        "text": text,
                                    }),
                                    ContentPart::ImageBase64 { media_type, data } => json!({
                                        "type": "image",
                                        "source": {
                                            "type": "base64",
                                            "media_type": media_type,
                                            "data": data,
                                        }
                                    }),
                                })
                                .collect(),
                        ),
                    };
                    let block = json!({
                        "type": "tool_result",
                        "tool_use_id": msg.tool_call_id.clone().unwrap_or_default(),
                        "content": tool_content,
                    });
                    // Group consecutive tool_result blocks into a single user message per Anthropic API rules
                    let merged = if let Some(last) = messages.last_mut() {
                        if last.get("role").and_then(|v| v.as_str()) == Some("user") {
                            if let Some(arr) = last.get_mut("content").and_then(|v| v.as_array_mut()) {
                                if arr
                                    .first()
                                    .and_then(|v| v.get("type"))
                                    .and_then(|v| v.as_str())
                                    == Some("tool_result")
                                {
                                    arr.push(block.clone());
                                    true
                                } else {
                                    false
                                }
                            } else {
                                false
                            }
                        } else {
                            false
                        }
                    } else {
                        false
                    };
                    if !merged {
                        messages.push(json!({
                            "role": "user",
                            "content": [block]
                        }));
                    }
                }
            }
        }

        let messages = normalize_anthropic_messages(messages);

        let mut payload = json!({
            "model": request.model,
            "max_tokens": request.max_tokens,
            "temperature": request.temperature.clamp(0.0, 1.0),
            "messages": messages,
            "stream": true,
        });

        if !system_parts.is_empty() {
            payload["system"] = Value::String(system_parts.join("\n\n"));
        }

        if !request.tools.is_empty() {
            let tools: Vec<Value> = request
                .tools
                .iter()
                .map(|t| {
                    json!({
                        "name": t.name,
                        "description": t.description,
                        "input_schema": t.parameters,
                    })
                })
                .collect();
            payload["tools"] = Value::Array(tools);
        }

        let req_future = self
            .client
            .post(self.messages_url())
            .header("x-api-key", api_key)
            .header("anthropic-version", ANTHROPIC_VERSION)
            .header("content-type", "application/json")
            .json(&payload)
            .send();

        let response = tokio::select! {
            _ = cancel.cancelled() => return Err(LlmError::Cancelled),
            res = req_future => res.map_err(|e| LlmError::Network(friendly_network_error(LlmProviderKind::Anthropic, &self.base_url, e)))?,
        };

        if !response.status().is_success() {
            let status = response.status().as_u16();
            let text = response.text().await.unwrap_or_default();
            return Err(format_http_status_error(LlmProviderKind::Anthropic, status, &text));
        }

        let mut event_stream = response.bytes_stream().eventsource();
        let mut finish_reason: Option<String> = None;

        loop {
            let next_item = tokio::select! {
                _ = cancel.cancelled() => return Err(LlmError::Cancelled),
                item = event_stream.next() => item,
            };

            let Some(item) = next_item else {
                break;
            };

            match item {
                Ok(ev) => {
                    let data = ev.data.trim();
                    if data.is_empty() {
                        continue;
                    }
                    let parsed: Value = match serde_json::from_str(data) {
                        Ok(v) => v,
                        Err(_) => continue,
                    };

                    let ev_type = parsed
                        .get("type")
                        .and_then(|v| v.as_str())
                        .unwrap_or(ev.event.as_str());

                    match ev_type {
                        "content_block_start" => {
                            let idx = parsed
                                .get("index")
                                .and_then(|v| v.as_u64())
                                .unwrap_or(0) as usize;
                            if let Some(cb) = parsed.get("content_block") {
                                if cb.get("type").and_then(|v| v.as_str()) == Some("tool_use") {
                                    let id = cb
                                        .get("id")
                                        .and_then(|v| v.as_str())
                                        .map(|s| s.to_string());
                                    let name = cb
                                        .get("name")
                                        .and_then(|v| v.as_str())
                                        .map(|s| s.to_string());
                                    let _ = tx
                                        .send(LlmStreamEvent::ToolCallDelta {
                                            index: idx,
                                            id,
                                            name,
                                            arguments_delta: String::new(),
                                        })
                                        .await;
                                }
                            }
                        }
                        "content_block_delta" => {
                            let idx = parsed
                                .get("index")
                                .and_then(|v| v.as_u64())
                                .unwrap_or(0) as usize;
                            if let Some(delta) = parsed.get("delta") {
                                match delta.get("type").and_then(|v| v.as_str()) {
                                    Some("text_delta") => {
                                        if let Some(text) =
                                            delta.get("text").and_then(|v| v.as_str())
                                        {
                                            if !text.is_empty() {
                                                let _ = tx
                                                    .send(LlmStreamEvent::TextDelta(
                                                        text.to_string(),
                                                    ))
                                                    .await;
                                            }
                                        }
                                    }
                                    Some("thinking_delta") => {
                                        if let Some(thinking) =
                                            delta.get("thinking").and_then(|v| v.as_str())
                                        {
                                            if !thinking.is_empty() {
                                                let _ = tx
                                                    .send(LlmStreamEvent::ReasoningDelta(
                                                        thinking.to_string(),
                                                    ))
                                                    .await;
                                            }
                                        }
                                    }
                                    Some("input_json_delta") => {
                                        if let Some(partial) =
                                            delta.get("partial_json").and_then(|v| v.as_str())
                                        {
                                            let _ = tx
                                                .send(LlmStreamEvent::ToolCallDelta {
                                                    index: idx,
                                                    id: None,
                                                    name: None,
                                                    arguments_delta: partial.to_string(),
                                                })
                                                .await;
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        }
                        "message_delta" => {
                            if let Some(sr) = parsed
                                .get("delta")
                                .and_then(|d| d.get("stop_reason"))
                                .and_then(|v| v.as_str())
                            {
                                finish_reason = Some(sr.to_string());
                            }
                        }
                        "message_stop" => break,
                        "error" => {
                            let msg = parsed
                                .get("error")
                                .and_then(|e| e.get("message"))
                                .and_then(|v| v.as_str())
                                .unwrap_or("Anthropic streaming error")
                                .to_string();
                            return Err(LlmError::Provider(msg));
                        }
                        _ => {}
                    }
                }
                Err(err) => {
                    return Err(LlmError::Network(format!("Anthropic stream error: {}", err)));
                }
            }
        }

        let _ = tx.send(LlmStreamEvent::Done { finish_reason }).await;
        Ok(())
    }

    async fn list_models(&self) -> Result<Vec<ModelInfo>, LlmError> {
        let Some(api_key) = self
            .api_key
            .as_deref()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
        else {
            return Ok(Self::curated_models());
        };

        let resp = self
            .client
            .get(self.models_url())
            .header("x-api-key", api_key)
            .header("anthropic-version", ANTHROPIC_VERSION)
            .timeout(Duration::from_secs(12))
            .send()
            .await
            .map_err(|e| {
                LlmError::Network(friendly_network_error(
                    LlmProviderKind::Anthropic,
                    &self.base_url,
                    e,
                ))
            })?;

        if !resp.status().is_success() {
            let status = resp.status().as_u16();
            let text = resp.text().await.unwrap_or_default();
            return Err(format_http_status_error(LlmProviderKind::Anthropic, status, &text));
        }

        let body: Value = resp
            .json()
            .await
            .map_err(|e| LlmError::Parse(e.to_string()))?;
        let mut models = Vec::new();
        if let Some(arr) = body.get("data").and_then(|v| v.as_array()) {
            for item in arr {
                let Some(id) = item.get("id").and_then(|v| v.as_str()) else {
                    continue;
                };
                let name = item
                    .get("display_name")
                    .and_then(|v| v.as_str())
                    .unwrap_or(id)
                    .to_string();
                models.push(ModelInfo {
                    id: id.to_string(),
                    name,
                    supports_vision: infer_vision_support(id, None),
                    supports_tools: true,
                    supports_reasoning: infer_reasoning_support(id),
                    context_length: Some(200_000),
                    owned_by: Some("anthropic".to_string()),
                });
            }
        }

        if models.is_empty() {
            models = Self::curated_models();
        }
        Ok(models)
    }

    async fn test_connection(&self) -> Result<ConnectionTestResult, LlmError> {
        let start = Instant::now();
        if self
            .api_key
            .as_deref()
            .map(|s| s.trim().is_empty())
            .unwrap_or(true)
        {
            return Err(LlmError::MissingApiKey("Anthropic".to_string()));
        }
        let models = self.list_models().await?;
        let latency_ms = start.elapsed().as_millis() as u64;
        Ok(ConnectionTestResult {
            ok: true,
            message: format!(
                "Anthropic connected! Found {} models (selected '{}').",
                models.len(),
                self.default_model
            ),
            latency_ms,
            discovered_models: models.len(),
        })
    }
}

/// Ensures messages conform to Anthropic's strict message contract:
/// - Drops empty-content messages that Anthropic rejects with HTTP 400.
/// - Strips leading non-`user` messages (e.g. an orphaned `assistant` reply at the start of a
///   rolling history window, which Anthropic rejects with `first message must use the "user" role`).
/// - Merges consecutive same-role messages that can appear after a failed/cancelled turn.
fn normalize_anthropic_messages(raw: Vec<Value>) -> Vec<Value> {
    let mut normalized: Vec<Value> = Vec::with_capacity(raw.len());
    for msg in raw {
        if !has_non_empty_content(msg.get("content")) {
            continue;
        }
        let role = msg.get("role").and_then(|v| v.as_str()).unwrap_or("");
        if normalized.is_empty() && role != "user" {
            continue;
        }
        let same_as_prev = normalized
            .last()
            .and_then(|prev| prev.get("role"))
            .and_then(|v| v.as_str())
            == Some(role);

        if same_as_prev {
            if let Some(prev) = normalized.last_mut() {
                let mut prev_blocks = content_to_blocks(prev.get("content").cloned().unwrap_or(Value::Null));
                let next_blocks = content_to_blocks(msg.get("content").cloned().unwrap_or(Value::Null));
                prev_blocks.extend(next_blocks);
                prev["content"] = Value::Array(prev_blocks);
                continue;
            }
        }
        normalized.push(msg);
    }
    normalized
}

fn has_non_empty_content(content: Option<&Value>) -> bool {
    match content {
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(arr)) => !arr.is_empty(),
        _ => false,
    }
}

fn content_to_blocks(content: Value) -> Vec<Value> {
    match content {
        Value::Array(arr) => arr,
        Value::String(s) if !s.is_empty() => vec![json!({ "type": "text", "text": s })],
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merges_consecutive_user_messages_for_anthropic() {
        let msgs = vec![
            json!({ "role": "user", "content": "Hello" }),
            json!({ "role": "user", "content": "Are you there?" }),
            json!({ "role": "assistant", "content": "Yes!" }),
        ];
        let merged = normalize_anthropic_messages(msgs);
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0]["role"], "user");
        assert_eq!(merged[0]["content"].as_array().unwrap().len(), 2);
        assert_eq!(merged[1]["role"], "assistant");
    }

    #[test]
    fn strips_leading_assistant_and_empty_messages_for_anthropic() {
        let msgs = vec![
            json!({ "role": "assistant", "content": "Orphaned reply from previous window" }),
            json!({ "role": "assistant", "content": "Another leading assistant" }),
            json!({ "role": "user", "content": "First user message" }),
            json!({ "role": "assistant", "content": "" }),
            json!({ "role": "user", "content": "Follow-up after empty assistant" }),
            json!({ "role": "assistant", "content": [] }),
            json!({ "role": "assistant", "content": "Valid reply" }),
        ];
        let normalized = normalize_anthropic_messages(msgs);
        assert_eq!(normalized.len(), 2);
        assert_eq!(normalized[0]["role"], "user");
        let user_blocks = normalized[0]["content"].as_array().unwrap();
        assert_eq!(user_blocks.len(), 2);
        assert_eq!(user_blocks[0]["text"], "First user message");
        assert_eq!(user_blocks[1]["text"], "Follow-up after empty assistant");
        assert_eq!(normalized[1]["role"], "assistant");
        assert_eq!(normalized[1]["content"], "Valid reply");
    }

    #[test]
    fn preserves_tool_use_and_tool_result_blocks_when_normalizing() {
        let msgs = vec![
            json!({ "role": "user", "content": "Check my screen" }),
            json!({
                "role": "assistant",
                "content": [{ "type": "tool_use", "id": "toolu_1", "name": "observe_desktop", "input": {} }]
            }),
            json!({
                "role": "user",
                "content": [{ "type": "tool_result", "tool_use_id": "toolu_1", "content": "" }]
            }),
        ];
        let normalized = normalize_anthropic_messages(msgs);
        assert_eq!(normalized.len(), 3);
        assert_eq!(normalized[1]["content"][0]["type"], "tool_use");
        assert_eq!(normalized[2]["content"][0]["type"], "tool_result");
    }
}
