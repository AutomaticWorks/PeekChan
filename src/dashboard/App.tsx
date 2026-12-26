import { lazy, Suspense, useEffect, useRef, useState } from "react";
import { AnimatePresence, motion } from "framer-motion";
import { useShallow } from "zustand/react/shallow";
import {
  AlertTriangle,
  ArrowUpCircle,
  Brain,
  CheckCircle2,
  History,
  Home,
  Info,
  Mic,
  Moon,
  Play,
  RefreshCw,
  RotateCcw,
  Shield,
  Sparkles,
  Sun,
  UserCircle2,
  X,
  XCircle,
} from "lucide-react";
import { useDashboardStore } from "../shared/store";
import { tauriClient, toAssetUrl } from "../shared/tauriClient";
import type { DashboardTab, UpdateCheckResult } from "../shared/types";
import { UpdateModal } from "./components/UpdateModal";
import { HomePage } from "./pages/HomePage";

// Code-split secondary dashboard tabs so startup loads only HomePage + core shell
const AvatarStudio = lazy(() =>
  import("./pages/AvatarStudio").then((m) => ({ default: m.AvatarStudio })),
);
const BrainSettings = lazy(() =>
  import("./pages/BrainSettings").then((m) => ({ default: m.BrainSettings })),
);
const VoiceSettings = lazy(() =>
  import("./pages/VoiceSettings").then((m) => ({ default: m.VoiceSettings })),
);
const PersonaSettings = lazy(() =>
  import("./pages/PersonaSettings").then((m) => ({ default: m.PersonaSettings })),
);
const SafetySettings = lazy(() =>
  import("./pages/SafetySettings").then((m) => ({ default: m.SafetySettings })),
);
const HistoryPage = lazy(() =>
  import("./pages/HistoryPage").then((m) => ({ default: m.HistoryPage })),
);

const NAV_ITEMS: { id: DashboardTab; label: string; icon: typeof Home }[] = [
  { id: "home", label: "Home", icon: Home },
  { id: "avatar", label: "Avatar", icon: Sparkles },
  { id: "brain", label: "Brain", icon: Brain },
  { id: "voice", label: "Voice", icon: Mic },
  { id: "persona", label: "Personality", icon: UserCircle2 },
  { id: "safety", label: "Computer Use", icon: Shield },
  { id: "history", label: "History", icon: History },
];

