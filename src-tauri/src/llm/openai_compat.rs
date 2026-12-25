use std::collections::HashMap;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use eventsource_stream::Eventsource;
use futures_util::stream::{self, StreamExt};
use reqwest::Client;
use serde_json::{json, Value};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::config::LlmProviderKind;
use crate::llm::secrets::SecretStore;
use crate::llm::{
    infer_reasoning_support, infer_vision_support, ChatCompletionRequest, ChatMessage, ChatRole,
    ConnectionTestResult, ContentPart, LlmError, LlmProvider, LlmStreamEvent, MessageContent,
    ModelInfo,
};

pub struct OpenAiCompatProvider {
    kind: LlmProviderKind,
    base_url: String,
    api_key: Option<String>,
    default_model: String,
    client: Client,
}

impl OpenAiCompatProvider {
    pub fn new(
        kind: LlmProviderKind,
        base_url: String,
        api_key: Option<String>,
        default_model: String,
    ) -> Self {
        let client = crate::shared_http_client();

        Self {
            kind,
            base_url: base_url.trim().trim_end_matches('/').to_string(),
            api_key,
            default_model,
            client,
        }
    }

    fn chat_completions_url(&self) -> String {
        if self.base_url.ends_with("/chat/completions") {
            self.base_url.clone()
        } else {
            format!("{}/chat/completions", self.base_url)
        }
    }

    fn models_url(&self) -> String {
        let base = self
            .base_url
            .strip_suffix("/chat/completions")
            .unwrap_or(&self.base_url);
        format!("{}/models", base.trim_end_matches('/'))
    }

    fn ollama_origin(&self) -> String {
        let trimmed = self
            .base_url
            .strip_suffix("/chat/completions")
            .unwrap_or(&self.base_url)
            .trim_end_matches('/');
        trimmed
            .strip_suffix("/v1")
            .unwrap_or(trimmed)
            .trim_end_matches('/')
            .to_string()
    }

    fn apply_headers(&self, req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        let mut builder = req.header("content-type", "application/json");
        if let Some(ref key) = self.api_key {
            if !key.trim().is_empty() {
                builder = builder.bearer_auth(key.trim());
            }
        }
        if self.kind == LlmProviderKind::Openrouter {
            builder = builder
                .header("HTTP-Referer", "https://github.com/Khangle272/PeekChan")
                .header("X-Title", "PeekChan");
        }
        builder
    }

    fn serialize_message(msg: &ChatMessage) -> Value {
        let role = match msg.role {
            ChatRole::System => "system",
            ChatRole::User => "user",
            ChatRole::Assistant => "assistant",
            ChatRole::Tool => "tool",
        };

        let content_val = match &msg.content {
            MessageContent::Text(s) => Value::String(s.clone()),
            MessageContent::Parts(parts) => {
                let arr: Vec<Value> = parts
                    .iter()
                    .map(|p| match p {
                        ContentPart::Text { text } => json!({
                            "type": "text",
                            "text": text,
                        }),
                        ContentPart::ImageBase64 { media_type, data } => json!({
                            "type": "image_url",
                            "image_url": {
                                "url": format!("data:{};base64,{}", media_type, data)
                            }
                        }),
                    })
                    .collect();
                Value::Array(arr)
            }
        };

        let mut obj = json!({
            "role": role,
            "content": content_val,
        });

        if !msg.tool_calls.is_empty() {
            let tc: Vec<Value> = msg
                .tool_calls
                .iter()
                .map(|c| {
                    json!({
                        "id": c.id,
                        "type": "function",
                        "function": {
                            "name": c.name,
                            "arguments": c.arguments,
                        }
                    })
                })
                .collect();
            obj["tool_calls"] = Value::Array(tc);
        }

        if let Some(ref id) = msg.tool_call_id {
            obj["tool_call_id"] = Value::String(id.clone());
        }
        if let Some(ref name) = msg.name {
            obj["name"] = Value::String(name.clone());
        }

        obj
    }

