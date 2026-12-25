import { useCallback, useEffect, useRef, useState } from "react";
import { useShallow } from "zustand/react/shallow";
import {
  CheckCircle2,
  Eye,
  ExternalLink,
  Hand,
  Loader2,
  Monitor,
  OctagonX,
  Plus,
  RefreshCw,
  ShieldAlert,
  ShieldCheck,
  Terminal,
  X,
} from "lucide-react";
import { useDashboardStore } from "../../shared/store";
import { tauriClient } from "../../shared/tauriClient";
import type {
  DesktopObservationTestResult,
  OsPermissionStatus,
  SafetyConfirmationTier,
  ShortcutRegistrationStatus,
} from "../../shared/types";

export function SafetySettings() {
  const { config, patchConfig, pushToast } = useDashboardStore(
    useShallow((s) => ({
      config: s.config,
      patchConfig: s.patchConfig,
      pushToast: s.pushToast,
    })),
  );
  const [permissions, setPermissions] = useState<OsPermissionStatus | null>(null);
  const [shortcutStatus, setShortcutStatus] =
    useState<ShortcutRegistrationStatus | null>(null);
  const [killDraft, setKillDraft] = useState("");
  const [maxStepsDraft, setMaxStepsDraft] = useState("");
  const [newAllowedPrefix, setNewAllowedPrefix] = useState("");
  const [newBlockedPattern, setNewBlockedPattern] = useState("");
  const [reregistering, setReregistering] = useState(false);
  const [testingVision, setTestingVision] = useState(false);
  const [observationResult, setObservationResult] =
    useState<DesktopObservationTestResult | null>(null);

  const mountedRef = useRef(true);
  const diagSeqRef = useRef(0);
  const shortcutSeqRef = useRef(0);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  const refreshDiagnostics = useCallback(async () => {
    const diagSeq = ++diagSeqRef.current;
    const shortcutSeq = ++shortcutSeqRef.current;
    try {
      const [perms, shortcuts] = await Promise.all([
        tauriClient.getOsPermissions(),
        tauriClient.getShortcutStatus(),
      ]);
      if (mountedRef.current && diagSeq === diagSeqRef.current) {
        setPermissions(perms);
      }
      if (mountedRef.current && shortcutSeq === shortcutSeqRef.current) {
        setShortcutStatus(shortcuts);
      }
    } catch {
      // Best-effort diagnostics
    }
  }, []);

  useEffect(() => {
    void refreshDiagnostics();
    let disposed = false;
    let unlisten: (() => void) | undefined;
    void tauriClient
      .onShortcutsUpdated((st) => {
        if (!disposed) {
          shortcutSeqRef.current++;
          setShortcutStatus(st);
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
  }, [refreshDiagnostics]);

  useEffect(() => {
    if (config) {
      setKillDraft(config.safety.kill_switch_shortcut);
    }
  }, [config?.safety.kill_switch_shortcut]);

  useEffect(() => {
    if (config) {
      setMaxStepsDraft(String(config.safety.max_agent_steps));
    }
  }, [config?.safety.max_agent_steps]);

  if (!config) return null;
  const isDark = config.theme === "dark";
  const cardBg = isDark
    ? "border-slate-800/80 bg-slate-900/60"
    : "border-slate-200 bg-white";
  const subCardBg = isDark
    ? "border-slate-800 bg-slate-950/60"
    : "border-slate-200 bg-slate-50";
  const inputBg = isDark
    ? "border-slate-700 bg-slate-950 text-slate-100"
    : "border-slate-300 bg-slate-50 text-slate-900";

  const handleSaveKillSwitch = async () => {
    const trimmed = killDraft.trim();
    if (!trimmed) {
      pushToast("Kill-switch shortcut cannot be empty", "error");
      return;
    }
    await patchConfig((c) => ({
      ...c,
      safety: { ...c.safety, kill_switch_shortcut: trimmed },
    }));
    pushToast(`Saved kill-switch shortcut: ${trimmed}`, "success");
  };

  const commitMaxAgentSteps = (raw: string) => {
    const parsed = Number.parseInt(raw, 10);
    const clamped = Number.isFinite(parsed)
      ? Math.min(50, Math.max(1, parsed))
      : config.safety.max_agent_steps;
    setMaxStepsDraft(String(clamped));
    if (clamped !== config.safety.max_agent_steps) {
      void patchConfig((c) => ({
        ...c,
        safety: { ...c.safety, max_agent_steps: clamped },
      }));
    }
  };

  const handleReregisterShortcuts = async () => {
    setReregistering(true);
    try {
      const st = await tauriClient.reregisterGlobalShortcuts();
      shortcutSeqRef.current++;
      if (mountedRef.current) {
        setShortcutStatus(st);
      }
      if (st.kill_switch_registered) {
        pushToast(`Kill-switch registered (${st.kill_switch_shortcut})`, "success");
      } else if (st.kill_switch_error) {
        pushToast(st.kill_switch_error, "error");
      }
    } catch (err) {
      pushToast(`Failed to register shortcuts: ${String(err)}`, "error");
    } finally {
      if (mountedRef.current) {
        setReregistering(false);
      }
    }
  };

  const handleTestObservation = async () => {
    setTestingVision(true);
    try {
      const res = await tauriClient.testDesktopObservation();
      if (mountedRef.current) {
        setObservationResult(res);
      }
      pushToast(
        `Captured ${res.image_width}x${res.image_height} (${res.jpeg_kb} KB) & ${res.ui_element_count} UI elements`,
        "success",
      );
    } catch (err) {
      pushToast(`Screen observation test failed: ${String(err)}`, "error");
    } finally {
      if (mountedRef.current) {
        setTestingVision(false);
      }
    }
  };

  const handleOpenPermissionSettings = async (kind: string) => {
    try {
      const msg = await tauriClient.openOsPermissionSettings(kind);
      pushToast(msg, "info");
    } catch (err) {
      pushToast(String(err), "error");
    }
  };

  const handleTriggerEmergencyStop = async () => {
    try {
      await tauriClient.triggerEmergencyStop();
      pushToast("Emergency stop triggered — all tasks aborted & keys released", "info");
    } catch (err) {
      pushToast(String(err), "error");
    }
  };

  const handleAddAllowedPrefix = () => {
    const val = newAllowedPrefix.trim();
    if (!val) return;
    if (config.safety.allowed_shell_prefixes.includes(val)) {
      setNewAllowedPrefix("");
      return;
    }
    void patchConfig((c) => ({
      ...c,
      safety: {
        ...c.safety,
        allowed_shell_prefixes: [...c.safety.allowed_shell_prefixes, val],
      },
    }));
    setNewAllowedPrefix("");
  };

  const handleRemoveAllowedPrefix = (val: string) => {
    void patchConfig((c) => ({
      ...c,
      safety: {
        ...c.safety,
        allowed_shell_prefixes: c.safety.allowed_shell_prefixes.filter((p) => p !== val),
      },
    }));
  };

  const handleAddBlockedPattern = () => {
    const val = newBlockedPattern.trim();
    if (!val) return;
    if (config.safety.blocked_shell_patterns.includes(val)) {
      setNewBlockedPattern("");
      return;
    }
    void patchConfig((c) => ({
      ...c,
      safety: {
        ...c.safety,
        blocked_shell_patterns: [...c.safety.blocked_shell_patterns, val],
      },
    }));
    setNewBlockedPattern("");
  };

  const handleRemoveBlockedPattern = (val: string) => {
    void patchConfig((c) => ({
      ...c,
      safety: {
        ...c.safety,
        blocked_shell_patterns: c.safety.blocked_shell_patterns.filter((p) => p !== val),
      },
    }));
  };

  return (
    <div className="space-y-5">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div>
          <h2 className="text-xl font-bold tracking-tight">Computer Use &amp; Safety</h2>
          <p className="text-sm text-slate-400">
            Desktop control permissions, confirmation tiers, shell guardrails, and kill-switch.
          </p>
        </div>

        <button
          type="button"
          onClick={() => void handleTriggerEmergencyStop()}
          className={`inline-flex items-center gap-1.5 rounded-xl border px-3.5 py-2 text-xs font-semibold transition ${
            isDark
              ? "border-rose-500/40 bg-rose-500/15 text-rose-300 hover:bg-rose-500/25"
              : "border-rose-300 bg-rose-50 text-rose-700 hover:bg-rose-100"
          }`}
        >
          <OctagonX className="h-4 w-4" />
          <span>Emergency Stop</span>
        </button>
      </div>

      {/* Mode & Confirmation Controls */}
      <div className={`space-y-5 rounded-2xl border p-5 ${cardBg}`}>
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div>
            <p className="text-sm font-semibold">Operating Mode</p>
            <p className="text-xs text-slate-400">
              Chat-Only exposes no mouse or keyboard tools.
            </p>
          </div>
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
              className={`rounded-lg px-3 py-1.5 text-xs font-semibold transition ${
                config.mode === "chat_only"
                  ? isDark
                    ? "bg-sky-500/20 text-sky-300 ring-1 ring-sky-400/30"
                    : "bg-white text-sky-700 shadow-xs ring-1 ring-slate-200"
                  : "text-slate-400 hover:text-slate-200"
              }`}
            >
              Chat-Only
            </button>
            <button
              type="button"
              onClick={() => void patchConfig((c) => ({ ...c, mode: "computer_use" }))}
              className={`rounded-lg px-3 py-1.5 text-xs font-semibold transition ${
                config.mode === "computer_use"
                  ? isDark
                    ? "bg-indigo-500/20 text-indigo-300 ring-1 ring-indigo-400/30"
                    : "bg-white text-indigo-700 shadow-xs ring-1 ring-slate-200"
                  : "text-slate-400 hover:text-slate-200"
              }`}
            >
              Computer Use
            </button>
          </div>
        </div>

        <div className={`h-px ${isDark ? "bg-slate-800/70" : "bg-slate-200"}`} />

        <label className="flex items-center justify-between gap-4">
          <div>
            <p className="text-sm font-semibold">Allow read-only Screen Peek in Chat-Only Mode</p>
            <p className="text-xs text-slate-400">
              Exposes only a single read-only <code>capture_screen</code> tool when you ask
              PeekChan what is on your screen—no mouse or keyboard control.
            </p>
          </div>
          <input
            type="checkbox"
            checked={config.safety.allow_screen_peek_in_chat_mode}
            onChange={(e) =>
              void patchConfig((c) => ({
                ...c,
                safety: { ...c.safety, allow_screen_peek_in_chat_mode: e.target.checked },
              }))
            }
            className="h-4 w-4 accent-sky-500"
          />
        </label>

        <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
          <label className="block space-y-1.5">
            <span className="text-xs font-medium text-slate-400">Confirmation Tier</span>
            <select
              value={config.safety.confirmation_tier}
              onChange={(e) =>
                void patchConfig((c) => ({
                  ...c,
                  safety: {
                    ...c.safety,
                    confirmation_tier: e.target.value as SafetyConfirmationTier,
                  },
                }))
              }
              className={`w-full rounded-xl border px-3 py-2 text-sm outline-none focus:border-sky-500 ${inputBg}`}
            >
              <option value="ask_on_destructive">Ask on destructive actions (Default)</option>
              <option value="ask_before_every_action">Ask before every action</option>
              <option value="autonomous">Autonomous (still obeys kill-switch &amp; shell gates)</option>
            </select>
            <p className="text-[11px] text-slate-500">
              Confirmation cards appear inline inside PeekChan&apos;s speech bubble with Allow
              Once, Allow Session, and Deny buttons.
            </p>
          </label>

          <label className="block space-y-1.5">
            <span className="text-xs font-medium text-slate-400">
              Max Agent Steps per Turn ({config.safety.max_agent_steps})
            </span>
            <input
              type="number"
              min={1}
              max={50}
              value={maxStepsDraft}
              onChange={(e) => setMaxStepsDraft(e.target.value)}
              onBlur={() => commitMaxAgentSteps(maxStepsDraft)}
              onKeyDown={(e) => {
                if (e.key === "Enter") {
                  e.preventDefault();
                  commitMaxAgentSteps(maxStepsDraft);
                }
              }}
              className={`w-full rounded-xl border px-3 py-2 font-mono text-sm outline-none focus:border-sky-500 ${inputBg}`}
            />
            <p className="text-[11px] text-slate-500">
              Bounds each ReAct tool loop (default 15, max 50) so PeekChan never runs indefinitely.
            </p>
          </label>
        </div>

        {/* Emergency Kill-Switch & Mouse-Grab Abort */}
        <div className={`space-y-3 rounded-xl border p-4 text-xs ${subCardBg}`}>
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-2 font-semibold">
              <ShieldAlert className="h-4 w-4 shrink-0 text-amber-400" />
              <span>Emergency Kill-Switch</span>
            </div>
            {shortcutStatus && (
              <span
                className={`rounded-full px-2.5 py-0.5 text-[11px] font-medium ${
                  shortcutStatus.kill_switch_registered
                    ? isDark
                      ? "bg-emerald-500/15 text-emerald-400"
                      : "bg-emerald-100 text-emerald-700"
                    : isDark
                      ? "bg-rose-500/15 text-rose-400"
                      : "bg-rose-100 text-rose-700"
                }`}
              >
                {shortcutStatus.kill_switch_registered
                  ? `Active: ${shortcutStatus.kill_switch_shortcut}`
                  : shortcutStatus.kill_switch_error ?? "Not registered"}
              </span>
            )}
          </div>

          <div className="flex flex-wrap items-center gap-2">
            <input
              value={killDraft}
              onChange={(e) => setKillDraft(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter") {
                  e.preventDefault();
                  void handleSaveKillSwitch();
                }
              }}
              placeholder="Ctrl+Shift+Escape"
              className={`min-w-[180px] flex-1 rounded-xl border px-3 py-1.5 font-mono text-xs outline-none focus:border-sky-500 ${inputBg}`}
            />
            <button
              type="button"
              disabled={!killDraft.trim()}
              onClick={() => void handleSaveKillSwitch()}
              className="rounded-xl bg-sky-500 px-3 py-1.5 font-semibold text-white transition hover:bg-sky-400 disabled:opacity-40"
            >
              Save Hotkey
            </button>
            <button
              type="button"
              onClick={() => void handleReregisterShortcuts()}
              disabled={reregistering}
              className={`inline-flex items-center gap-1 rounded-xl border px-3 py-1.5 font-medium transition disabled:opacity-50 ${
                isDark
                  ? "border-slate-700 text-slate-300 hover:bg-slate-800"
                  : "border-slate-300 text-slate-700 hover:bg-slate-100"
              }`}
            >
              <RefreshCw className={`h-3.5 w-3.5 ${reregistering ? "animate-spin" : ""}`} />
              <span>Re-register</span>
            </button>
          </div>

          <div className="flex items-start gap-2 text-[11px] text-slate-400">
            <Hand className="mt-0.5 h-3.5 w-3.5 shrink-0 text-amber-400" />
            <p>
              Aborts tasks, stops voice, and releases held keys immediately. Moving your mouse more
              than <strong>150px</strong> from PeekChan&apos;s last target also pauses automation.
            </p>
          </div>
        </div>
      </div>

      {/* Shell Command Guardrails */}
      <div className={`space-y-4 rounded-2xl border p-5 ${cardBg}`}>
        <div className="flex items-center justify-between gap-4">
          <div className="flex items-start gap-3">
            <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl bg-rose-500/15 text-rose-400">
              <Terminal className="h-4 w-4" />
            </div>
            <div>
              <p className="text-sm font-semibold">Shell Command Tool (Opt-In)</p>
              <p className="text-xs text-slate-400">
                {config.safety.allow_shell_command
                  ? "Enabled — non-allowlisted commands require confirmation and blocked patterns are always denied."
                  : "Disabled by default. Toggle on to configure allowlisted prefixes and blocked patterns."}
              </p>
            </div>
          </div>
          <input
            type="checkbox"
            checked={config.safety.allow_shell_command}
            onChange={(e) =>
              void patchConfig((c) => ({
                ...c,
                safety: { ...c.safety, allow_shell_command: e.target.checked },
              }))
            }
            className="h-4 w-4 accent-rose-500"
          />
        </div>

        {config.safety.allow_shell_command && (
          <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
          {/* Allowed Prefixes */}
          <div className={`space-y-2.5 rounded-xl border p-3.5 ${subCardBg}`}>
            <p className="text-xs font-semibold text-emerald-400">
              Allowlisted Shell Prefixes (Skip Prompt)
            </p>
            <div className="flex gap-1.5">
              <input
                value={newAllowedPrefix}
                onChange={(e) => setNewAllowedPrefix(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter") {
                    e.preventDefault();
                    handleAddAllowedPrefix();
                  }
                }}
                placeholder="e.g. git status"
                className={`flex-1 rounded-lg border px-2.5 py-1.5 font-mono text-xs outline-none focus:border-sky-500 ${inputBg}`}
              />
              <button
                type="button"
                onClick={handleAddAllowedPrefix}
                className="inline-flex items-center gap-1 rounded-lg bg-emerald-500/20 px-2.5 py-1.5 text-xs font-medium text-emerald-300 hover:bg-emerald-500/30"
              >
                <Plus className="h-3.5 w-3.5" />
                <span>Add</span>
              </button>
            </div>
            <div className="flex flex-wrap gap-1.5">
              {config.safety.allowed_shell_prefixes.length === 0 ? (
                <span className="text-[11px] text-slate-500">
                  None — all shell commands require manual confirmation.
                </span>
              ) : (
                config.safety.allowed_shell_prefixes.map((pref) => (
                  <span
                    key={pref}
                    className="inline-flex items-center gap-1 rounded-lg bg-emerald-500/15 px-2 py-0.5 font-mono text-[11px] text-emerald-300 ring-1 ring-emerald-500/30"
                  >
                    {pref}
                    <button
                      type="button"
                      onClick={() => handleRemoveAllowedPrefix(pref)}
                      aria-label={`Remove allowed prefix ${pref}`}
                      className="hover:text-white"
                    >
                      <X className="h-3 w-3" />
                    </button>
                  </span>
                ))
              )}
            </div>
          </div>

          {/* Blocked Patterns */}
          <div className={`space-y-2.5 rounded-xl border p-3.5 ${subCardBg}`}>
            <p className="text-xs font-semibold text-rose-400">
              Blocked Shell Patterns (Always Denied)
            </p>
            <div className="flex gap-1.5">
              <input
                value={newBlockedPattern}
                onChange={(e) => setNewBlockedPattern(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter") {
                    e.preventDefault();
                    handleAddBlockedPattern();
                  }
                }}
                placeholder="e.g. rm -rf"
                className={`flex-1 rounded-lg border px-2.5 py-1.5 font-mono text-xs outline-none focus:border-rose-500 ${inputBg}`}
              />
              <button
                type="button"
                onClick={handleAddBlockedPattern}
                className="inline-flex items-center gap-1 rounded-lg bg-rose-500/20 px-2.5 py-1.5 text-xs font-medium text-rose-300 hover:bg-rose-500/30"
              >
                <Plus className="h-3.5 w-3.5" />
                <span>Add</span>
              </button>
            </div>
            <div className="flex flex-wrap gap-1.5">
              {config.safety.blocked_shell_patterns.map((pat) => (
                <span
                  key={pat}
                  className="inline-flex items-center gap-1 rounded-lg bg-rose-500/15 px-2 py-0.5 font-mono text-[11px] text-rose-300 ring-1 ring-rose-500/30"
                >
                  {pat}
                  <button
                    type="button"
                    onClick={() => handleRemoveBlockedPattern(pat)}
                    aria-label={`Remove blocked pattern ${pat}`}
                    className="hover:text-white"
                  >
                    <X className="h-3 w-3" />
                  </button>
                </span>
              ))}
            </div>
          </div>
        </div>
        )}
      </div>

      {/* OS Permissions Wizard & Vision Diagnostics */}
      <div className={`space-y-4 rounded-2xl border p-5 ${cardBg}`}>
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="flex items-center gap-2.5">
            <Monitor className="h-5 w-5 text-sky-400" />
            <div>
              <p className="text-sm font-semibold">OS Permissions &amp; Desktop Vision Diagnostics</p>
              <p className="text-xs text-slate-400">
                {permissions
                  ? `Platform: ${permissions.platform} • Self-exclusion: ${permissions.self_exclusion_mode}`
                  : "Checking screen capture and accessibility capabilities..."}
              </p>
            </div>
          </div>

          <div className="flex items-center gap-2">
            <button
              type="button"
              onClick={() => void refreshDiagnostics()}
              className={`inline-flex items-center gap-1.5 rounded-xl border px-3 py-1.5 text-xs font-medium transition ${
                isDark
                  ? "border-slate-700 text-slate-300 hover:bg-slate-800"
                  : "border-slate-300 text-slate-700 hover:bg-slate-100"
              }`}
            >
              <RefreshCw className="h-3.5 w-3.5" />
              <span>Recheck</span>
            </button>
            <button
              type="button"
              onClick={() => void handleTestObservation()}
              disabled={testingVision}
              className={`inline-flex items-center gap-1.5 rounded-xl px-3.5 py-1.5 text-xs font-semibold ring-1 transition disabled:opacity-50 ${
                isDark
                  ? "bg-sky-500/20 text-sky-300 ring-sky-400/35 hover:bg-sky-500/30"
                  : "bg-sky-100 text-sky-700 ring-sky-300 hover:bg-sky-200/70"
              }`}
            >
              {testingVision ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
              ) : (
                <Eye className="h-3.5 w-3.5" />
              )}
              <span>Test Screen &amp; UI Tree</span>
            </button>
          </div>
        </div>

        {permissions && (
          <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
            <PermissionTile
              title="Screen Capture"
              ok={permissions.screen_capture_ok}
              note={permissions.screen_capture_note}
              subCardBg={subCardBg}
              actionLabel={
                !permissions.screen_capture_ok && permissions.platform === "macos"
                  ? "Open Screen Settings"
                  : undefined
              }
              onAction={() => void handleOpenPermissionSettings("screen")}
            />
            <PermissionTile
              title="Accessibility UI Tree"
              ok={permissions.accessibility_ok}
              note={permissions.accessibility_note}
              subCardBg={subCardBg}
              actionLabel={
                !permissions.accessibility_ok && permissions.platform === "macos"
                  ? "Open Accessibility"
                  : undefined
              }
              onAction={() => void handleOpenPermissionSettings("accessibility")}
            />
            <PermissionTile
              title="Mouse & Keyboard Control"
              ok={permissions.input_control_ok}
              note={permissions.input_control_note}
              subCardBg={subCardBg}
              actionLabel={
                !permissions.input_control_ok && permissions.platform === "macos"
                  ? "Open Accessibility"
                  : undefined
              }
              onAction={() => void handleOpenPermissionSettings("input")}
            />
          </div>
        )}

        {observationResult && (
          <div className={`space-y-2 rounded-xl border p-4 text-xs ${subCardBg}`}>
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-2 font-semibold text-emerald-400">
                <ShieldCheck className="h-4 w-4" />
                <span>
                  Observation OK ({observationResult.duration_ms}ms) —{" "}
                  {observationResult.monitor_name}
                </span>
              </div>
              <span className="font-mono text-[11px] text-slate-400">
                OS {observationResult.screen_width}x{observationResult.screen_height} → LLM{" "}
                {observationResult.image_width}x{observationResult.image_height} (
                {Math.round(observationResult.scale_factor * 100)}% HiDPI,{" "}
                {observationResult.jpeg_kb} KB JPEG)
              </span>
            </div>
            <p className={isDark ? "text-slate-300" : "text-slate-700"}>
              Foreground Window:{" "}
              <span className={`font-semibold ${isDark ? "text-sky-300" : "text-sky-700"}`}>
                {observationResult.window_title || "(untitled)"}
              </span>{" "}
              • {observationResult.ui_element_count} interactive UI elements detected
            </p>
            {observationResult.sample_elements.length > 0 && (
              <div
                className={`max-h-28 overflow-y-auto rounded-lg border p-2 font-mono text-[11px] ${
                  isDark
                    ? "border-slate-800 bg-slate-950/80 text-slate-300"
                    : "border-slate-200 bg-white text-slate-700"
                }`}
              >
                {observationResult.sample_elements.map((line, i) => (
                  <div key={i} className="truncate">
                    {line}
                  </div>
                ))}
              </div>
            )}
            {observationResult.accessibility_note && (
              <p className="text-[11px] text-amber-300">{observationResult.accessibility_note}</p>
            )}
          </div>
        )}
      </div>
    </div>
  );
}

function PermissionTile({
  title,
  ok,
  note,
  subCardBg,
  actionLabel,
  onAction,
}: {
  title: string;
  ok: boolean;
  note: string;
  subCardBg: string;
  actionLabel?: string;
  onAction: () => void;
}) {
  return (
    <div className={`flex flex-col justify-between gap-2 rounded-xl border p-3.5 ${subCardBg}`}>
      <div>
        <div className="flex items-center justify-between gap-2">
          <span className="text-xs font-semibold">{title}</span>
          {ok ? (
            <CheckCircle2 className="h-4 w-4 text-emerald-400" />
          ) : (
            <ShieldAlert className="h-4 w-4 text-amber-400" />
          )}
        </div>
        <p className="mt-1.5 text-[11px] leading-relaxed text-slate-400">{note}</p>
      </div>
      {actionLabel && (
        <button
          type="button"
          onClick={onAction}
          className="inline-flex items-center gap-1 self-start rounded-lg bg-amber-500/20 px-2.5 py-1 text-[11px] font-semibold text-amber-300 hover:bg-amber-500/30"
        >
          <span>{actionLabel}</span>
          <ExternalLink className="h-3 w-3" />
        </button>
      )}
    </div>
  );
}
