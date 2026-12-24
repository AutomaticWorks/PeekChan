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
  saveConfig: (next: AppConfig) => Promise<void>;
  patchConfig: (updater: (prev: AppConfig) => AppConfig) => Promise<void>;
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
let configWriteSeq = 0;
let configDebounceTimer: number | null = null;
let pendingConfigToSave: AppConfig | null = null;

export const useDashboardStore = create<DashboardStore>((set, get) => ({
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
    set((s) => ({ toasts: [...s.toasts.slice(-3), { id, kind, text: trimmed, action }] }));
    window.setTimeout(() => {
      set((s) => ({ toasts: s.toasts.filter((t) => t.id !== id) }));
    }, durationMs);
  },

  dismissToast: (id) =>
    set((s) => ({ toasts: s.toasts.filter((t) => t.id !== id) })),

  bootstrap: async () => {
    set({ loading: true, bootstrapError: null });
    try {
      const [config, packs, activePack, overlayVisible] = await Promise.all([
        tauriClient.getConfig(),
        tauriClient.listCharacterPacks(),
        tauriClient.getActiveCharacterPack().catch(() => null),
        tauriClient.getOverlayVisibility().catch(() => false),
      ]);
      set({
        config,
        packs,
        activePack: activePack ?? packs[0] ?? null,
        overlayVisible,
        loading: false,
        bootstrapError: null,
      });
    } catch (err) {
      const msg = String(err);
      set({ loading: false, bootstrapError: msg });
      get().pushToast(`Failed to load PeekChan state: ${msg}`, "error");
    }
  },

  refreshPacks: async () => {
    try {
      const [packs, activePack] = await Promise.all([
        tauriClient.listCharacterPacks(),
        tauriClient.getActiveCharacterPack().catch(() => null),
      ]);
      set({ packs, activePack: activePack ?? packs[0] ?? null });
    } catch (err) {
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
    try {
      const saved = await tauriClient.updateConfig(next);
      if (seq === configWriteSeq) {
        set({ config: saved });
      }
    } catch (err) {
      get().pushToast(`Failed to save settings: ${String(err)}`, "error");
    }
  },

  patchConfig: async (updater) => {
    const prev = get().config;
    if (!prev) return;
    const next = updater(prev);
    set({ config: next });
    await get().saveConfig(next);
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
      void tauriClient
        .updateConfig(snapshot)
        .then((saved) => {
          if (seq === configWriteSeq) {
            set({ config: saved });
          }
        })
        .catch((err) => {
          get().pushToast(`Failed to save settings: ${String(err)}`, "error");
        });
    }, delayMs);
  },

  setConfigFromEvent: (cfg) => {
    // Avoid clobbering newer in-progress optimistic edits while a debounced write is pending
    if (pendingConfigToSave !== null) return;
    set({ config: cfg });
  },

  setActivePackFromEvent: (pack) =>
    set((s) => ({
      activePack: pack,
      packs: s.packs.map((p) => (p.id === pack.id ? pack : p)),
    })),

  setOverlayVisible: (visible) => set({ overlayVisible: visible }),

  setTtsDownloadProgress: (payload) =>
    set((s) => ({
      ttsDownloads: { ...s.ttsDownloads, [payload.model_id]: payload },
    })),
}));