    async fn list_ollama_models(&self) -> Result<Vec<ModelInfo>, LlmError> {
        let origin = self.ollama_origin();
        let tags_url = format!("{}/api/tags", origin);
        let resp = self
            .client
            .get(&tags_url)
            .timeout(Duration::from_secs(10))
            .send()
            .await
            .map_err(|e| {
                LlmError::Network(format!(
                    "Could not reach Ollama at {} ({}). Is `ollama serve` running?",
                    origin, e
                ))
            })?;

        if !resp.status().is_success() {
            let status = resp.status().as_u16();
            let text = resp.text().await.unwrap_or_default();
            return Err(LlmError::HttpStatus {
                status,
                message: extract_error_message(&text),
            });
        }

        let body: Value = resp
            .json()
            .await
            .map_err(|e| LlmError::Parse(e.to_string()))?;

        let raw_models = body
            .get("models")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();

        let model_names: Vec<String> = raw_models
            .into_iter()
            .filter_map(|entry| {
                entry
                    .get("name")
                    .or_else(|| entry.get("model"))
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string())
            })
            .collect();

        // Inspect model capabilities via `/api/show` concurrently (bounded to 6 in-flight)
        // instead of serially so users with many local Ollama models see fast discovery.
        let show_url = format!("{}/api/show", origin);
        let client = self.client.clone();
        let mut models: Vec<ModelInfo> = stream::iter(model_names)
            .map(|name| {
                let client = client.clone();
                let show_url = show_url.clone();
                async move {
                    let show_json = match client
                        .post(&show_url)
                        .timeout(Duration::from_secs(3))
                        .json(&json!({ "name": name }))
                        .send()
                        .await
                    {
                        Ok(resp) if resp.status().is_success() => resp.json::<Value>().await.ok(),
                        _ => None,
                    };

                    build_ollama_model_info(name, show_json.as_ref())
                }
            })
            .buffer_unordered(6)
            .collect()
            .await;

        models.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(models)
    }

    fn deepseek_presets() -> Vec<ModelInfo> {
        vec![
            ModelInfo {
                id: "deepseek-flash".to_string(),
                name: "DeepSeek V4.1 Flash (Vision + Fast)".to_string(),
                supports_vision: true,
                supports_tools: true,
                supports_reasoning: false,
                context_length: Some(128_000),
                owned_by: Some("deepseek".to_string()),
            },
            ModelInfo {
                id: "deepseek-v4-pro".to_string(),
                name: "DeepSeek V4 Pro (Reasoning)".to_string(),
                supports_vision: false,
                supports_tools: true,
                supports_reasoning: true,
                context_length: Some(128_000),
                owned_by: Some("deepseek".to_string()),
            },
        ]
    }
}

#[async_trait]
impl LlmProvider for OpenAiCompatProvider {
    async fn stream_chat(
        &self,
        request: ChatCompletionRequest,
        tx: mpsc::Sender<LlmStreamEvent>,
        cancel: CancellationToken,
    ) -> Result<(), LlmError> {
        if SecretStore::provider_requires_key(self.kind)
            && self
                .api_key
                .as_deref()
                .map(|s| s.trim().is_empty())
                .unwrap_or(true)
        {
            return Err(LlmError::MissingApiKey(format!("{:?}", self.kind)));
        }

        let messages: Vec<Value> = request
            .messages
            .iter()
            .map(Self::serialize_message)
            .collect();

        let mut payload = json!({
            "model": request.model,
            "messages": messages,
            "temperature": request.temperature,
            "max_tokens": request.max_tokens,
            "stream": true,
        });

        if !request.tools.is_empty() {
            let tools: Vec<Value> = request
                .tools
                .iter()
                .map(|t| {
                    json!({
                        "type": "function",
                        "function": {
                            "name": t.name,
                            "description": t.description,
                            "parameters": t.parameters,
                        }
                    })
                })
                .collect();
            payload["tools"] = Value::Array(tools);
        }

        if let Some(ref effort) = request.reasoning_effort {
            let trimmed = effort.trim();
            if !trimmed.is_empty() && trimmed != "off" && trimmed != "none" {
                payload["reasoning_effort"] = Value::String(trimmed.to_string());
            }
        }

        let url = self.chat_completions_url();
        let req_future = self.apply_headers(self.client.post(&url)).json(&payload).send();

        let response = tokio::select! {
            _ = cancel.cancelled() => return Err(LlmError::Cancelled),
            res = req_future => res.map_err(|e| LlmError::Network(friendly_network_error(self.kind, &self.base_url, e)))?,
        };

        if !response.status().is_success() {
            let status = response.status().as_u16();
            let text = response.text().await.unwrap_or_default();
            return Err(format_http_status_error(self.kind, status, &text));
        }

        let mut event_stream = response.bytes_stream().eventsource();
        let mut sse_parser = OpenAiSseParser::default();

        loop {
            let next_item = tokio::select! {
                _ = cancel.cancelled() => return Err(LlmError::Cancelled),
                item = event_stream.next() => item,
            };

            let Some(item) = next_item else {
                break;
            };

            match item {
                Ok(ev) => match sse_parser.parse_data(&ev.data)? {
                    Some(events) => {
                        for stream_ev in events {
                            let _ = tx.send(stream_ev).await;
                        }
                    }
                    None => break,
                },
                Err(err) => {
                    return Err(LlmError::Network(format!("Stream interrupted: {}", err)));
                }
            }
        }

        let _ = tx
            .send(LlmStreamEvent::Done {
                finish_reason: sse_parser.finish_reason,
            })
            .await;
        Ok(())
    }

