import { useCallback, useEffect, useRef, useState } from "react";
import { motion, AnimatePresence } from "framer-motion";
import { useShallow } from "zustand/react/shallow";
import {
  AlertCircle,
  Brain,
  CheckCircle2,
  ChevronLeft,
  ChevronRight,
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
  DashboardTab,
  OsPermissionStatus,
  ShortcutRegistrationStatus,
  SttStatusInfo,
  TtsStatusInfo,
} from "../../shared/types";

export function HomePage() {
  const { config, activePack, overlayVisible, setActiveTab, patchConfig, pushToast } =
    useDashboardStore(
      useShallow((s) => ({
        config: s.config,
        activePack: s.activePack,
        overlayVisible: s.overlayVisible,
        setActiveTab: s.setActiveTab,
        patchConfig: s.patchConfig,
        pushToast: s.pushToast,
      })),
    );
  const [previewMoodId, setPreviewMoodId] = useState<string | null>(null);
  const [brainKeyStatus, setBrainKeyStatus] = useState<ApiKeyStatus | null>(null);
  const [ttsStatus, setTtsStatus] = useState<TtsStatusInfo | null>(null);
  const [sttStatus, setSttStatus] = useState<SttStatusInfo | null>(null);
  const [osPerms, setOsPerms] = useState<OsPermissionStatus | null>(null);
  const [shortcutStatus, setShortcutStatus] =
    useState<ShortcutRegistrationStatus | null>(null);
  const mountedRef = useRef(true);
  const ttsSeqRef = useRef(0);
  const sttSeqRef = useRef(0);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  const refreshTts = useCallback(() => {
    const seq = ++ttsSeqRef.current;
    void tauriClient
      .getTtsStatus()
      .then((st) => {
        if (mountedRef.current && seq === ttsSeqRef.current) {
          setTtsStatus(st);
        }
      })
      .catch(() => {});
  }, []);

  const refreshStt = useCallback(() => {
    const seq = ++sttSeqRef.current;
    void tauriClient
      .getSttStatus()
      .then((st) => {
        if (mountedRef.current && seq === sttSeqRef.current) {
          setSttStatus(st);
        }
      })
      .catch(() => {});
  }, []);

  const brainProvider = config?.brain.provider;
  useEffect(() => {
    setBrainKeyStatus(null);
    if (!brainProvider) return;
    let active = true;
    let updatedByEvent = false;
    void tauriClient
      .getProviderApiKeyStatus(brainProvider)
      .then((st) => {
        if (active && !updatedByEvent) setBrainKeyStatus(st);
      })
      .catch(() => {});

    let unlisten: (() => void) | undefined;
    void tauriClient
      .onApiKeyUpdated((st) => {
        if (active && st.provider === brainProvider) {
          updatedByEvent = true;
          setBrainKeyStatus(st);
        }
      })
      .then((fn) => {
        if (!active) {
          fn();
        } else {
          unlisten = fn;
        }
      })
      .catch(() => {});

    return () => {
      active = false;
      unlisten?.();
    };
  }, [brainProvider]);

  useEffect(() => {
    let active = true;
    let shortcutUpdatedByEvent = false;

    void tauriClient
      .getOsPermissions()
      .then((p) => {
        if (active) setOsPerms(p);
      })
      .catch(() => {});
    void tauriClient
      .getShortcutStatus()
      .then((st) => {
        if (active && !shortcutUpdatedByEvent) setShortcutStatus(st);
      })
      .catch(() => {});

    const unlisteners: Array<() => void> = [];
    void Promise.allSettled([
      tauriClient.onTtsModelsUpdated(refreshTts),
      tauriClient.onSttModelsUpdated(refreshStt),
      tauriClient.onShortcutsUpdated((st) => {
        refreshStt();
        if (active) {
          shortcutUpdatedByEvent = true;
          setShortcutStatus(st);
        }
      }),
    ]).then((results) => {
      const fns = results
        .filter((r): r is PromiseFulfilledResult<() => void> => r.status === "fulfilled")
        .map((r) => r.value);
      if (!active) {
        fns.forEach((fn) => fn());
      } else {
        unlisteners.push(...fns);
      }
    });

    return () => {
      active = false;
      unlisteners.forEach((fn) => fn());
    };
  }, [refreshTts, refreshStt]);

  useEffect(() => {
    refreshTts();
  }, [
    refreshTts,
    config?.voice.tts_engine,
    config?.voice.muted,
    config?.voice.local_model_id,
  ]);

  useEffect(() => {
    refreshStt();
  }, [
    refreshStt,
    config?.voice.stt_engine,
    config?.voice.stt_mode,
    config?.voice.stt_model_id,
    config?.voice.ptt_shortcut,
  ]);

  useEffect(() => {
    setPreviewMoodId(null);
  }, [activePack?.id]);

  if (!config) return null;
  const isDark = config.theme === "dark";
  const brainReady =
    brainKeyStatus === null ? true : !brainKeyStatus.requires_api_key || brainKeyStatus.has_key;
  const voiceReady = ttsStatus ? ttsStatus.ready : !config.voice.muted;
  const micReady = sttStatus ? sttStatus.ready : false;
  const safetyReady =
    !(osPerms?.needs_user_action ?? false) &&
    (shortcutStatus ? shortcutStatus.kill_switch_registered : true);

  const moods = activePack?.moods ?? [];
  const targetMoodId =
    previewMoodId && moods.some((m) => m.id === previewMoodId)
      ? previewMoodId
      : activePack?.default_mood;
  const selectedMoodIdx = Math.max(
    0,
    moods.findIndex((m) => m.id === targetMoodId),
  );
  const selectedMood = moods[selectedMoodIdx] ?? moods[0];

  const cycleMood = (delta: number) => {
    if (moods.length <= 1) return;
    const nextIdx = (selectedMoodIdx + delta + moods.length) % moods.length;
    setPreviewMoodId(moods[nextIdx].id);
  };

  // Single concise setup prompt when something genuinely needs action
  const setupPrompt: { message: string; actionLabel: string; tab: DashboardTab } | null =
    !brainReady
      ? {
          message: `Add a ${config.brain.provider} API key or switch to local Ollama to start chatting.`,
          actionLabel: "Setup Brain",
          tab: "brain",
        }
      : ttsStatus &&
          !ttsStatus.active_model_installed &&
          config.voice.tts_engine === "sherpa_onnx"
        ? {
            message: "Download a local voice model for offline speech, or keep chatting silently.",
            actionLabel: "Voice Setup",
            tab: "voice",
          }
        : osPerms?.needs_user_action
          ? {
              message: "Grant OS screen & accessibility permissions before enabling Computer Use.",
              actionLabel: "Permissions",
              tab: "safety",
            }
          : null;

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
    <div className="space-y-5">
      {/* Compact Setup Nudge (only shown until dismissed & when an action is helpful) */}
      {!config.onboarding_dismissed && setupPrompt && (
        <div
          className={`flex items-center justify-between gap-3 rounded-2xl border px-4 py-2.5 text-xs ${
            isDark
              ? "border-sky-500/25 bg-sky-500/10 text-slate-200"
              : "border-sky-200 bg-sky-50 text-slate-700"
          }`}
        >
          <div className="flex min-w-0 items-center gap-2.5">
            <Sparkles className="h-4 w-4 shrink-0 text-sky-400" />
            <p className="truncate">{setupPrompt.message}</p>
          </div>
          <div className="flex shrink-0 items-center gap-2">
            <button
              type="button"
              onClick={() => setActiveTab(setupPrompt.tab)}
              className={`rounded-lg px-2.5 py-1 text-xs font-semibold transition ${
                isDark
                  ? "bg-sky-500/20 text-sky-300 hover:bg-sky-500/30"
                  : "bg-sky-100 text-sky-700 hover:bg-sky-200/80"
              }`}
            >
              {setupPrompt.actionLabel}
            </button>
            <button
              type="button"
              onClick={() =>
                void patchConfig((c) => ({ ...c, onboarding_dismissed: true }))
              }
              aria-label="Dismiss setup tip"
              className={`rounded-lg p-1 transition ${
                isDark
                  ? "text-slate-400 hover:bg-slate-800 hover:text-slate-200"
                  : "text-slate-500 hover:bg-slate-200/70 hover:text-slate-800"
              }`}
            >
              <X className="h-3.5 w-3.5" />
            </button>
          </div>
        </div>
      )}

      {/* Hero Launch Card */}
      <div
        className={`grid grid-cols-1 gap-6 rounded-3xl border p-6 md:grid-cols-12 ${cardBg}`}
      >
        <div className="flex flex-col justify-between space-y-5 md:col-span-7">
          <div className="space-y-2">
            <p className="text-xs font-medium text-sky-400">
              {activePack
                ? `${activePack.name} • ${activePack.moods.length} expression${
                    activePack.moods.length === 1 ? "" : "s"
                  }`
                : "Desktop Companion"}
            </p>
            <h2 className="text-2xl font-bold tracking-tight">
              Summon PeekChan to your desktop
            </h2>
            <p className="text-sm leading-relaxed text-slate-400">
              Hides this window to the system tray and launches your draggable companion.
              Single-click her to chat or right-click to switch packs and return here.
            </p>
          </div>

          {/* Clean Segmented Mode Switch */}
          <div className="space-y-2">
            <div
              className={`inline-flex rounded-xl border p-1 ${
                isDark
                  ? "border-slate-800 bg-slate-950/60"
                  : "border-slate-200 bg-slate-100/80"
              }`}
            >
              <button
                type="button"
                onClick={() => void patchConfig((c) => ({ ...c, mode: "chat_only" }))}
                className={`inline-flex items-center gap-1.5 rounded-lg px-3 py-1.5 text-xs font-semibold transition ${
                  config.mode === "chat_only"
                    ? isDark
                      ? "bg-sky-500/20 text-sky-300 ring-1 ring-sky-400/30"
                      : "bg-white text-sky-700 shadow-xs ring-1 ring-slate-200"
                    : "text-slate-400 hover:text-slate-200"
                }`}
              >
                <MessageSquare className="h-3.5 w-3.5" />
                <span>Chat-Only</span>
              </button>

              <button
                type="button"
                onClick={() => void patchConfig((c) => ({ ...c, mode: "computer_use" }))}
                className={`inline-flex items-center gap-1.5 rounded-lg px-3 py-1.5 text-xs font-semibold transition ${
                  config.mode === "computer_use"
                    ? isDark
                      ? "bg-indigo-500/20 text-indigo-300 ring-1 ring-indigo-400/30"
                      : "bg-white text-indigo-700 shadow-xs ring-1 ring-slate-200"
                    : "text-slate-400 hover:text-slate-200"
                }`}
              >
                <Monitor className="h-3.5 w-3.5" />
                <span>Computer Use</span>
              </button>
            </div>
            <p className="text-xs text-slate-400">
              {config.mode === "chat_only"
                ? "Safe default — no mouse or keyboard control tools exposed."
                : "Sees your screen, inspects UI trees, and asks before risky actions."}
            </p>
          </div>

          {/* Launch Buttons */}
          <div className="flex flex-wrap items-center gap-2.5">
            <button
              type="button"
              onClick={handleStart}
              className="inline-flex items-center gap-2 rounded-2xl bg-gradient-to-r from-sky-500 via-blue-500 to-indigo-500 px-5 py-3 text-sm font-semibold text-white shadow-lg shadow-sky-500/20 transition hover:brightness-110 active:scale-[0.98]"
            >
              <Play className="h-4 w-4 fill-current" />
              <span>{overlayVisible ? "Show & Focus PeekChan" : "Start PeekChan"}</span>
            </button>

            {overlayVisible && (
              <button
                type="button"
                onClick={handleExitOverlay}
                className={`rounded-2xl border px-4 py-3 text-sm font-medium transition ${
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

        {/* Clean Live Avatar Preview */}
        <div
          className={`flex flex-col items-center justify-between rounded-2xl border p-4 md:col-span-5 ${
            isDark
              ? "border-slate-800/90 bg-slate-950/60"
              : "border-slate-200 bg-slate-50/70"
          }`}
        >
          <div className="relative my-2 flex h-48 w-full items-center justify-center">
            <div
              className={`pointer-events-none absolute h-32 w-32 rounded-full blur-2xl ${
                isDark ? "bg-sky-500/12" : "bg-sky-400/15"
              }`}
            />
            <AnimatePresence mode="wait">
              {selectedMood && (
                <motion.img
                  key={selectedMood.file_path}
                  src={toAssetUrl(selectedMood.file_path)}
                  alt={selectedMood.id}
                  initial={{ opacity: 0, scale: 0.94, y: 4 }}
                  animate={{ opacity: 1, scale: 1, y: [0, -3, 0] }}
                  exit={{ opacity: 0, scale: 0.96 }}
                  transition={{
                    opacity: { duration: 0.16 },
                    scale: { duration: 0.16 },
                    y: { duration: 3.6, repeat: Infinity, ease: "easeInOut" },
                  }}
                  style={{
                    transform: config.overlay.flip_horizontal ? "scaleX(-1)" : undefined,
                    opacity: config.overlay.opacity,
                  }}
                  className="relative max-h-44 max-w-44 object-contain drop-shadow-[0_12px_20px_rgba(14,165,233,0.18)]"
                />
              )}
            </AnimatePresence>
          </div>

          {/* Compact Mood Switcher (replaces noisy scrollable pill wall) */}
          {moods.length > 0 && (
            <div className="flex w-full items-center justify-between gap-1.5 pt-1">
              <button
                type="button"
                onClick={() => cycleMood(-1)}
                disabled={moods.length <= 1}
                aria-label="Previous mood"
                className={`rounded-lg p-1.5 transition disabled:opacity-30 ${
                  isDark
                    ? "text-slate-400 hover:bg-slate-800 hover:text-slate-200"
                    : "text-slate-500 hover:bg-slate-200/70 hover:text-slate-800"
                }`}
              >
                <ChevronLeft className="h-4 w-4" />
              </button>

              <select
                value={selectedMood?.id ?? ""}
                onChange={(e) => setPreviewMoodId(e.target.value)}
                aria-label="Preview mood"
                className={`min-w-0 flex-1 rounded-lg border px-2.5 py-1 text-center font-mono text-xs outline-none focus:border-sky-500 ${
                  isDark
                    ? "border-slate-800 bg-slate-900 text-sky-300"
                    : "border-slate-200 bg-white text-sky-700"
                }`}
              >
                {moods.map((m) => (
                  <option key={m.id} value={m.id}>
                    {m.id}
                  </option>
                ))}
              </select>

              <button
                type="button"
                onClick={() => cycleMood(1)}
                disabled={moods.length <= 1}
                aria-label="Next mood"
                className={`rounded-lg p-1.5 transition disabled:opacity-30 ${
                  isDark
                    ? "text-slate-400 hover:bg-slate-800 hover:text-slate-200"
                    : "text-slate-500 hover:bg-slate-200/70 hover:text-slate-800"
                }`}
              >
                <ChevronRight className="h-4 w-4" />
              </button>
            </div>
          )}
        </div>
      </div>

      {/* System Status Grid — spacious 2–3 column layout so values never get squished */}
      <div className="space-y-2.5">
        <h3 className="px-0.5 text-xs font-semibold tracking-wider text-slate-400 uppercase">
          System Status
        </h3>
        <div className="grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-3">
          <StatusCard
            isDark={isDark}
            icon={Sparkles}
            title="Character"
            status={activePack ? `${activePack.name} (${activePack.moods.length})` : "None"}
            ok={!!activePack}
            onClick={() => setActiveTab("avatar")}
          />
          <StatusCard
            isDark={isDark}
            icon={Brain}
            title="Brain"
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
            title="Voice Output"
            status={
              ttsStatus
                ? ttsStatus.detail
                : config.voice.muted
                  ? "Muted"
                  : config.voice.tts_engine
            }
            ok={voiceReady}
            onClick={() => setActiveTab("voice")}
          />
          <StatusCard
            isDark={isDark}
            icon={Mic}
            title="Voice Input"
            status={sttStatus ? sttStatus.detail : `PTT (${config.voice.ptt_shortcut})`}
            ok={micReady}
            onClick={() => setActiveTab("voice")}
          />
          <StatusCard
            isDark={isDark}
            icon={ShieldCheck}
            title="Safety & Hotkeys"
            status={
              osPerms?.needs_user_action
                ? "OS permission needed"
                : shortcutStatus && !shortcutStatus.kill_switch_registered
                  ? `${config.safety.kill_switch_shortcut} (inactive)`
                  : `${config.safety.kill_switch_shortcut} • Ready`
            }
            ok={safetyReady}
            onClick={() => setActiveTab("safety")}
          />
        </div>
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
      type="button"
      onClick={onClick}
      className={`flex items-center gap-3 rounded-2xl border px-4 py-3.5 text-left transition hover:border-sky-500/40 ${
        isDark
          ? "border-slate-800/80 bg-slate-900/60"
          : "border-slate-200 bg-white"
      }`}
    >
      <div
        className={`flex h-9 w-9 shrink-0 items-center justify-center rounded-xl ${
          isDark ? "bg-slate-800/80 text-sky-400" : "bg-sky-50 text-sky-600"
        }`}
      >
        <Icon className="h-4 w-4" />
      </div>
      <div className="min-w-0 flex-1">
        <div className="flex items-center justify-between gap-2">
          <p className="text-xs font-medium text-slate-400">{title}</p>
          {ok ? (
            <CheckCircle2 className="h-3.5 w-3.5 shrink-0 text-emerald-400" />
          ) : (
            <AlertCircle className="h-3.5 w-3.5 shrink-0 text-amber-400" />
          )}
        </div>
        <p className="mt-0.5 truncate text-xs font-semibold">{status}</p>
      </div>
    </button>
  );
}
