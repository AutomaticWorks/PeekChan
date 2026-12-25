import { useCallback, useEffect, useMemo, useState } from "react";
import { createPortal } from "react-dom";
import { open } from "@tauri-apps/plugin-dialog";
import { useShallow } from "zustand/react/shallow";
import {
  AlertTriangle,
  CheckCircle2,
  ChevronDown,
  ChevronUp,
  Cpu,
  Download,
  FileAudio,
  FolderPlus,
  Globe,
  KeyRound,
  Loader2,
  Mic,
  Play,
  RefreshCw,
  ShieldCheck,
  SlidersHorizontal,
  Sparkles,
  Square,
  Trash2,
  Volume2,
  VolumeX,
  X,
} from "lucide-react";
import { useDashboardStore } from "../../shared/store";
import { tauriClient } from "../../shared/tauriClient";
import { SttVoiceInputPanel } from "../components/SttVoiceInputPanel";
import type {
  KokoroVoiceInfo,
  NamedSecretStatus,
  TtsEngineKind,
  TtsModelCatalogEntry,
  TtsTestResult,
  VoicevoxSpeakerInfo,
} from "../../shared/types";

const SAMPLE_PHRASES: Array<{ label: string; text: string }> = [
  {
    label: "EN",
    text: "Hey there! PeekChan is awake and ready to help you on your desktop!",
  },
  {
    label: "JA",
    text: "こんにちは！ピークちゃんだよ、今日も一緒に頑張ろうね！",
  },
  {
    label: "ZH",
    text: "你好呀！我是PeekChan，今天想一起做点什么呢？",
  },
  {
    label: "VI",
    text: "Chào bạn! Mình là PeekChan, rất vui được đồng hành cùng bạn hôm nay!",
  },
];

function formatSpeed(bps: number): string {
  if (bps <= 0) return "";
  const mb = bps / (1024 * 1024);
  if (mb >= 1) return `${mb.toFixed(1)} MB/s`;
  return `${Math.round(bps / 1024)} KB/s`;
}

function basename(path: string | null): string {
  if (!path) return "";
  const parts = path.split(/[\\/]/);
  return parts[parts.length - 1] || path;
}

