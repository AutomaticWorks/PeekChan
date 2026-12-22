import { useEffect, useState } from "react";
import { motion, AnimatePresence } from "framer-motion";
import {
  Brain,
  CheckCircle2,
  MessageSquare,
  Mic,
  Monitor,
  Play,
  ShieldCheck,
  Sparkles,
  Volume2,
  X,
} from "lucide-react";
import { useDashboardStore } from "../../shared/store";
import { tauriClient, toAssetUrl } from "../../shared/tauriClient";
import type {
  ApiKeyStatus,
  OsPermissionStatus,
  ShortcutRegistrationStatus,
  SttStatusInfo,
  TtsStatusInfo,
} from "../../shared/types";

export function HomePage() {
  const { config, activePack, overlayVisible, setActiveTab, patchConfig, pushToast } =
    useDashboardStore();
  const [previewMoodId, setPreviewMoodId] = useState<string | null>(null);
  const [brainKeyStatus, setBrainKeyStatus] = useState<ApiKeyStatus | null>(null);
  const [ttsStatus, setTtsStatus] = useState<TtsStatusInfo | null>(null);
  const [sttStatus, setSttStatus] = useState<SttStatusInfo | null>(null);
  const [osPerms, setOsPerms] = useState<OsPermissionStatus | null>(null);
  const [shortcutStatus, setShortcutStatus] =
    useState<ShortcutRegistrationStatus | null>(null);

  const brainProvider = config?.brain.provider;
  useEffect(() => {
    if (!brainProvider) return;
    let active = true;
    void tauriClient
      .getProviderApiKeyStatus(brainProvider)
      .then((st) => {
        if (active) setBrainKeyStatus(st);
      })
      .catch(() => {});

    let unlisten: (() => void) | undefined;
    void tauriClient
      .onApiKeyUpdated((st) => {
        if (st.provider === brainProvider) {
          setBrainKeyStatus(st);
        }
      })
      .then((fn) => {
        unlisten = fn;
      });

    return () => {
      active = false;
      unlisten?.();
    };
  }, [brainProvider]);

  useEffect(() => {
    let active = true;
    const refreshTts = () => {
      void tauriClient
        .getTtsStatus()
        .then((st) => {
          if (active) setTtsStatus(st);
        })
        .catch(() => {});
    };
    const refreshStt = () => {
      void tauriClient
        .getSttStatus()
        .then((st) => {
          if (active) setSttStatus(st);
        })
        .catch(() => {});
    };
    const refreshSafety = () => {
      void tauriClient
        .getOsPermissions()
        .then((p) => {
          if (active) setOsPerms(p);
        })
        .catch(() => {});
      void tauriClient
        .getShortcutStatus()
        .then((st) => {
          if (active) setShortcutStatus(st);
        })
        .catch(() => {});
    };
    refreshTts();
    refreshStt();
    refreshSafety();

    const unlisteners: Array<() => void> = [];
    void Promise.all([
      tauriClient.onTtsModelsUpdated(refreshTts),
      tauriClient.onSttModelsUpdated(refreshStt),
      tauriClient.onShortcutsUpdated((st) => {
        refreshStt();
        if (active) setShortcutStatus(st);
      }),
    ]).then((fns) => unlisteners.push(...fns));

    return () => {
      active = false;
      unlisteners.forEach((fn) => fn());
    };
  }, [
    config?.voice.tts_engine,
    config?.voice.muted,
    config?.voice.local_model_id,
    config?.voice.stt_engine,
    config?.voice.stt_mode,
    config?.voice.stt_model_id,
    config?.voice.ptt_shortcut,
  ]);

  if (!config) return null;
  const isDark = config.theme === "dark";
  const brainReady =
    brainKeyStatus === null ? true : !brainKeyStatus.requires_api_key || brainKeyStatus.has_key;
  const voiceReady = ttsStatus ? ttsStatus.ready : !config.voice.muted;
  const micReady = sttStatus ? sttStatus.ready : false;

  const selectedMood =
    activePack?.moods.find((m) => m.id === (previewMoodId ?? activePack.default_mood)) ??
    activePack?.moods[0];

  const handleStart = async () => {
    try {
      await tauriClient.startPeekChan();
    } catch (err) {
      pushToast(`Failed to launch overlay: ${String(err)}`, "error");
    }
  };

  const handleExitOverlay = async () => {
    try {
      await tauriClient.exitOverlay();
      pushToast("Companion overlay hidden", "info");
    } catch (err) {
      pushToast(`Failed to hide overlay: ${String(err)}`, "error");
    }
  };

  const cardBg = isDark
    ? "border-slate-800/80 bg-slate-900/60"
    : "border-slate-200 bg-white";

  return (
    <div className="space-y-6">
      {/* First-Run Onboarding Banner */}
      {!config.onboarding_dismissed && (
        <div
          className={`relative overflow-hidden rounded-2xl border p-4 ${
            isDark
              ? "border-sky-500/30 bg-gradient-to-r from-sky-500/15 via-indigo-500/10 to-pink-500/15"
              : "border-sky-200 bg-gradient-to-r from-sky-50 via-indigo-50/70 to-pink-50/70"
          }`}
        >
          <button
            type="button"
            onClick={() =>
              void patchConfig((c) => ({ ...c, onboarding_dismissed: true }))
            }
            aria-label="Dismiss welcome banner"
            className={`absolute top-3 right-3 rounded-lg p-1 transition ${
              isDark
                ? "text-slate-400 hover:bg-slate-800/50 hover:text-slate-200"
                : "text-slate-500 hover:bg-slate-200/70 hover:text-slate-800"
            }`}
          >
            <X className="h-4 w-4" />
          </button>
          <div className="flex flex-col gap-3 pr-8 sm:flex-row sm:items-center sm:justify-between">
            <div className="space-y-1.5">
              <p className={`text-sm font-semibold ${isDark ? "text-sky-300" : "text-sky-700"}`}>
                Welcome to PeekChan!
              </p>
              <p className={`text-xs ${isDark ? "text-slate-300" : "text-slate-600"}`}>
                {activePack
                  ? `${activePack.name} (${activePack.moods.length} expression${
                      activePack.moods.length === 1 ? "" : "s"
                    }) is ready to launch.`
                  : "Your anime desktop companion is ready to launch."}{" "}
                {!brainReady
                  ? `Add a ${config.brain.provider} API key or switch to local Ollama to start chatting.`
                  : ttsStatus && !ttsStatus.active_model_installed && config.voice.tts_engine === "sherpa_onnx"
                    ? "Download local Kokoro voice for offline anime speech, or customize sprites in Avatar Studio."
                    : osPerms?.needs_user_action
                      ? "Grant OS permissions in Safety settings before using Computer-Use Mode."
                      : "Customize sprites in Avatar Studio, or tune Brain & Voice settings anytime."}
              </p>
              <div className="flex flex-wrap items-center gap-2 pt-0.5 text-[11px]">
                <span
                  className={`inline-flex items-center gap-1 rounded-full px-2 py-0.5 font-medium ${
                    brainReady
                      ? isDark
                        ? "bg-emerald-500/15 text-emerald-300"
                        : "bg-emerald-100 text-emerald-700"
                      : isDark
                        ? "bg-amber-500/15 text-amber-300"
                        : "bg-amber-100 text-amber-800"
                  }`}
                >
                  <CheckCircle2 className="h-3 w-3" />
                  1. Brain {brainReady ? "Ready" : "Setup"}
                </span>
                <span
                  className={`inline-flex items-center gap-1 rounded-full px-2 py-0.5 font-medium ${
                    voiceReady
                      ? isDark
                        ? "bg-emerald-500/15 text-emerald-300"
                        : "bg-emerald-100 text-emerald-700"
                      : isDark
                        ? "bg-slate-800 text-slate-300"
                        : "bg-slate-200/80 text-slate-600"
                  }`}
                >
                  <CheckCircle2 className="h-3 w-3" />
                  2. Voice {voiceReady ? "Ready" : "(Optional)"}
                </span>
                <span
                  className={`inline-flex items-center gap-1 rounded-full px-2 py-0.5 font-medium ${
                    isDark ? "bg-sky-500/15 text-sky-300" : "bg-sky-100 text-sky-700"
                  }`}
                >
                  <Play className="h-2.5 w-2.5 fill-current" />
                  3. Start PeekChan
                </span>
              </div>
            </div>
            <div className="flex shrink-0 flex-wrap gap-2">
              <button
                type="button"
                onClick={() => setActiveTab("brain")}
                className={`rounded-lg px-3 py-1.5 text-xs font-medium ring-1 transition ${
                  isDark
                    ? "bg-sky-500/20 text-sky-300 ring-sky-400/30 hover:bg-sky-500/30"
                    : "bg-sky-100 text-sky-700 ring-sky-300 hover:bg-sky-200/70"
                }`}
              >
                {!brainReady ? "Add API Key / Ollama" : "Setup Brain"}
              </button>
              <button
                type="button"
                onClick={() => setActiveTab("voice")}
                className={`rounded-lg px-3 py-1.5 text-xs font-medium ring-1 transition ${
                  isDark
                    ? "bg-indigo-500/20 text-indigo-300 ring-indigo-400/30 hover:bg-indigo-500/30"
                    : "bg-indigo-100 text-indigo-700 ring-indigo-300 hover:bg-indigo-200/70"
                }`}
              >
                {ttsStatus && !ttsStatus.active_model_installed
                  ? "Download Voice"
                  : "Voice Studio"}
              </button>
              {osPerms?.needs_user_action ? (
                <button
                  type="button"
                  onClick={() => setActiveTab("safety")}
                  className={`rounded-lg px-3 py-1.5 text-xs font-medium ring-1 transition ${
                    isDark
                      ? "bg-amber-500/20 text-amber-300 ring-amber-400/30 hover:bg-amber-500/30"
                      : "bg-amber-100 text-amber-800 ring-amber-300 hover:bg-amber-200/70"
                  }`}
                >
                  Fix OS Permissions
                </button>
              ) : (
                <button
                  type="button"
                  onClick={() => setActiveTab("avatar")}
                  className={`rounded-lg px-3 py-1.5 text-xs font-medium transition ${
                    isDark
                      ? "bg-slate-800/80 text-slate-200 hover:bg-slate-800"
                      : "bg-white text-slate-700 ring-1 ring-slate-200 hover:bg-slate-100"
                  }`}
                >
                  Avatar Studio
                </button>
              )}
            </div>
          </div>
        </div>
      )}

      {/* Hero Launch Card */}
      <div
        className={`grid grid-cols-1 gap-6 rounded-3xl border p-6 lg:grid-cols-5 ${cardBg}`}
      >
        <div className="flex flex-col justify-between space-y-5 lg:col-span-3">
          <div>
            <div className="inline-flex items-center gap-1.5 rounded-full bg-sky-500/15 px-3 py-1 text-xs font-medium text-sky-400 ring-1 ring-sky-400/25">
              <Sparkles className="h-3.5 w-3.5" />
              <span>
                {activePack
                  ? `${activePack.name} • ${activePack.moods.length} expression${
                      activePack.moods.length === 1 ? "" : "s"
                    }`
                  : "Character Ready"}
              </span>
            </div>
            <h2 className="mt-3 text-2xl font-bold tracking-tight">
              Launch your anime companion onto your desktop
            </h2>
            <p className="mt-2 text-sm leading-relaxed text-slate-400">
              Clicking <strong className="text-sky-400">Start PeekChan</strong> hides this
              dashboard to the system tray and summons PeekChan in the bottom-right corner. Drag
              her anywhere, or single-click her to chat, switch modes, or return to settings.
            </p>
          </div>

          {/* Mode Selector */}
          <div className="grid grid-cols-2 gap-3">
            <button
              onClick={() => void patchConfig((c) => ({ ...c, mode: "chat_only" }))}
              className={`rounded-2xl border p-3.5 text-left transition ${
                config.mode === "chat_only"
                  ? "border-sky-500 bg-sky-500/10 ring-1 ring-sky-400/40"
                  : isDark
                    ? "border-slate-800 bg-slate-950/40 hover:border-slate-700"
                    : "border-slate-200 bg-slate-50 hover:border-slate-300"
              }`}
            >
              <div className="flex items-center gap-2">
                <MessageSquare className="h-4 w-4 text-sky-400" />
                <span className="text-sm font-semibold">Chat-Only Mode</span>
              </div>
              <p className="mt-1 text-xs text-slate-400">
                Safe default. Zero mouse or keyboard control tools exposed.
              </p>
            </button>

            <button
              onClick={() => void patchConfig((c) => ({ ...c, mode: "computer_use" }))}
              className={`rounded-2xl border p-3.5 text-left transition ${
                config.mode === "computer_use"
                  ? "border-indigo-500 bg-indigo-500/10 ring-1 ring-indigo-400/40"
                  : isDark
                    ? "border-slate-800 bg-slate-950/40 hover:border-slate-700"
                    : "border-slate-200 bg-slate-50 hover:border-slate-300"
              }`}
            >
              <div className="flex items-center gap-2">
                <Monitor className="h-4 w-4 text-indigo-400" />
                <span className="text-sm font-semibold">Computer Use</span>
              </div>
              <p className="mt-1 text-xs text-slate-400">
                Sees screen, reads UI trees, and acts safely with confirmations.
              </p>
            </button>
          </div>

          {/* Launch Buttons */}
          <div className="flex flex-wrap items-center gap-3">
            <button
              onClick={handleStart}
              className="inline-flex items-center gap-2.5 rounded-2xl bg-gradient-to-r from-sky-500 via-blue-500 to-indigo-500 px-6 py-3.5 text-sm font-bold text-white shadow-xl shadow-sky-500/25 transition hover:brightness-110 active:scale-[0.98]"
            >
              <Play className="h-4 w-4 fill-current" />
              <span>{overlayVisible ? "Show & Focus PeekChan" : "Start PeekChan"}</span>
            </button>

            {overlayVisible && (
              <button
                type="button"
                onClick={handleExitOverlay}
                className={`rounded-2xl border px-4 py-3.5 text-sm font-medium transition ${
                  isDark
                    ? "border-slate-700 text-slate-300 hover:bg-slate-800/70"
                    : "border-slate-300 text-slate-700 hover:bg-slate-100"
                }`}
              >
                Hide Overlay
              </button>
            )}
          </div>
        </div>

        {/* Live Avatar Preview Box */}
        <div
          className={`flex flex-col items-center justify-between rounded-2xl border p-4 lg:col-span-2 ${
            isDark
              ? "border-slate-800 bg-gradient-to-b from-slate-950/90 to-slate-900/80"
              : "border-slate-200 bg-gradient-to-b from-sky-50/70 to-white"
          }`}
        >
          <div className="flex w-full items-center justify-between text-xs text-slate-400">
            <span>Live Sprite Preview</span>
            <span className="rounded-md bg-sky-500/15 px-2 py-0.5 font-mono text-sky-400">
              {selectedMood?.id ?? "idle"}
            </span>
          </div>

          <div className="relative my-3 flex h-44 w-44 items-center justify-center">
            <div
              className={`pointer-events-none absolute inset-4 rounded-full blur-2xl ${
                isDark ? "bg-sky-500/15" : "bg-sky-400/20"
              }`}
            />
            <AnimatePresence mode="wait">
              {selectedMood && (
                <motion.img
                  key={selectedMood.file_path}
                  src={toAssetUrl(selectedMood.file_path)}
                  alt={selectedMood.id}
                  initial={{ opacity: 0, scale: 0.92, y: 6 }}
                  animate={{ opacity: 1, scale: 1, y: [0, -3, 0] }}
                  exit={{ opacity: 0, scale: 0.95 }}
                  transition={{
                    opacity: { duration: 0.18 },
                    scale: { duration: 0.18 },
                    y: { duration: 3.4, repeat: Infinity, ease: "easeInOut" },
                  }}
                  style={{
                    transform: config.overlay.flip_horizontal ? "scaleX(-1)" : undefined,
                    opacity: config.overlay.opacity,
                  }}
                  className="relative max-h-44 max-w-44 object-contain drop-shadow-[0_12px_20px_rgba(14,165,233,0.22)]"
                />
              )}
            </AnimatePresence>
          </div>

          {/* Mood quick-switcher pills */}
          {activePack && activePack.moods.length > 0 && (
            <div className="flex max-h-20 w-full flex-wrap justify-center gap-1.5 overflow-y-auto pt-1">
              {activePack.moods.map((m) => {
                const active = selectedMood?.id === m.id;
                return (
                  <button
                    key={m.id}
                    onClick={() => setPreviewMoodId(m.id)}
                    className={`rounded-lg px-2 py-0.5 text-[11px] font-medium transition ${
                      active
                        ? "bg-sky-500 text-white"
                        : isDark
                          ? "bg-slate-800 text-slate-300 hover:bg-slate-700"
                          : "bg-slate-200/80 text-slate-700 hover:bg-slate-200"
                    }`}
                  >
                    {m.id}
                  </button>
                );
              })}
            </div>
          )}
        </div>
      </div>

      {/* Quick System Health Cards */}
      <div className="grid grid-cols-1 gap-4 sm:grid-cols-2 lg:grid-cols-5">
        <StatusCard
          isDark={isDark}
          icon={Sparkles}
          title="Character Pack"
          status={activePack ? `${activePack.name} (${activePack.moods.length})` : "None"}
          ok={!!activePack}
          onClick={() => setActiveTab("avatar")}
        />
        <StatusCard
          isDark={isDark}
          icon={Brain}
          title="Brain (LLM)"
          status={
            brainReady
              ? `${config.brain.provider} • ${config.brain.model}`
              : `${config.brain.provider} • Key needed`
          }
          ok={brainReady}
          onClick={() => setActiveTab("brain")}
        />
        <StatusCard
          isDark={isDark}
          icon={Volume2}
          title="Voice Output (TTS)"
          status={ttsStatus ? ttsStatus.detail : config.voice.muted ? "Muted" : config.voice.tts_engine}
          ok={voiceReady}
          onClick={() => setActiveTab("voice")}
        />
        <StatusCard
          isDark={isDark}
          icon={Mic}
          title="Mic & Voice Input"
          status={sttStatus ? sttStatus.detail : `PTT (${config.voice.ptt_shortcut})`}
          ok={micReady}
          onClick={() => setActiveTab("voice")}
        />
        <StatusCard
          isDark={isDark}
          icon={ShieldCheck}
          title="Safety & OS Perms"
          status={
            osPerms?.needs_user_action
              ? "OS permission needed"
              : shortcutStatus && !shortcutStatus.kill_switch_registered
                ? `${config.safety.kill_switch_shortcut} (inactive)`
                : `${config.safety.kill_switch_shortcut} • Ready`
          }
          ok={
            !(osPerms?.needs_user_action ?? false) &&
            (shortcutStatus ? shortcutStatus.kill_switch_registered : true)
          }
          onClick={() => setActiveTab("safety")}
        />
      </div>
    </div>
  );
}

function StatusCard({
  isDark,
  icon: Icon,
  title,
  status,
  ok,
  onClick,
}: {
  isDark: boolean;
  icon: typeof Sparkles;
  title: string;
  status: string;
  ok: boolean;
  onClick: () => void;
}) {
  return (
    <button
      onClick={onClick}
      className={`flex flex-col gap-2 rounded-2xl border p-4 text-left transition hover:border-sky-500/40 ${
        isDark
          ? "border-slate-800/80 bg-slate-900/60"
          : "border-slate-200 bg-white"
      }`}
    >
      <div className="flex items-center justify-between">
        <Icon className="h-4 w-4 text-sky-400" />
        <CheckCircle2
          className={`h-4 w-4 ${ok ? "text-emerald-400" : "text-amber-400"}`}
        />
      </div>
      <div>
        <p className="text-xs font-medium text-slate-400">{title}</p>
        <p className="mt-0.5 truncate text-sm font-semibold">{status}</p>
      </div>
    </button>
  );
}
