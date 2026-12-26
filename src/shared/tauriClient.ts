import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { emit, listen, type UnlistenFn } from "@tauri-apps/api/event";
import type {
  ActionAuditEntry,
  ActionConfirmationPayload,
  ApiKeyStatus,
  AppConfig,
  AppMode,
  CharacterPack,
  ChatCancelledPayload,
  ChatDeltaPayload,
  ChatDonePayload,
  ChatErrorPayload,
  ChatHistoryEntry,
  ChatSearchHit,
  ChatSentencePayload,
  ChatSessionSummary,
  ChatStartPayload,
  ClickIndicatorPayload,
  ConfirmationDecision,
  ConnectionTestResult,
  DashboardTab,
  DesktopObservationTestResult,
  InteractiveRect,
  KokoroVoiceInfo,
  LlmProviderKind,
  MemoryEntry,
  MicDeviceInfo,
  ModelDownloadProgressPayload,
  ModelInfo,
  NamedSecretStatus,
  OsPermissionStatus,
  OverlayEdgeInfo,
  ShortcutRegistrationStatus,
  SttModelCatalogEntry,
  SttStatePayload,
  SttStatusInfo,
  SttTranscriptPayload,
  TtsModelCatalogEntry,
  TtsStatusInfo,
  TtsTestResult,
  UpdateCheckResult,
  UpdateDownloadProgressPayload,
  UpdateInstallOutcome,
  VoicevoxSpeakerInfo,
} from "./types";

export function toAssetUrl(filePath: string): string {
  if (!filePath) return "";
  if (filePath.startsWith("http://") || filePath.startsWith("https://") || filePath.startsWith("data:")) {
    return filePath;
  }
  return convertFileSrc(filePath);
}

export async function fileToBase64(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      if (typeof reader.result === "string") {
        resolve(reader.result);
      } else {
        reject(new Error("Failed to read file as base64 string"));
      }
    };
    reader.onerror = () => reject(reader.error ?? new Error("File read failed"));
    reader.readAsDataURL(file);
  });
}