export function VoiceSettings() {
  const {
    config,
    patchConfig,
    patchConfigDebounced,
    pushToast,
    ttsDownloads: downloads,
  } = useDashboardStore(
    useShallow((s) => ({
      config: s.config,
      patchConfig: s.patchConfig,
      patchConfigDebounced: s.patchConfigDebounced,
      pushToast: s.pushToast,
      ttsDownloads: s.ttsDownloads,
    })),
  );

  const [voiceTab, setVoiceTab] = useState<"tts" | "stt">("tts");
  const [showDspControls, setShowDspControls] = useState(false);
  const [showCloneUploader, setShowCloneUploader] = useState(false);
  const [models, setModels] = useState<TtsModelCatalogEntry[]>([]);
  const [kokoroVoices, setKokoroVoices] = useState<KokoroVoiceInfo[]>([]);
  const [licenseModalModel, setLicenseModalModel] =
    useState<TtsModelCatalogEntry | null>(null);
  const [confirmDeleteModelId, setConfirmDeleteModelId] = useState<string | null>(
    null,
  );

  const [sampleText, setSampleText] = useState(SAMPLE_PHRASES[0].text);
  const [testingVoice, setTestingVoice] = useState(false);
  const [lastTestResult, setLastTestResult] = useState<TtsTestResult | null>(
    null,
  );
  const [speaking, setSpeaking] = useState(false);

  // VOICEVOX state
  const [voicevoxSpeakers, setVoicevoxSpeakers] = useState<
    VoicevoxSpeakerInfo[]
  >([]);
  const [fetchingVoicevox, setFetchingVoicevox] = useState(false);

  // HTTP TTS API Key state
  const [httpKeyStatus, setHttpKeyStatus] = useState<NamedSecretStatus | null>(
    null,
  );
  const [httpKeyDraft, setHttpKeyDraft] = useState("");
  const [savingHttpKey, setSavingHttpKey] = useState(false);

  const loadModels = useCallback(async () => {
    try {
      const list = await tauriClient.listTtsModels();
      setModels(list);
    } catch (err) {
      pushToast(`Failed to load TTS models: ${String(err)}`, "error");
    }
  }, [pushToast]);

  useEffect(() => {
    void loadModels();
    void tauriClient
      .listKokoroVoices()
      .then(setKokoroVoices)
      .catch(() => {});
    void tauriClient
      .getHttpTtsApiKeyStatus()
      .then(setHttpKeyStatus)
      .catch(() => {});

    let disposed = false;
    const unlisteners: Array<() => void> = [];
    void Promise.all([
      tauriClient.onTtsModelsUpdated(() => {
        void loadModels();
      }),
      tauriClient.onTtsSpeaking((isSpeaking) => setSpeaking(isSpeaking)),
    ]).then((fns) => {
      if (disposed) {
        fns.forEach((fn) => fn());
      } else {
        unlisteners.push(...fns);
      }
    });

    return () => {
      disposed = true;
      unlisteners.forEach((fn) => fn());
    };
  }, [loadModels]);

  const activeLocalModel = useMemo(
    () =>
      models.find((m) => m.id === config?.voice.local_model_id) ?? models[0],
    [models, config?.voice.local_model_id],
  );

  const enVoices = useMemo(
    () => kokoroVoices.filter((v) => v.language === "en"),
    [kokoroVoices],
  );
  const jaVoices = useMemo(
    () => kokoroVoices.filter((v) => v.language === "ja"),
    [kokoroVoices],
  );
  const zhVoices = useMemo(
    () => kokoroVoices.filter((v) => v.language === "zh"),
    [kokoroVoices],
  );

  if (!config) return null;

  const beginDownload = async (model: TtsModelCatalogEntry) => {
    try {
      await tauriClient.downloadTtsModel(model.id);
      pushToast(`Started downloading ${model.name}`, "info");
    } catch (err) {
      pushToast(String(err), "error");
    }
  };

  const handleRequestDownload = (model: TtsModelCatalogEntry) => {
    if (model.requires_license_ack) {
      setLicenseModalModel(model);
    } else {
      void beginDownload(model);
    }
  };

  const handleCancelDownload = async (modelId: string) => {
    await tauriClient.cancelTtsModelDownload(modelId);
  };

  const handleDeleteModel = async (model: TtsModelCatalogEntry) => {
    if (confirmDeleteModelId !== model.id) {
      setConfirmDeleteModelId(model.id);
      window.setTimeout(() => {
        setConfirmDeleteModelId((prev) => (prev === model.id ? null : prev));
      }, 4000);
      return;
    }
    setConfirmDeleteModelId(null);
    try {
      await tauriClient.deleteTtsModel(model.id);
      pushToast(`Removed ${model.name}`, "info");
      await loadModels();
    } catch (err) {
      pushToast(String(err), "error");
    }
  };

  const handleImportCustomFolder = async () => {
    try {
      const selected = await open({
        directory: true,
        multiple: false,
        title: "Select Local ONNX TTS Model Folder (VITS / Piper / Kokoro / Matcha)",
      });
      if (!selected || typeof selected !== "string") return;
      const entry = await tauriClient.importCustomTtsModel(selected);
      pushToast(
        `Imported "${entry.name}" (${entry.family.toUpperCase()})`,
        "success",
      );
      await loadModels();
      await patchConfig((c) => ({
        ...c,
        voice: {
          ...c.voice,
          tts_engine: "sherpa_onnx",
          local_model_id: entry.id,
        },
      }));
    } catch (err) {
      pushToast(String(err), "error");
    }
  };

  const handleImportCloneWav = async () => {
    try {
      const selected = await open({
        multiple: false,
        title: "Select Clean 5–10s Reference Voice (.wav)",
        filters: [{ name: "WAV Audio", extensions: ["wav"] }],
      });
      if (!selected || typeof selected !== "string") return;
      await tauriClient.importCustomCloneWav(selected);
      pushToast("Saved custom reference .wav for local voice cloning!", "success");
    } catch (err) {
      pushToast(String(err), "error");
    }
  };

  const handleClearCloneWav = async () => {
    try {
      await tauriClient.clearCustomCloneWav();
      pushToast("Cleared custom voice clone clip", "info");
    } catch (err) {
      pushToast(String(err), "error");
    }
  };

  const handleTestVoice = async () => {
    setTestingVoice(true);
    setLastTestResult(null);
    try {
      const res = await tauriClient.testTtsVoice(sampleText);
      setLastTestResult(res);
    } catch (err) {
      pushToast(String(err), "error");
    } finally {
      setTestingVoice(false);
    }
  };

  const handleStopVoice = async () => {
    await tauriClient.stopTtsPlayback();
  };

  const handleFetchVoicevox = async () => {
    setFetchingVoicevox(true);
    try {
      const speakers = await tauriClient.listVoicevoxSpeakers(
        config.voice.voicevox_url,
      );
      setVoicevoxSpeakers(speakers);
      pushToast(`Loaded ${speakers.length} VOICEVOX speaker styles`, "success");
    } catch (err) {
      pushToast(String(err), "error");
    } finally {
      setFetchingVoicevox(false);
    }
  };

  const handleSaveHttpKey = async () => {
    setSavingHttpKey(true);
    try {
      const st = await tauriClient.setHttpTtsApiKey(httpKeyDraft);
      setHttpKeyStatus(st);
      setHttpKeyDraft("");
      pushToast("Saved HTTP TTS API key securely", "success");
    } catch (err) {
      pushToast(String(err), "error");
    } finally {
      setSavingHttpKey(false);
    }
  };

  const handleDeleteHttpKey = async () => {
    try {
      const st = await tauriClient.deleteHttpTtsApiKey();
      setHttpKeyStatus(st);
      pushToast("Removed HTTP TTS API key", "info");
    } catch (err) {
      pushToast(String(err), "error");
    }
  };

  const engineOptions: Array<{
    id: TtsEngineKind;
    title: string;
    subtitle: string;
    icon: typeof Cpu;
  }> = [
    {
      id: "sherpa_onnx",
      title: "Local sherpa-onnx",
      subtitle: "Zero-Python CPU · Kokoro / Pocket / Supertonic",
      icon: Cpu,
    },
    {
      id: "voicevox",
      title: "VOICEVOX",
      subtitle: "Native Japanese anime engine (:50021)",
      icon: Sparkles,
    },
    {
      id: "openai_compat",
      title: "OpenAI-Compat HTTP",
      subtitle: "Kokoro-FastAPI, Qwen3-TTS, OpenAI, etc.",
      icon: Globe,
    },
    {
      id: "muted",
      title: "Muted",
      subtitle: "Text speech bubble only (silent)",
      icon: VolumeX,
    },
  ];

  return (
    <div className="space-y-5 pb-8">
      {/* Header */}
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h2 className="text-lg font-semibold tracking-tight text-ink">Voice</h2>
          <p className="text-[13px] text-ink-secondary">
            Configure local neural speech synthesis (TTS) and microphone voice input (STT).
          </p>
        </div>

        <button
          type="button"
          onClick={() => void tauriClient.toggleMute()}
          className={`inline-flex items-center gap-2 rounded-lg border px-3 py-1.5 text-xs font-medium transition ${
            config.voice.muted
              ? "border-danger-border bg-danger-soft text-danger-text hover:bg-danger hover:text-accent-fg"
              : "border-ok-border bg-ok-soft text-ok-text hover:bg-ok hover:text-accent-fg"
          }`}
        >
          {config.voice.muted ? (
            <VolumeX className="h-3.5 w-3.5" />
          ) : (
            <Volume2 className="h-3.5 w-3.5" />
          )}
          <span>{config.voice.muted ? "Voice Muted" : "Voice Active"}</span>
        </button>
      </div>

      {/* Sub-tab Switcher: TTS vs STT */}
      <div className="inline-flex rounded-lg border border-line bg-surface-subtle p-0.5">
        <button
          type="button"
          onClick={() => setVoiceTab("tts")}
          className={`inline-flex items-center gap-2 rounded-md px-3.5 py-1.5 text-xs font-medium transition ${
            voiceTab === "tts"
              ? "bg-surface-active text-ink shadow-[0_1px_2px_rgba(0,0,0,0.08)] ring-1 ring-line"
              : "text-ink-secondary hover:text-ink"
          }`}
        >
          <Volume2
            className={`h-3.5 w-3.5 ${voiceTab === "tts" ? "text-accent-text" : "text-ink-muted"}`}
          />
          <span>Speech Output (TTS)</span>
        </button>
        <button
          type="button"
          onClick={() => setVoiceTab("stt")}
          className={`inline-flex items-center gap-2 rounded-md px-3.5 py-1.5 text-xs font-medium transition ${
            voiceTab === "stt"
              ? "bg-surface-active text-ink shadow-[0_1px_2px_rgba(0,0,0,0.08)] ring-1 ring-line"
              : "text-ink-secondary hover:text-ink"
          }`}
        >
          <Mic
            className={`h-3.5 w-3.5 ${voiceTab === "stt" ? "text-accent-text" : "text-ink-muted"}`}
          />
          <span>Voice Input (STT &amp; Mic)</span>
        </button>
      </div>

      {voiceTab === "tts" && (
        <>
          {/* Engine Selector Grid */}
          <div className="space-y-4 rounded-xl border border-line bg-surface p-5">
            <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2 lg:grid-cols-4">
              {engineOptions.map((opt) => {
                const Icon = opt.icon;
                const active = config.voice.tts_engine === opt.id;
                return (
                  <button
                    key={opt.id}
                    type="button"
                    onClick={() =>
                      void patchConfig((c) => ({
                        ...c,
                        voice: { ...c.voice, tts_engine: opt.id },
                      }))
                    }
                    className={`rounded-lg border p-3 text-left transition ${
                      active
                        ? "border-accent-border bg-accent-soft"
                        : "border-line bg-surface-subtle hover:border-line-strong"
                    }`}
                  >
                    <div className="flex items-center gap-2">
                      <Icon
                        className={`h-4 w-4 ${active ? "text-accent-text" : "text-ink-muted"}`}
                      />
                      <span className="text-xs font-semibold text-ink">{opt.title}</span>
                    </div>
                    <p className="mt-1 text-[11px] leading-snug text-ink-muted">
                      {opt.subtitle}
                    </p>
                  </button>
                );
              })}
            </div>

            {/* Test Voice Bar */}
            <div className="space-y-3 rounded-lg border border-line bg-surface-subtle p-4">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <span className="text-xs font-semibold text-ink">
                  Live Voice Preview
                </span>
                <div className="flex items-center gap-1">
                  {SAMPLE_PHRASES.map((p) => (
                    <button
                      key={p.label}
                      type="button"
                      onClick={() => setSampleText(p.text)}
                      className={`rounded-md border px-2 py-0.5 text-[11px] font-medium transition ${
                        sampleText === p.text
                          ? "border-accent-border bg-accent-soft text-accent-text"
                          : "border-line bg-surface text-ink-muted hover:text-ink"
                      }`}
                    >
                      {p.label}
                    </button>
                  ))}
                </div>
              </div>

              <div className="flex flex-col gap-2 sm:flex-row">
                <input
                  type="text"
                  value={sampleText}
                  onChange={(e) => setSampleText(e.target.value)}
                  placeholder="Type a line for PeekChan to speak..."
                  className="flex-1 rounded-lg border border-line-strong bg-surface px-3 py-2 text-[13px] text-ink placeholder-ink-muted outline-none focus:border-accent"
                />
                <div className="flex gap-2">
                  <button
                    type="button"
                    disabled={testingVoice || config.voice.tts_engine === "muted"}
                    onClick={() => void handleTestVoice()}
                    className="inline-flex items-center gap-1.5 rounded-lg bg-accent px-4 py-2 text-xs font-medium text-accent-fg shadow-[inset_0_1px_0_rgba(255,255,255,0.14)] transition hover:bg-accent-hover disabled:opacity-50"
                  >
                    {testingVoice ? (
                      <Loader2 className="h-3.5 w-3.5 animate-spin" />
                    ) : (
                      <Play className="h-3.5 w-3.5 fill-current" />
                    )}
                    <span>Test Voice</span>
                  </button>
                  {speaking && (
                    <button
                      type="button"
                      onClick={() => void handleStopVoice()}
                      className="inline-flex items-center gap-1.5 rounded-lg border border-danger-border bg-danger-soft px-3 py-2 text-xs font-medium text-danger-text transition hover:bg-danger hover:text-accent-fg"
                    >
                      <Square className="h-3 w-3 fill-current" />
                      <span>Stop</span>
                    </button>
                  )}
                </div>
              </div>

              {lastTestResult && (
                <div className="flex flex-wrap items-center gap-2 text-[11px] text-ok-text">
                  <CheckCircle2 className="h-3.5 w-3.5" />
                  <span>
                    {lastTestResult.engine} &middot; voice{" "}
                    <code className="rounded border border-ok-border bg-ok-soft px-1.5 py-0.5 font-mono">
                      {lastTestResult.voice_used}
                    </code>{" "}
                    &middot; lang{" "}
                    <code className="rounded border border-ok-border bg-ok-soft px-1.5 py-0.5 font-mono uppercase">
                      {lastTestResult.language_detected}
                    </code>{" "}
                    &middot; {lastTestResult.synthesis_ms}ms synth /{" "}
                    {(lastTestResult.duration_ms / 1000).toFixed(1)}s audio (
                    {lastTestResult.sample_rate} Hz)
                  </span>
                </div>
              )}
            </div>
          </div>

          {/* Collapsible Anime Voice DSP & Speed Controls */}
          {config.voice.tts_engine !== "muted" && (
            <div className="rounded-xl border border-line bg-surface">
              <button
                type="button"
                onClick={() => setShowDspControls((v) => !v)}
                className="flex w-full items-center justify-between gap-3 px-5 py-3.5 text-left transition hover:bg-surface-hover/40"
              >
                <div className="flex min-w-0 items-center gap-2.5">
                  <SlidersHorizontal className="h-4 w-4 shrink-0 text-ink-muted" />
                  <span className="text-xs font-semibold text-ink">
                    Voice Tone &amp; Speed
                  </span>
                  <span className="truncate text-xs text-ink-muted">
                    Pitch {config.voice.anime_pitch_semitones >= 0 ? "+" : ""}
                    {config.voice.anime_pitch_semitones.toFixed(1)} st &middot;{" "}
                    {config.voice.speed.toFixed(2)}× speed
                    {config.voice.anime_brightness ? " · Brightness EQ" : ""}
                  </span>
                </div>
                {showDspControls ? (
                  <ChevronUp className="h-4 w-4 shrink-0 text-ink-muted" />
                ) : (
                  <ChevronDown className="h-4 w-4 shrink-0 text-ink-muted" />
                )}
              </button>

              {showDspControls && (
                <div className="space-y-4 border-t border-line p-5">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <p className="text-xs text-ink-secondary">
                      Duration-preserving pitch shift and vocal brightness EQ.
                    </p>
                    <div className="flex gap-1.5">
                      {[
                        { label: "Natural (0.0)", st: 0.0, bright: false },
                        { label: "Anime (+1.5)", st: 1.5, bright: true },
                        { label: "Genki (+2.5)", st: 2.5, bright: true },
                      ].map((preset) => (
                        <button
                          key={preset.label}
                          type="button"
                          onClick={() =>
                            void patchConfig((c) => ({
                              ...c,
                              voice: {
                                ...c.voice,
                                anime_pitch_semitones: preset.st,
                                anime_brightness: preset.bright,
                              },
                            }))
                          }
                          className={`rounded-md border px-2.5 py-1 text-[11px] font-medium transition ${
                            Math.abs(config.voice.anime_pitch_semitones - preset.st) < 0.05
                              ? "border-accent-border bg-accent-soft text-accent-text"
                              : "border-line bg-surface-subtle text-ink-secondary hover:text-ink"
                          }`}
                        >
                          {preset.label}
                        </button>
                      ))}
                    </div>
                  </div>

                  <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
                    <div>
                      <div className="flex items-center justify-between text-xs font-medium">
                        <span className="text-ink-secondary">Anime Pitch Shift</span>
                        <span className="font-mono text-ink">
                          {config.voice.anime_pitch_semitones >= 0 ? "+" : ""}
                          {config.voice.anime_pitch_semitones.toFixed(1)} st
                        </span>
                      </div>
                      <input
                        type="range"
                        min={-4}
                        max={4}
                        step={0.5}
                        value={config.voice.anime_pitch_semitones}
                        onChange={(e) => {
                          const st = Number(e.target.value);
                          patchConfigDebounced((c) => ({
                            ...c,
                            voice: {
                              ...c.voice,
                              anime_pitch_semitones: st,
                            },
                          }));
                        }}
                        className="pc-range mt-2.5 w-full"
                      />
                    </div>

                    <div>
                      <div className="flex items-center justify-between text-xs font-medium">
                        <span className="text-ink-secondary">Speech Speed</span>
                        <span className="font-mono text-ink">
                          {config.voice.speed.toFixed(2)}×
                        </span>
                      </div>
                      <input
                        type="range"
                        min={0.7}
                        max={1.5}
                        step={0.05}
                        value={config.voice.speed}
                        onChange={(e) => {
                          const spd = Number(e.target.value);
                          patchConfigDebounced((c) => ({
                            ...c,
                            voice: { ...c.voice, speed: spd },
                          }));
                        }}
                        className="pc-range mt-2.5 w-full"
                      />
                    </div>
                  </div>

                  <label className="inline-flex cursor-pointer items-center gap-2.5 text-xs text-ink-secondary">
                    <input
                      type="checkbox"
                      checked={config.voice.anime_brightness}
                      onChange={(e) =>
                        void patchConfig((c) => ({
                          ...c,
                          voice: { ...c.voice, anime_brightness: e.target.checked },
                        }))
                      }
                      className="h-4 w-4 rounded accent-accent"
                    />
                    <span>
                      Enable crisp anime vocal brightness EQ (3.2 kHz high-shelf when pitch &gt; 0)
                    </span>
                  </label>
                </div>
              )}
            </div>
          )}

          {/* LOCAL SHERPA-ONNX VOICE ROUTING + CUSTOM CLONE + MODEL MANAGER */}
          {config.voice.tts_engine === "sherpa_onnx" && (
            <>
              {/* Active Local Model Voice Controls */}
              <div className="space-y-4 rounded-xl border border-line bg-surface p-5">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div>
                    <h3 className="text-[13px] font-semibold text-ink">
                      Active Local Voice Settings
                    </h3>
                    <p className="text-xs text-ink-secondary">
                      Active model:{" "}
                      <span className="font-mono text-accent-text">
                        {config.voice.local_model_id}
                      </span>
                      {activeLocalModel?.family === "kokoro"
                        ? " — Auto-detects sentence language and switches EN/JA/ZH/ES/FR/HI/IT/PT voices seamlessly."
                        : ""}
                    </p>
                  </div>
                </div>

                {activeLocalModel?.family === "kokoro" && (
                  <div className="grid grid-cols-1 gap-4 sm:grid-cols-3">
                    <label className="block space-y-1.5">
                      <span className="text-xs font-medium text-ink-secondary">
                        English Voice (Default)
                      </span>
                      <select
                        value={config.voice.voice_id}
                        onChange={(e) =>
                          void patchConfig((c) => ({
                            ...c,
                            voice: { ...c.voice, voice_id: e.target.value },
                          }))
                        }
                        className="w-full rounded-lg border border-line-strong bg-surface-subtle px-3 py-2 text-xs text-ink outline-none focus:border-accent"
                      >
                        {enVoices.map((v) => (
                          <option key={v.id} value={v.id} className="bg-surface text-ink">
                            {v.label} ({v.id})
                          </option>
                        ))}
                      </select>
                    </label>

                    <label className="block space-y-1.5">
                      <span className="text-xs font-medium text-ink-secondary">
                        Japanese Auto-Route Voice
                      </span>
                      <select
                        value={config.voice.ja_voice_id}
                        onChange={(e) =>
                          void patchConfig((c) => ({
                            ...c,
                            voice: { ...c.voice, ja_voice_id: e.target.value },
                          }))
                        }
                        className="w-full rounded-lg border border-line-strong bg-surface-subtle px-3 py-2 text-xs text-ink outline-none focus:border-accent"
                      >
                        {jaVoices.map((v) => (
                          <option key={v.id} value={v.id} className="bg-surface text-ink">
                            {v.label} ({v.id})
                          </option>
                        ))}
                      </select>
                    </label>

                    <label className="block space-y-1.5">
                      <span className="text-xs font-medium text-ink-secondary">
                        Chinese Auto-Route Voice
                      </span>
                      <select
                        value={config.voice.zh_voice_id}
                        onChange={(e) =>
                          void patchConfig((c) => ({
                            ...c,
                            voice: { ...c.voice, zh_voice_id: e.target.value },
                          }))
                        }
                        className="w-full rounded-lg border border-line-strong bg-surface-subtle px-3 py-2 text-xs text-ink outline-none focus:border-accent"
                      >
                        {zhVoices.map((v) => (
                          <option key={v.id} value={v.id} className="bg-surface text-ink">
                            {v.label} ({v.id})
                          </option>
                        ))}
                      </select>
                    </label>
                  </div>
                )}

                {activeLocalModel &&
                  activeLocalModel.family !== "kokoro" &&
                  !activeLocalModel.supports_voice_cloning && (
                    <div className="max-w-xs space-y-1.5">
                      <label className="block text-xs font-medium text-ink-secondary">
                        Speaker ID (sid)
                      </label>
                      <input
                        type="number"
                        min={0}
                        max={500}
                        value={config.voice.local_speaker_id ?? 0}
                        onChange={(e) =>
                          void patchConfig((c) => ({
                            ...c,
                            voice: {
                              ...c.voice,
                              local_speaker_id: Math.max(0, Number(e.target.value) || 0),
                            },
                          }))
                        }
                        className="w-full rounded-lg border border-line-strong bg-surface-subtle px-3 py-2 text-[13px] text-ink outline-none focus:border-accent"
                      />
                    </div>
                  )}

                {/* Custom Voice Clone .wav Uploader */}
                {activeLocalModel?.supports_voice_cloning ||
                config.voice.custom_clone_wav_path ||
                showCloneUploader ? (
                  <div className="flex flex-col gap-3 rounded-lg border border-line bg-surface-subtle p-3.5 sm:flex-row sm:items-center sm:justify-between">
                    <div className="space-y-0.5">
                      <div className="flex items-center gap-2 text-xs font-semibold text-ink">
                        <FileAudio className="h-4 w-4 text-agent-text" />
                        <span>Reference Voice Clip (.wav)</span>
                      </div>
                      <p className="text-[11px] text-ink-muted">
                        Clean 5–10s WAV clip for zero-shot voice cloning (Pocket TTS / ZipVoice).
                      </p>
                      {config.voice.custom_clone_wav_path && (
                        <p className="pt-0.5 font-mono text-[11px] text-ok-text">
                          Active: {basename(config.voice.custom_clone_wav_path)}
                        </p>
                      )}
                    </div>

                    <div className="flex shrink-0 items-center gap-2">
                      <button
                        type="button"
                        onClick={() => void handleImportCloneWav()}
                        className="rounded-lg border border-agent-border bg-agent-soft px-3 py-1.5 text-xs font-medium text-agent-text transition hover:bg-agent hover:text-accent-fg"
                      >
                        Upload .wav
                      </button>
                      {config.voice.custom_clone_wav_path && (
                        <button
                          type="button"
                          onClick={() => void handleClearCloneWav()}
                          className="rounded-lg border border-line-strong bg-surface px-2 py-1.5 text-xs text-ink-muted transition hover:text-danger-text"
                          title="Clear custom .wav clip"
                        >
                          <X className="h-3.5 w-3.5" />
                        </button>
                      )}
                    </div>
                  </div>
                ) : (
                  <button
                    type="button"
                    onClick={() => setShowCloneUploader(true)}
                    className="inline-flex items-center gap-1.5 text-xs font-medium text-ink-muted transition hover:text-accent-text"
                  >
                    <FileAudio className="h-3.5 w-3.5" />
                    <span>Configure custom voice clone reference (.wav)</span>
                  </button>
                )}
              </div>

              {/* Local Model Manager */}
              <div className="space-y-4 rounded-xl border border-line bg-surface p-5">
                <div className="flex flex-wrap items-center justify-between gap-3">
                  <div>
                    <h3 className="text-[13px] font-semibold text-ink">Local TTS Models</h3>
                    <p className="text-xs text-ink-secondary">
                      Downloaded on-demand with SHA-256 verification.
                    </p>
                  </div>
                  <button
                    type="button"
                    onClick={() => void handleImportCustomFolder()}
                    className="inline-flex items-center gap-1.5 rounded-lg border border-line-strong bg-surface-subtle px-3 py-1.5 text-xs font-medium text-ink-secondary transition hover:bg-surface-hover hover:text-ink"
                  >
                    <FolderPlus className="h-3.5 w-3.5" />
                    <span>Import ONNX Folder</span>
                  </button>
                </div>

                <div className="grid grid-cols-1 gap-2.5">
                  {models.map((model) => {
                    const isActive = config.voice.local_model_id === model.id;
                    const progress = downloads[model.id];
                    const isBusy =
                      progress &&
                      (progress.status === "downloading" ||
                        progress.status === "verifying" ||
                        progress.status === "extracting");

                    return (
                      <div
                        key={model.id}
                        className={`rounded-lg border p-3.5 transition ${
                          isActive
                            ? "border-accent-border bg-accent-soft/50"
                            : "border-line bg-surface-subtle"
                        }`}
                      >
                        <div className="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
                          <div className="min-w-0 space-y-1">
                            <div className="flex flex-wrap items-center gap-2">
                              <span className="text-[13px] font-semibold text-ink">
                                {model.name}
                              </span>
                              {isActive && (
                                <span className="rounded border border-accent-border bg-accent-soft px-1.5 py-0.5 text-[10px] font-medium text-accent-text">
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
                                  className="inline-flex items-center text-ok-text"
                                >
                                  <ShieldCheck className="h-3.5 w-3.5" />
                                </span>
                              )}
                            </div>

                            <p className="text-[11px] text-ink-muted">
                              <span className="uppercase">{model.family}</span> &middot; ~
                              {model.size_mb} MB &middot; {model.license_name}
                              {model.languages.length > 0 && (
                                <> &middot; {model.languages.join(", ")}</>
                              )}
                            </p>

                            <p className="text-xs text-ink-secondary">
                              {model.description}
                            </p>
                          </div>

                          {/* Actions */}
                          <div className="flex shrink-0 items-center gap-2">
                            {isBusy ? (
                              <button
                                type="button"
                                onClick={() => void handleCancelDownload(model.id)}
                                className="inline-flex items-center gap-1.5 rounded-lg border border-danger-border bg-danger-soft px-3 py-1.5 text-xs font-medium text-danger-text transition hover:bg-danger hover:text-accent-fg"
                              >
                                <X className="h-3.5 w-3.5" />
                                <span>Cancel</span>
                              </button>
                            ) : model.installed ? (
                              <>
                                {!isActive && (
                                  <button
                                    type="button"
                                    onClick={() =>
                                      void patchConfig((c) => ({
                                        ...c,
                                        voice: { ...c.voice, local_model_id: model.id },
                                      }))
                                    }
                                    className="rounded-lg bg-accent px-3 py-1.5 text-xs font-medium text-accent-fg transition hover:bg-accent-hover"
                                  >
                                    Use Model
                                  </button>
                                )}
                                <button
                                  type="button"
                                  onClick={() => void handleDeleteModel(model)}
                                  className={`inline-flex items-center gap-1 rounded-lg border px-2 py-1.5 text-xs font-medium transition ${
                                    confirmDeleteModelId === model.id
                                      ? "border-danger bg-danger text-accent-fg"
                                      : "border-line-strong bg-surface text-ink-muted hover:border-danger-border hover:text-danger-text"
                                  }`}
                                  title="Delete model from disk"
                                >
                                  <Trash2 className="h-3.5 w-3.5" />
                                  {confirmDeleteModelId === model.id && (
                                    <span>Delete?</span>
                                  )}
                                </button>
                              </>
                            ) : (
                              <button
                                type="button"
                                onClick={() => handleRequestDownload(model)}
                                className="inline-flex items-center gap-1.5 rounded-lg border border-accent-border bg-accent-soft px-3 py-1.5 text-xs font-medium text-accent-text transition hover:bg-accent hover:text-accent-fg"
                              >
                                <Download className="h-3.5 w-3.5" />
                                <span>Download</span>
                              </button>
                            )}
                          </div>
                        </div>

                        {/* Progress bar */}
                        {isBusy && progress && (
                          <div className="mt-3 space-y-1.5">
                            <div className="flex items-center justify-between text-[11px] text-ink-secondary">
                              <span>{progress.message}</span>
                              <span className="font-mono text-ink">
                                {progress.percent.toFixed(0)}%{" "}
                                {formatSpeed(progress.speed_bps)}
                              </span>
                            </div>
                            <div className="h-1.5 w-full overflow-hidden rounded-full bg-line">
                              <div
                                className="h-full rounded-full bg-accent transition-all duration-200"
                                style={{
                                  width: `${Math.min(100, Math.max(4, progress.percent))}%`,
                                }}
                              />
                            </div>
                          </div>
                        )}

                        {progress?.status === "error" && (
                          <p className="mt-2 text-xs text-danger-text">
                            {progress.message}
                          </p>
                        )}
                      </div>
                    );
                  })}
                </div>
              </div>
            </>
          )}

          {/* NATIVE VOICEVOX SETTINGS */}
          {config.voice.tts_engine === "voicevox" && (
            <div className="space-y-4 rounded-xl border border-line bg-surface p-5">
              <div>
                <h3 className="text-[13px] font-semibold text-ink">
                  Native VOICEVOX Engine
                </h3>
                <p className="text-xs text-ink-secondary">
                  Connects to a local VOICEVOX Engine for authentic Japanese anime voices
                  (Zundamon, Shikoku Metan, Kasukabe Tsumugi, etc.).
                </p>
              </div>

              <div className="grid grid-cols-1 gap-4 sm:grid-cols-3">
                <label className="block space-y-1.5 sm:col-span-2">
                  <span className="text-xs font-medium text-ink-secondary">
                    VOICEVOX Base URL
                  </span>
                  <div className="flex gap-2">
                    <input
                      type="text"
                      value={config.voice.voicevox_url}
                      onChange={(e) =>
                        void patchConfig((c) => ({
                          ...c,
                          voice: { ...c.voice, voicevox_url: e.target.value },
                        }))
                      }
                      placeholder="http://127.0.0.1:50021"
                      className="flex-1 rounded-lg border border-line-strong bg-surface-subtle px-3 py-2 text-[13px] text-ink outline-none focus:border-accent"
                    />
                    <button
                      type="button"
                      disabled={fetchingVoicevox}
                      onClick={() => void handleFetchVoicevox()}
                      className="inline-flex items-center gap-1.5 rounded-lg border border-accent-border bg-accent-soft px-3.5 py-2 text-xs font-medium text-accent-text transition hover:bg-accent hover:text-accent-fg disabled:opacity-50"
                    >
                      <RefreshCw
                        className={`h-3.5 w-3.5 ${fetchingVoicevox ? "animate-spin" : ""}`}
                      />
                      <span>Fetch Speakers</span>
                    </button>
                  </div>
                </label>

                <label className="block space-y-1.5">
                  <span className="text-xs font-medium text-ink-secondary">
                    Speaker Style ID
                  </span>
                  {voicevoxSpeakers.length > 0 ? (
                    <select
                      value={config.voice.voicevox_speaker_id}
                      onChange={(e) =>
                        void patchConfig((c) => ({
                          ...c,
                          voice: {
                            ...c.voice,
                            voicevox_speaker_id: Number(e.target.value),
                          },
                        }))
                      }
                      className="w-full rounded-lg border border-line-strong bg-surface-subtle px-3 py-2 text-xs text-ink outline-none focus:border-accent"
                    >
                      {voicevoxSpeakers.map((sp) => (
                        <option key={sp.id} value={sp.id} className="bg-surface text-ink">
                          #{sp.id} — {sp.display_name}
                        </option>
                      ))}
                    </select>
                  ) : (
                    <input
                      type="number"
                      min={0}
                      value={config.voice.voicevox_speaker_id}
                      onChange={(e) =>
                        void patchConfig((c) => ({
                          ...c,
                          voice: {
                            ...c.voice,
                            voicevox_speaker_id: Math.max(0, Number(e.target.value) || 0),
                          },
                        }))
                      }
                      className="w-full rounded-lg border border-line-strong bg-surface-subtle px-3 py-2 text-[13px] text-ink outline-none focus:border-accent"
                    />
                  )}
                </label>
              </div>
            </div>
          )}

          {/* OPENAI-COMPATIBLE HTTP TTS SETTINGS */}
          {config.voice.tts_engine === "openai_compat" && (
            <div className="space-y-4 rounded-xl border border-line bg-surface p-5">
              <div>
                <h3 className="text-[13px] font-semibold text-ink">
                  OpenAI-Compatible HTTP TTS{" "}
                  <code className="rounded border border-line bg-surface-subtle px-1.5 py-0.5 font-mono text-xs text-accent-text">
                    /v1/audio/speech
                  </code>
                </h3>
                <p className="text-xs text-ink-secondary">
                  Works with Kokoro-FastAPI, Qwen3-TTS, Chatterbox, Fish Audio, LocalAI, or OpenAI.
                </p>
              </div>

              <div className="grid grid-cols-1 gap-4 sm:grid-cols-3">
                <label className="block space-y-1.5 sm:col-span-3">
                  <span className="text-xs font-medium text-ink-secondary">
                    Speech Endpoint URL
                  </span>
                  <input
                    type="text"
                    value={config.voice.http_tts_url}
                    onChange={(e) =>
                      void patchConfig((c) => ({
                        ...c,
                        voice: { ...c.voice, http_tts_url: e.target.value },
                      }))
                    }
                    placeholder="http://127.0.0.1:8880/v1/audio/speech"
                    className="w-full rounded-lg border border-line-strong bg-surface-subtle px-3 py-2 text-[13px] text-ink outline-none focus:border-accent"
                  />
                </label>

                <label className="block space-y-1.5">
                  <span className="text-xs font-medium text-ink-secondary">Model</span>
                  <input
                    type="text"
                    value={config.voice.http_tts_model}
                    onChange={(e) =>
                      void patchConfig((c) => ({
                        ...c,
                        voice: { ...c.voice, http_tts_model: e.target.value },
                      }))
                    }
                    placeholder="kokoro or tts-1"
                    className="w-full rounded-lg border border-line-strong bg-surface-subtle px-3 py-2 text-[13px] text-ink outline-none focus:border-accent"
                  />
                </label>

                <label className="block space-y-1.5 sm:col-span-2">
                  <span className="text-xs font-medium text-ink-secondary">
                    Voice ID
                  </span>
                  <input
                    type="text"
                    value={config.voice.http_tts_voice}
                    onChange={(e) =>
                      void patchConfig((c) => ({
                        ...c,
                        voice: { ...c.voice, http_tts_voice: e.target.value },
                      }))
                    }
                    placeholder="af_kore, alloy, nova..."
                    className="w-full rounded-lg border border-line-strong bg-surface-subtle px-3 py-2 text-[13px] text-ink outline-none focus:border-accent"
                  />
                </label>
              </div>

              {/* Optional Keychain API Key */}
              <div className="space-y-2 rounded-lg border border-line bg-surface-subtle p-3.5">
                <div className="flex items-center justify-between">
                  <span className="inline-flex items-center gap-1.5 text-xs font-medium text-ink-secondary">
                    <KeyRound className="h-3.5 w-3.5 text-ink-muted" />
                    <span>API Key (Optional for local servers, stored in OS Keychain)</span>
                  </span>
                  {httpKeyStatus?.has_key && (
                    <span className="font-mono text-[11px] text-ok-text">
                      {httpKeyStatus.masked_preview} ({httpKeyStatus.storage_backend})
                    </span>
                  )}
                </div>
                <div className="flex gap-2">
                  <input
                    type="password"
                    value={httpKeyDraft}
                    onChange={(e) => setHttpKeyDraft(e.target.value)}
                    placeholder={
                      httpKeyStatus?.has_key
                        ? "Enter new key to replace saved key..."
                        : "sk-..."
                    }
                    className="flex-1 rounded-lg border border-line-strong bg-surface px-3 py-1.5 text-xs text-ink outline-none focus:border-accent"
                  />
                  <button
                    type="button"
                    disabled={savingHttpKey || !httpKeyDraft.trim()}
                    onClick={() => void handleSaveHttpKey()}
                    className="rounded-lg bg-accent px-3 py-1.5 text-xs font-medium text-accent-fg transition hover:bg-accent-hover disabled:opacity-50"
                  >
                    Save Key
                  </button>
                  {httpKeyStatus?.has_key && (
                    <button
                      type="button"
                      onClick={() => void handleDeleteHttpKey()}
                      className="rounded-lg border border-danger-border bg-danger-soft px-3 py-1.5 text-xs font-medium text-danger-text transition hover:bg-danger hover:text-accent-fg"
                    >
                      Clear
                    </button>
                  )}
                </div>
              </div>
            </div>
          )}
        </>
      )}

      {/* VOICE INPUT (STT & SILERO VAD) TAB */}
      {voiceTab === "stt" && <SttVoiceInputPanel />}

      {/* Upstream Model License Acknowledgement Modal */}
      {licenseModalModel &&
        createPortal(
          <div
            className="fixed inset-0 z-50 flex items-center justify-center bg-black/55 p-4 backdrop-blur-xs"
            onClick={() => setLicenseModalModel(null)}
          >
            <div
              onClick={(e) => e.stopPropagation()}
              className="w-full max-w-md space-y-4 rounded-xl border border-line-strong bg-surface p-5 text-ink shadow-xl"
            >
              <div className="flex items-start gap-3">
                <div className="rounded-lg border border-warn-border bg-warn-soft p-2 text-warn-text">
                  <AlertTriangle className="h-4 w-4" />
                </div>
                <div>
                  <h4 className="text-sm font-semibold text-ink">
                    Upstream License Notice ({licenseModalModel.license_name})
                  </h4>
                  <p className="mt-0.5 text-xs text-ink-muted">
                    {licenseModalModel.name} (~{licenseModalModel.size_mb} MB)
                  </p>
                </div>
              </div>

              <div className="rounded-lg border border-warn-border bg-warn-soft p-3 text-xs leading-relaxed text-ink">
                {licenseModalModel.license_notice}
              </div>

              <div className="flex justify-end gap-2">
                <button
                  type="button"
                  onClick={() => setLicenseModalModel(null)}
                  className="rounded-lg border border-line-strong bg-surface-subtle px-3.5 py-1.5 text-xs font-medium text-ink-secondary transition hover:bg-surface-hover hover:text-ink"
                >
                  Cancel
                </button>
                <button
                  type="button"
                  onClick={() => {
                    const chosen = licenseModalModel;
                    setLicenseModalModel(null);
                    void beginDownload(chosen);
                  }}
                  className="inline-flex items-center gap-1.5 rounded-lg bg-accent px-4 py-1.5 text-xs font-medium text-accent-fg transition hover:bg-accent-hover"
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
