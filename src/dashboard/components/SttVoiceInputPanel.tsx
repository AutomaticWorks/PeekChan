import { memo, useCallback, useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { open } from "@tauri-apps/plugin-dialog";
import { useShallow } from "zustand/react/shallow";
import {
  Activity,
  AlertTriangle,
  CheckCircle2,
  ChevronDown,
  ChevronUp,
  Cpu,
  Download,
  FolderPlus,
  Globe,
  KeyRound,
  Keyboard,
  Loader2,
  Mic,
  MicOff,
  Radio,
  RefreshCw,
  ShieldCheck,
  Square,
  Trash2,
  Waves,
  X,
} from "lucide-react";
import { useDashboardStore } from "../../shared/store";
import { tauriClient } from "../../shared/tauriClient";
import type {
  MicDeviceInfo,
  ModelDownloadProgressPayload,
  NamedSecretStatus,
  ShortcutRegistrationStatus,
  SttEngineKind,
  SttMode,
  SttModelCatalogEntry,
  SttStatePayload,
  SttTranscriptPayload,
} from "../../shared/types";

const STT_LANGUAGES: Array<{ code: string; label: string }> = [
  { code: "auto", label: "Auto-detect" },
  { code: "en", label: "English (en)" },
  { code: "ja", label: "Japanese (ja)" },
  { code: "zh", label: "Chinese (zh)" },
  { code: "vi", label: "Vietnamese (vi)" },
  { code: "ko", label: "Korean (ko)" },
  { code: "fr", label: "French (fr)" },
  { code: "de", label: "German (de)" },
  { code: "es", label: "Spanish (es)" },
];

const PTT_PRESETS = ["Alt+V", "F8", "Ctrl+Shift+Space"];

function formatSpeed(bps: number): string {
  if (bps <= 0) return "";
  const mb = bps / (1024 * 1024);
  if (mb >= 1) return `${mb.toFixed(1)} MB/s`;
  return `${Math.round(bps / 1024)} KB/s`;
}

export function SttVoiceInputPanel() {
  const { config, patchConfig, patchConfigDebounced, pushToast } = useDashboardStore(
    useShallow((s) => ({
      config: s.config,
      patchConfig: s.patchConfig,
      patchConfigDebounced: s.patchConfigDebounced,
      pushToast: s.pushToast,
    })),
  );

  const [sttModels, setSttModels] = useState<SttModelCatalogEntry[]>([]);
  const [mics, setMics] = useState<MicDeviceInfo[]>([]);
  const [downloads, setDownloads] = useState<
    Record<string, ModelDownloadProgressPayload>
  >({});
  const [shortcutStatus, setShortcutStatus] =
    useState<ShortcutRegistrationStatus | null>(null);
  const [sttState, setSttState] = useState<SttStatePayload | null>(null);
  const [micTesting, setMicTesting] = useState(false);
  const [recordingTest, setRecordingTest] = useState(false);
  const [lastTranscript, setLastTranscript] =
    useState<SttTranscriptPayload | null>(null);
  const [refreshingMics, setRefreshingMics] = useState(false);
  const [confirmDeleteModelId, setConfirmDeleteModelId] = useState<string | null>(
    null,
  );
  const [licenseModalModel, setLicenseModalModel] =
    useState<SttModelCatalogEntry | null>(null);
  const [showVadTuning, setShowVadTuning] = useState(false);

  // HTTP STT API Key state
  const [httpKeyStatus, setHttpKeyStatus] = useState<NamedSecretStatus | null>(
    null,
  );
  const [httpKeyDraft, setHttpKeyDraft] = useState("");
  const [savingHttpKey, setSavingHttpKey] = useState(false);

  const mountedRef = useRef(true);
  const modelsSeqRef = useRef(0);
  const micsSeqRef = useRef(0);
  const micTestingRef = useRef(false);
  const confirmDeleteTimerRef = useRef<number | null>(null);

  const clearConfirmDeleteTimer = useCallback(() => {
    if (confirmDeleteTimerRef.current !== null) {
      window.clearTimeout(confirmDeleteTimerRef.current);
      confirmDeleteTimerRef.current = null;
    }
  }, []);

  useEffect(() => {
    micTestingRef.current = micTesting;
  }, [micTesting]);

  useEffect(() => {
    if (!licenseModalModel) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        setLicenseModalModel(null);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [licenseModalModel]);

  const loadModels = useCallback(async () => {
    const seq = ++modelsSeqRef.current;
    try {
      const list = await tauriClient.listSttModels();
      if (mountedRef.current && seq === modelsSeqRef.current) {
        setSttModels(list);
      }
    } catch (err) {
      if (mountedRef.current) {
        pushToast(`Failed to load STT models: ${String(err)}`, "error");
      }
    }
  }, [pushToast]);

  const loadMics = useCallback(async () => {
    const seq = ++micsSeqRef.current;
    setRefreshingMics(true);
    try {
      const list = await tauriClient.listMicDevices();
      if (mountedRef.current && seq === micsSeqRef.current) {
        setMics(list);
      }
    } catch {
      if (mountedRef.current && seq === micsSeqRef.current) {
        setMics([]);
      }
    } finally {
      if (mountedRef.current && seq === micsSeqRef.current) {
        setRefreshingMics(false);
      }
    }
  }, []);

  useEffect(() => {
    mountedRef.current = true;
    let disposed = false;
    let shortcutUpdatedByEvent = false;
    void loadModels();
    void loadMics();
    void tauriClient
      .getShortcutStatus()
      .then((st) => {
        if (!disposed && !shortcutUpdatedByEvent) setShortcutStatus(st);
      })
      .catch(() => {});
    void tauriClient
      .getHttpSttApiKeyStatus()
      .then((st) => {
        if (!disposed) setHttpKeyStatus(st);
      })
      .catch(() => {});

    const unlisteners: Array<() => void> = [];
    void Promise.allSettled([
      tauriClient.onSttModelDownloadProgress((payload) => {
        if (disposed) return;
        setDownloads((prev) => ({ ...prev, [payload.model_id]: payload }));
        if (payload.status === "completed") {
          pushToast(`Voice input model ready: ${payload.model_id}`, "success");
          void loadModels();
        } else if (payload.status === "error") {
          pushToast(`STT download failed: ${payload.message}`, "error");
        }
      }),
      tauriClient.onSttModelsUpdated(() => {
        if (!disposed) void loadModels();
      }),
      tauriClient.onSttState((st) => {
        if (disposed) return;
        setSttState(st);
        if (st.state !== "mic_testing") setMicTesting(false);
        if (st.state !== "recording_ptt") setRecordingTest(false);
      }),
      tauriClient.onSttTranscript((tr) => {
        if (!disposed) setLastTranscript(tr);
      }),
      tauriClient.onSttError(() => {
        // App.tsx already surfaces global peekchan://stt-error toasts
        if (!disposed) setRecordingTest(false);
      }),
      tauriClient.onShortcutsUpdated((st) => {
        if (!disposed) {
          shortcutUpdatedByEvent = true;
          setShortcutStatus(st);
        }
      }),
    ]).then((results) => {
      const fns = results
        .filter((r): r is PromiseFulfilledResult<() => void> => r.status === "fulfilled")
        .map((r) => r.value);
      if (disposed) {
        fns.forEach((fn) => fn());
      } else {
        unlisteners.push(...fns);
      }
    });

    return () => {
      disposed = true;
      mountedRef.current = false;
      clearConfirmDeleteTimer();
      unlisteners.forEach((fn) => fn());
      if (micTestingRef.current) {
        void tauriClient.stopMicTest().catch(() => {});
      }
    };
  }, [clearConfirmDeleteTimer, loadModels, loadMics, pushToast]);

  if (!config) return null;

  const isDark = config.theme === "dark";
  const cardBg = isDark
    ? "border-slate-800/80 bg-slate-900/60"
    : "border-slate-200 bg-white";
  const subCardBg = isDark
    ? "border-slate-800 bg-slate-950/60"
    : "border-slate-200 bg-slate-50/80";
  const inputBg = isDark
    ? "border-slate-700 bg-slate-950 text-slate-100"
    : "border-slate-300 bg-slate-50 text-slate-900";

  const vadModel = sttModels.find((m) => m.is_vad);
  const asrModels = sttModels.filter((m) => !m.is_vad);

  const handleToggleMicTest = async () => {
    try {
      if (micTesting) {
        await tauriClient.stopMicTest();
        setMicTesting(false);
      } else {
        await tauriClient.startMicTest(config.voice.mic_device);
        setMicTesting(true);
      }
    } catch (err) {
      pushToast(String(err), "error");
    }
  };

  const handleToggleRecordTest = async () => {
    try {
      if (recordingTest) {
        await tauriClient.stopVoiceInput();
        setRecordingTest(false);
      } else {
        setLastTranscript(null);
        await tauriClient.startVoiceInput(false);
        setRecordingTest(true);
      }
    } catch (err) {
      setRecordingTest(false);
      pushToast(String(err), "error");
    }
  };

  const beginDownloadModel = async (model: SttModelCatalogEntry) => {
    try {
      await tauriClient.downloadSttModel(model.id);
      pushToast(`Started downloading ${model.name}`, "info");
    } catch (err) {
      pushToast(String(err), "error");
    }
  };

  const handleRequestDownloadModel = (model: SttModelCatalogEntry) => {
    if (model.requires_license_ack) {
      setLicenseModalModel(model);
    } else {
      void beginDownloadModel(model);
    }
  };

  const handleCancelDownload = async (modelId: string) => {
    try {
      await tauriClient.cancelSttModelDownload(modelId);
    } catch (err) {
      pushToast(`Failed to cancel download: ${String(err)}`, "error");
    }
  };

  const handleDeleteModel = async (model: SttModelCatalogEntry) => {
    if (confirmDeleteModelId !== model.id) {
      setConfirmDeleteModelId(model.id);
      clearConfirmDeleteTimer();
      confirmDeleteTimerRef.current = window.setTimeout(() => {
        confirmDeleteTimerRef.current = null;
        if (mountedRef.current) {
          setConfirmDeleteModelId((prev) => (prev === model.id ? null : prev));
        }
      }, 4000);
      return;
    }
    clearConfirmDeleteTimer();
    setConfirmDeleteModelId(null);
    try {
      await tauriClient.deleteSttModel(model.id);
      pushToast(`Removed ${model.name}`, "info");
      await loadModels();
    } catch (err) {
      pushToast(String(err), "error");
    }
  };

  const handleImportCustomAsr = async () => {
    try {
      const selected = await open({
        directory: true,
        multiple: false,
        title: "Select Local ONNX ASR Model Folder (SenseVoice / Whisper / Paraformer)",
      });
      if (!selected || typeof selected !== "string") return;
      const entry = await tauriClient.importCustomSttModel(selected);
      pushToast(
        `Imported "${entry.name}" (${entry.family.toUpperCase()})`,
        "success",
      );
      await loadModels();
      if (!entry.is_vad) {
        await patchConfig((c) => ({
          ...c,
          voice: {
            ...c.voice,
            stt_engine: "sherpa_onnx",
            stt_model_id: entry.id,
          },
        }));
      }
    } catch (err) {
      pushToast(String(err), "error");
    }
  };

  const handleReregisterShortcuts = async () => {
    try {
      const st = await tauriClient.reregisterGlobalShortcuts();
      setShortcutStatus(st);
      if (st.ptt_registered) {
        pushToast(`Registered Push-to-Talk shortcut: ${st.ptt_shortcut}`, "success");
      } else if (st.ptt_error) {
        pushToast(st.ptt_error, "error");
      }
    } catch (err) {
      pushToast(String(err), "error");
    }
  };

  const handleSaveHttpKey = async () => {
    const trimmed = httpKeyDraft.trim();
    if (!trimmed) return;
    setSavingHttpKey(true);
    try {
      const st = await tauriClient.setHttpSttApiKey(trimmed);
      if (mountedRef.current) {
        setHttpKeyStatus(st);
        setHttpKeyDraft("");
      }
      pushToast("Saved HTTP STT API key securely", "success");
    } catch (err) {
      pushToast(String(err), "error");
    } finally {
      if (mountedRef.current) {
        setSavingHttpKey(false);
      }
    }
  };

  const handleDeleteHttpKey = async () => {
    try {
      const st = await tauriClient.deleteHttpSttApiKey();
      if (mountedRef.current) {
        setHttpKeyStatus(st);
      }
      pushToast("Removed HTTP STT API key", "info");
    } catch (err) {
      pushToast(String(err), "error");
    }
  };

  const sttEngineOptions: Array<{
    id: SttEngineKind;
    title: string;
    subtitle: string;
    icon: typeof Cpu;
  }> = [
    {
      id: "sherpa_onnx",
      title: "Local sherpa-onnx",
      subtitle: "Zero-Python CPU • SenseVoice / Whisper + Silero VAD",
      icon: Cpu,
    },
    {
      id: "openai_compat",
      title: "OpenAI-Compat HTTP",
      subtitle: "External /v1/audio/transcriptions fallback",
      icon: Globe,
    },
    {
      id: "disabled",
      title: "Disabled",
      subtitle: "Keyboard chat only (microphone unused)",
      icon: MicOff,
    },
  ];

  const isTranscribing = sttState?.state === "transcribing";
  const vadExpanded =
    showVadTuning || config.voice.stt_mode === "hands_free_vad";

  return (
    <div className="space-y-4">
      {/* Main Voice Input Card */}
      <div className={`space-y-4 rounded-2xl border p-5 ${cardBg}`}>
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div>
            <h3 className="text-sm font-semibold">Voice Input Engine</h3>
            <p className="text-xs text-slate-400">
              Local SenseVoice / Whisper speech recognition with Push-to-Talk or Hands-Free VAD.
            </p>
          </div>
          {sttState && sttState.state !== "idle" && (
            <span className="inline-flex items-center gap-1.5 rounded-full bg-sky-500/15 px-2.5 py-1 text-[11px] font-semibold text-sky-300 ring-1 ring-sky-400/30">
              <span className="h-1.5 w-1.5 animate-pulse rounded-full bg-sky-400" />
              <span>{sttState.detail ?? sttState.state}</span>
            </span>
          )}
        </div>

        {/* STT Engine Selector */}
        <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-3">
          {sttEngineOptions.map((opt) => {
            const Icon = opt.icon;
            const active = config.voice.stt_engine === opt.id;
            return (
              <button
                key={opt.id}
                type="button"
                onClick={() =>
                  void patchConfig((c) => ({
                    ...c,
                    voice: { ...c.voice, stt_engine: opt.id },
                  }))
                }
                className={`rounded-xl border p-3 text-left transition ${
                  active
                    ? "border-sky-500 bg-sky-500/12 ring-1 ring-sky-400/40"
                    : `${subCardBg} hover:border-slate-600`
                }`}
              >
                <div className="flex items-center gap-2">
                  <Icon
                    className={`h-4 w-4 ${active ? "text-sky-400" : "text-slate-400"}`}
                  />
                  <span className="text-xs font-semibold">{opt.title}</span>
                </div>
                <p className="mt-1 text-[11px] leading-snug text-slate-400">
                  {opt.subtitle}
                </p>
              </button>
            );
          })}
        </div>

        {config.voice.stt_engine !== "disabled" && (
          <>
            {/* Mode, Microphone, Language & Shortcut Grid */}
            <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
              <label className="block space-y-1.5">
                <span className="text-xs font-medium text-slate-400">
                  Interaction Mode
                </span>
                <select
                  value={config.voice.stt_mode}
                  onChange={(e) =>
                    void patchConfig((c) => ({
                      ...c,
                      voice: { ...c.voice, stt_mode: e.target.value as SttMode },
                    }))
                  }
                  className={`w-full rounded-xl border px-3 py-2 text-sm outline-none focus:border-sky-500 ${inputBg}`}
                >
                  <option value="push_to_talk">
                    Push-to-Talk (Hold {config.voice.ptt_shortcut} or Mic button)
                  </option>
                  <option value="hands_free_vad">
                    Hands-Free Silero VAD (Auto-mutes during TTS)
                  </option>
                </select>
              </label>

              <label className="block space-y-1.5">
                <span className="text-xs font-medium text-slate-400">
                  Recognition Language Hint
                </span>
                <select
                  value={config.voice.stt_language}
                  onChange={(e) =>
                    void patchConfig((c) => ({
                      ...c,
                      voice: { ...c.voice, stt_language: e.target.value },
                    }))
                  }
                  className={`w-full rounded-xl border px-3 py-2 text-sm outline-none focus:border-sky-500 ${inputBg}`}
                >
                  {STT_LANGUAGES.map((l) => (
                    <option key={l.code} value={l.code}>
                      {l.label}
                    </option>
                  ))}
                </select>
              </label>

              {/* Microphone Device Picker */}
              <div className="space-y-1.5">
                <div className="flex items-center justify-between">
                  <span className="text-xs font-medium text-slate-400">
                    Microphone Device ({mics.length} detected)
                  </span>
                  <button
                    type="button"
                    onClick={() => void loadMics()}
                    className="inline-flex items-center gap-1 text-[11px] font-medium text-sky-400 hover:underline"
                  >
                    <RefreshCw
                      className={`h-3 w-3 ${refreshingMics ? "animate-spin" : ""}`}
                    />
                    <span>Refresh</span>
                  </button>
                </div>
                <select
                  value={config.voice.mic_device ?? ""}
                  onChange={(e) =>
                    void patchConfig((c) => ({
                      ...c,
                      voice: {
                        ...c.voice,
                        mic_device: e.target.value || null,
                      },
                    }))
                  }
                  className={`w-full rounded-xl border px-3 py-2 text-sm outline-none focus:border-sky-500 ${inputBg}`}
                >
                  <option value="">System Default Microphone</option>
                  {mics.map((m) => (
                    <option key={m.name} value={m.name}>
                      {m.name}
                      {m.is_default ? " (Default)" : ""}
                    </option>
                  ))}
                </select>
              </div>

              {/* Push-to-Talk Global Shortcut */}
              <div className="space-y-1.5">
                <div className="flex items-center justify-between">
                  <span className="inline-flex items-center gap-1 text-xs font-medium text-slate-400">
                    <Keyboard className="h-3.5 w-3.5" />
                    <span>Push-to-Talk Global Shortcut</span>
                  </span>
                  {shortcutStatus && (
                    <span
                      className={`text-[10px] font-semibold ${
                        shortcutStatus.ptt_registered
                          ? "text-emerald-400"
                          : "text-amber-400"
                      }`}
                    >
                      {shortcutStatus.ptt_registered
                        ? "Active Globally"
                        : shortcutStatus.ptt_error ?? "Not registered"}
                    </span>
                  )}
                </div>
                <div className="flex gap-2">
                  <input
                    type="text"
                    value={config.voice.ptt_shortcut}
                    onChange={(e) => {
                      const shortcut = e.target.value;
                      patchConfigDebounced((c) => ({
                        ...c,
                        voice: { ...c.voice, ptt_shortcut: shortcut },
                      }), 350);
                    }}
                    placeholder="Alt+V or F8"
                    className={`flex-1 rounded-xl border px-3 py-2 text-sm outline-none focus:border-sky-500 ${inputBg}`}
                  />
                  <button
                    type="button"
                    onClick={() => void handleReregisterShortcuts()}
                    className={`rounded-xl px-3 py-2 text-xs font-semibold ring-1 transition ${
                      isDark
                        ? "bg-sky-500/20 text-sky-300 ring-sky-400/30 hover:bg-sky-500/30"
                        : "bg-sky-100 text-sky-700 ring-sky-300 hover:bg-sky-200/70"
                    }`}
                  >
                    Apply
                  </button>
                </div>
                <div className="flex flex-wrap gap-1.5">
                  {PTT_PRESETS.map((preset) => (
                    <button
                      key={preset}
                      type="button"
                      onClick={() =>
                        void patchConfig((c) => ({
                          ...c,
                          voice: { ...c.voice, ptt_shortcut: preset },
                        }))
                      }
                      className={`rounded-md px-2 py-0.5 font-mono text-[10px] transition ${
                        config.voice.ptt_shortcut === preset
                          ? "bg-sky-500 text-white"
                          : isDark
                            ? "bg-slate-800 text-slate-300 hover:bg-slate-700"
                            : "bg-slate-200 text-slate-700 hover:bg-slate-300"
                      }`}
                    >
                      {preset}
                    </button>
                  ))}
                </div>
              </div>
            </div>

            {/* Live Microphone Test & Speech Recognition Test Bar */}
            <div className={`space-y-3 rounded-xl border p-4 ${subCardBg}`}>
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="flex items-center gap-2 text-xs font-semibold">
                  <Activity className="h-4 w-4 text-sky-400" />
                  <span>Microphone Level & Speech Recognition Test</span>
                </div>
                <div className="flex flex-wrap items-center gap-2">
                  <button
                    type="button"
                    onClick={() => void handleToggleMicTest()}
                    className={`inline-flex items-center gap-1.5 rounded-xl px-3 py-1.5 text-xs font-semibold transition ${
                      micTesting
                        ? isDark
                          ? "bg-amber-500/20 text-amber-300 ring-1 ring-amber-400/40"
                          : "bg-amber-100 text-amber-800 ring-1 ring-amber-300"
                        : isDark
                          ? "bg-slate-800 text-slate-200 hover:bg-slate-700"
                          : "bg-slate-200 text-slate-700 hover:bg-slate-300"
                    }`}
                  >
                    <Waves className="h-3.5 w-3.5" />
                    <span>{micTesting ? "Stop Mic Meter" : "Test Mic Level"}</span>
                  </button>

                  <button
                    type="button"
                    disabled={isTranscribing}
                    onClick={() => void handleToggleRecordTest()}
                    className={`inline-flex items-center gap-1.5 rounded-xl px-3.5 py-1.5 text-xs font-semibold text-white transition disabled:opacity-50 ${
                      recordingTest
                        ? "bg-rose-500 shadow-lg shadow-rose-500/30 hover:bg-rose-400"
                        : "bg-gradient-to-r from-sky-500 to-indigo-500 shadow-md shadow-sky-500/20 hover:brightness-110"
                    }`}
                  >
                    {isTranscribing ? (
                      <Loader2 className="h-3.5 w-3.5 animate-spin" />
                    ) : recordingTest ? (
                      <Square className="h-3 w-3 fill-current" />
                    ) : (
                      <Mic className="h-3.5 w-3.5" />
                    )}
                    <span>
                      {isTranscribing
                        ? "Transcribing..."
                        : recordingTest
                          ? "Stop & Transcribe"
                          : "Test Speech-to-Text"}
                    </span>
                  </button>
                </div>
              </div>

              {/* Live RMS Meter (isolated component so 20 Hz updates never re-render this panel) */}
              <MicLevelMeter
                resetKey={`${micTesting}-${recordingTest}-${sttState?.state ?? "idle"}`}
              />

              {lastTranscript && (
                <div
                  className={`rounded-xl border p-3 text-xs ${
                    isDark
                      ? "border-emerald-500/25 bg-emerald-500/10"
                      : "border-emerald-300 bg-emerald-50"
                  }`}
                >
                  <div
                    className={`flex flex-wrap items-center justify-between gap-1 text-[11px] ${
                      isDark ? "text-emerald-300" : "text-emerald-700"
                    }`}
                  >
                    <span className="inline-flex items-center gap-1 font-semibold">
                      <CheckCircle2 className="h-3.5 w-3.5" />
                      <span>
                        {lastTranscript.engine}
                        {lastTranscript.language ? ` • ${lastTranscript.language}` : ""}
                      </span>
                    </span>
                    <span className="font-mono opacity-85">
                      {lastTranscript.processing_ms}ms decode /{" "}
                      {(lastTranscript.duration_ms / 1000).toFixed(1)}s audio
                    </span>
                  </div>
                  <p
                    className={`mt-1.5 text-sm font-medium ${
                      isDark ? "text-slate-100" : "text-slate-900"
                    }`}
                  >
                    {lastTranscript.text || "(No speech detected)"}
                  </p>
                </div>
              )}
            </div>

            {/* Silero VAD Sensitivity & Echo Suppression Settings (collapsible in PTT mode) */}
            <div className={`rounded-xl border ${subCardBg}`}>
              <button
                type="button"
                onClick={() => setShowVadTuning((v) => !v)}
                className="flex w-full items-center justify-between gap-2 px-4 py-3 text-left"
              >
                <div className="flex min-w-0 items-center gap-2">
                  <Radio className="h-4 w-4 shrink-0 text-emerald-400" />
                  <span className="text-xs font-semibold">Silero VAD &amp; Echo Suppression</span>
                  <span className="truncate text-[11px] text-slate-400">
                    {vadModel?.installed ? "Ready" : "Not downloaded"} &bull; Threshold{" "}
                    {config.voice.vad_threshold.toFixed(2)} &bull; {config.voice.vad_min_silence_ms}
                    ms silence
                  </span>
                </div>
                {vadExpanded ? (
                  <ChevronUp className="h-4 w-4 shrink-0 text-slate-400" />
                ) : (
                  <ChevronDown className="h-4 w-4 shrink-0 text-slate-400" />
                )}
              </button>

              {vadExpanded && (
                <div
                  className={`space-y-3 border-t p-4 ${
                    isDark ? "border-slate-800/80" : "border-slate-200"
                  }`}
                >
                  <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
                    <div>
                      <div className="flex items-center justify-between text-xs font-medium">
                        <span className="text-slate-400">VAD Speech Threshold</span>
                        <span className="font-mono text-sky-400">
                          {config.voice.vad_threshold.toFixed(2)}
                        </span>
                      </div>
                      <input
                        type="range"
                        min={0.15}
                        max={0.9}
                        step={0.05}
                        value={config.voice.vad_threshold}
                        onChange={(e) => {
                          const threshold = Number(e.target.value);
                          patchConfigDebounced((c) => ({
                            ...c,
                            voice: { ...c.voice, vad_threshold: threshold },
                          }));
                        }}
                        className="mt-2 w-full accent-sky-500"
                      />
                      <p className="mt-0.5 text-[10px] text-slate-500">
                        Lower = more sensitive. Higher = stricter noise rejection.
                      </p>
                    </div>

                    <div>
                      <div className="flex items-center justify-between text-xs font-medium">
                        <span className="text-slate-400">End-of-Speech Silence</span>
                        <span className="font-mono text-sky-400">
                          {config.voice.vad_min_silence_ms} ms
                        </span>
                      </div>
                      <input
                        type="range"
                        min={300}
                        max={2000}
                        step={50}
                        value={config.voice.vad_min_silence_ms}
                        onChange={(e) => {
                          const ms = Number(e.target.value);
                          patchConfigDebounced((c) => ({
                            ...c,
                            voice: {
                              ...c.voice,
                              vad_min_silence_ms: ms,
                            },
                          }));
                        }}
                        className="mt-2 w-full accent-sky-500"
                      />
                      <p className="mt-0.5 text-[10px] text-slate-500">
                        Pause duration before sending your spoken message.
                      </p>
                    </div>
                  </div>

                  {config.voice.stt_mode === "hands_free_vad" && (
                    <label
                      className={`inline-flex cursor-pointer items-center gap-2.5 text-xs ${
                        isDark ? "text-slate-300" : "text-slate-700"
                      }`}
                    >
                      <input
                        type="checkbox"
                        checked={config.voice.vad_enabled}
                        onChange={(e) =>
                          void patchConfig((c) => ({
                            ...c,
                            voice: { ...c.voice, vad_enabled: e.target.checked },
                          }))
                        }
                        className="h-4 w-4 rounded accent-sky-500"
                      />
                      <span>
                        Auto-start Hands-Free Silero VAD when launching PeekChan overlay
                      </span>
                    </label>
                  )}
                </div>
              )}
            </div>
          </>
        )}
      </div>

      {/* OpenAI-Compatible External STT Fallback */}
      {config.voice.stt_engine === "openai_compat" && (
        <div className={`space-y-4 rounded-2xl border p-5 ${cardBg}`}>
          <div>
            <h3 className="text-sm font-semibold">
              OpenAI-Compatible HTTP STT{" "}
              <code className="rounded bg-sky-500/15 px-1.5 py-0.5 font-mono text-xs text-sky-500">
                /v1/audio/transcriptions
              </code>
            </h3>
            <p className="text-xs text-slate-400">
              Works with OpenAI Whisper API, Groq Whisper, Faster-Whisper-Server, or LocalAI.
            </p>
          </div>

          <div className="grid grid-cols-1 gap-4 sm:grid-cols-3">
            <label className="block space-y-1.5 sm:col-span-2">
              <span className="text-xs font-medium text-slate-400">
                Transcription Endpoint URL
              </span>
              <input
                type="text"
                value={config.voice.http_stt_url}
                onChange={(e) => {
                  const nextUrl = e.target.value;
                  patchConfigDebounced((c) => ({
                    ...c,
                    voice: { ...c.voice, http_stt_url: nextUrl },
                  }));
                }}
                placeholder="https://api.openai.com/v1/audio/transcriptions"
                className={`w-full rounded-xl border px-3 py-2 text-sm outline-none focus:border-sky-500 ${inputBg}`}
              />
            </label>

            <label className="block space-y-1.5">
              <span className="text-xs font-medium text-slate-400">Model</span>
              <input
                type="text"
                value={config.voice.http_stt_model}
                onChange={(e) => {
                  const nextModel = e.target.value;
                  patchConfigDebounced((c) => ({
                    ...c,
                    voice: { ...c.voice, http_stt_model: nextModel },
                  }));
                }}
                placeholder="whisper-1"
                className={`w-full rounded-xl border px-3 py-2 text-sm outline-none focus:border-sky-500 ${inputBg}`}
              />
            </label>
          </div>

          <div className={`space-y-2 rounded-xl border p-3.5 ${subCardBg}`}>
            <div className="flex items-center justify-between">
              <span
                className={`inline-flex items-center gap-1.5 text-xs font-medium ${
                  isDark ? "text-slate-300" : "text-slate-700"
                }`}
              >
                <KeyRound className="h-3.5 w-3.5 text-sky-400" />
                <span>HTTP STT API Key (Stored in OS Keychain)</span>
              </span>
              {httpKeyStatus?.has_key && (
                <span className="font-mono text-[11px] text-emerald-400">
                  {httpKeyStatus.masked_preview} ({httpKeyStatus.storage_backend})
                </span>
              )}
            </div>
            <div className="flex gap-2">
              <input
                type="password"
                value={httpKeyDraft}
                onChange={(e) => setHttpKeyDraft(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter") {
                    e.preventDefault();
                    void handleSaveHttpKey();
                  }
                }}
                placeholder={
                  httpKeyStatus?.has_key
                    ? "Enter new key to replace saved key..."
                    : "sk-..."
                }
                className={`flex-1 rounded-xl border px-3 py-1.5 text-xs outline-none focus:border-sky-500 ${inputBg}`}
              />
              <button
                type="button"
                disabled={savingHttpKey || !httpKeyDraft.trim()}
                onClick={() => void handleSaveHttpKey()}
                className="rounded-xl bg-sky-500 px-3 py-1.5 text-xs font-semibold text-white disabled:opacity-50"
              >
                Save Key
              </button>
              {httpKeyStatus?.has_key && (
                <button
                  type="button"
                  onClick={() => void handleDeleteHttpKey()}
                  className="rounded-xl border border-slate-700 px-3 py-1.5 text-xs text-rose-300 hover:bg-rose-500/15"
                >
                  Clear
                </button>
              )}
            </div>
          </div>
        </div>
      )}

      {/* Local STT & Silero VAD Model Manager */}
      {config.voice.stt_engine !== "disabled" && (
        <div className={`space-y-4 rounded-2xl border p-5 ${cardBg}`}>
          <div className="flex flex-wrap items-center justify-between gap-3">
            <div>
              <h3 className="text-sm font-semibold">Local STT &amp; VAD Models</h3>
              <p className="text-xs text-slate-400">
                Downloaded on-demand with SHA-256 verification.
              </p>
            </div>
            <button
              type="button"
              onClick={() => void handleImportCustomAsr()}
              className={`inline-flex items-center gap-1.5 rounded-xl border px-3 py-1.5 text-xs font-semibold transition ${
                isDark
                  ? "border-sky-500/40 bg-sky-500/10 text-sky-300 hover:bg-sky-500/20"
                  : "border-sky-300 bg-sky-50 text-sky-700 hover:bg-sky-100"
              }`}
            >
              <FolderPlus className="h-3.5 w-3.5" />
              <span>Import ASR Folder</span>
            </button>
          </div>

          <div className="grid grid-cols-1 gap-2.5">
            {[...asrModels, ...(vadModel ? [vadModel] : [])].map((model) => {
              const isActive = !model.is_vad && config.voice.stt_model_id === model.id;
              const progress = downloads[model.id];
              const isBusy =
                progress &&
                (progress.status === "downloading" ||
                  progress.status === "verifying" ||
                  progress.status === "extracting");

              return (
                <div
                  key={model.id}
                  className={`rounded-xl border p-3.5 transition ${
                    isActive
                      ? "border-sky-500/50 bg-sky-500/8"
                      : model.is_vad && model.installed
                        ? "border-emerald-500/30 bg-emerald-500/5"
                        : subCardBg
                  }`}
                >
                  <div className="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
                    <div className="min-w-0 space-y-1">
                      <div className="flex flex-wrap items-center gap-2">
                        <span className="text-sm font-semibold">{model.name}</span>
                        {isActive && (
                          <span className="rounded-full bg-sky-500/20 px-2 py-0.5 text-[10px] font-semibold text-sky-400">
                            Active
                          </span>
                        )}
                        {model.installed && (
                          <span
                            title={
                              model.verified_sha256
                                ? `Installed & verified (SHA-256: ${model.verified_sha256})`
                                : "Installed locally"
                            }
                            className="inline-flex items-center text-emerald-400"
                          >
                            <ShieldCheck className="h-3.5 w-3.5" />
                          </span>
                        )}
                      </div>

                      <p className="text-[11px] text-slate-400">
                        <span className="uppercase">{model.is_vad ? "VAD" : model.family}</span>{" "}
                        &bull; ~{model.size_mb} MB &bull; {model.license_name}
                        {model.languages.length > 0 && (
                          <> &bull; {model.languages.join(", ")}</>
                        )}
                      </p>

                      <p className="text-xs text-slate-400/90">{model.description}</p>
                    </div>

                    <div className="flex shrink-0 items-center gap-2">
                      {isBusy ? (
                        <button
                          type="button"
                          onClick={() => void handleCancelDownload(model.id)}
                          className="inline-flex items-center gap-1.5 rounded-xl bg-rose-500/20 px-3 py-1.5 text-xs font-semibold text-rose-300 ring-1 ring-rose-500/30 hover:bg-rose-500/30"
                        >
                          <X className="h-3.5 w-3.5" />
                          <span>Cancel</span>
                        </button>
                      ) : model.installed ? (
                        <>
                          {!model.is_vad && !isActive && (
                            <button
                              type="button"
                              onClick={() =>
                                void patchConfig((c) => ({
                                  ...c,
                                  voice: {
                                    ...c.voice,
                                    stt_engine: "sherpa_onnx",
                                    stt_model_id: model.id,
                                  },
                                }))
                              }
                              className="rounded-xl bg-sky-500 px-3 py-1.5 text-xs font-semibold text-white hover:brightness-110"
                            >
                              Use Model
                            </button>
                          )}
                          <button
                            type="button"
                            onClick={() => void handleDeleteModel(model)}
                            className={`inline-flex items-center gap-1 rounded-xl border px-2 py-1.5 text-xs font-medium transition ${
                              confirmDeleteModelId === model.id
                                ? "border-rose-500 bg-rose-500 text-white"
                                : isDark
                                  ? "border-slate-700 text-slate-400 hover:border-rose-500/50 hover:text-rose-400"
                                  : "border-slate-300 text-slate-500 hover:border-rose-400 hover:text-rose-600"
                            }`}
                            title="Delete model from disk"
                          >
                            <Trash2 className="h-4 w-4" />
                            {confirmDeleteModelId === model.id && <span>Delete?</span>}
                          </button>
                        </>
                      ) : (
                        <button
                          type="button"
                          onClick={() => handleRequestDownloadModel(model)}
                          className={`inline-flex items-center gap-1.5 rounded-xl px-3 py-1.5 text-xs font-semibold ring-1 transition ${
                            isDark
                              ? "bg-sky-500/20 text-sky-300 ring-sky-400/30 hover:bg-sky-500/30"
                              : "bg-sky-100 text-sky-700 ring-sky-300 hover:bg-sky-200/70"
                          }`}
                        >
                          <Download className="h-3.5 w-3.5" />
                          <span>Download</span>
                        </button>
                      )}
                    </div>
                  </div>

                  {isBusy && progress && (
                    <div className="mt-3 space-y-1.5">
                      <div className="flex items-center justify-between text-[11px] text-slate-300">
                        <span>{progress.message}</span>
                        <span className="font-mono text-sky-400">
                          {progress.percent.toFixed(0)}%{" "}
                          {formatSpeed(progress.speed_bps)}
                        </span>
                      </div>
                      <div className="h-2 w-full overflow-hidden rounded-full bg-slate-800">
                        <div
                          className="h-full rounded-full bg-gradient-to-r from-sky-500 to-indigo-400 transition-all duration-200"
                          style={{
                            width: `${Math.min(100, Math.max(4, progress.percent))}%`,
                          }}
                        />
                      </div>
                    </div>
                  )}

                  {progress?.status === "error" && (
                    <p className="mt-2 text-xs text-rose-400">{progress.message}</p>
                  )}
                </div>
              );
            })}
          </div>
        </div>
      )}

      {licenseModalModel &&
        createPortal(
          <div
            className="fixed inset-0 z-50 flex items-center justify-center bg-slate-950/75 p-4 backdrop-blur-sm"
            onClick={() => setLicenseModalModel(null)}
          >
            <div
              role="dialog"
              aria-modal="true"
              aria-labelledby="stt-license-modal-title"
              onClick={(e) => e.stopPropagation()}
              className={`w-full max-w-md space-y-4 rounded-2xl border p-5 shadow-2xl ${
                isDark
                  ? "border-slate-700 bg-slate-900 text-slate-100"
                  : "border-slate-200 bg-white text-slate-900"
              }`}
            >
              <div className="flex items-start gap-3">
                <div className="rounded-xl bg-amber-500/15 p-2 text-amber-400">
                  <AlertTriangle className="h-5 w-5" />
                </div>
                <div>
                  <h4 id="stt-license-modal-title" className="text-sm font-bold">
                    Upstream License Notice ({licenseModalModel.license_name})
                  </h4>
                  <p className="mt-1 text-xs text-slate-400">
                    {licenseModalModel.name} (~{licenseModalModel.size_mb} MB)
                  </p>
                </div>
              </div>

              <div
                className={`rounded-xl border p-3 text-xs leading-relaxed ${
                  isDark
                    ? "border-amber-500/30 bg-amber-500/10 text-amber-200"
                    : "border-amber-300 bg-amber-50 text-amber-900"
                }`}
              >
                {licenseModalModel.license_notice}
              </div>

              <div className="flex justify-end gap-2">
                <button
                  type="button"
                  onClick={() => setLicenseModalModel(null)}
                  className={`rounded-xl border px-3.5 py-2 text-xs font-medium transition ${
                    isDark
                      ? "border-slate-700 text-slate-300 hover:bg-slate-800"
                      : "border-slate-300 text-slate-700 hover:bg-slate-100"
                  }`}
                >
                  Cancel
                </button>
                <button
                  type="button"
                  onClick={() => {
                    const chosen = licenseModalModel;
                    setLicenseModalModel(null);
                    void beginDownloadModel(chosen);
                  }}
                  className="inline-flex items-center gap-1.5 rounded-xl bg-sky-500 px-4 py-2 text-xs font-semibold text-white hover:brightness-110"
                >
                  <Download className="h-3.5 w-3.5" />
                  <span>Accept &amp; Download</span>
                </button>
              </div>
            </div>
          </div>,
          document.body,
        )}
    </div>
  );
}

/**
 * Isolated 20 Hz microphone level meter that updates its bar width & percentage
 * directly via DOM refs so audio ticks never trigger React re-renders of the parent panel.
 */
const MicLevelMeter = memo(function MicLevelMeter({
  resetKey,
}: {
  resetKey: string;
}) {
  const barRef = useRef<HTMLDivElement | null>(null);
  const labelRef = useRef<HTMLSpanElement | null>(null);

  useEffect(() => {
    if (barRef.current) {
      barRef.current.style.width = "0%";
      barRef.current.className = "h-full rounded-full transition-all duration-75 bg-sky-400";
    }
    if (labelRef.current) {
      labelRef.current.textContent = "0%";
    }
  }, [resetKey]);

  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;
    void tauriClient
      .onMicLevel((lvl) => {
        const pct = Math.min(100, Math.round(lvl * 100));
        if (labelRef.current) {
          labelRef.current.textContent = `${pct}%`;
        }
        if (barRef.current) {
          barRef.current.style.width = `${pct}%`;
          const color =
            lvl > 0.75 ? "bg-rose-400" : lvl > 0.25 ? "bg-emerald-400" : "bg-sky-400";
          barRef.current.className = `h-full rounded-full transition-all duration-75 ${color}`;
        }
      })
      .then((fn) => {
        if (disposed) {
          fn();
        } else {
          unlisten = fn;
        }
      })
      .catch(() => {});

    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);

  return (
    <div className="space-y-1">
      <div className="flex items-center justify-between text-[11px] text-slate-400">
        <span>Input Level (16 kHz Mono)</span>
        <span ref={labelRef} className="font-mono">
          0%
        </span>
      </div>
      <div className="h-2 w-full overflow-hidden rounded-full bg-slate-800">
        <div
          ref={barRef}
          className="h-full rounded-full bg-sky-400 transition-all duration-75"
          style={{ width: "0%" }}
        />
      </div>
    </div>
  );
});
