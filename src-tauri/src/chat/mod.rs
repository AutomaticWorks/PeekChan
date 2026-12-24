pub mod history;
pub mod mood_parser;
pub mod sentence_buffer;

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::characters::manifest::CharacterPack;
use crate::chat::history::{ChatHistoryEntry, ChatHistoryStore};
use crate::chat::mood_parser::{MoodEvent, MoodParser};
use crate::chat::sentence_buffer::SentenceBuffer;
use crate::computer_use::{tools_for_mode, ComputerUseManager};
use crate::config::{AppConfig, AppMode, LlmProviderKind, SafetyConfig};
use crate::llm::secrets::SecretStore;
use crate::llm::{
    build_system_prompt, create_provider, ChatCompletionRequest, ChatMessage, ContentPart,
    LlmError, LlmStreamEvent, MessageContent, ToolCall,
};
use crate::tts::TtsManager;

const CONTEXT_HISTORY_LIMIT: usize = 24;
/// Maximum number of full base64 desktop screenshots retained simultaneously in ReAct
/// LLM context so multi-step computer-use turns stay fast and bounded in payload size.
const MAX_REACT_SCREENSHOTS_IN_CONTEXT: usize = 2;

#[derive(Debug, Clone, Serialize)]
pub struct ChatStartPayload {
    pub request_id: String,
    pub user_message: ChatHistoryEntry,
}

