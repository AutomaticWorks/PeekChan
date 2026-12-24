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
                    let mut supports_vision = infer_vision_support(&name, None);
                    let mut supports_tools = true;
                    let mut supports_reasoning = infer_reasoning_support(&name);
                    let mut context_length = None;

                    if let Ok(show_resp) = client
                        .post(&show_url)
                        .timeout(Duration::from_secs(3))
                        .json(&json!({ "name": name }))
                        .send()
                        .await
                    {
                        if let Ok(show_json) = show_resp.json::<Value>().await {
                            if let Some(caps) =
                                show_json.get("capabilities").and_then(|v| v.as_array())
                            {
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
                            if show_json.get("projector_info").is_some() {
                                supports_vision = true;
                            }
                            if let Some(info) =
                                show_json.get("model_info").and_then(|v| v.as_object())
                            {
                                for (k, v) in info {
                                    if k.ends_with(".context_length") {
                                        if let Some(n) = v.as_u64() {
                                            context_length = Some(n as u32);
                                        }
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
                    if data == "[DONE]" {
                        break;
                    }

                    let parsed: Value = match serde_json::from_str(data) {
                        Ok(v) => v,
                        Err(err) => {
                            tracing::debug!("Skipping non-JSON SSE chunk: {} ({})", data, err);
                            continue;
                        }
                    };

                    if let Some(err_obj) = parsed.get("error") {
                        let msg = err_obj
                            .get("message")
                            .and_then(|v| v.as_str())
                            .unwrap_or("Provider streaming error")
                            .to_string();
                        return Err(LlmError::Provider(msg));
                    }

                    if let Some(usage) = parsed.get("usage") {
                        if let (Some(pt), Some(ct)) = (
                            usage.get("prompt_tokens").and_then(|v| v.as_u64()),
                            usage.get("completion_tokens").and_then(|v| v.as_u64()),
                        ) {
                            let _ = tx
                                .send(LlmStreamEvent::Usage {
                                    prompt_tokens: pt as u32,
                                    completion_tokens: ct as u32,
                                })
                                .await;
                        }
                    }

                    if let Some(choice) = parsed
                        .get("choices")
                        .and_then(|v| v.as_array())
                        .and_then(|arr| arr.first())
                    {
                        if let Some(fr) = choice.get("finish_reason").and_then(|v| v.as_str()) {
                            finish_reason = Some(fr.to_string());
                        }

                        if let Some(delta) = choice.get("delta") {
                            if let Some(reasoning) = delta
                                .get("reasoning_content")
                                .or_else(|| delta.get("reasoning"))
                                .and_then(|v| v.as_str())
                            {
                                if !reasoning.is_empty() {
                                    let _ = tx
                                        .send(LlmStreamEvent::ReasoningDelta(reasoning.to_string()))
                                        .await;
                                }
                            }

                            if let Some(content) = delta.get("content").and_then(|v| v.as_str()) {
                                if !content.is_empty() {
                                    let _ = tx
                                        .send(LlmStreamEvent::TextDelta(content.to_string()))
                                        .await;
                                }
                            }

                            if let Some(tool_calls) =
                                delta.get("tool_calls").and_then(|v| v.as_array())
                            {
                                for tc in tool_calls {
                                    let index =
                                        tc.get("index").and_then(|v| v.as_u64()).unwrap_or(0)
                                            as usize;
                                    let id = tc
                                        .get("id")
                                        .and_then(|v| v.as_str())
                                        .map(|s| s.to_string());
                                    let func = tc.get("function");
                                    let name = func
                                        .and_then(|f| f.get("name"))
                                        .and_then(|v| v.as_str())
                                        .map(|s| s.to_string());
                                    let arguments_delta = func
                                        .and_then(|f| f.get("arguments"))
                                        .and_then(|v| v.as_str())
                                        .unwrap_or("")
                                        .to_string();

                                    let _ = tx
                                        .send(LlmStreamEvent::ToolCallDelta {
                                            index,
                                            id,
                                            name,
                                            arguments_delta,
                                        })
                                        .await;
                                }
                            }
                        }
                    }
                }
                Err(err) => {
                    return Err(LlmError::Network(format!("Stream interrupted: {}", err)));
                }
            }
        }

        let _ = tx.send(LlmStreamEvent::Done { finish_reason }).await;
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
