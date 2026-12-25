import { create } from "zustand";
import { tauriClient } from "./tauriClient";
import type {
  AppConfig,
  CharacterPack,
  DashboardTab,
  ModelDownloadProgressPayload,
} from "./types";

export interface ToastAction {
  label: string;
  tab?: DashboardTab;
}

export interface ToastMessage {
  id: number;
  kind: "info" | "success" | "warning" | "error";
  text: string;
  action?: ToastAction;
}

interface DashboardStore {
  config: AppConfig | null;
  packs: CharacterPack[];
  activePack: CharacterPack | null;
  activeTab: DashboardTab;
  overlayVisible: boolean;
  loading: boolean;
  bootstrapError: string | null;
  toasts: ToastMessage[];
  ttsDownloads: Record<string, ModelDownloadProgressPayload>;

  setActiveTab: (tab: DashboardTab) => void;
  pushToast: (
    text: string,
    kind?: ToastMessage["kind"],
    action?: ToastAction,
  ) => void;
  dismissToast: (id: number) => void;
  bootstrap: () => Promise<void>;
  refreshPacks: () => Promise<void>;
  saveConfig: (next: AppConfig) => Promise<boolean>;
  patchConfig: (updater: (prev: AppConfig) => AppConfig) => Promise<boolean>;
  patchConfigDebounced: (
    updater: (prev: AppConfig) => AppConfig,
    delayMs?: number,
  ) => void;
  setConfigFromEvent: (cfg: AppConfig) => void;
  setActivePackFromEvent: (pack: CharacterPack) => void;
  setOverlayVisible: (visible: boolean) => void;
  setTtsDownloadProgress: (payload: ModelDownloadProgressPayload) => void;
}

let toastSeq = 1;
const toastTimers = new Map<number, number>();
let bootstrapSeq = 0;
let packsRefreshSeq = 0;
let configWriteSeq = 0;
let inFlightConfigWrites = 0;
let configDebounceTimer: number | null = null;
let pendingConfigToSave: AppConfig | null = null;
let lastSyncedConfig: AppConfig | null = null;

function clearToastTimer(id: number) {
  const timer = toastTimers.get(id);
  if (timer !== undefined) {
    window.clearTimeout(timer);
    toastTimers.delete(id);
  }
}

