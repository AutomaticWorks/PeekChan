import { useEffect, useRef, useState } from "react";
import { useShallow } from "zustand/react/shallow";
import {
  CheckCircle2,
  ChevronDown,
  ChevronUp,
  Eye,
  EyeOff,
  KeyRound,
  Loader2,
  PlugZap,
  RefreshCw,
  ShieldCheck,
  SlidersHorizontal,
  Sparkles,
  Trash2,
  XCircle,
} from "lucide-react";
import { useDashboardStore } from "../../shared/store";
import { tauriClient } from "../../shared/tauriClient";
import type {
  ApiKeyStatus,
  ConnectionTestResult,
  LlmProviderKind,
  ModelInfo,
} from "../../shared/types";

const PROVIDER_DEFAULTS: Record<
  LlmProviderKind,
  {
    label: string;
    baseUrl: string;
    model: string;
    vision: boolean;
    local?: boolean;
    keyPlaceholder: string;
  }
> = {
  deepseek: {
    label: "DeepSeek API (Default)",
    baseUrl: "https://api.deepseek.com/v1",
    model: "deepseek-flash",
    vision: true,
    keyPlaceholder: "sk-...",
  },
  openrouter: {
    label: "OpenRouter",
    baseUrl: "https://openrouter.ai/api/v1",
    model: "deepseek/deepseek-chat",
    vision: true,
    keyPlaceholder: "sk-or-v1-...",
  },
  openai: {
    label: "OpenAI",
    baseUrl: "https://api.openai.com/v1",
    model: "gpt-4o-mini",
    vision: true,
    keyPlaceholder: "sk-proj-...",
  },
  anthropic: {
    label: "Anthropic (Native Messages API)",
    baseUrl: "https://api.anthropic.com/v1/messages",
    model: "claude-sonnet-4-5",
    vision: true,
    keyPlaceholder: "sk-ant-...",
  },
  gemini: {
    label: "Google Gemini (OpenAI-Compat)",
    baseUrl: "https://generativelanguage.googleapis.com/v1beta/openai",
    model: "gemini-2.5-flash",
    vision: true,
    keyPlaceholder: "AIza...",
  },
  ollama: {
    label: "Ollama (Local)",
    baseUrl: "http://localhost:11434/v1",
    model: "qwen2.5vl:7b",
    vision: true,
    local: true,
    keyPlaceholder: "Optional (not required for Ollama)",
  },
  lm_studio: {
    label: "LM Studio (Local)",
    baseUrl: "http://localhost:1234/v1",
    model: "local-model",
    vision: false,
    local: true,
    keyPlaceholder: "Optional (not required for LM Studio)",
  },
  llama_cpp: {
    label: "llama.cpp Server (Local)",
    baseUrl: "http://localhost:8080/v1",
    model: "local-model",
    vision: false,
    local: true,
    keyPlaceholder: "Optional API key if server requires auth",
  },
  custom: {
    label: "Custom OpenAI-Compatible",
    baseUrl: "http://localhost:8000/v1",
    model: "custom-model",
    vision: false,
    keyPlaceholder: "Optional Bearer token",
  },
};

const DEEPSEEK_QUICK_PRESETS = [
  { id: "deepseek-flash", label: "deepseek-flash", badge: "Vision · Fast", vision: true },
  { id: "deepseek-v4-pro", label: "deepseek-v4-pro", badge: "Flagship Reasoning", vision: false },
];