    async fn list_models(&self) -> Result<Vec<ModelInfo>, LlmError> {
        if self.kind == LlmProviderKind::Ollama {
            return self.list_ollama_models().await;
        }

        let url = self.models_url();
        let resp = self
            .apply_headers(self.client.get(&url))
            .timeout(Duration::from_secs(12))
            .send()
            .await;

        let mut models = match resp {
            Ok(r) if r.status().is_success() => {
                let body: Value = r
                    .json()
                    .await
                    .map_err(|e| LlmError::Parse(e.to_string()))?;
                parse_openai_models_response(&body)
            }
            Ok(r) => {
                let status = r.status().as_u16();
                let text = r.text().await.unwrap_or_default();
                return Err(format_http_status_error(self.kind, status, &text));
            }
            Err(e) => {
                return Err(LlmError::Network(friendly_network_error(
                    self.kind,
                    &self.base_url,
                    e,
                )));
            }
        };

        // Ensure DeepSeek's flagship preset models are present with accurate vision/reasoning badges
        if self.kind == LlmProviderKind::Deepseek {
            for preset in Self::deepseek_presets() {
                if !models.iter().any(|m| m.id == preset.id) {
                    models.insert(0, preset);
                }
            }
        }

        if models.is_empty() && !self.default_model.is_empty() {
            models.push(ModelInfo {
                id: self.default_model.clone(),
                name: self.default_model.clone(),
                supports_vision: infer_vision_support(&self.default_model, None),
                supports_tools: true,
                supports_reasoning: infer_reasoning_support(&self.default_model),
                context_length: None,
                owned_by: None,
            });
        }

        Ok(models)
    }

    async fn test_connection(&self) -> Result<ConnectionTestResult, LlmError> {
        let start = Instant::now();
        if SecretStore::provider_requires_key(self.kind)
            && self
                .api_key
                .as_deref()
                .map(|s| s.trim().is_empty())
                .unwrap_or(true)
        {
            return Err(LlmError::MissingApiKey(format!("{:?}", self.kind)));
        }

        let models = self.list_models().await?;
        let latency_ms = start.elapsed().as_millis() as u64;
        let has_selected = models.iter().any(|m| m.id == self.default_model);
        let message = if has_selected {
            format!(
                "Connected! Found {} models (selected '{}' ready).",
                models.len(),
                self.default_model
            )
        } else {
            format!(
                "Connected! Discovered {} models at {}.",
                models.len(),
                self.base_url
            )
        };

        Ok(ConnectionTestResult {
            ok: true,
            message,
            latency_ms,
            discovered_models: models.len(),
        })
    }
}

