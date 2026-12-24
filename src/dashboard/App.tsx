import { lazy, Suspense, useEffect } from "react";
import { AnimatePresence, motion } from "framer-motion";
import { useShallow } from "zustand/react/shallow";
import {
  AlertTriangle,
  Brain,
  CheckCircle2,
  History,
  Home,
  Info,
  Mic,
  Moon,
  Play,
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
import type { DashboardTab } from "../shared/types";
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

  if (loading) {
    return (
      <div className="flex h-full items-center justify-center bg-slate-950 text-slate-200">
        <div className="flex flex-col items-center gap-3">
          <div className="h-10 w-10 animate-spin rounded-full border-2 border-sky-400 border-t-transparent" />
          <p className="text-sm text-slate-400">Waking up PeekChan...</p>
        </div>
      </div>
    );
  }

  if (!config) {
    return (
      <div className="flex h-full items-center justify-center bg-slate-950 p-6 text-slate-100">
        <div className="w-full max-w-md rounded-3xl border border-rose-500/30 bg-slate-900/80 p-6 text-center shadow-2xl">
          <AlertTriangle className="mx-auto h-8 w-8 text-rose-400" />
          <h2 className="mt-3 text-base font-bold">Could not load PeekChan configuration</h2>
          <p className="mt-1.5 text-xs text-slate-400">
            {bootstrapError || "The backend did not respond in time."}
          </p>
          <button
            type="button"
            onClick={() => void bootstrap()}
            className="mt-4 inline-flex items-center gap-2 rounded-xl bg-sky-500 px-4 py-2 text-xs font-semibold text-white hover:bg-sky-400"
          >
            <RotateCcw className="h-3.5 w-3.5" />
            <span>Retry Startup</span>
          </button>
        </div>
      </div>
    );
  }

  return (
    <div
      className={
        isDark
          ? "peekchan-backdrop-dark flex h-full bg-slate-950 text-slate-100"
          : "peekchan-backdrop-light flex h-full bg-slate-50 text-slate-900"
      }
    >
      {/* Sidebar Navigation */}
      <aside
        className={`flex w-56 shrink-0 flex-col border-r backdrop-blur-md ${
          isDark
            ? "border-slate-800/80 bg-slate-900/75"
            : "border-slate-200/90 bg-white/90"
        }`}
      >
        {/* Brand Header */}
        <div className="flex items-center gap-3 px-4 py-4">
          <div className="relative flex h-10 w-10 shrink-0 items-center justify-center overflow-hidden rounded-xl bg-gradient-to-br from-sky-500/20 via-indigo-500/15 to-pink-500/20 ring-1 ring-sky-400/25">
            {defaultMood ? (
              <img
                src={toAssetUrl(defaultMood.file_path)}
                alt="PeekChan"
                className="h-9 w-9 object-contain"
              />
            ) : (
              <Sparkles className="h-4 w-4 text-sky-400" />
            )}
          </div>
          <div className="min-w-0">
            <h1 className="truncate text-sm font-bold tracking-tight">PeekChan</h1>
            <p className={`truncate text-[11px] ${isDark ? "text-slate-400" : "text-slate-500"}`}>
              {config.mode === "computer_use" ? "Computer Use" : "Chat Only"}
            </p>
          </div>
        </div>

        {/* Navigation Links */}
        <nav className="flex-1 space-y-0.5 px-2.5 py-1.5" aria-label="Primary navigation">
          {NAV_ITEMS.map((item, idx) => {
            const Icon = item.icon;
            const active = activeTab === item.id;
            return (
              <button
                key={item.id}
                type="button"
                onClick={() => setActiveTab(item.id)}
                title={`${item.label} (Ctrl+${idx + 1})`}
                className={`flex w-full items-center gap-2.5 rounded-xl px-3 py-2 text-left text-[13px] font-medium transition-all ${
                  active
                    ? isDark
                      ? "bg-sky-500/15 text-sky-300 ring-1 ring-sky-400/25"
                      : "bg-sky-50 text-sky-700 ring-1 ring-sky-200"
                    : isDark
                      ? "text-slate-400 hover:bg-slate-800/70 hover:text-slate-100"
                      : "text-slate-600 hover:bg-slate-100 hover:text-slate-900"
                }`}
              >
                <Icon className="h-4 w-4 shrink-0" />
                <span className="truncate">{item.label}</span>
              </button>
            );
          })}
        </nav>

        {/* Bottom Quick Launch & Theme Toggle */}
        <div
          className={`space-y-2 border-t p-3 ${
            isDark ? "border-slate-800/80" : "border-slate-200"
          }`}
        >
          <button
            type="button"
            onClick={handleStartPeekChan}
            className="flex w-full items-center justify-center gap-2 rounded-xl bg-gradient-to-r from-sky-500 via-blue-500 to-indigo-500 px-3.5 py-2 text-[13px] font-semibold text-white shadow-md shadow-sky-500/20 transition hover:brightness-110 active:scale-[0.98]"
          >
            <Play className="h-3.5 w-3.5 fill-current" />
            <span>{overlayVisible ? "Focus PeekChan" : "Start PeekChan"}</span>
          </button>

          <div className="flex items-center justify-between px-1 pt-0.5">
            <span
              className={`text-[11px] ${
                isDark ? "text-slate-500" : "text-slate-400"
              }`}
            >
              v0.1.0
            </span>
            <button
              type="button"
              onClick={() =>
                void patchConfig((c) => ({
                  ...c,
                  theme: isDark ? "light" : "dark",
                }))
              }
              title={isDark ? "Switch to Light Mode" : "Switch to Dark Mode"}
              className={`inline-flex items-center gap-1.5 rounded-lg px-2 py-1 text-[11px] font-medium transition ${
                isDark
                  ? "text-slate-400 hover:bg-slate-800 hover:text-slate-200"
                  : "text-slate-600 hover:bg-slate-100 hover:text-slate-900"
              }`}
            >
              {isDark ? <Sun className="h-3.5 w-3.5" /> : <Moon className="h-3.5 w-3.5" />}
              <span>{isDark ? "Light" : "Dark"}</span>
            </button>
          </div>
        </div>
      </aside>

      {/* Main Content Area */}
      <main className="relative flex-1 overflow-y-auto">
        <div className="mx-auto max-w-4xl px-6 py-6">
          <AnimatePresence mode="wait">
            <motion.div
              key={activeTab}
              initial={{ opacity: 0, y: 6 }}
              animate={{ opacity: 1, y: 0 }}
              exit={{ opacity: 0, y: -4 }}
              transition={{ duration: 0.14, ease: "easeOut" }}
            >
              <Suspense
                fallback={
                  <div className="flex h-48 items-center justify-center text-xs text-slate-400">
                    <div className="h-5 w-5 animate-spin rounded-full border-2 border-sky-400 border-t-transparent" />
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
              return (
                <div
                  key={t.id}
                  role="status"
                  className={`flex items-start gap-2.5 rounded-2xl px-4 py-3 text-xs font-medium shadow-2xl backdrop-blur-md ${
                    t.kind === "error"
                      ? "border border-rose-400/40 bg-rose-600/95 text-white"
                      : t.kind === "warning"
                        ? "border border-amber-400/40 bg-amber-600/95 text-white"
                        : t.kind === "success"
                          ? "border border-emerald-400/40 bg-emerald-600/95 text-white"
                          : "border border-slate-700 bg-slate-900/95 text-slate-100"
                  }`}
                >
                  <Icon className="mt-0.5 h-4 w-4 shrink-0 opacity-90" />
                  <div className="min-w-0 flex-1 space-y-1.5">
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
                        className="inline-flex items-center rounded-lg bg-white/15 px-2.5 py-1 text-[11px] font-semibold text-white transition hover:bg-white/25"
                      >
                        {t.action.label}
                      </button>
                    )}
                  </div>
                  <button
                    type="button"
                    onClick={() => dismissToast(t.id)}
                    aria-label="Dismiss notification"
                    className="rounded-md p-0.5 opacity-75 transition hover:bg-white/10 hover:opacity-100"
                  >
                    <X className="h-3.5 w-3.5" />
                  </button>
                </div>
              );
            })}
          </div>
        )}
      </main>
    </div>
  );
}
