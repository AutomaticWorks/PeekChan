import { useCallback, useEffect, useRef, useState } from "react";
import { motion, AnimatePresence } from "framer-motion";
import { useShallow } from "zustand/react/shallow";
import {
  AlertCircle,
  ArrowUpRight,
  Brain,
  CheckCircle2,
  ChevronLeft,
  ChevronRight,
  Keyboard,
  MessageSquare,
  Mic,
  Monitor,
  MousePointerClick,
  Play,
  Power,
  ShieldCheck,
  Sparkles,
  UserCircle2,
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
  const [autostartEnabled, setAutostartEnabled] = useState<boolean | null>(null);
  const [savingAutostart, setSavingAutostart] = useState(false);
  const [quickChatDraft, setQuickChatDraft] = useState("");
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
    void tauriClient
      .getAutostartEnabled()
      .then((enabled) => {
        if (active) setAutostartEnabled(enabled);
      })
      .catch(() => {
        if (active) setAutostartEnabled(false);
      });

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

  useEffect(() => {
    if (config) {
      setQuickChatDraft(config.overlay.quick_chat_shortcut);
    }
  }, [config?.overlay.quick_chat_shortcut]);

  if (!config) return null;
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

  const handleToggleAutostart = async (next: boolean) => {
    setSavingAutostart(true);
    try {
      const actual = await tauriClient.setAutostartEnabled(next);
      if (mountedRef.current) {
        setAutostartEnabled(actual);
      }
      pushToast(
        actual
          ? "PeekChan will launch automatically when you sign in"
          : "Disabled launch at login",
        "success",
      );
    } catch (err) {
      pushToast(`Could not update launch at login: ${String(err)}`, "error");
    } finally {
      if (mountedRef.current) {
        setSavingAutostart(false);
      }
    }
  };

  const handleSaveQuickChatShortcut = async (rawValue: string) => {
    const trimmed = rawValue.trim();
    setQuickChatDraft(trimmed);
    const saved = await patchConfig((c) => ({
      ...c,
      overlay: { ...c.overlay, quick_chat_shortcut: trimmed },
    }));
    if (saved) {
      pushToast(
        trimmed
          ? `Quick-Chat hotkey set to ${trimmed}`
          : "Quick-Chat global hotkey disabled",
        "success",
      );
    }
  };

  return (
    <div className="space-y-6">
      {/* Compact Setup Nudge (only shown until dismissed & when an action is helpful) */}
      {!config.onboarding_dismissed && setupPrompt && (
        <div className="flex items-center justify-between gap-3 rounded-lg border border-line-strong border-l-[3px] border-l-accent bg-surface px-4 py-2.5 text-xs">
          <div className="flex min-w-0 items-center gap-2.5">
            <span className="h-1.5 w-1.5 shrink-0 rounded-full bg-accent" />
            <p className="truncate text-ink">{setupPrompt.message}</p>
          </div>
          <div className="flex shrink-0 items-center gap-2">
            <button
              type="button"
              onClick={() => setActiveTab(setupPrompt.tab)}
              className="rounded-md border border-accent-border bg-accent-soft px-2.5 py-1 text-xs font-medium text-accent-text transition hover:bg-accent hover:text-accent-fg"
            >
              {setupPrompt.actionLabel}
            </button>
            <button
              type="button"
              onClick={() =>
                void patchConfig((c) => ({ ...c, onboarding_dismissed: true }))
              }
              aria-label="Dismiss setup tip"
              className="rounded-md p-1 text-ink-muted transition hover:bg-surface-hover hover:text-ink"
            >
              <X className="h-3.5 w-3.5" />
            </button>
          </div>
        </div>
      )}

      {/* Companion Studio Card */}
      <div className="grid grid-cols-1 gap-6 rounded-xl border border-line bg-surface p-6 md:grid-cols-12">
        <div className="flex flex-col justify-between space-y-6 md:col-span-7">
          <div className="space-y-2.5">
            <div className="flex items-center gap-2 text-xs font-medium text-ink-muted">
              <span className="text-accent-text">{activePack ? activePack.name : "Companion"}</span>
              {activePack && (
                <>
                  <span>&middot;</span>
                  <span>
                    {activePack.moods.length} expression
                    {activePack.moods.length === 1 ? "" : "s"}
                  </span>
                </>
              )}
              {overlayVisible && (
                <>
                  <span>&middot;</span>
                  <span className="inline-flex items-center gap-1 text-ok-text">
                    <span className="h-1.5 w-1.5 rounded-full bg-ok" />
                    On desktop
                  </span>
                </>
              )}
            </div>
            <h2 className="text-[22px] leading-tight font-semibold tracking-tight text-ink">
              Summon PeekChan to your desktop
            </h2>
            <p className="max-w-md text-[13px] leading-relaxed text-ink-secondary">
              Minimizes this studio to the system tray and floats your companion on screen.
              Click her to chat, or right-click to switch packs and return here.
            </p>
          </div>

          {/* Tactile Segmented Mode Switch */}
          <div className="space-y-2">
            <div className="inline-flex rounded-lg border border-line bg-surface-subtle p-0.5">
              <button
                type="button"
                onClick={() => void patchConfig((c) => ({ ...c, mode: "chat_only" }))}
                className={`inline-flex items-center gap-1.5 rounded-md px-3 py-1.5 text-xs font-medium transition ${
                  config.mode === "chat_only"
                    ? "bg-surface-active text-ink shadow-[0_1px_2px_rgba(0,0,0,0.08)] ring-1 ring-line"
                    : "text-ink-secondary hover:text-ink"
                }`}
              >
                <MessageSquare
                  className={`h-3.5 w-3.5 ${
                    config.mode === "chat_only" ? "text-accent-text" : "text-ink-muted"
                  }`}
                />
                <span>Chat-Only</span>
              </button>

              <button
                type="button"
                onClick={() => void patchConfig((c) => ({ ...c, mode: "computer_use" }))}
                className={`inline-flex items-center gap-1.5 rounded-md px-3 py-1.5 text-xs font-medium transition ${
                  config.mode === "computer_use"
                    ? "bg-surface-active text-ink shadow-[0_1px_2px_rgba(0,0,0,0.08)] ring-1 ring-line"
                    : "text-ink-secondary hover:text-ink"
                }`}
              >
                <Monitor
                  className={`h-3.5 w-3.5 ${
                    config.mode === "computer_use" ? "text-agent-text" : "text-ink-muted"
                  }`}
                />
                <span>Computer Use</span>
              </button>
            </div>
            <p className="text-xs text-ink-muted">
              {config.mode === "chat_only"
                ? "Safe default — no mouse or keyboard control tools exposed."
                : "Observes your screen, inspects UI trees, and asks before risky actions."}
            </p>
          </div>

          {/* Launch Buttons */}
          <div className="flex flex-wrap items-center gap-2.5 pt-1">
            <button
              type="button"
              onClick={handleStart}
              className="inline-flex items-center gap-2 rounded-lg bg-accent px-4 py-2.5 text-[13px] font-medium text-accent-fg shadow-[inset_0_1px_0_rgba(255,255,255,0.14)] transition hover:bg-accent-hover active:translate-y-[0.5px]"
            >
              <Play className="h-3.5 w-3.5 fill-current" />
              <span>{overlayVisible ? "Show & Focus PeekChan" : "Start PeekChan"}</span>
            </button>

            {overlayVisible && (
              <button
                type="button"
                onClick={handleExitOverlay}
                className="rounded-lg border border-line-strong bg-surface-subtle px-4 py-2.5 text-[13px] font-medium text-ink-secondary transition hover:bg-surface-hover hover:text-ink"
              >
                Hide Overlay
              </button>
            )}
          </div>
        </div>

        {/* Architectural Studio Mat Avatar Stage */}
        <div className="pc-studio-mat flex flex-col items-center justify-between rounded-lg border border-line p-3.5 md:col-span-5">
          <div className="flex w-full items-center justify-between text-[11px] text-ink-muted">
            <span className="font-medium">Stage Preview</span>
            {moods.length > 0 && (
              <span className="font-mono">
                {selectedMoodIdx + 1} / {moods.length}
              </span>
            )}
          </div>

          <div className="relative my-3 flex h-44 w-full items-end justify-center">
            {/* Grounded physical contact shadow (no neon glow) */}
            <div
              aria-hidden="true"
              className="pointer-events-none absolute bottom-1 h-2.5 w-24 rounded-full bg-black/15 blur-[5px] dark:bg-black/45"
            />
            <AnimatePresence mode="wait">
              {selectedMood && (
                <motion.img
                  key={selectedMood.file_path}
                  src={toAssetUrl(selectedMood.file_path)}
                  alt={selectedMood.id}
                  initial={{ opacity: 0, scale: 0.96, y: 3 }}
                  animate={{ opacity: 1, scale: 1, y: [0, -2.5, 0] }}
                  exit={{ opacity: 0, scale: 0.97 }}
                  transition={{
                    opacity: { duration: 0.14 },
                    scale: { duration: 0.14 },
                    y: { duration: 3.8, repeat: Infinity, ease: "easeInOut" },
                  }}
                  style={{
                    transform: config.overlay.flip_horizontal ? "scaleX(-1)" : undefined,
                    opacity: config.overlay.opacity,
                  }}
                  className="relative max-h-40 max-w-40 object-contain drop-shadow-[0_6px_10px_rgba(0,0,0,0.18)]"
                />
              )}
            </AnimatePresence>
          </div>

          {/* Clean Mood Switcher Plate */}
          {moods.length > 0 && (
            <div className="flex w-full items-center gap-1 rounded-md border border-line bg-surface p-1">
              <button
                type="button"
                onClick={() => cycleMood(-1)}
                disabled={moods.length <= 1}
                aria-label="Previous mood"
                className="rounded p-1 text-ink-muted transition hover:bg-surface-hover hover:text-ink disabled:opacity-30"
              >
                <ChevronLeft className="h-3.5 w-3.5" />
              </button>

              <select
                value={selectedMood?.id ?? ""}
                onChange={(e) => setPreviewMoodId(e.target.value)}
                aria-label="Preview mood"
                className="min-w-0 flex-1 bg-transparent px-1.5 py-0.5 text-center font-mono text-xs font-medium text-ink outline-none"
              >
                {moods.map((m) => (
                  <option key={m.id} value={m.id} className="bg-surface text-ink">
                    {m.id}
                  </option>
                ))}
              </select>

              <button
                type="button"
                onClick={() => cycleMood(1)}
                disabled={moods.length <= 1}
                aria-label="Next mood"
                className="rounded p-1 text-ink-muted transition hover:bg-surface-hover hover:text-ink disabled:opacity-30"
              >
                <ChevronRight className="h-3.5 w-3.5" />
              </button>
            </div>
          )}
        </div>
      </div>

      {/* System Status Grid */}
      <div className="space-y-3">
        <div className="flex items-center justify-between px-0.5">
          <h3 className="text-xs font-medium text-ink-muted">System Readiness</h3>
          <span className="text-[11px] text-ink-muted">
            Click any module to configure
          </span>
        </div>
        <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2 lg:grid-cols-3">
          <StatusCard
            icon={Sparkles}
            title="Character"
            status={activePack ? `${activePack.name} (${activePack.moods.length})` : "None"}
            ok={!!activePack}
            onClick={() => setActiveTab("avatar")}
          />
          <StatusCard
            icon={Brain}
            title="Brain"
            status={
              brainReady
                ? `${config.brain.provider} · ${config.brain.model}`
                : `${config.brain.provider} · Key needed`
            }
            ok={brainReady}
            onClick={() => setActiveTab("brain")}
          />
          <StatusCard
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
            icon={Mic}
            title="Voice Input"
            status={sttStatus ? sttStatus.detail : `PTT (${config.voice.ptt_shortcut})`}
            ok={micReady}
            onClick={() => setActiveTab("voice")}
          />
          <StatusCard
            icon={ShieldCheck}
            title="Safety & Hotkeys"
            status={
              osPerms?.needs_user_action
                ? "OS permission needed"
                : shortcutStatus && !shortcutStatus.kill_switch_registered
                  ? `${config.safety.kill_switch_shortcut} (inactive)`
                  : `${config.safety.kill_switch_shortcut} · Ready`
            }
            ok={safetyReady}
            onClick={() => setActiveTab("safety")}
          />
          <StatusCard
            icon={UserCircle2}
            title="Personality"
            status={`${config.persona.preset_id} · ${
              config.persona.language_preference === "auto"
                ? "Auto lang"
                : config.persona.language_preference.toUpperCase()
            }`}
            ok={Boolean(config.persona.system_prompt.trim())}
            onClick={() => setActiveTab("persona")}
          />
        </div>
      </div>

      {/* Desktop & Startup Behavior */}
      <div className="space-y-4 rounded-xl border border-line bg-surface p-5">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div>
            <h3 className="text-[13px] font-semibold text-ink">Desktop &amp; Startup</h3>
            <p className="text-xs text-ink-secondary">
              Daily-driver controls for transparent overlay hit-testing, quick-chat summon, and login startup.
            </p>
          </div>
          {shortcutStatus && config.overlay.quick_chat_shortcut && (
            <span
              className={`rounded border px-2 py-0.5 font-mono text-[11px] font-medium ${
                shortcutStatus.quick_chat_registered
                  ? "border-ok-border bg-ok-soft text-ok-text"
                  : "border-warn-border bg-warn-soft text-warn-text"
              }`}
            >
              {shortcutStatus.quick_chat_registered
                ? `Quick Chat: ${shortcutStatus.quick_chat_shortcut}`
                : shortcutStatus.quick_chat_error ?? "Hotkey inactive"}
            </span>
          )}
        </div>

        <div className="grid grid-cols-1 gap-3 md:grid-cols-3">
          <label className="flex cursor-pointer items-start justify-between gap-3 rounded-lg border border-line bg-surface-subtle p-3.5 transition hover:border-line-strong">
            <div className="space-y-1">
              <div className="flex items-center gap-1.5 text-xs font-semibold text-ink">
                <MousePointerClick className="h-3.5 w-3.5 text-accent-text" />
                <span>Click-Through Empty Area</span>
              </div>
              <p className="text-[11px] leading-relaxed text-ink-muted">
                Pass clicks through empty transparent overlay space to apps behind PeekChan.
              </p>
            </div>
            <input
              type="checkbox"
              checked={config.overlay.click_through_empty}
              onChange={(e) =>
                void patchConfig((c) => ({
                  ...c,
                  overlay: { ...c.overlay, click_through_empty: e.target.checked },
                }))
              }
              className="mt-0.5 h-4 w-4 shrink-0 accent-accent"
            />
          </label>

          <label className="flex cursor-pointer items-start justify-between gap-3 rounded-lg border border-line bg-surface-subtle p-3.5 transition hover:border-line-strong">
            <div className="space-y-1">
              <div className="flex items-center gap-1.5 text-xs font-semibold text-ink">
                <Power className="h-3.5 w-3.5 text-accent-text" />
                <span>Launch at Login</span>
              </div>
              <p className="text-[11px] leading-relaxed text-ink-muted">
                Start PeekChan automatically when you sign into your computer.
              </p>
            </div>
            <input
              type="checkbox"
              disabled={savingAutostart || autostartEnabled === null}
              checked={autostartEnabled ?? false}
              onChange={(e) => void handleToggleAutostart(e.target.checked)}
              className="mt-0.5 h-4 w-4 shrink-0 accent-accent disabled:opacity-50"
            />
          </label>

          <label className="flex cursor-pointer items-start justify-between gap-3 rounded-lg border border-line bg-surface-subtle p-3.5 transition hover:border-line-strong">
            <div className="space-y-1">
              <div className="flex items-center gap-1.5 text-xs font-semibold text-ink">
                <Sparkles className="h-3.5 w-3.5 text-accent-text" />
                <span>Start Directly in Overlay</span>
              </div>
              <p className="text-[11px] leading-relaxed text-ink-muted">
                Summon the floating avatar immediately on launch and minimize setup to the tray.
              </p>
            </div>
            <input
              type="checkbox"
              checked={config.overlay.start_in_overlay}
              onChange={(e) =>
                void patchConfig((c) => ({
                  ...c,
                  overlay: { ...c.overlay, start_in_overlay: e.target.checked },
                }))
              }
              className="mt-0.5 h-4 w-4 shrink-0 accent-accent"
            />
          </label>
        </div>

        {/* Global Quick-Chat Hotkey Bar */}
        <div className="flex flex-col gap-2.5 rounded-lg border border-line bg-surface-subtle p-3.5 sm:flex-row sm:items-center sm:justify-between">
          <div className="min-w-0 space-y-0.5">
            <div className="flex items-center gap-1.5 text-xs font-semibold text-ink">
              <Keyboard className="h-3.5 w-3.5 text-ink-muted" />
              <span>Quick-Chat Summon Hotkey</span>
            </div>
            <p className="text-[11px] text-ink-muted">
              Summons PeekChan and focuses the chat input from any app. Leave blank to disable.
            </p>
          </div>

          <div className="flex flex-wrap items-center gap-1.5">
            <input
              type="text"
              value={quickChatDraft}
              onChange={(e) => setQuickChatDraft(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter") {
                  e.preventDefault();
                  void handleSaveQuickChatShortcut(quickChatDraft);
                }
              }}
              placeholder="Alt+Shift+Space"
              aria-label="Quick-Chat global shortcut"
              className="w-40 rounded-lg border border-line-strong bg-surface px-2.5 py-1.5 font-mono text-xs text-ink outline-none focus:border-accent"
            />
            <button
              type="button"
              onClick={() => void handleSaveQuickChatShortcut(quickChatDraft)}
              className="rounded-lg bg-accent px-3 py-1.5 text-xs font-medium text-accent-fg transition hover:bg-accent-hover"
            >
              Apply
            </button>
            {[
              { label: "Alt+Shift+Space", value: "Alt+Shift+Space" },
              { label: "Ctrl+Shift+K", value: "Ctrl+Shift+K" },
              { label: "Off", value: "" },
            ].map((preset) => (
              <button
                key={preset.label}
                type="button"
                onClick={() => void handleSaveQuickChatShortcut(preset.value)}
                className={`rounded-md border px-2 py-1 font-mono text-[10px] transition ${
                  config.overlay.quick_chat_shortcut === preset.value
                    ? "border-accent-border bg-accent-soft text-accent-text"
                    : "border-line bg-surface text-ink-muted hover:text-ink"
                }`}
              >
                {preset.label}
              </button>
            ))}
          </div>
        </div>
      </div>
    </div>
  );
}

function StatusCard({
  icon: Icon,
  title,
  status,
  ok,
  onClick,
}: {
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
      className="group flex items-center gap-3 rounded-xl border border-line bg-surface px-3.5 py-3 text-left transition hover:border-line-strong hover:bg-surface-hover/40"
    >
      <div className="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg border border-line bg-surface-subtle text-ink-secondary transition group-hover:text-ink">
        <Icon className="h-4 w-4" />
      </div>
      <div className="min-w-0 flex-1">
        <div className="flex items-center justify-between gap-2">
          <p className="text-[11px] font-medium text-ink-muted">{title}</p>
          <div className="flex items-center gap-1">
            {ok ? (
              <CheckCircle2 className="h-3.5 w-3.5 shrink-0 text-ok-text" />
            ) : (
              <AlertCircle className="h-3.5 w-3.5 shrink-0 text-warn-text" />
            )}
            <ArrowUpRight className="h-3 w-3 text-ink-muted opacity-0 transition-opacity group-hover:opacity-100" />
          </div>
        </div>
        <p className="mt-0.5 truncate text-xs font-medium text-ink">{status}</p>
      </div>
    </button>
  );
}