fn parse_openai_models_response(body: &Value) -> Vec<ModelInfo> {
    let arr = body
        .get("data")
        .or_else(|| body.get("models"))
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    let mut out = Vec::new();
    for item in arr {
        let Some(id) = item
            .get("id")
            .or_else(|| item.get("name"))
            .and_then(|v| v.as_str())
        else {
            continue;
        };

        let mut modalities: Vec<String> = Vec::new();
        if let Some(arr) = item.get("input_modalities").and_then(|v| v.as_array()) {
            for m in arr {
                if let Some(s) = m.as_str() {
                    modalities.push(s.to_string());
                }
            }
        }
        if let Some(arch) = item.get("architecture") {
            if let Some(arr) = arch.get("input_modalities").and_then(|v| v.as_array()) {
                for m in arr {
                    if let Some(s) = m.as_str() {
                        modalities.push(s.to_string());
                    }
                }
            }
            if let Some(mod_str) = arch.get("modality").and_then(|v| v.as_str()) {
                if mod_str.contains("image") {
                    modalities.push("image".to_string());
                }
            }
        }

        let mod_slice = if modalities.is_empty() {
            None
        } else {
            Some(modalities.as_slice())
        };

        let name = item
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or(id)
            .to_string();
        let context_length = item
            .get("context_length")
            .or_else(|| item.get("max_context_length"))
            .and_then(|v| v.as_u64())
            .map(|n| n as u32);
        let owned_by = item
            .get("owned_by")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());

        out.push(ModelInfo {
            id: id.to_string(),
            name,
            supports_vision: infer_vision_support(id, mod_slice),
            supports_tools: true,
            supports_reasoning: infer_reasoning_support(id),
            context_length,
            owned_by,
        });
    }

    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

pub fn extract_error_message(body: &str) -> String {
    if let Ok(v) = serde_json::from_str::<Value>(body) {
        if let Some(msg) = v
            .get("error")
            .and_then(|e| e.get("message"))
            .and_then(|m| m.as_str())
        {
            return msg.to_string();
        }
        if let Some(msg) = v.get("message").and_then(|m| m.as_str()) {
            return msg.to_string();
        }
        if let Some(msg) = v.get("error").and_then(|m| m.as_str()) {
            return msg.to_string();
        }
    }
    let trimmed = body.trim();
    if trimmed.is_empty() {
        "Empty error response from provider".to_string()
    } else if trimmed.chars().count() > 260 {
        format!("{}...", trimmed.chars().take(260).collect::<String>())
    } else {
        trimmed.to_string()
    }
}

pub(crate) fn format_http_status_error(
    kind: LlmProviderKind,
    status: u16,
    body: &str,
) -> LlmError {
    let raw = extract_error_message(body);
    let message = match status {
        401 | 403 => format!(
            "Authentication failed for {:?} ({}). Open Brain Settings to verify your API key.",
            kind, raw
        ),
        429 => format!(
            "Rate limited or quota exceeded ({}). Wait a moment or switch models in Brain Settings.",
            raw
        ),
        _ => raw,
    };
    LlmError::HttpStatus { status, message }
}

pub(crate) fn friendly_network_error(
    kind: LlmProviderKind,
    base_url: &str,
    err: reqwest::Error,
) -> String {
    if err.is_timeout() {
        format!(
            "Request timed out talking to {}. Check your connection or try again.",
            base_url
        )
    } else if err.is_connect() {
        match kind {
            LlmProviderKind::Ollama => {
                format!("Cannot connect to Ollama at {}. Make sure `ollama serve` is running.", base_url)
            }
            LlmProviderKind::LmStudio => {
                format!("Cannot connect to LM Studio at {}. Start the Local Server in LM Studio.", base_url)
            }
            LlmProviderKind::LlamaCpp => {
                format!("Cannot connect to llama.cpp server at {}. Make sure the server is running.", base_url)
            }
            _ => format!(
                "You appear to be offline or {} is unreachable. Check your internet connection or switch to a local provider like Ollama.",
                base_url
            ),
        }
    } else {
        format!("Network error talking to {}: {}", base_url, err)
    }
}