export function BrainSettings() {
  const { config, patchConfig, patchConfigDebounced, pushToast } = useDashboardStore(
    useShallow((s) => ({
      config: s.config,
      patchConfig: s.patchConfig,
      patchConfigDebounced: s.patchConfigDebounced,
      pushToast: s.pushToast,
    })),
  );
  const [keyStatus, setKeyStatus] = useState<ApiKeyStatus | null>(null);
  const [keyInput, setKeyInput] = useState("");
  const [showKey, setShowKey] = useState(false);
  const [savingKey, setSavingKey] = useState(false);

  const [models, setModels] = useState<ModelInfo[]>([]);
  const [loadingModels, setLoadingModels] = useState(false);
  const [testingConn, setTestingConn] = useState(false);
  const [testResult, setTestResult] = useState<ConnectionTestResult | null>(null);
  const [testError, setTestError] = useState<string | null>(null);
  const [showGenParams, setShowGenParams] = useState(false);
  const [maxTokensDraft, setMaxTokensDraft] = useState("");

  const mountedRef = useRef(true);
  const providerEpochRef = useRef(0);
  const modelsReqRef = useRef(0);
  const testReqRef = useRef(0);
  const keyReqRef = useRef(0);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  const provider = config?.brain.provider ?? "deepseek";

  useEffect(() => {
    providerEpochRef.current++;
    setKeyStatus(null);
    setModels([]);
    setTestResult(null);
    setTestError(null);
    setKeyInput("");
    setShowKey(false);
    setLoadingModels(false);
    setTestingConn(false);
    setSavingKey(false);

    let active = true;
    let updatedByEvent = false;
    void tauriClient
      .getProviderApiKeyStatus(provider)
      .then((status) => {
        if (active && !updatedByEvent) {
          setKeyStatus(status);
        }
      })
      .catch((err) => {
        console.error("Failed to check API key status:", err);
      });

    let unlisten: (() => void) | undefined;
    void tauriClient
      .onApiKeyUpdated((status) => {
        if (active && status.provider === provider) {
          updatedByEvent = true;
          setKeyStatus(status);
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
  }, [provider]);

  useEffect(() => {
    if (config) {
      setMaxTokensDraft(String(config.brain.max_tokens));
    }
  }, [config?.brain.max_tokens]);

  if (!config) return null;

  const presetMeta = PROVIDER_DEFAULTS[config.brain.provider];

  const handleSaveApiKey = async () => {
    const trimmed = keyInput.trim();
    if (!trimmed) return;
    const targetProvider = config.brain.provider;
    const epoch = providerEpochRef.current;
    const reqId = ++keyReqRef.current;
    setSavingKey(true);
    try {
      const status = await tauriClient.setProviderApiKey(targetProvider, trimmed);
      if (mountedRef.current && epoch === providerEpochRef.current && reqId === keyReqRef.current) {
        setKeyStatus(status);
        setKeyInput("");
        setShowKey(false);
      }
      pushToast(
        status.storage_backend === "keychain"
          ? "API key saved securely in OS Keychain"
          : "API key saved in local secrets store",
        "success",
      );
    } catch (err) {
      pushToast(`Failed to save API key: ${String(err)}`, "error");
    } finally {
      if (mountedRef.current && epoch === providerEpochRef.current && reqId === keyReqRef.current) {
        setSavingKey(false);
      }
    }
  };

  const handleDeleteApiKey = async () => {
    const targetProvider = config.brain.provider;
    const epoch = providerEpochRef.current;
    const reqId = ++keyReqRef.current;
    setSavingKey(true);
    try {
      const status = await tauriClient.deleteProviderApiKey(targetProvider);
      if (mountedRef.current && epoch === providerEpochRef.current && reqId === keyReqRef.current) {
        setKeyStatus(status);
      }
      pushToast("Stored API key cleared", "info");
    } catch (err) {
      pushToast(`Failed to delete API key: ${String(err)}`, "error");
    } finally {
      if (mountedRef.current && epoch === providerEpochRef.current && reqId === keyReqRef.current) {
        setSavingKey(false);
      }
    }
  };

  const handleFetchModels = async () => {
    const targetProvider = config.brain.provider;
    const targetBaseUrl = config.brain.base_url;
    const epoch = providerEpochRef.current;
    const reqId = ++modelsReqRef.current;
    setLoadingModels(true);
    setTestError(null);
    try {
      const discovered = await tauriClient.listLlmModels({
        providerOverride: targetProvider,
        baseUrlOverride: targetBaseUrl,
      });
      if (!mountedRef.current || epoch !== providerEpochRef.current || reqId !== modelsReqRef.current) {
        return;
      }
      setModels(discovered);
      const liveBrain = useDashboardStore.getState().config?.brain;
      const currentMatch = liveBrain ? discovered.find((m) => m.id === liveBrain.model) : undefined;
      if (
        liveBrain &&
        liveBrain.provider === targetProvider &&
        currentMatch &&
        currentMatch.supports_vision !== liveBrain.supports_vision
      ) {
        await patchConfig((c) => ({
          ...c,
          brain: { ...c.brain, supports_vision: currentMatch.supports_vision },
        }));
      }
      pushToast(`Discovered ${discovered.length} model${discovered.length === 1 ? "" : "s"}`, "success");
    } catch (err) {
      if (!mountedRef.current || epoch !== providerEpochRef.current || reqId !== modelsReqRef.current) {
        return;
      }
      const msg = String(err);
      setTestError(msg);
      pushToast(msg, "error");
    } finally {
      if (mountedRef.current && epoch === providerEpochRef.current && reqId === modelsReqRef.current) {
        setLoadingModels(false);
      }
    }
  };

  const handleTestConnection = async () => {
    const targetProvider = config.brain.provider;
    const targetBaseUrl = config.brain.base_url;
    const targetModel = config.brain.model;
    const epoch = providerEpochRef.current;
    const reqId = ++testReqRef.current;
    setTestingConn(true);
    setTestResult(null);
    setTestError(null);
    try {
      const res = await tauriClient.testLlmConnection({
        providerOverride: targetProvider,
        baseUrlOverride: targetBaseUrl,
        modelOverride: targetModel,
      });
      if (!mountedRef.current || epoch !== providerEpochRef.current || reqId !== testReqRef.current) {
        return;
      }
      setTestResult(res);
      pushToast(res.message, "success");
    } catch (err) {
      if (!mountedRef.current || epoch !== providerEpochRef.current || reqId !== testReqRef.current) {
        return;
      }
      const msg = String(err);
      setTestError(msg);
      pushToast(msg, "error");
    } finally {
      if (mountedRef.current && epoch === providerEpochRef.current && reqId === testReqRef.current) {
        setTestingConn(false);
      }
    }
  };

  const commitMaxTokens = (raw: string) => {
    const parsed = Number.parseInt(raw, 10);
    const clamped = Number.isFinite(parsed)
      ? Math.min(32768, Math.max(64, parsed))
      : config.brain.max_tokens;
    setMaxTokensDraft(String(clamped));
    if (clamped !== config.brain.max_tokens) {
      void patchConfig((c) => ({
        ...c,
        brain: { ...c.brain, max_tokens: clamped },
      }));
    }
  };

  return (
    <div className="space-y-5">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div>
          <h2 className="text-lg font-semibold tracking-tight text-ink">Brain (LLM)</h2>
          <p className="text-[13px] text-ink-secondary">
            Configure your cloud or local model provider and API key.
          </p>
        </div>

        <button
          type="button"
          onClick={() => void handleTestConnection()}
          disabled={testingConn}
          className="inline-flex items-center gap-1.5 rounded-lg bg-accent px-3.5 py-1.5 text-xs font-medium text-accent-fg shadow-[inset_0_1px_0_rgba(255,255,255,0.14)] transition hover:bg-accent-hover disabled:opacity-60"
        >
          {testingConn ? (
            <Loader2 className="h-3.5 w-3.5 animate-spin" />
          ) : (
            <PlugZap className="h-3.5 w-3.5" />
          )}
          <span>Test Connection</span>
        </button>
      </div>

      {/* Connection Test Result Banner */}
      {testResult && (
        <div className="flex items-center justify-between gap-3 rounded-lg border border-ok-border bg-ok-soft px-4 py-2.5 text-xs text-ok-text">
          <div className="flex items-center gap-2">
            <CheckCircle2 className="h-4 w-4 shrink-0" />
            <span>{testResult.message}</span>
          </div>
          <span className="shrink-0 font-mono text-[11px] opacity-80">
            {testResult.latency_ms} ms
          </span>
        </div>
      )}

      {testError && (
        <div className="flex items-start gap-2 rounded-lg border border-danger-border bg-danger-soft px-4 py-2.5 text-xs text-danger-text">
          <XCircle className="mt-0.5 h-4 w-4 shrink-0" />
          <span>{testError}</span>
        </div>
      )}

      {/* Provider & Base URL */}
      <div className="space-y-4 rounded-xl border border-line bg-surface p-5">
        <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
          <label className="block space-y-1.5">
            <span className="text-xs font-medium text-ink-secondary">Provider</span>
            <select
              value={config.brain.provider}
              onChange={(e) => {
                const nextProv = e.target.value as LlmProviderKind;
                const preset = PROVIDER_DEFAULTS[nextProv];
                void patchConfig((c) => ({
                  ...c,
                  brain: {
                    ...c.brain,
                    provider: nextProv,
                    base_url: preset.baseUrl,
                    model: preset.model,
                    supports_vision: preset.vision,
                  },
                }));
              }}
              className="w-full rounded-lg border border-line-strong bg-surface-subtle px-3 py-2 text-[13px] text-ink outline-none focus:border-accent"
            >
              {(Object.keys(PROVIDER_DEFAULTS) as LlmProviderKind[]).map((key) => (
                <option key={key} value={key} className="bg-surface text-ink">
                  {PROVIDER_DEFAULTS[key].label}
                </option>
              ))}
            </select>
          </label>

          <label className="block space-y-1.5">
            <span className="text-xs font-medium text-ink-secondary">Base URL</span>
            <input
              value={config.brain.base_url}
              onChange={(e) => {
                const nextUrl = e.target.value;
                patchConfigDebounced((c) => ({
                  ...c,
                  brain: { ...c.brain, base_url: nextUrl },
                }));
              }}
              className="w-full rounded-lg border border-line-strong bg-surface-subtle px-3 py-2 font-mono text-[13px] text-ink outline-none focus:border-accent"
            />
          </label>
        </div>

        {/* Secure OS Keychain API Key Card */}
        <div className="space-y-2.5 rounded-lg border border-line bg-surface-subtle p-3.5">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-2 text-xs font-semibold text-ink">
              <KeyRound className="h-3.5 w-3.5 text-ink-muted" />
              <span>API Key ({presetMeta.label})</span>
            </div>

            {keyStatus && (
              <span
                className={`inline-flex items-center gap-1 rounded border px-2 py-0.5 text-[11px] font-medium ${
                  keyStatus.has_key
                    ? "border-ok-border bg-ok-soft text-ok-text"
                    : !keyStatus.requires_api_key
                      ? "border-accent-border bg-accent-soft text-accent-text"
                      : "border-warn-border bg-warn-soft text-warn-text"
                }`}
              >
                <ShieldCheck className="h-3 w-3" />
                {keyStatus.has_key
                  ? `${keyStatus.masked_preview} (${
                      keyStatus.storage_backend === "keychain"
                        ? "OS Keychain"
                        : keyStatus.storage_backend === "env"
                          ? "Env Var"
                          : "Local Secrets"
                    })`
                  : !keyStatus.requires_api_key
                    ? "Local provider — no key required"
                    : "API key required"}
              </span>
            )}
          </div>

          <div className="flex items-center gap-2">
            <div className="relative flex-1">
              <input
                type={showKey ? "text" : "password"}
                value={keyInput}
                onChange={(e) => setKeyInput(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter") {
                    e.preventDefault();
                    void handleSaveApiKey();
                  }
                }}
                placeholder={
                  keyStatus?.has_key
                    ? "Enter a new key to replace stored key..."
                    : presetMeta.keyPlaceholder
                }
                className="w-full rounded-lg border border-line-strong bg-surface py-1.5 pr-9 pl-3 font-mono text-xs text-ink placeholder-ink-muted outline-none focus:border-accent"
              />
              <button
                type="button"
                onClick={() => setShowKey((v) => !v)}
                aria-label={showKey ? "Hide API key" : "Show API key"}
                className="absolute top-1/2 right-2.5 -translate-y-1/2 text-ink-muted hover:text-ink"
              >
                {showKey ? <EyeOff className="h-3.5 w-3.5" /> : <Eye className="h-3.5 w-3.5" />}
              </button>
            </div>

            <button
              type="button"
              onClick={() => void handleSaveApiKey()}
              disabled={savingKey || !keyInput.trim()}
              className="rounded-lg bg-accent px-3.5 py-1.5 text-xs font-medium text-accent-fg transition hover:bg-accent-hover disabled:opacity-40"
            >
              Save Key
            </button>

            {keyStatus?.has_key && keyStatus.storage_backend !== "env" && (
              <button
                type="button"
                onClick={() => void handleDeleteApiKey()}
                disabled={savingKey}
                title="Remove stored key"
                aria-label="Remove stored API key"
                className="rounded-lg border border-danger-border bg-danger-soft p-1.5 text-danger-text transition hover:bg-danger hover:text-accent-fg"
              >
                <Trash2 className="h-3.5 w-3.5" />
              </button>
            )}
          </div>
          <p className="text-[11px] text-ink-muted">
            Keys are stored in your OS Keychain (never saved inside{" "}
            <code className="font-mono text-ink-secondary">config.json</code>).
          </p>
        </div>

        {/* Model Selection & Discovery */}
        <div className="space-y-3">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <span className="text-xs font-medium text-ink-secondary">Model</span>

            <button
              type="button"
              onClick={() => void handleFetchModels()}
              disabled={loadingModels}
              className="inline-flex items-center gap-1.5 rounded-md border border-line-strong bg-surface-subtle px-2.5 py-1 text-xs font-medium text-ink-secondary transition hover:bg-surface-hover hover:text-ink"
            >
              <RefreshCw className={`h-3 w-3 ${loadingModels ? "animate-spin" : ""}`} />
              <span>
                {config.brain.provider === "ollama"
                  ? "Discover Ollama Models"
                  : "Fetch Models (/models)"}
              </span>
            </button>
          </div>

          {/* DeepSeek Quick Presets */}
          {config.brain.provider === "deepseek" && (
            <div className="flex flex-wrap gap-2">
              {DEEPSEEK_QUICK_PRESETS.map((p) => {
                const selected = config.brain.model === p.id;
                return (
                  <button
                    key={p.id}
                    type="button"
                    onClick={() =>
                      void patchConfig((c) => ({
                        ...c,
                        brain: {
                          ...c.brain,
                          model: p.id,
                          supports_vision: p.vision,
                        },
                      }))
                    }
                    className={`inline-flex items-center gap-1.5 rounded-lg border px-3 py-1.5 text-xs transition ${
                      selected
                        ? "border-accent-border bg-accent-soft text-accent-text"
                        : "border-line bg-surface-subtle text-ink-secondary hover:border-line-strong hover:text-ink"
                    }`}
                  >
                    <span className="font-mono font-medium">{p.label}</span>
                    <span className="rounded bg-surface px-1.5 py-0.5 text-[10px] text-ink-muted">
                      {p.badge}
                    </span>
                  </button>
                );
              })}
            </div>
          )}

          {/* Discovered Models Dropdown */}
          {models.length > 0 && (
            <select
              value={models.some((m) => m.id === config.brain.model) ? config.brain.model : ""}
              onChange={(e) => {
                const picked = models.find((m) => m.id === e.target.value);
                if (!picked) return;
                void patchConfig((c) => ({
                  ...c,
                  brain: {
                    ...c.brain,
                    model: picked.id,
                    supports_vision: picked.supports_vision,
                  },
                }));
              }}
              className="w-full rounded-lg border border-line-strong bg-surface-subtle px-3 py-2 text-xs text-ink outline-none focus:border-accent"
            >
              <option value="" disabled className="bg-surface text-ink-muted">
                Select from {models.length} discovered models...
              </option>
              {models.map((m) => (
                <option key={m.id} value={m.id} className="bg-surface text-ink">
                  {m.id}
                  {m.supports_vision ? " [Vision]" : ""}
                  {m.supports_reasoning ? " [Reasoning]" : ""}
                </option>
              ))}
            </select>
          )}

          {/* Direct Model ID Input + Vision Toggle */}
          <div className="flex flex-col gap-3 sm:flex-row sm:items-center">
            <input
              value={config.brain.model}
              onChange={(e) => {
                const nextModel = e.target.value;
                patchConfigDebounced((c) => ({
                  ...c,
                  brain: { ...c.brain, model: nextModel },
                }));
              }}
              placeholder="e.g. deepseek-flash"
              className="flex-1 rounded-lg border border-line-strong bg-surface-subtle px-3 py-2 font-mono text-[13px] text-ink placeholder-ink-muted outline-none focus:border-accent"
            />

            <label className="inline-flex cursor-pointer items-center gap-2 text-xs text-ink-secondary">
              <input
                type="checkbox"
                checked={config.brain.supports_vision}
                onChange={(e) =>
                  void patchConfig((c) => ({
                    ...c,
                    brain: { ...c.brain, supports_vision: e.target.checked },
                  }))
                }
                className="h-4 w-4 rounded accent-accent"
              />
              <span>Model supports Vision</span>
            </label>
          </div>
        </div>
      </div>

      {/* Collapsible Generation Parameters */}
      <div className="rounded-xl border border-line bg-surface">
        <button
          type="button"
          onClick={() => setShowGenParams((v) => !v)}
          className="flex w-full items-center justify-between gap-3 px-5 py-3.5 text-left transition hover:bg-surface-hover/40"
        >
          <div className="flex min-w-0 items-center gap-2.5">
            <SlidersHorizontal className="h-4 w-4 shrink-0 text-ink-muted" />
            <span className="text-xs font-semibold text-ink">Generation Parameters</span>
            <span className="truncate text-xs text-ink-muted">
              Temp {config.brain.temperature.toFixed(2)} &middot; {config.brain.max_tokens} max
              tokens &middot; Reasoning {config.brain.reasoning_effort ?? "off"}
            </span>
          </div>
          {showGenParams ? (
            <ChevronUp className="h-4 w-4 shrink-0 text-ink-muted" />
          ) : (
            <ChevronDown className="h-4 w-4 shrink-0 text-ink-muted" />
          )}
        </button>

        {showGenParams && (
          <div className="grid grid-cols-1 gap-4 border-t border-line p-5 sm:grid-cols-3">
            <div>
              <div className="flex items-center justify-between text-xs font-medium">
                <span className="text-ink-secondary">Temperature</span>
                <span className="font-mono text-ink">
                  {config.brain.temperature.toFixed(2)}
                </span>
              </div>
              <input
                type="range"
                min={0}
                max={1.5}
                step={0.05}
                value={config.brain.temperature}
                onChange={(e) => {
                  const temp = Number(e.target.value);
                  patchConfigDebounced((c) => ({
                    ...c,
                    brain: { ...c.brain, temperature: temp },
                  }));
                }}
                className="pc-range mt-3 w-full"
              />
            </div>

            <label className="block space-y-1.5">
              <span className="text-xs font-medium text-ink-secondary">Max Tokens</span>
              <input
                type="number"
                min={64}
                max={32768}
                value={maxTokensDraft}
                onChange={(e) => {
                  const raw = e.target.value;
                  setMaxTokensDraft(raw);
                  const parsed = Number.parseInt(raw, 10);
                  if (Number.isFinite(parsed) && parsed >= 64 && parsed <= 32768) {
                    patchConfigDebounced((c) => ({
                      ...c,
                      brain: { ...c.brain, max_tokens: parsed },
                    }));
                  }
                }}
                onBlur={() => commitMaxTokens(maxTokensDraft)}
                onKeyDown={(e) => {
                  if (e.key === "Enter") {
                    e.preventDefault();
                    commitMaxTokens(maxTokensDraft);
                  }
                }}
                className="w-full rounded-lg border border-line-strong bg-surface-subtle px-3 py-1.5 font-mono text-[13px] text-ink outline-none focus:border-accent"
              />
            </label>

            <label className="block space-y-1.5">
              <span className="flex items-center gap-1 text-xs font-medium text-ink-secondary">
                <Sparkles className="h-3 w-3 text-ink-muted" />
                <span>Reasoning Effort</span>
              </span>
              <select
                value={config.brain.reasoning_effort ?? "off"}
                onChange={(e) => {
                  const v = e.target.value;
                  void patchConfig((c) => ({
                    ...c,
                    brain: {
                      ...c.brain,
                      reasoning_effort: v === "off" ? null : v,
                    },
                  }));
                }}
                className="w-full rounded-lg border border-line-strong bg-surface-subtle px-3 py-1.5 text-[13px] text-ink outline-none focus:border-accent"
              >
                <option value="off" className="bg-surface text-ink">
                  Off (Default / Fast)
                </option>
                <option value="low" className="bg-surface text-ink">
                  Low
                </option>
                <option value="medium" className="bg-surface text-ink">
                  Medium
                </option>
                <option value="high" className="bg-surface text-ink">
                  High
                </option>
              </select>
            </label>
          </div>
        )}
      </div>
    </div>
  );
}