export const tauriClient = {
  // Config
  getConfig: () => invoke<AppConfig>("get_config"),
  updateConfig: (newConfig: AppConfig) =>
    invoke<AppConfig>("update_config", { newConfig }),
  setAppMode: (mode: AppMode) => invoke<AppConfig>("set_app_mode", { mode }),
  toggleMute: () => invoke<AppConfig>("toggle_mute"),
  getDefaultSystemPrompt: () => invoke<string>("get_default_system_prompt"),

  // Window Lifecycle
  startPeekChan: () => invoke<OverlayEdgeInfo>("start_peekchan"),
  exitOverlay: () => invoke<void>("exit_overlay"),
  showDashboard: () => invoke<void>("show_dashboard_window"),
  getOverlayVisibility: () => invoke<boolean>("get_overlay_visibility"),
  saveOverlayPosition: () => invoke<OverlayEdgeInfo>("save_overlay_position"),
  resetOverlayPosition: () => invoke<OverlayEdgeInfo>("reset_overlay_position"),
  getOverlayEdgeInfo: () => invoke<OverlayEdgeInfo>("get_overlay_edge_info"),
  setOverlayInteractiveRects: (rects: InteractiveRect[]) =>
    invoke<void>("set_overlay_interactive_rects", { rects }),
  setOverlayPointerActive: (active: boolean) =>
    invoke<void>("set_overlay_pointer_active", { active }),
  getAutostartEnabled: () => invoke<boolean>("get_autostart_enabled"),
  setAutostartEnabled: (enabled: boolean) =>
    invoke<boolean>("set_autostart_enabled", { enabled }),
  quitApp: () => invoke<void>("quit_app"),
  emitPreviewMood: (moodId: string) =>
    invoke<void>("emit_preview_mood", { moodId }),

  // Characters
  listCharacterPacks: () => invoke<CharacterPack[]>("list_character_packs"),
  getActiveCharacterPack: () => invoke<CharacterPack>("get_active_character_pack"),
  setActiveCharacterPack: (packId: string) =>
    invoke<CharacterPack>("set_active_character_pack", { packId }),
  createCharacterPack: (args: {
    name: string;
    author?: string;
    initialMoodId: string;
    filename: string;
    imageBase64: string;
    description?: string;
  }) => invoke<CharacterPack>("create_character_pack", args),
  updateCharacterPackMeta: (args: {
    packId: string;
    name?: string;
    author?: string;
    defaultMood?: string;
  }) => invoke<CharacterPack>("update_character_pack_meta", args),
  deleteCharacterPack: (packId: string) =>
    invoke<void>("delete_character_pack", { packId }),
  addMoodImageBase64: (args: {
    packId: string;
    moodId: string;
    filename: string;
    imageBase64: string;
    description: string;
  }) => invoke<CharacterPack>("add_mood_image_base64", args),
  addMoodImageFromPath: (args: {
    packId: string;
    moodId: string;
    sourcePath: string;
    description: string;
  }) => invoke<CharacterPack>("add_mood_image_from_path", args),
  updateMoodMeta: (args: {
    packId: string;
    moodId: string;
    newId?: string;
    description?: string;
  }) => invoke<CharacterPack>("update_mood_meta", args),
  setMoodTalkingImage: (args: {
    packId: string;
    moodId: string;
    filename: string | null;
    imageBase64: string | null;
  }) => invoke<CharacterPack>("set_mood_talking_image", args),
  removeMood: (packId: string, moodId: string) =>
    invoke<CharacterPack>("remove_mood", { packId, moodId }),
  exportPeekpack: (packId: string, destPath: string) =>
    invoke<void>("export_peekpack", { packId, destPath }),
  importPeekpack: (zipPath: string) =>
    invoke<CharacterPack>("import_peekpack", { zipPath }),

  // Brain (LLM), Keychain Secrets & Chat Streaming
  setProviderApiKey: (provider: LlmProviderKind, apiKey: string) =>
    invoke<ApiKeyStatus>("set_provider_api_key", { provider, apiKey }),
  getProviderApiKeyStatus: (provider: LlmProviderKind) =>
    invoke<ApiKeyStatus>("get_provider_api_key_status", { provider }),
  deleteProviderApiKey: (provider: LlmProviderKind) =>
    invoke<ApiKeyStatus>("delete_provider_api_key", { provider }),
  listLlmModels: (args?: {
    providerOverride?: LlmProviderKind;
    baseUrlOverride?: string;
  }) => invoke<ModelInfo[]>("list_llm_models", args ?? {}),
  testLlmConnection: (args?: {
    providerOverride?: LlmProviderKind;
    baseUrlOverride?: string;
    modelOverride?: string;
  }) => invoke<ConnectionTestResult>("test_llm_connection", args ?? {}),
  sendChatMessage: (userText: string) =>
    invoke<string>("send_chat_message", { userText }),
  abortChat: () => invoke<void>("abort_chat"),
  getChatHistory: (sessionId?: string) =>
    invoke<ChatHistoryEntry[]>("get_chat_history", {
      sessionId: sessionId ?? null,
    }),
  clearChatHistory: (sessionId?: string) =>
    invoke<void>("clear_chat_history", { sessionId: sessionId ?? null }),
  exportChatHistory: (destPath: string, sessionId?: string) =>
    invoke<void>("export_chat_history", {
      destPath,
      sessionId: sessionId ?? null,
    }),
  listChatSessions: () => invoke<ChatSessionSummary[]>("list_chat_sessions"),
  getActiveSessionId: () => invoke<string>("get_active_session_id"),
  createChatSession: (title?: string) =>
    invoke<ChatSessionSummary>("create_chat_session", { title: title ?? null }),
  switchChatSession: (sessionId: string) =>
    invoke<ChatSessionSummary>("switch_chat_session", { sessionId }),
  renameChatSession: (sessionId: string, title: string) =>
    invoke<ChatSessionSummary>("rename_chat_session", { sessionId, title }),
  deleteChatSession: (sessionId: string) =>
    invoke<string>("delete_chat_session", { sessionId }),
  searchChatMessages: (query: string, limit = 50) =>
    invoke<ChatSearchHit[]>("search_chat_messages", { query, limit }),

  // Persistent Long-Term Memory
  listMemories: () => invoke<MemoryEntry[]>("list_memories"),
  addMemory: (category: string, content: string, pinned = false) =>
    invoke<MemoryEntry>("add_memory", { category, content, pinned }),
  updateMemory: (args: {
    id: string;
    category?: string;
    content?: string;
    pinned?: boolean;
  }) =>
    invoke<MemoryEntry>("update_memory", {
      id: args.id,
      category: args.category ?? null,
      content: args.content ?? null,
      pinned: args.pinned ?? null,
    }),
  deleteMemory: (id: string) => invoke<boolean>("delete_memory", { id }),
  clearMemories: () => invoke<void>("clear_memories"),
  exportMemories: (destPath: string) =>
    invoke<void>("export_memories", { destPath }),

  // Voice (TTS), Model Manager, VOICEVOX & Voice Cloning
  getTtsStatus: () => invoke<TtsStatusInfo>("get_tts_status"),
  listTtsModels: () => invoke<TtsModelCatalogEntry[]>("list_tts_models"),
  downloadTtsModel: (modelId: string) =>
    invoke<void>("download_tts_model", { modelId }),
  cancelTtsModelDownload: (modelId: string) =>
    invoke<boolean>("cancel_tts_model_download", { modelId }),
  deleteTtsModel: (modelId: string) =>
    invoke<void>("delete_tts_model", { modelId }),
  importCustomTtsModel: (folderPath: string, displayName?: string) =>
    invoke<TtsModelCatalogEntry>("import_custom_tts_model", {
      folderPath,
      displayName: displayName ?? null,
    }),
  importCustomCloneWav: (wavPath: string) =>
    invoke<AppConfig>("import_custom_clone_wav", { wavPath }),
  clearCustomCloneWav: () => invoke<AppConfig>("clear_custom_clone_wav"),
  listKokoroVoices: () => invoke<KokoroVoiceInfo[]>("list_kokoro_voices"),
  listVoicevoxSpeakers: (voicevoxUrlOverride?: string) =>
    invoke<VoicevoxSpeakerInfo[]>("list_voicevox_speakers", {
      voicevoxUrlOverride: voicevoxUrlOverride ?? null,
    }),
  setHttpTtsApiKey: (apiKey: string) =>
    invoke<NamedSecretStatus>("set_http_tts_api_key", { apiKey }),
  getHttpTtsApiKeyStatus: () =>
    invoke<NamedSecretStatus>("get_http_tts_api_key_status"),
  deleteHttpTtsApiKey: () =>
    invoke<NamedSecretStatus>("delete_http_tts_api_key"),
  testTtsVoice: (sampleText: string) =>
    invoke<TtsTestResult>("test_tts_voice", { sampleText }),
  stopTtsPlayback: () => invoke<void>("stop_tts_playback"),

  // Voice Input (STT), Silero VAD, Microphone & Global Shortcuts
  getSttStatus: () => invoke<SttStatusInfo>("get_stt_status"),
  listSttModels: () => invoke<SttModelCatalogEntry[]>("list_stt_models"),
  downloadSttModel: (modelId: string) =>
    invoke<void>("download_stt_model", { modelId }),
  cancelSttModelDownload: (modelId: string) =>
    invoke<boolean>("cancel_stt_model_download", { modelId }),
  deleteSttModel: (modelId: string) =>
    invoke<void>("delete_stt_model", { modelId }),
  importCustomSttModel: (folderPath: string, displayName?: string) =>
    invoke<SttModelCatalogEntry>("import_custom_stt_model", {
      folderPath,
      displayName: displayName ?? null,
    }),
  listMicDevices: () => invoke<MicDeviceInfo[]>("list_mic_devices"),
  startVoiceInput: (autoSend = true) =>
    invoke<void>("start_voice_input", { autoSend }),
  stopVoiceInput: () => invoke<void>("stop_voice_input"),
  cancelVoiceInput: () => invoke<void>("cancel_voice_input"),
  toggleHandsFreeVad: (enabled: boolean) =>
    invoke<boolean>("toggle_hands_free_vad", { enabled }),
  startMicTest: (deviceName?: string | null) =>
    invoke<void>("start_mic_test", { deviceName: deviceName ?? null }),
  stopMicTest: () => invoke<void>("stop_mic_test"),
  setHttpSttApiKey: (apiKey: string) =>
    invoke<NamedSecretStatus>("set_http_stt_api_key", { apiKey }),
  getHttpSttApiKeyStatus: () =>
    invoke<NamedSecretStatus>("get_http_stt_api_key_status"),
  deleteHttpSttApiKey: () =>
    invoke<NamedSecretStatus>("delete_http_stt_api_key"),
  getShortcutStatus: () =>
    invoke<ShortcutRegistrationStatus>("get_shortcut_status"),
  reregisterGlobalShortcuts: () =>
    invoke<ShortcutRegistrationStatus>("reregister_global_shortcuts"),

  // Computer-Use Safety, Confirmations, Audit Log & OS Permissions
  respondActionConfirmation: (
    confirmationId: string,
    decision: ConfirmationDecision,
  ) =>
    invoke<boolean>("respond_action_confirmation", { confirmationId, decision }),
  getActionAuditLog: () => invoke<ActionAuditEntry[]>("get_action_audit_log"),
  clearActionAuditLog: () => invoke<void>("clear_action_audit_log"),
  exportActionAuditLog: (destPath: string) =>
    invoke<void>("export_action_audit_log", { destPath }),
  getOsPermissions: () => invoke<OsPermissionStatus>("get_os_permissions"),
  openOsPermissionSettings: (kind: string) =>
    invoke<string>("open_os_permission_settings", { kind }),
  testDesktopObservation: () =>
    invoke<DesktopObservationTestResult>("test_desktop_observation"),
  triggerEmergencyStop: () => invoke<void>("trigger_emergency_stop"),

  // App Updates
  getAppVersion: () => invoke<string>("get_app_version"),
  checkForUpdates: () => invoke<UpdateCheckResult>("check_for_updates"),
  installUpdate: () => invoke<UpdateInstallOutcome>("install_update"),
  cancelUpdateDownload: () => invoke<boolean>("cancel_update_download"),
  openUpdateReleaseUrl: () => invoke<void>("open_update_release_url"),

  // Event Subscriptions
  onConfigUpdated: (cb: (cfg: AppConfig) => void): Promise<UnlistenFn> =>
    listen<AppConfig>("peekchan://config-updated", (e) => cb(e.payload)),
  onCharacterUpdated: (cb: (pack: CharacterPack) => void): Promise<UnlistenFn> =>
    listen<CharacterPack>("peekchan://character-updated", (e) => cb(e.payload)),
  onCharacterListChanged: (cb: () => void): Promise<UnlistenFn> =>
    listen<void>("peekchan://character-list-changed", () => cb()),
  onOverlayVisibility: (cb: (visible: boolean) => void): Promise<UnlistenFn> =>
    listen<boolean>("peekchan://overlay-visibility", (e) => cb(e.payload)),
  onOverlayEdge: (cb: (edge: OverlayEdgeInfo) => void): Promise<UnlistenFn> =>
    listen<OverlayEdgeInfo>("peekchan://overlay-edge", (e) => cb(e.payload)),
  onQuickChatSummon: (cb: () => void): Promise<UnlistenFn> =>
    listen<void>("peekchan://quick-chat-summon", () => cb()),
  onMoodChanged: (cb: (moodId: string) => void): Promise<UnlistenFn> =>
    listen<string>("peekchan://mood", (e) => cb(e.payload)),
  onAudioLevel: (cb: (level: number) => void): Promise<UnlistenFn> =>
    listen<number>("peekchan://audio-level", (e) => cb(e.payload)),
  onEmergencyStop: (cb: (msg: string) => void): Promise<UnlistenFn> =>
    listen<string>("peekchan://emergency-stop", (e) => cb(e.payload)),
  onStatusChanged: (cb: (status: string | null) => void): Promise<UnlistenFn> =>
    listen<string | null>("peekchan://status", (e) => cb(e.payload)),
  onChatStart: (cb: (payload: ChatStartPayload) => void): Promise<UnlistenFn> =>
    listen<ChatStartPayload>("peekchan://chat-start", (e) => cb(e.payload)),
  onChatDelta: (cb: (payload: ChatDeltaPayload) => void): Promise<UnlistenFn> =>
    listen<ChatDeltaPayload>("peekchan://chat-delta", (e) => cb(e.payload)),
  onChatSentence: (cb: (payload: ChatSentencePayload) => void): Promise<UnlistenFn> =>
    listen<ChatSentencePayload>("peekchan://chat-sentence", (e) => cb(e.payload)),
  onChatDone: (cb: (payload: ChatDonePayload) => void): Promise<UnlistenFn> =>
    listen<ChatDonePayload>("peekchan://chat-done", (e) => cb(e.payload)),
  onChatError: (cb: (payload: ChatErrorPayload) => void): Promise<UnlistenFn> =>
    listen<ChatErrorPayload>("peekchan://chat-error", (e) => cb(e.payload)),
  onChatCancelled: (cb: (payload: ChatCancelledPayload) => void): Promise<UnlistenFn> =>
    listen<ChatCancelledPayload>("peekchan://chat-cancelled", (e) => cb(e.payload)),
  onHistoryUpdated: (cb: () => void): Promise<UnlistenFn> =>
    listen<void>("peekchan://history-updated", () => cb()),
  onMemoryUpdated: (cb: () => void): Promise<UnlistenFn> =>
    listen<void>("peekchan://memory-updated", () => cb()),
  onApiKeyUpdated: (cb: (status: ApiKeyStatus) => void): Promise<UnlistenFn> =>
    listen<ApiKeyStatus>("peekchan://api-key-updated", (e) => cb(e.payload)),
  emitNavigateTab: (tab: DashboardTab) => emit("peekchan://navigate-tab", tab),
  onNavigateTab: (cb: (tab: DashboardTab) => void): Promise<UnlistenFn> =>
    listen<DashboardTab>("peekchan://navigate-tab", (e) => cb(e.payload)),
  onModelDownloadProgress: (
    cb: (payload: ModelDownloadProgressPayload) => void,
  ): Promise<UnlistenFn> =>
    listen<ModelDownloadProgressPayload>("peekchan://model-download-progress", (e) =>
      cb(e.payload),
    ),
  onTtsModelsUpdated: (cb: () => void): Promise<UnlistenFn> =>
    listen<void>("peekchan://tts-models-updated", () => cb()),
  onTtsSpeaking: (cb: (speaking: boolean) => void): Promise<UnlistenFn> =>
    listen<boolean>("peekchan://tts-speaking", (e) => cb(e.payload)),
  onTtsError: (cb: (err: string) => void): Promise<UnlistenFn> =>
    listen<string>("peekchan://tts-error", (e) => cb(e.payload)),
  onSttModelDownloadProgress: (
    cb: (payload: ModelDownloadProgressPayload) => void,
  ): Promise<UnlistenFn> =>
    listen<ModelDownloadProgressPayload>("peekchan://stt-model-download-progress", (e) =>
      cb(e.payload),
    ),
  onSttModelsUpdated: (cb: () => void): Promise<UnlistenFn> =>
    listen<void>("peekchan://stt-models-updated", () => cb()),
  onSttState: (cb: (payload: SttStatePayload) => void): Promise<UnlistenFn> =>
    listen<SttStatePayload>("peekchan://stt-state", (e) => cb(e.payload)),
  onSttTranscript: (cb: (payload: SttTranscriptPayload) => void): Promise<UnlistenFn> =>
    listen<SttTranscriptPayload>("peekchan://stt-transcript", (e) => cb(e.payload)),
  onSttError: (cb: (err: string) => void): Promise<UnlistenFn> =>
    listen<string>("peekchan://stt-error", (e) => cb(e.payload)),
  onMicLevel: (cb: (level: number) => void): Promise<UnlistenFn> =>
    listen<number>("peekchan://mic-level", (e) => cb(e.payload)),
  onShortcutsUpdated: (
    cb: (status: ShortcutRegistrationStatus) => void,
  ): Promise<UnlistenFn> =>
    listen<ShortcutRegistrationStatus>("peekchan://shortcuts-updated", (e) =>
      cb(e.payload),
    ),
  onActionConfirmation: (
    cb: (payload: ActionConfirmationPayload) => void,
  ): Promise<UnlistenFn> =>
    listen<ActionConfirmationPayload>("peekchan://action-confirmation", (e) =>
      cb(e.payload),
    ),
  onActionConfirmationResolved: (
    cb: (confirmationId: string) => void,
  ): Promise<UnlistenFn> =>
    listen<string>("peekchan://action-confirmation-resolved", (e) =>
      cb(e.payload),
    ),
  onAuditLogUpdated: (cb: () => void): Promise<UnlistenFn> =>
    listen<void>("peekchan://audit-log-updated", () => cb()),
  onClickIndicator: (
    cb: (payload: ClickIndicatorPayload) => void,
  ): Promise<UnlistenFn> =>
    listen<ClickIndicatorPayload>("peekchan://click-indicator", (e) =>
      cb(e.payload),
    ),
  onUpdateProgress: (
    cb: (payload: UpdateDownloadProgressPayload) => void,
  ): Promise<UnlistenFn> =>
    listen<UpdateDownloadProgressPayload>("peekchan://update-progress", (e) =>
      cb(e.payload),
    ),
};