#[derive(Default)]
struct OpenAiSseParser {
    finish_reason: Option<String>,
    next_fallback_tool_index: usize,
    tool_id_to_index: HashMap<String, usize>,
    last_fallback_tool_index: Option<usize>,
}

impl OpenAiSseParser {
    fn resolve_tool_index(
        &mut self,
        explicit_index: Option<u64>,
        id: Option<&str>,
        batch_len: usize,
    ) -> usize {
        let non_empty_id = id.filter(|s| !s.is_empty());

        if let Some(idx_u64) = explicit_index {
            let idx = idx_u64 as usize;
            self.next_fallback_tool_index = self.next_fallback_tool_index.max(idx.saturating_add(1));
            if let Some(id_str) = non_empty_id {
                self.tool_id_to_index.insert(id_str.to_string(), idx);
            }
            self.last_fallback_tool_index = Some(idx);
            return idx;
        }

        if let Some(id_str) = non_empty_id {
            if let Some(&existing) = self.tool_id_to_index.get(id_str) {
                self.last_fallback_tool_index = Some(existing);
                return existing;
            }
            let idx = self.next_fallback_tool_index;
            self.next_fallback_tool_index += 1;
            self.tool_id_to_index.insert(id_str.to_string(), idx);
            self.last_fallback_tool_index = Some(idx);
            return idx;
        }

        if batch_len > 1 {
            let idx = self.next_fallback_tool_index;
            self.next_fallback_tool_index += 1;
            self.last_fallback_tool_index = Some(idx);
            idx
        } else {
            self.last_fallback_tool_index.unwrap_or(0)
        }
    }

    /// Parses one SSE `data:` frame.
    /// Returns `Ok(None)` when the `[DONE]` sentinel is reached.
    fn parse_data(&mut self, raw_data: &str) -> Result<Option<Vec<LlmStreamEvent>>, LlmError> {
        let data = raw_data.trim();
        if data.is_empty() {
            return Ok(Some(Vec::new()));
        }
        if data == "[DONE]" {
            return Ok(None);
        }

        let parsed: Value = match serde_json::from_str(data) {
            Ok(v) => v,
            Err(err) => {
                tracing::debug!("Skipping non-JSON SSE chunk: {} ({})", data, err);
                return Ok(Some(Vec::new()));
            }
        };

        // Ignore explicit `"error": null` fields that some OpenAI-compatible proxies emit on
        // healthy streaming chunks, while preserving both object and string error payloads.
        if let Some(err_val) = parsed.get("error").filter(|v| !v.is_null()) {
            let msg = err_val
                .get("message")
                .and_then(|v| v.as_str())
                .or_else(|| err_val.as_str())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("Provider streaming error")
                .to_string();
            return Err(LlmError::Provider(msg));
        }

        let mut events = Vec::new();

        if let Some(usage) = parsed.get("usage") {
            if let (Some(pt), Some(ct)) = (
                usage.get("prompt_tokens").and_then(|v| v.as_u64()),
                usage.get("completion_tokens").and_then(|v| v.as_u64()),
            ) {
                events.push(LlmStreamEvent::Usage {
                    prompt_tokens: pt.min(u32::MAX as u64) as u32,
                    completion_tokens: ct.min(u32::MAX as u64) as u32,
                });
            }
        }

        if let Some(choice) = parsed
            .get("choices")
            .and_then(|v| v.as_array())
            .and_then(|arr| arr.first())
        {
            if let Some(fr) = choice.get("finish_reason").and_then(|v| v.as_str()) {
                self.finish_reason = Some(fr.to_string());
            }

            if let Some(delta) = choice.get("delta") {
                if let Some(reasoning) = delta
                    .get("reasoning_content")
                    .or_else(|| delta.get("reasoning"))
                    .and_then(|v| v.as_str())
                {
                    if !reasoning.is_empty() {
                        events.push(LlmStreamEvent::ReasoningDelta(reasoning.to_string()));
                    }
                }

                if let Some(content) = delta.get("content").and_then(|v| v.as_str()) {
                    if !content.is_empty() {
                        events.push(LlmStreamEvent::TextDelta(content.to_string()));
                    }
                }

                if let Some(tool_calls) = delta.get("tool_calls").and_then(|v| v.as_array()) {
                    let batch_len = tool_calls.len();
                    for tc in tool_calls {
                        let explicit_index = tc.get("index").and_then(|v| v.as_u64());
                        let id = tc
                            .get("id")
                            .and_then(|v| v.as_str())
                            .map(|s| s.to_string());
                        let index = self.resolve_tool_index(explicit_index, id.as_deref(), batch_len);
                        let func = tc.get("function");
                        let name = func
                            .and_then(|f| f.get("name"))
                            .and_then(|v| v.as_str())
                            .map(|s| s.to_string());
                        let arguments_delta = match func.and_then(|f| f.get("arguments")) {
                            Some(Value::String(s)) => s.clone(),
                            Some(Value::Null) | None => String::new(),
                            Some(other) => other.to_string(),
                        };

                        events.push(LlmStreamEvent::ToolCallDelta {
                            index,
                            id,
                            name,
                            arguments_delta,
                        });
                    }
                }
            }
        }

        Ok(Some(events))
    }
}