export function App() {
  const {
    config,
    activePack,
    activeTab,
    overlayVisible,
    loading,
    bootstrapError,
    toasts,
    setActiveTab,
    dismissToast,
    bootstrap,
    refreshPacks,
    patchConfig,
    setConfigFromEvent,
    setActivePackFromEvent,
    setOverlayVisible,
    setTtsDownloadProgress,
    pushToast,
  } = useDashboardStore(
    useShallow((s) => ({
      config: s.config,
      activePack: s.activePack,
      activeTab: s.activeTab,
      overlayVisible: s.overlayVisible,
      loading: s.loading,
      bootstrapError: s.bootstrapError,
      toasts: s.toasts,
      setActiveTab: s.setActiveTab,
      dismissToast: s.dismissToast,
      bootstrap: s.bootstrap,
      refreshPacks: s.refreshPacks,
      patchConfig: s.patchConfig,
      setConfigFromEvent: s.setConfigFromEvent,
      setActivePackFromEvent: s.setActivePackFromEvent,
      setOverlayVisible: s.setOverlayVisible,
      setTtsDownloadProgress: s.setTtsDownloadProgress,
      pushToast: s.pushToast,
    })),
  );

  const [appVersion, setAppVersion] = useState("0.1.0");
  const [checkingUpdates, setCheckingUpdates] = useState(false);
  const [availableUpdate, setAvailableUpdate] = useState<UpdateCheckResult | null>(null);
  const [updateModalOpen, setUpdateModalOpen] = useState(false);
  const mountedRef = useRef(true);

  useEffect(() => {
    mountedRef.current = true;
    void tauriClient
      .getAppVersion()
      .then((ver) => {
        if (mountedRef.current && ver) {
          setAppVersion(ver);
        }
      })
      .catch(() => {});
    return () => {
      mountedRef.current = false;
    };
  }, []);

  useEffect(() => {
    void bootstrap();
    let disposed = false;
    const unlisteners: Array<() => void> = [];

    void Promise.all([
      tauriClient.onConfigUpdated((cfg) => setConfigFromEvent(cfg)),
      tauriClient.onCharacterUpdated((pack) => setActivePackFromEvent(pack)),
      tauriClient.onCharacterListChanged(() => void refreshPacks()),
      tauriClient.onOverlayVisibility((vis) => setOverlayVisible(vis)),
      tauriClient.onNavigateTab((tab) => setActiveTab(tab)),
      tauriClient.onModelDownloadProgress((payload) => {
        setTtsDownloadProgress(payload);
        if (payload.status === "completed") {
          pushToast(`Model ready: ${payload.model_id}`, "success");
        } else if (payload.status === "error") {
          pushToast(`Download failed: ${payload.message}`, "error");
        }
      }),
      tauriClient.onTtsError((err) =>
        pushToast(`Voice output error: ${err}`, "warning", {
          label: "Voice Settings",
          tab: "voice",
        }),
      ),
      tauriClient.onSttError((err) =>
        pushToast(`Voice input error: ${err}`, "warning", {
          label: "Voice Settings",
          tab: "voice",
        }),
      ),
      tauriClient.onChatError((payload) => {
        const targetTab: DashboardTab | undefined =
          payload.suggested_tab ?? (payload.missing_api_key ? "brain" : undefined);
        const actionLabel =
          targetTab === "voice"
            ? "Voice Settings"
            : targetTab === "safety"
              ? "Safety Settings"
              : targetTab === "brain"
                ? "Brain Settings"
                : undefined;
        pushToast(
          payload.error,
          "error",
          targetTab && actionLabel ? { label: actionLabel, tab: targetTab } : undefined,
        );
      }),
      tauriClient.onEmergencyStop((msg) =>
        pushToast(`Emergency Stop: ${msg}`, "warning", {
          label: "Safety",
          tab: "safety",
        }),
      ),
      tauriClient.onShortcutsUpdated((st) => {
        if (st.kill_switch_error) {
          pushToast(
            `Kill-switch hotkey (${st.kill_switch_shortcut}) unavailable: ${st.kill_switch_error}`,
            "warning",
            { label: "Fix Hotkey", tab: "safety" },
          );
        } else if (st.ptt_error) {
          pushToast(
            `Push-to-Talk hotkey (${st.ptt_shortcut}) unavailable: ${st.ptt_error}`,
            "warning",
            { label: "Fix Hotkey", tab: "voice" },
          );
        } else if (st.quick_chat_error) {
          pushToast(
            `Quick-Chat hotkey (${st.quick_chat_shortcut}) unavailable: ${st.quick_chat_error}`,
            "warning",
            { label: "Fix Hotkey", tab: "home" },
          );
        }
      }),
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
  }, [
    bootstrap,
    pushToast,
    refreshPacks,
    setActivePackFromEvent,
    setActiveTab,
    setConfigFromEvent,
    setOverlayVisible,
    setTtsDownloadProgress,
  ]);

  const isDark = (config?.theme ?? "dark") === "dark";

  useEffect(() => {
    document.documentElement.classList.toggle("dark", isDark);
  }, [isDark]);

  // Quick keyboard navigation: Ctrl/Cmd + 1..7 switches dashboard tabs
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (!(e.ctrlKey || e.metaKey) || e.altKey || e.shiftKey) return;
      const idx = Number(e.key) - 1;
      if (idx >= 0 && idx < NAV_ITEMS.length) {
        const tag = (e.target as HTMLElement | null)?.tagName;
        if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return;
        e.preventDefault();
        setActiveTab(NAV_ITEMS[idx].id);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [setActiveTab]);

  const defaultMood =
    activePack?.moods.find((m) => m.id === activePack.default_mood) ?? activePack?.moods[0];

  const handleStartPeekChan = async () => {
    try {
      await tauriClient.startPeekChan();
    } catch (err) {
      pushToast(`Could not start PeekChan overlay: ${String(err)}`, "error");
    }
  };

  const handleCheckForUpdates = async () => {
    if (checkingUpdates) return;
    setCheckingUpdates(true);
    try {
      const result = await tauriClient.checkForUpdates();
      if (!mountedRef.current) return;
      if (result.current_version) {
        setAppVersion(result.current_version);
      }
      if (result.update_available) {
        setAvailableUpdate(result);
        setUpdateModalOpen(true);
      } else {
        setAvailableUpdate(null);
        pushToast(`PeekChan v${result.current_version} is up to date.`, "success");
      }
    } catch (err) {
      if (!mountedRef.current) return;
      pushToast(`Update check failed: ${String(err)}`, "error");
    } finally {
      if (mountedRef.current) {
        setCheckingUpdates(false);
      }
    }
  };

  if (loading) {
    return (
      <div className="flex h-full items-center justify-center bg-canvas text-ink">
        <div className="flex flex-col items-center gap-3">
          <div className="h-6 w-6 animate-spin rounded-full border-2 border-line-strong border-t-accent" />
          <p className="text-xs font-medium text-ink-muted">Waking up PeekChan...</p>
        </div>
      </div>
    );
  }

  if (!config) {
    return (
      <div className="flex h-full items-center justify-center bg-canvas p-6 text-ink">
        <div className="w-full max-w-md rounded-xl border border-line bg-surface p-6 text-center shadow-sm">
          <div className="mx-auto flex h-10 w-10 items-center justify-center rounded-lg border border-danger-border bg-danger-soft text-danger-text">
            <AlertTriangle className="h-5 w-5" />
          </div>
          <h2 className="mt-3 text-sm font-semibold text-ink">
            Could not load PeekChan configuration
          </h2>
          <p className="mt-1.5 text-xs text-ink-secondary">
            {bootstrapError || "The backend did not respond in time."}
          </p>
          <button
            type="button"
            onClick={() => void bootstrap()}
            className="mt-4 inline-flex items-center gap-2 rounded-lg bg-accent px-4 py-2 text-xs font-medium text-accent-fg transition hover:bg-accent-hover"
          >
            <RotateCcw className="h-3.5 w-3.5" />
            <span>Retry Startup</span>
          </button>
        </div>
      </div>
    );
  }

  return (
    <div className="flex h-full bg-canvas text-ink">
      {/* Sidebar Navigation */}
      <aside className="flex w-56 shrink-0 flex-col border-r border-line bg-sidebar">
        {/* Brand Header */}
        <div className="flex items-center gap-2.5 border-b border-line px-4 py-3.5">
          <div className="relative flex h-9 w-9 shrink-0 items-center justify-center overflow-hidden rounded-lg border border-line bg-surface">
            {defaultMood ? (
              <img
                src={toAssetUrl(defaultMood.file_path)}
                alt="PeekChan"
                className="h-8 w-8 object-contain"
              />
            ) : (
              <Sparkles className="h-4 w-4 text-accent-text" />
            )}
          </div>
          <div className="min-w-0 flex-1">
            <h1 className="truncate text-[13px] font-semibold tracking-tight text-ink">
              PeekChan
            </h1>
            <div className="mt-0.5 flex items-center gap-1.5">
              <span
                className={`h-1.5 w-1.5 shrink-0 rounded-full ${
                  overlayVisible ? "bg-ok" : "bg-ink-muted/50"
                }`}
              />
              <p className="truncate text-[11px] text-ink-muted">
                {config.mode === "computer_use" ? "Computer Use" : "Chat Only"}
              </p>
            </div>
          </div>
        </div>

        {/* Navigation Links */}
        <nav className="flex-1 space-y-0.5 px-2.5 py-3" aria-label="Primary navigation">
          {NAV_ITEMS.map((item, idx) => {
            const Icon = item.icon;
            const active = activeTab === item.id;
            return (
              <button
                key={item.id}
                type="button"
                onClick={() => setActiveTab(item.id)}
                title={`${item.label} (Ctrl+${idx + 1})`}
                className={`group relative flex w-full items-center gap-2.5 rounded-lg px-2.5 py-1.5 text-left text-[13px] transition-colors ${
                  active
                    ? "bg-surface font-medium text-ink shadow-[0_1px_2px_rgba(0,0,0,0.06)] ring-1 ring-line"
                    : "font-normal text-ink-secondary hover:bg-surface-hover/70 hover:text-ink"
                }`}
              >
                {active && (
                  <span
                    aria-hidden="true"
                    className="absolute top-1.5 bottom-1.5 left-0 w-[2.5px] rounded-r-full bg-accent"
                  />
                )}
                <Icon
                  className={`h-4 w-4 shrink-0 ${
                    active ? "text-accent-text" : "text-ink-muted group-hover:text-ink-secondary"
                  }`}
                />
                <span className="min-w-0 flex-1 truncate">{item.label}</span>
                <span className="font-mono text-[10px] text-ink-muted/60 opacity-0 transition-opacity group-hover:opacity-100">
                  {idx + 1}
                </span>
              </button>
            );
          })}
        </nav>

        {/* Bottom Quick Launch, Updates & Theme Toggle */}
        <div className="space-y-2 border-t border-line p-3">
          <button
            type="button"
            onClick={handleStartPeekChan}
            className="flex w-full items-center justify-center gap-2 rounded-lg bg-accent px-3.5 py-2 text-[13px] font-medium text-accent-fg shadow-[inset_0_1px_0_rgba(255,255,255,0.14)] transition hover:bg-accent-hover active:translate-y-[0.5px]"
          >
            <Play className="h-3.5 w-3.5 fill-current" />
            <span>{overlayVisible ? "Focus PeekChan" : "Start PeekChan"}</span>
          </button>

          {availableUpdate?.update_available ? (
            <div className="flex items-center gap-1.5">
              <button
                type="button"
                onClick={() => setUpdateModalOpen(true)}
                className="flex min-w-0 flex-1 items-center justify-center gap-1.5 rounded-lg border border-accent-border bg-accent-soft px-2.5 py-1.5 text-xs font-medium text-accent-text transition hover:bg-accent hover:text-accent-fg"
              >
                <ArrowUpCircle className="h-3.5 w-3.5 shrink-0" />
                <span className="truncate">Update v{availableUpdate.latest_version}</span>
              </button>
              <button
                type="button"
                onClick={() => void handleCheckForUpdates()}
                disabled={checkingUpdates}
                title="Re-check for updates"
                aria-label="Re-check for updates"
                className="flex shrink-0 items-center justify-center rounded-lg border border-line bg-surface p-1.5 text-ink-secondary transition hover:border-line-strong hover:bg-surface-hover hover:text-ink disabled:opacity-60"
              >
                <RefreshCw
                  className={`h-3.5 w-3.5 ${checkingUpdates ? "animate-spin text-accent-text" : ""}`}
                />
              </button>
            </div>
          ) : (
            <button
              type="button"
              onClick={() => void handleCheckForUpdates()}
              disabled={checkingUpdates}
              className="flex w-full items-center justify-center gap-1.5 rounded-lg border border-line bg-surface px-3 py-1.5 text-xs font-medium text-ink-secondary transition hover:border-line-strong hover:bg-surface-hover hover:text-ink disabled:opacity-60"
            >
              <RefreshCw
                className={`h-3.5 w-3.5 shrink-0 ${checkingUpdates ? "animate-spin text-accent-text" : ""}`}
              />
              <span>{checkingUpdates ? "Checking..." : "Check for Updates"}</span>
            </button>
          )}

          <div className="flex items-center justify-between px-0.5 pt-0.5">
            <span className="font-mono text-[11px] text-ink-muted">v{appVersion}</span>
            <button
              type="button"
              onClick={() =>
                void patchConfig((c) => ({
                  ...c,
                  theme: isDark ? "light" : "dark",
                }))
              }
              title={isDark ? "Switch to Washi Light Mode" : "Switch to Sumi Dark Mode"}
              className="inline-flex items-center gap-1.5 rounded-md border border-transparent px-2 py-1 text-[11px] font-medium text-ink-secondary transition hover:border-line hover:bg-surface hover:text-ink"
            >
              {isDark ? <Sun className="h-3.5 w-3.5" /> : <Moon className="h-3.5 w-3.5" />}
              <span>{isDark ? "Light" : "Dark"}</span>
            </button>
          </div>
        </div>
      </aside>

      {/* Main Content Area */}
      <main className="relative flex-1 overflow-y-auto bg-canvas">
        <div className="mx-auto max-w-4xl px-7 py-7">
          <AnimatePresence mode="wait">
            <motion.div
              key={activeTab}
              initial={{ opacity: 0, y: 4 }}
              animate={{ opacity: 1, y: 0 }}
              exit={{ opacity: 0, y: -3 }}
              transition={{ duration: 0.13, ease: "easeOut" }}
            >
              <Suspense
                fallback={
                  <div className="flex h-48 items-center justify-center">
                    <div className="h-5 w-5 animate-spin rounded-full border-2 border-line-strong border-t-accent" />
                  </div>
                }
              >
                {activeTab === "home" && <HomePage />}
                {activeTab === "avatar" && <AvatarStudio />}
                {activeTab === "brain" && <BrainSettings />}
                {activeTab === "voice" && <VoiceSettings />}
                {activeTab === "persona" && <PersonaSettings />}
                {activeTab === "safety" && <SafetySettings />}
                {activeTab === "history" && <HistoryPage />}
              </Suspense>
            </motion.div>
          </AnimatePresence>
        </div>

        {/* Floating Actionable Toasts */}
        {toasts.length > 0 && (
          <div className="fixed right-5 bottom-5 z-50 flex max-w-md flex-col gap-2">
            {toasts.map((t) => {
              const Icon =
                t.kind === "error"
                  ? XCircle
                  : t.kind === "warning"
                    ? AlertTriangle
                    : t.kind === "success"
                      ? CheckCircle2
                      : Info;
              const stripeClass =
                t.kind === "error"
                  ? "border-l-danger text-danger-text"
                  : t.kind === "warning"
                    ? "border-l-warn text-warn-text"
                    : t.kind === "success"
                      ? "border-l-ok text-ok-text"
                      : "border-l-accent text-accent-text";
              return (
                <div
                  key={t.id}
                  role="status"
                  className={`flex items-start gap-2.5 rounded-lg border border-line-strong border-l-[3px] bg-surface px-3.5 py-2.5 text-xs text-ink shadow-lg ${stripeClass}`}
                >
                  <Icon className="mt-0.5 h-4 w-4 shrink-0" />
                  <div className="min-w-0 flex-1 space-y-1.5 text-ink">
                    <p className="leading-snug break-words">{t.text}</p>
                    {t.action && (
                      <button
                        type="button"
                        onClick={() => {
                          if (t.action?.tab) {
                            setActiveTab(t.action.tab);
                          }
                          dismissToast(t.id);
                        }}
                        className="inline-flex items-center rounded-md border border-line-strong bg-surface-subtle px-2 py-0.5 text-[11px] font-medium text-ink transition hover:bg-surface-hover"
                      >
                        {t.action.label}
                      </button>
                    )}
                  </div>
                  <button
                    type="button"
                    onClick={() => dismissToast(t.id)}
                    aria-label="Dismiss notification"
                    className="rounded p-0.5 text-ink-muted transition hover:bg-surface-hover hover:text-ink"
                  >
                    <X className="h-3.5 w-3.5" />
                  </button>
                </div>
              );
            })}
          </div>
        )}
        {/* Update Available Prompt Modal */}
        {updateModalOpen && availableUpdate && (
          <UpdateModal
            update={availableUpdate}
            onLater={() => setUpdateModalOpen(false)}
            onCompleted={(outcome) => {
              setUpdateModalOpen(false);
              pushToast(outcome.message, "success");
            }}
            onToast={pushToast}
          />
        )}
      </main>
    </div>
  );
}