export const useDashboardStore = create<DashboardStore>((set, get) => {
  const persistConfig = async (snapshot: AppConfig, seq: number): Promise<boolean> => {
    inFlightConfigWrites++;
    try {
      const saved = await tauriClient.updateConfig(snapshot);
      if (seq === configWriteSeq) {
        lastSyncedConfig = saved;
        set({ config: saved });
      }
      return true;
    } catch (err) {
      get().pushToast(`Failed to save settings: ${String(err)}`, "error");
      if (seq === configWriteSeq) {
        const fallback = lastSyncedConfig;
        try {
          const current = await tauriClient.getConfig();
          if (seq === configWriteSeq) {
            lastSyncedConfig = current;
            set({ config: current });
          }
        } catch {
          if (seq === configWriteSeq && fallback) {
            set({ config: fallback });
          }
        }
      }
      return false;
    } finally {
      inFlightConfigWrites = Math.max(0, inFlightConfigWrites - 1);
    }
  };

  return {
    config: null,
    packs: [],
    activePack: null,
    activeTab: "home",
    overlayVisible: false,
    loading: true,
    bootstrapError: null,
    toasts: [],
    ttsDownloads: {},

    setActiveTab: (tab) => set({ activeTab: tab }),

    pushToast: (text, kind = "info", action) => {
      const trimmed = text.trim();
      if (!trimmed) return;
      const existing = get().toasts;
      if (existing.some((t) => t.text === trimmed && t.kind === kind)) {
        return;
      }
      const id = toastSeq++;
      const durationMs = kind === "error" || kind === "warning" ? 6500 : 3600;
      set((s) => {
        const evicted = s.toasts.slice(0, Math.max(0, s.toasts.length - 3));
        evicted.forEach((t) => clearToastTimer(t.id));
        return { toasts: [...s.toasts.slice(-3), { id, kind, text: trimmed, action }] };
      });
      const timerId = window.setTimeout(() => {
        toastTimers.delete(id);
        set((s) => ({ toasts: s.toasts.filter((t) => t.id !== id) }));
      }, durationMs);
      toastTimers.set(id, timerId);
    },

    dismissToast: (id) => {
      clearToastTimer(id);
      set((s) => ({ toasts: s.toasts.filter((t) => t.id !== id) }));
    },

    bootstrap: async () => {
      const seq = ++bootstrapSeq;
      const packsSeq = ++packsRefreshSeq;
      set({ loading: true, bootstrapError: null });
      try {
        const [config, packs, activePack, overlayVisible] = await Promise.all([
          tauriClient.getConfig(),
          tauriClient.listCharacterPacks(),
          tauriClient.getActiveCharacterPack().catch(() => null),
          tauriClient.getOverlayVisibility().catch(() => false),
        ]);
        if (seq !== bootstrapSeq) return;
        if (pendingConfigToSave === null && inFlightConfigWrites === 0) {
          lastSyncedConfig = config;
        }
        set((s) => ({
          config:
            pendingConfigToSave === null && inFlightConfigWrites === 0
              ? config
              : s.config ?? config,
          packs: packsSeq === packsRefreshSeq ? packs : s.packs,
          activePack:
            packsSeq === packsRefreshSeq
              ? (activePack ?? packs[0] ?? null)
              : s.activePack,
          overlayVisible,
          loading: false,
          bootstrapError: null,
        }));
      } catch (err) {
        if (seq !== bootstrapSeq) return;
        const msg = String(err);
        set({ loading: false, bootstrapError: msg });
        get().pushToast(`Failed to load PeekChan state: ${msg}`, "error");
      }
    },

    refreshPacks: async () => {
      const seq = ++packsRefreshSeq;
      try {
        const [packs, activePack] = await Promise.all([
          tauriClient.listCharacterPacks(),
          tauriClient.getActiveCharacterPack().catch(() => null),
        ]);
        if (seq !== packsRefreshSeq) return;
        set({ packs, activePack: activePack ?? packs[0] ?? null });
      } catch (err) {
        if (seq !== packsRefreshSeq) return;
        get().pushToast(`Failed to reload character packs: ${String(err)}`, "error");
      }
    },

    saveConfig: async (next) => {
      if (configDebounceTimer !== null) {
        window.clearTimeout(configDebounceTimer);
        configDebounceTimer = null;
        pendingConfigToSave = null;
      }
      const seq = ++configWriteSeq;
      return persistConfig(next, seq);
    },

    patchConfig: async (updater) => {
      const prev = get().config;
      if (!prev) return false;
      const next = updater(prev);
      set({ config: next });
      return get().saveConfig(next);
    },

    patchConfigDebounced: (updater, delayMs = 240) => {
      const prev = get().config;
      if (!prev) return;
      const next = updater(prev);
      set({ config: next });
      pendingConfigToSave = next;
      const seq = ++configWriteSeq;
      if (configDebounceTimer !== null) {
        window.clearTimeout(configDebounceTimer);
      }
      configDebounceTimer = window.setTimeout(() => {
        configDebounceTimer = null;
        const snapshot = pendingConfigToSave;
        pendingConfigToSave = null;
        if (!snapshot) return;
        void persistConfig(snapshot, seq);
      }, delayMs);
    },

    setConfigFromEvent: (cfg) => {
      // Avoid clobbering newer in-progress optimistic edits while a debounced or in-flight write is pending
      if (pendingConfigToSave !== null || inFlightConfigWrites > 0) return;
      lastSyncedConfig = cfg;
      set({ config: cfg });
    },

    setActivePackFromEvent: (pack) =>
      set((s) => {
        const exists = s.packs.some((p) => p.id === pack.id);
        return {
          activePack: pack,
          packs: exists
            ? s.packs.map((p) => (p.id === pack.id ? pack : p))
            : [...s.packs, pack],
        };
      }),

    setOverlayVisible: (visible) => set({ overlayVisible: visible }),

    setTtsDownloadProgress: (payload) =>
      set((s) => ({
        ttsDownloads: { ...s.ttsDownloads, [payload.model_id]: payload },
      })),
  };
});