#[derive(Debug, Clone, Serialize)]
pub struct ChatDeltaPayload {
    pub request_id: String,
    pub delta: String,
    pub full_text: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ChatSentencePayload {
    pub request_id: String,
    pub sentence: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ChatDonePayload {
    pub request_id: String,
    pub full_text: String,
    pub mood: String,
    pub assistant_message: ChatHistoryEntry,
}

#[derive(Debug, Clone, Serialize)]
pub struct ChatErrorPayload {
    pub request_id: String,
    pub error: String,
    pub missing_api_key: bool,
    pub error_kind: String,
    pub suggested_tab: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ChatCancelledPayload {
    pub request_id: String,
}

#[derive(Default)]
struct ToolCallAccumulator {
    id: String,
    name: String,
    arguments: String,
}

/// Orchestrates streaming LLM conversations, bounded ReAct Computer-Use loops, real-time
/// `[mood:...]` parsing, sentence chunking for TTS, barge-in cancellation, idle mood settling,
/// and persistent history.
pub struct ChatOrchestrator {
    history: Arc<Mutex<ChatHistoryStore>>,
    active_cancel: Arc<Mutex<Option<CancellationToken>>>,
    request_seq: Arc<AtomicU64>,
}

impl ChatOrchestrator {
    pub fn new(app_data_dir: &Path) -> Self {
        Self {
            history: Arc::new(Mutex::new(ChatHistoryStore::load_or_empty(app_data_dir))),
            active_cancel: Arc::new(Mutex::new(None)),
            request_seq: Arc::new(AtomicU64::new(0)),
        }
    }

    pub fn list_history(&self) -> Vec<ChatHistoryEntry> {
        crate::lock_unpoisoned(&self.history).list()
    }

    pub fn clear_history(&self) -> Result<(), String> {
        crate::lock_unpoisoned(&self.history).clear()
    }

    pub fn export_history(&self, dest: &Path) -> Result<(), String> {
        crate::lock_unpoisoned(&self.history).export_to_path(dest)
    }

    /// Cancels any currently streaming LLM request or Computer-Use agent turn (barge-in / kill-switch).
    /// Returns `true` if an active turn was cancelled.
    pub fn abort_active(&self) -> bool {
        self.request_seq.fetch_add(1, Ordering::SeqCst);
        if let Some(token) = crate::lock_unpoisoned(&self.active_cancel).take() {
            token.cancel();
            true
        } else {
            false
        }
    }

    /// Starts a streaming chat or bounded ReAct Computer-Use turn asynchronously and immediately
    /// returns its `request_id`.
    #[allow(clippy::too_many_arguments)]
    pub fn send_user_message(
        &self,
        app: AppHandle,
        config: AppConfig,
        active_pack: Option<CharacterPack>,
        secrets: &SecretStore,
        tts: Arc<TtsManager>,
        computer_use: Arc<ComputerUseManager>,
        raw_user_text: String,
    ) -> Result<String, String> {
        let user_text = raw_user_text.trim().to_string();
        if user_text.is_empty() {
            return Err("Message cannot be empty".to_string());
        }

        // Barge-in: cancel any previous in-flight LLM/agent turn AND stop active TTS immediately
        self.abort_active();
        tts.stop_and_clear(Some(&app));
        computer_use.reset_turn_tracking();
        let tts_generation = tts.current_generation();
        let http_tts_api_key = secrets.get_http_tts_api_key().map(|(k, _)| k);
        let voice_cfg = config.voice.clone();

        let seq = self.request_seq.fetch_add(1, Ordering::SeqCst) + 1;
        let request_id = uuid::Uuid::new_v4().to_string();
        let cancel = CancellationToken::new();
        *crate::lock_unpoisoned(&self.active_cancel) = Some(cancel.clone());

        let api_key = secrets
            .get_api_key(config.brain.provider)
            .map(|(secret, _)| secret);

        // Save user message to persistent history & snapshot context window
        let (user_entry, context_messages) = {
            let mut store = crate::lock_unpoisoned(&self.history);
            let entry = store.push(ChatHistoryEntry::user(user_text.clone()));
            let msgs = store.recent_llm_messages(CONTEXT_HISTORY_LIMIT);
            (entry, msgs)
        };
        let _ = app.emit("peekchan://history-updated", ());

        let _ = app.emit(
            "peekchan://chat-start",
            ChatStartPayload {
                request_id: request_id.clone(),
                user_message: user_entry,
            },
        );

        let valid_moods: Vec<String> = active_pack
            .as_ref()
            .map(|p| p.moods.iter().map(|m| m.id.clone()).collect())
            .unwrap_or_default();
        let default_mood = active_pack
            .as_ref()
            .map(|p| p.default_mood.clone())
            .unwrap_or_else(|| "idle".to_string());

        // Fast fail with friendly UX if cloud provider has no API key configured
        if SecretStore::provider_requires_key(config.brain.provider)
            && api_key
                .as_deref()
                .map(|s| s.trim().is_empty())
                .unwrap_or(true)
        {
            if let Some(shy_mood) = pick_fallback_mood(&valid_moods, &["shy", "pleading", "surprised"]) {
                let _ = app.emit("peekchan://mood", shy_mood);
            }
            let err_msg = LlmError::MissingApiKey(format!("{:?}", config.brain.provider)).to_string();
            let _ = app.emit("peekchan://status", Option::<String>::None);
            let _ = app.emit(
                "peekchan://chat-error",
                ChatErrorPayload {
                    request_id: request_id.clone(),
                    error: err_msg,
                    missing_api_key: true,
                    error_kind: "missing_api_key".to_string(),
                    suggested_tab: Some("brain".to_string()),
                },
            );
            return Ok(request_id);
        }

        // Switch sprite to "thinking" while waiting for first token
        if let Some(thinking_mood) = pick_fallback_mood(&valid_moods, &["thinking"]) {
            let _ = app.emit("peekchan://mood", thinking_mood);
        }
        let _ = app.emit("peekchan://status", Some("Thinking...".to_string()));

        let system_prompt = build_system_prompt(&config.persona, active_pack.as_ref(), config.mode);
        let mut messages = Vec::with_capacity(context_messages.len() + 1);
        messages.push(ChatMessage::system(system_prompt));
        messages.extend(context_messages);

        let initial_tools = tools_for_mode(config.mode, &config.safety, config.brain.supports_vision);
        let max_steps = if initial_tools.is_empty() {
            1
        } else {
            config.safety.max_agent_steps.clamp(1, 50)
        };

        let provider: Arc<dyn crate::llm::LlmProvider> =
            Arc::from(create_provider(&config.brain, api_key));
        let history_arc = Arc::clone(&self.history);
        let active_cancel_arc = Arc::clone(&self.active_cancel);
        let request_seq_arc = Arc::clone(&self.request_seq);
        let req_id_clone = request_id.clone();
        let idle_settle_secs = config.overlay.idle_settle_secs;
        let provider_label = format!("{:?}", config.brain.provider).to_ascii_lowercase();
        let model_label = config.brain.model.clone();

        tauri::async_runtime::spawn(async move {
            let mut full_clean_text = String::new();
            let mut last_mood = default_mood.clone();
            let mut final_result: Result<(), LlmError> = Ok(());
            let mut aborted_by_user = false;

            for step in 1..=max_steps {
                if cancel.is_cancelled() {
                    final_result = Err(LlmError::Cancelled);
                    break;
                }

                // Always read the latest mode & safety config so mid-turn policy changes
                // take effect immediately instead of relying on the turn-start snapshot.
                let (live_mode, live_safety, live_supports_vision) =
                    snapshot_live_policy(&app, &config);
                let step_tools = tools_for_mode(live_mode, &live_safety, live_supports_vision);
                let live_max_steps = if step_tools.is_empty() {
                    1
                } else {
                    live_safety.max_agent_steps.clamp(1, 50)
                };

                if step > 1 && step > live_max_steps {
                    let cap_note = format!(
                        "\n(Paused after reaching the {}-step safety limit for this turn.)",
                        live_max_steps
                    );
                    full_clean_text.push_str(&cap_note);
                    let _ = app.emit(
                        "peekchan://chat-delta",
                        ChatDeltaPayload {
                            request_id: req_id_clone.clone(),
                            delta: cap_note,
                            full_text: full_clean_text.clone(),
                        },
                    );
                    break;
                }

                if step > 1 {
                    prune_old_screenshots(&mut messages, MAX_REACT_SCREENSHOTS_IN_CONTEXT);
                    if let Some(thinking_mood) = pick_fallback_mood(&valid_moods, &["thinking"]) {
                        let _ = app.emit("peekchan://mood", thinking_mood);
                    }
                    let _ = app.emit(
                        "peekchan://status",
                        Some(format!("Thinking (step {}/{})...", step, live_max_steps)),
                    );
                }

                let llm_request = ChatCompletionRequest {
                    model: config.brain.model.clone(),
                    messages: messages.clone(),
                    temperature: config.brain.temperature,
                    max_tokens: config.brain.max_tokens,
                    reasoning_effort: config.brain.reasoning_effort.clone(),
                    tools: step_tools,
                };

                let (tx, mut rx) = mpsc::channel::<LlmStreamEvent>(64);
                let stream_cancel = cancel.clone();
                let provider_step = Arc::clone(&provider);
                let stream_task = tauri::async_runtime::spawn(async move {
                    provider_step.stream_chat(llm_request, tx, stream_cancel).await
                });

                let mut mood_parser = MoodParser::new(valid_moods.clone(), default_mood.clone());
                let mut sentence_buf = SentenceBuffer::new();
                let mut step_raw_text = String::new();
                let mut step_clean_started = false;
                let mut shown_reasoning_pill = false;
                let mut tool_acc: BTreeMap<usize, ToolCallAccumulator> = BTreeMap::new();

                while let Some(ev) = rx.recv().await {
                    if cancel.is_cancelled() {
                        break;
                    }
                    match ev {
                        LlmStreamEvent::ReasoningDelta(_) => {
                            if !step_clean_started && !shown_reasoning_pill {
                                shown_reasoning_pill = true;
                                let _ = app.emit(
                                    "peekchan://status",
                                    Some("Deep thinking...".to_string()),
                                );
                            }
                        }
                        LlmStreamEvent::TextDelta(chunk) => {
                            step_raw_text.push_str(&chunk);
                            for parsed_ev in mood_parser.push(&chunk) {
                                match parsed_ev {
                                    MoodEvent::Mood(m) => {
                                        last_mood = m.clone();
                                        let _ = app.emit("peekchan://mood", &m);
                                    }
                                    MoodEvent::Text(clean) => {
                                        if !step_clean_started {
                                            step_clean_started = true;
                                            let _ = app.emit(
                                                "peekchan://status",
                                                Option::<String>::None,
                                            );
                                            if !full_clean_text.is_empty()
                                                && !full_clean_text.ends_with('\n')
                                                && !clean.starts_with('\n')
                                            {
                                                full_clean_text.push('\n');
                                            }
                                        }
                                        full_clean_text.push_str(&clean);
                                        let _ = app.emit(
                                            "peekchan://chat-delta",
                                            ChatDeltaPayload {
                                                request_id: req_id_clone.clone(),
                                                delta: clean.clone(),
                                                full_text: full_clean_text.clone(),
                                            },
                                        );
                                        for sentence in sentence_buf.push(&clean) {
                                            tts.enqueue_sentence(
                                                app.clone(),
                                                voice_cfg.clone(),
                                                http_tts_api_key.clone(),
                                                sentence.clone(),
                                            );
                                            let _ = app.emit(
                                                "peekchan://chat-sentence",
                                                ChatSentencePayload {
                                                    request_id: req_id_clone.clone(),
                                                    sentence,
                                                },
                                            );
                                        }
                                    }
                                }
                            }
                        }
                        LlmStreamEvent::ToolCallDelta {
                            index,
                            id,
                            name,
                            arguments_delta,
                        } => {
                            let entry = tool_acc.entry(index).or_default();
                            if let Some(id_val) = id {
                                if !id_val.is_empty() {
                                    entry.id = id_val;
                                }
                            }
                            if let Some(name_val) = name {
                                if !name_val.is_empty() {
                                    entry.name.push_str(&name_val);
                                }
                            }
                            if !arguments_delta.is_empty() {
                                entry.arguments.push_str(&arguments_delta);
                            }
                        }
                        LlmStreamEvent::Usage { .. } | LlmStreamEvent::Done { .. } => {}
                    }
                }

                let stream_result = match stream_task.await {
                    Ok(res) => res,
                    Err(join_err) => Err(LlmError::Provider(format!("Task panic: {}", join_err))),
                };

                if let Err(err) = stream_result {
                    final_result = Err(err);
                    break;
                }
                if cancel.is_cancelled() {
                    final_result = Err(LlmError::Cancelled);
                    break;
                }

                // Flush parser & sentence buffer for this step
                for leftover in mood_parser.finish() {
                    match leftover {
                        MoodEvent::Mood(m) => {
                            last_mood = m.clone();
                            let _ = app.emit("peekchan://mood", &m);
                        }
                        MoodEvent::Text(clean) => {
                            if !step_clean_started {
                                step_clean_started = true;
                                if !full_clean_text.is_empty()
                                    && !full_clean_text.ends_with('\n')
                                    && !clean.starts_with('\n')
                                {
                                    full_clean_text.push('\n');
                                }
                            }
                            full_clean_text.push_str(&clean);
                            let _ = app.emit(
                                "peekchan://chat-delta",
                                ChatDeltaPayload {
                                    request_id: req_id_clone.clone(),
                                    delta: clean.clone(),
                                    full_text: full_clean_text.clone(),
                                },
                            );
                            for sentence in sentence_buf.push(&clean) {
                                tts.enqueue_sentence(
                                    app.clone(),
                                    voice_cfg.clone(),
                                    http_tts_api_key.clone(),
                                    sentence.clone(),
                                );
                                let _ = app.emit(
                                    "peekchan://chat-sentence",
                                    ChatSentencePayload {
                                        request_id: req_id_clone.clone(),
                                        sentence,
                                    },
                                );
                            }
                        }
                    }
                }
                if let Some(final_sentence) = sentence_buf.finish() {
                    tts.enqueue_sentence(
                        app.clone(),
                        voice_cfg.clone(),
                        http_tts_api_key.clone(),
                        final_sentence.clone(),
                    );
                    let _ = app.emit(
                        "peekchan://chat-sentence",
                        ChatSentencePayload {
                            request_id: req_id_clone.clone(),
                            sentence: final_sentence,
                        },
                    );
                }

                // Collect completed tool calls for this step
                let tool_calls: Vec<ToolCall> = tool_acc
                    .into_iter()
                    .filter_map(|(idx, acc)| {
                        let name = acc.name.trim().to_string();
                        if name.is_empty() {
                            return None;
                        }
                        let id = if acc.id.trim().is_empty() {
                            format!("call_{}_{}", step, idx)
                        } else {
                            acc.id
                        };
                        let arguments = if acc.arguments.trim().is_empty() {
                            "{}".to_string()
                        } else {
                            acc.arguments
                        };
                        Some(ToolCall {
                            id,
                            name,
                            arguments,
                        })
                    })
                    .collect();

                if tool_calls.is_empty() {
                    break;
                }

                if step >= live_max_steps {
                    let cap_note = format!(
                        "\n(Paused after reaching the {}-step safety limit for this turn.)",
                        live_max_steps
                    );
                    full_clean_text.push_str(&cap_note);
                    let _ = app.emit(
                        "peekchan://chat-delta",
                        ChatDeltaPayload {
                            request_id: req_id_clone.clone(),
                            delta: cap_note,
                            full_text: full_clean_text.clone(),
                        },
                    );
                    break;
                }

                // Append assistant message with tool calls to the ReAct conversation context
                messages.push(ChatMessage::assistant_with_tools(
                    step_raw_text,
                    tool_calls.clone(),
                ));

                // Execute each tool call safely through the ComputerUseManager gate using live config
                let mut deferred_openai_images: Vec<(String, String, String)> = Vec::new();
                for tc in &tool_calls {
                    if cancel.is_cancelled() {
                        aborted_by_user = true;
                        break;
                    }
                    let (tc_mode, tc_safety, tc_supports_vision) =
                        snapshot_live_policy(&app, &config);
                    let out = computer_use
                        .execute_tool_call(
                            &app,
                            &req_id_clone,
                            step,
                            tc_mode,
                            &tc_safety,
                            tc_supports_vision,
                            &valid_moods,
                            &tc.name,
                            &tc.arguments,
                            &cancel,
                        )
                        .await;

                    if out.aborted_by_user {
                        aborted_by_user = true;
                        break;
                    }

                    if let Some((media_type, b64)) = out.image {
                        if config.brain.provider == LlmProviderKind::Anthropic {
                            messages.push(ChatMessage::tool_result(
                                tc.id.clone(),
                                tc.name.clone(),
                                MessageContent::Parts(vec![
                                    ContentPart::Text { text: out.text },
                                    ContentPart::ImageBase64 {
                                        media_type,
                                        data: b64,
                                    },
                                ]),
                            ));
                        } else {
                            // OpenAI-compatible APIs expect string content in role:"tool",
                            // followed by a user message carrying the base64 screenshot.
                            messages.push(ChatMessage::tool_result(
                                tc.id.clone(),
                                tc.name.clone(),
                                MessageContent::text(out.text),
                            ));
                            deferred_openai_images.push((tc.name.clone(), media_type, b64));
                        }
                    } else {
                        messages.push(ChatMessage::tool_result(
                            tc.id.clone(),
                            tc.name.clone(),
                            MessageContent::text(out.text),
                        ));
                    }
                }

                if aborted_by_user || cancel.is_cancelled() {
                    final_result = Err(LlmError::Cancelled);
                    break;
                }

                if !deferred_openai_images.is_empty() {
                    let mut parts = vec![ContentPart::Text {
                        text: "Desktop screenshot captured by the tool above. Use the coordinate space specified in the tool output.".to_string(),
                    }];
                    for (_tool_name, media_type, data) in deferred_openai_images {
                        parts.push(ContentPart::ImageBase64 { media_type, data });
                    }
                    messages.push(ChatMessage::user_parts(parts));
                }
            }

            // Cleanup turn tracking & active cancel handle
            computer_use.reset_turn_tracking();
            if request_seq_arc.load(Ordering::SeqCst) == seq {
                *crate::lock_unpoisoned(&active_cancel_arc) = None;
            }
            let _ = app.emit("peekchan://status", Option::<String>::None);

            match final_result {
                Ok(()) if !cancel.is_cancelled() && !aborted_by_user => {
                    let final_text = full_clean_text.trim().to_string();
                    let assistant_entry = if !final_text.is_empty() {
                        let mut store = crate::lock_unpoisoned(&history_arc);
                        store.push(ChatHistoryEntry::assistant(
                            final_text.clone(),
                            Some(last_mood.clone()),
                            Some(provider_label),
                            Some(model_label),
                        ))
                    } else {
                        ChatHistoryEntry::assistant(
                            String::new(),
                            Some(last_mood.clone()),
                            Some(provider_label),
                            Some(model_label),
                        )
                    };
                    if !final_text.is_empty() {
                        let _ = app.emit("peekchan://history-updated", ());
                    }
                    let _ = app.emit(
                        "peekchan://chat-done",
                        ChatDonePayload {
                            request_id: req_id_clone.clone(),
                            full_text: final_text,
                            mood: last_mood.clone(),
                            assistant_message: assistant_entry,
                        },
                    );

                    // Smoothly settle back to default idle mood after TTS finishes + idle_settle_secs
                    if last_mood != default_mood {
                        let app_settle = app.clone();
                        let seq_check = Arc::clone(&request_seq_arc);
                        let settle_mood = default_mood.clone();
                        let tts_wait = Arc::clone(&tts);
                        tauri::async_runtime::spawn(async move {
                            tts_wait.wait_until_idle(tts_generation).await;
                            tokio::time::sleep(Duration::from_secs(idle_settle_secs as u64)).await;
                            if seq_check.load(Ordering::SeqCst) == seq {
                                let _ = app_settle.emit("peekchan://mood", settle_mood);
                            }
                        });
                    }
                }
                Err(LlmError::Cancelled) | Ok(()) => {
                    if aborted_by_user {
                        let stop_msg = "Okay, I stopped and stepped back!";
                        let _ = app.emit(
                            "peekchan://chat-done",
                            ChatDonePayload {
                                request_id: req_id_clone,
                                full_text: if full_clean_text.trim().is_empty() {
                                    stop_msg.to_string()
                                } else {
                                    format!("{}\n{}", full_clean_text.trim(), stop_msg)
                                },
                                mood: last_mood,
                                assistant_message: ChatHistoryEntry::assistant(
                                    stop_msg.to_string(),
                                    None,
                                    None,
                                    None,
                                ),
                            },
                        );
                    } else {
                        let _ = app.emit(
                            "peekchan://chat-cancelled",
                            ChatCancelledPayload {
                                request_id: req_id_clone,
                            },
                        );
                    }
                }
                Err(err) => {
                    let missing_key = matches!(err, LlmError::MissingApiKey(_));
                    let error_kind = err.error_kind().to_string();
                    let suggested_tab = err.suggested_tab().map(|s| s.to_string());
                    if let Some(err_mood) =
                        pick_fallback_mood(&valid_moods, &["annoyed", "panicked", "shy"])
                    {
                        let _ = app.emit("peekchan://mood", err_mood);
                    }
                    let _ = app.emit(
                        "peekchan://chat-error",
                        ChatErrorPayload {
                            request_id: req_id_clone,
                            error: err.to_string(),
                            missing_api_key: missing_key,
                            error_kind,
                            suggested_tab,
                        },
                    );
                }
            }
        });

        Ok(request_id)
    }
}

fn snapshot_live_policy(app: &AppHandle, fallback: &AppConfig) -> (AppMode, SafetyConfig, bool) {
    if let Some(state) = app.try_state::<crate::AppState>() {
        let live = crate::lock_unpoisoned(&state.config);
        (live.mode, live.safety.clone(), live.brain.supports_vision)
    } else {
        (
            fallback.mode,
            fallback.safety.clone(),
            fallback.brain.supports_vision,
        )
    }
}

fn pick_fallback_mood(valid_moods: &[String], preferred: &[&str]) -> Option<String> {
    for candidate in preferred {
        if let Some(found) = valid_moods
            .iter()
            .find(|m| m.eq_ignore_ascii_case(candidate))
        {
            return Some(found.clone());
        }
    }
    None
}

/// Retains only the most recent `max_images_to_keep` base64 screenshots in `messages`,
/// replacing older image payloads with a compact text placeholder so multi-step ReAct loops
/// do not re-upload megabytes of stale screenshots on every turn.
pub(crate) fn prune_old_screenshots(messages: &mut [ChatMessage], max_images_to_keep: usize) {
    let mut kept = 0usize;
    for msg in messages.iter_mut().rev() {
        if let MessageContent::Parts(parts) = &mut msg.content {
            for part in parts.iter_mut().rev() {
                if matches!(part, ContentPart::ImageBase64 { .. }) {
                    if kept < max_images_to_keep {
                        kept += 1;
                    } else {
                        *part = ContentPart::Text {
                            text: "[Earlier desktop screenshot omitted to keep context fast]"
                                .to_string(),
                        };
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prunes_older_react_screenshots_while_keeping_latest_two() {
        let mut messages = vec![
            ChatMessage::system("sys"),
            ChatMessage::user("Open calculator"),
            // Step 1 screenshot (OpenAI-compat style user parts)
            ChatMessage::user_parts(vec![
                ContentPart::Text {
                    text: "Screenshot 1".into(),
                },
                ContentPart::ImageBase64 {
                    media_type: "image/jpeg".into(),
                    data: "IMG_1".into(),
                },
            ]),
            // Step 2 screenshot (Anthropic style tool result parts)
            ChatMessage::tool_result(
                "call_2",
                "observe_desktop",
                MessageContent::Parts(vec![
                    ContentPart::Text {
                        text: "Screenshot 2".into(),
                    },
                    ContentPart::ImageBase64 {
                        media_type: "image/jpeg".into(),
                        data: "IMG_2".into(),
                    },
                ]),
            ),
            // Step 3 screenshot
            ChatMessage::user_parts(vec![
                ContentPart::Text {
                    text: "Screenshot 3".into(),
                },
                ContentPart::ImageBase64 {
                    media_type: "image/jpeg".into(),
                    data: "IMG_3".into(),
                },
            ]),
        ];

        prune_old_screenshots(&mut messages, 2);

        let remaining_images: Vec<String> = messages
            .iter()
            .filter_map(|m| match &m.content {
                MessageContent::Parts(parts) => Some(parts),
                _ => None,
            })
            .flatten()
            .filter_map(|p| match p {
                ContentPart::ImageBase64 { data, .. } => Some(data.clone()),
                _ => None,
            })
            .collect();

        assert_eq!(remaining_images, vec!["IMG_2".to_string(), "IMG_3".to_string()]);
        // Step 1 image was replaced with a compact text marker while keeping its original text
        if let MessageContent::Parts(parts) = &messages[2].content {
            assert_eq!(parts.len(), 2);
            assert!(matches!(&parts[1], ContentPart::Text { text } if text.contains("omitted")));
        } else {
            panic!("Expected Parts content");
        }
    }
}