fn build_ollama_model_info(name: String, show_json: Option<&Value>) -> ModelInfo {
    let mut supports_vision = infer_vision_support(&name, None);
    let mut supports_tools = true;
    let mut supports_reasoning = infer_reasoning_support(&name);
    let mut context_length = None;

    if let Some(show_json) = show_json {
        if let Some(caps) = show_json.get("capabilities").and_then(|v| v.as_array()) {
            let cap_strs: Vec<String> = caps
                .iter()
                .filter_map(|v| v.as_str().map(|s| s.to_ascii_lowercase()))
                .collect();
            if !cap_strs.is_empty() {
                supports_vision = cap_strs.iter().any(|c| c == "vision");
                supports_tools = cap_strs.iter().any(|c| c == "tools");
                if cap_strs.iter().any(|c| c == "thinking") {
                    supports_reasoning = true;
                }
            }
        }
        // Only treat `projector_info` as vision capability when it is a non-empty JSON object
        // (Ollama/proxies may return `"projector_info": null` or `{}` for text-only models).
        if show_json
            .get("projector_info")
            .is_some_and(|v| matches!(v, Value::Object(map) if !map.is_empty()))
        {
            supports_vision = true;
        }
        if let Some(info) = show_json.get("model_info").and_then(|v| v.as_object()) {
            for (k, v) in info {
                if k.ends_with(".context_length") {
                    if let Some(n) = v.as_u64() {
                        context_length = Some(n.min(u32::MAX as u64) as u32);
                    }
                }
            }
        }
    }

    ModelInfo {
        id: name.clone(),
        name,
        supports_vision,
        supports_tools,
        supports_reasoning,
        context_length,
        owned_by: Some("ollama".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sse_parser_ignores_null_error_field_and_extracts_object_or_string_errors() {
        let mut parser = OpenAiSseParser::default();

        // Healthy chunk with `"error": null` must NOT abort the stream
        let evs = parser
            .parse_data(
                r#"{"error":null,"choices":[{"delta":{"content":"Hello!"},"finish_reason":null}]}"#,
            )
            .unwrap()
            .unwrap();
        assert_eq!(evs.len(), 1);
        assert!(matches!(&evs[0], LlmStreamEvent::TextDelta(t) if t == "Hello!"));

        // Object error payload
        let err_obj = parser
            .parse_data(r#"{"error":{"message":"Quota exceeded"}}"#)
            .unwrap_err();
        assert!(matches!(err_obj, LlmError::Provider(msg) if msg == "Quota exceeded"));

        // String error payload
        let err_str = parser
            .parse_data(r#"{"error":"Upstream overloaded"}"#)
            .unwrap_err();
        assert!(matches!(err_str, LlmError::Provider(msg) if msg == "Upstream overloaded"));
    }

    #[test]
    fn sse_parser_assigns_distinct_indices_to_parallel_tool_calls_without_index_field() {
        let mut parser = OpenAiSseParser::default();

        // Single chunk containing two tool calls with omitted `index` (e.g. Ollama / Gemini)
        let evs1 = parser
            .parse_data(
                r#"{"choices":[{"delta":{"tool_calls":[
                    {"id":"call_a","function":{"name":"observe_desktop","arguments":{"include_screenshot":true}}},
                    {"id":"call_b","function":{"name":"wait","arguments":{"ms":500}}}
                ]}}]}"#,
            )
            .unwrap()
            .unwrap();
        assert_eq!(evs1.len(), 2);
        assert!(matches!(
            &evs1[0],
            LlmStreamEvent::ToolCallDelta {
                index: 0,
                id: Some(id),
                name: Some(name),
                arguments_delta,
            } if id == "call_a" && name == "observe_desktop" && arguments_delta.contains("include_screenshot")
        ));
        assert!(matches!(
            &evs1[1],
            LlmStreamEvent::ToolCallDelta {
                index: 1,
                id: Some(id),
                name: Some(name),
                arguments_delta,
            } if id == "call_b" && name == "wait" && arguments_delta.contains("500")
        ));

        // Subsequent chunk with another distinct ID and no index gets index 2
        let evs2 = parser
            .parse_data(
                r#"{"choices":[{"delta":{"tool_calls":[
                    {"id":"call_c","function":{"name":"clipboard_read","arguments":"{}"}}
                ]}}]}"#,
            )
            .unwrap()
            .unwrap();
        assert!(matches!(
            &evs2[0],
            LlmStreamEvent::ToolCallDelta {
                index: 2,
                id: Some(id),
                name: Some(name),
                arguments_delta,
            } if id == "call_c" && name == "clipboard_read" && arguments_delta == "{}"
        ));

        // Continuation argument delta with neither index nor id appends to the last tool call (2)
        let evs3 = parser
            .parse_data(
                r#"{"choices":[{"delta":{"tool_calls":[
                    {"function":{"arguments":"/*tail*/"}}
                ]}}]}"#,
            )
            .unwrap()
            .unwrap();
        assert!(matches!(
            &evs3[0],
            LlmStreamEvent::ToolCallDelta {
                index: 2,
                id: None,
                name: None,
                arguments_delta,
            } if arguments_delta == "/*tail*/"
        ));

        // Done sentinel
        assert!(parser.parse_data("[DONE]").unwrap().is_none());
    }

    #[test]
    fn ollama_model_info_does_not_mark_null_or_empty_projector_info_as_vision() {
        let null_proj = json!({
            "capabilities": ["completion", "tools"],
            "projector_info": null,
            "model_info": { "llama.context_length": 32768 }
        });
        let m1 = build_ollama_model_info("llama3.2:latest".into(), Some(&null_proj));
        assert!(!m1.supports_vision);
        assert!(m1.supports_tools);
        assert_eq!(m1.context_length, Some(32768));

        let empty_proj = json!({
            "capabilities": ["completion"],
            "projector_info": {}
        });
        let m2 = build_ollama_model_info("qwen2.5:7b".into(), Some(&empty_proj));
        assert!(!m2.supports_vision);
        assert!(!m2.supports_tools);

        let real_proj = json!({
            "capabilities": ["completion"],
            "projector_info": { "general.architecture": "clip" }
        });
        let m3 = build_ollama_model_info("custom-vlm:latest".into(), Some(&real_proj));
        assert!(m3.supports_vision);
    }

    #[test]
    fn extract_error_message_truncates_utf8_safely_and_handles_formats() {
        assert_eq!(
            extract_error_message(r#"{"error":{"message":"Invalid key"}}"#),
            "Invalid key"
        );
        assert_eq!(extract_error_message(r#"{"error":"Bad request"}"#), "Bad request");
        assert_eq!(
            extract_error_message("   "),
            "Empty error response from provider"
        );
        let long_jp = "あ".repeat(300);
        let truncated = extract_error_message(&long_jp);
        assert!(truncated.ends_with("..."));
        assert_eq!(truncated.chars().count(), 263);
    }
}
