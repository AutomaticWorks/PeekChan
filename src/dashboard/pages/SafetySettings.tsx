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
          <h2 className="text-lg font-semibold tracking-tight text-ink">
            Computer Use &amp; Safety
          </h2>
          <p className="text-[13px] text-ink-secondary">
            Desktop control permissions, confirmation tiers, shell guardrails, and kill-switch.
          </p>
        </div>

        <button
          type="button"
          onClick={() => void handleTriggerEmergencyStop()}
          className="inline-flex items-center gap-1.5 rounded-lg border border-danger-border bg-danger-soft px-3.5 py-1.5 text-xs font-medium text-danger-text transition hover:bg-danger hover:text-accent-fg"
        >
          <OctagonX className="h-3.5 w-3.5" />
          <span>Emergency Stop</span>
        </button>
      </div>

      {/* Mode & Confirmation Controls */}
      <div className="space-y-5 rounded-xl border border-line bg-surface p-5">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div>
            <p className="text-[13px] font-semibold text-ink">Operating Mode</p>
            <p className="text-xs text-ink-secondary">
              Chat-Only exposes no mouse or keyboard tools.
            </p>
          </div>
          <div className="inline-flex rounded-lg border border-line bg-surface-subtle p-0.5">
            <button
              type="button"
              onClick={() => void patchConfig((c) => ({ ...c, mode: "chat_only" }))}
              className={`rounded-md px-3 py-1.5 text-xs font-medium transition ${
                config.mode === "chat_only"
                  ? "bg-surface-active text-ink shadow-[0_1px_2px_rgba(0,0,0,0.08)] ring-1 ring-line"
                  : "text-ink-secondary hover:text-ink"
              }`}
            >
              Chat-Only
            </button>
            <button
              type="button"
              onClick={() => void patchConfig((c) => ({ ...c, mode: "computer_use" }))}
              className={`rounded-md px-3 py-1.5 text-xs font-medium transition ${
                config.mode === "computer_use"
                  ? "bg-surface-active text-agent-text shadow-[0_1px_2px_rgba(0,0,0,0.08)] ring-1 ring-line"
                  : "text-ink-secondary hover:text-ink"
              }`}
            >
              Computer Use
            </button>
          </div>
        </div>

        <div className="h-px bg-line" />

        <label className="flex cursor-pointer items-center justify-between gap-4">
          <div>
            <p className="text-[13px] font-semibold text-ink">
              Allow read-only Screen Peek in Chat-Only Mode
            </p>
            <p className="text-xs text-ink-secondary">
              Exposes only a single read-only{" "}
              <code className="font-mono text-ink">capture_screen</code> tool when you ask
              PeekChan what is on your screen — no mouse or keyboard control.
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
            className="h-4 w-4 shrink-0 accent-accent"
          />
        </label>

        <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
          <label className="block space-y-1.5">
            <span className="text-xs font-medium text-ink-secondary">Confirmation Tier</span>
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
              className="w-full rounded-lg border border-line-strong bg-surface-subtle px-3 py-2 text-[13px] text-ink outline-none focus:border-accent"
            >
              <option value="ask_on_destructive" className="bg-surface text-ink">
                Ask on destructive actions (Default)
              </option>
              <option value="ask_before_every_action" className="bg-surface text-ink">
                Ask before every action
              </option>
              <option value="autonomous" className="bg-surface text-ink">
                Autonomous (still obeys kill-switch &amp; shell gates)
              </option>
            </select>
            <p className="text-[11px] text-ink-muted">
              Confirmation cards appear inline inside PeekChan&apos;s speech bubble with Allow
              Once, Allow Session, and Deny buttons.
            </p>
          </label>

          <label className="block space-y-1.5">
            <span className="text-xs font-medium text-ink-secondary">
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
              className="w-full rounded-lg border border-line-strong bg-surface-subtle px-3 py-2 font-mono text-[13px] text-ink outline-none focus:border-accent"
            />
            <p className="text-[11px] text-ink-muted">
              Bounds each ReAct tool loop (default 15, max 50) so PeekChan never runs indefinitely.
            </p>
          </label>
        </div>

        {/* Emergency Kill-Switch & Mouse-Grab Abort */}
        <div className="space-y-3 rounded-lg border border-line bg-surface-subtle p-4 text-xs">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-2 font-semibold text-ink">
              <ShieldAlert className="h-4 w-4 shrink-0 text-warn-text" />
              <span>Emergency Kill-Switch</span>
            </div>
            {shortcutStatus && (
              <span
                className={`rounded border px-2 py-0.5 text-[11px] font-medium ${
                  shortcutStatus.kill_switch_registered
                    ? "border-ok-border bg-ok-soft text-ok-text"
                    : "border-danger-border bg-danger-soft text-danger-text"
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
              className="min-w-[180px] flex-1 rounded-lg border border-line-strong bg-surface px-3 py-1.5 font-mono text-xs text-ink outline-none focus:border-accent"
            />
            <button
              type="button"
              disabled={!killDraft.trim()}
              onClick={() => void handleSaveKillSwitch()}
              className="rounded-lg bg-accent px-3 py-1.5 font-medium text-accent-fg transition hover:bg-accent-hover disabled:opacity-40"
            >
              Save Hotkey
            </button>
            <button
              type="button"
              onClick={() => void handleReregisterShortcuts()}
              disabled={reregistering}
              className="inline-flex items-center gap-1 rounded-lg border border-line-strong bg-surface px-3 py-1.5 font-medium text-ink-secondary transition hover:bg-surface-hover hover:text-ink disabled:opacity-50"
            >
              <RefreshCw className={`h-3.5 w-3.5 ${reregistering ? "animate-spin" : ""}`} />
              <span>Re-register</span>
            </button>
          </div>

          <div className="flex items-start gap-2 text-[11px] text-ink-muted">
            <Hand className="mt-0.5 h-3.5 w-3.5 shrink-0 text-warn-text" />
            <p>
              Aborts tasks, stops voice, and releases held keys immediately. Moving your mouse more
              than <strong className="font-medium text-ink-secondary">150px</strong> from
              PeekChan&apos;s last target also pauses automation.
            </p>
          </div>
        </div>
      </div>

      {/* Shell Command Guardrails */}
      <div className="space-y-4 rounded-xl border border-line bg-surface p-5">
        <div className="flex items-center justify-between gap-4">
          <div className="flex items-start gap-3">
            <div className="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg border border-danger-border bg-danger-soft text-danger-text">
              <Terminal className="h-4 w-4" />
            </div>
            <div>
              <p className="text-[13px] font-semibold text-ink">Shell Command Tool (Opt-In)</p>
              <p className="text-xs text-ink-secondary">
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
            className="h-4 w-4 shrink-0 accent-danger"
          />
        </div>

        {config.safety.allow_shell_command && (
          <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
            {/* Allowed Prefixes */}
            <div className="space-y-2.5 rounded-lg border border-line bg-surface-subtle p-3.5">
              <p className="text-xs font-semibold text-ok-text">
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
                  className="flex-1 rounded-md border border-line-strong bg-surface px-2.5 py-1.5 font-mono text-xs text-ink outline-none focus:border-accent"
                />
                <button
                  type="button"
                  onClick={handleAddAllowedPrefix}
                  className="inline-flex items-center gap-1 rounded-md border border-ok-border bg-ok-soft px-2.5 py-1.5 text-xs font-medium text-ok-text transition hover:bg-ok hover:text-accent-fg"
                >
                  <Plus className="h-3.5 w-3.5" />
                  <span>Add</span>
                </button>
              </div>
              <div className="flex flex-wrap gap-1.5">
                {config.safety.allowed_shell_prefixes.length === 0 ? (
                  <span className="text-[11px] text-ink-muted">
                    None — all shell commands require manual confirmation.
                  </span>
                ) : (
                  config.safety.allowed_shell_prefixes.map((pref) => (
                    <span
                      key={pref}
                      className="inline-flex items-center gap-1 rounded-md border border-ok-border bg-ok-soft px-2 py-0.5 font-mono text-[11px] text-ok-text"
                    >
                      {pref}
                      <button
                        type="button"
                        onClick={() => handleRemoveAllowedPrefix(pref)}
                        aria-label={`Remove allowed prefix ${pref}`}
                        className="opacity-75 hover:opacity-100"
                      >
                        <X className="h-3 w-3" />
                      </button>
                    </span>
                  ))
                )}
              </div>
            </div>

            {/* Blocked Patterns */}
            <div className="space-y-2.5 rounded-lg border border-line bg-surface-subtle p-3.5">
              <p className="text-xs font-semibold text-danger-text">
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
                  className="flex-1 rounded-md border border-line-strong bg-surface px-2.5 py-1.5 font-mono text-xs text-ink outline-none focus:border-danger"
                />
                <button
                  type="button"
                  onClick={handleAddBlockedPattern}
                  className="inline-flex items-center gap-1 rounded-md border border-danger-border bg-danger-soft px-2.5 py-1.5 text-xs font-medium text-danger-text transition hover:bg-danger hover:text-accent-fg"
                >
                  <Plus className="h-3.5 w-3.5" />
                  <span>Add</span>
                </button>
              </div>
              <div className="flex flex-wrap gap-1.5">
                {config.safety.blocked_shell_patterns.map((pat) => (
                  <span
                    key={pat}
                    className="inline-flex items-center gap-1 rounded-md border border-danger-border bg-danger-soft px-2 py-0.5 font-mono text-[11px] text-danger-text"
                  >
                    {pat}
                    <button
                      type="button"
                      onClick={() => handleRemoveBlockedPattern(pat)}
                      aria-label={`Remove blocked pattern ${pat}`}
                      className="opacity-75 hover:opacity-100"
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
      <div className="space-y-4 rounded-xl border border-line bg-surface p-5">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="flex items-center gap-2.5">
            <div className="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg border border-line bg-surface-subtle text-ink-secondary">
              <Monitor className="h-4 w-4" />
            </div>
            <div>
              <p className="text-[13px] font-semibold text-ink">
                OS Permissions &amp; Desktop Vision Diagnostics
              </p>
              <p className="text-xs text-ink-secondary">
                {permissions
                  ? `Platform: ${permissions.platform} · Self-exclusion: ${permissions.self_exclusion_mode}`
                  : "Checking screen capture and accessibility capabilities..."}
              </p>
            </div>
          </div>

          <div className="flex items-center gap-2">
            <button
              type="button"
              onClick={() => void refreshDiagnostics()}
              className="inline-flex items-center gap-1.5 rounded-lg border border-line-strong bg-surface-subtle px-3 py-1.5 text-xs font-medium text-ink-secondary transition hover:bg-surface-hover hover:text-ink"
            >
              <RefreshCw className="h-3.5 w-3.5" />
              <span>Recheck</span>
            </button>
            <button
              type="button"
              onClick={() => void handleTestObservation()}
              disabled={testingVision}
              className="inline-flex items-center gap-1.5 rounded-lg border border-accent-border bg-accent-soft px-3.5 py-1.5 text-xs font-medium text-accent-text transition hover:bg-accent hover:text-accent-fg disabled:opacity-50"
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
          <div className="space-y-2 rounded-lg border border-line bg-surface-subtle p-4 text-xs">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-2 font-semibold text-ok-text">
                <ShieldCheck className="h-4 w-4" />
                <span>
                  Observation OK ({observationResult.duration_ms}ms) —{" "}
                  {observationResult.monitor_name}
                </span>
              </div>
              <span className="font-mono text-[11px] text-ink-muted">
                OS {observationResult.screen_width}x{observationResult.screen_height} → LLM{" "}
                {observationResult.image_width}x{observationResult.image_height} (
                {Math.round(observationResult.scale_factor * 100)}% HiDPI,{" "}
                {observationResult.jpeg_kb} KB JPEG)
              </span>
            </div>
            <p className="text-ink-secondary">
              Foreground Window:{" "}
              <span className="font-semibold text-ink">
                {observationResult.window_title || "(untitled)"}
              </span>{" "}
              &middot; {observationResult.ui_element_count} interactive UI elements detected
            </p>
            {observationResult.sample_elements.length > 0 && (
              <div className="max-h-28 overflow-y-auto rounded-md border border-line bg-surface p-2 font-mono text-[11px] text-ink-secondary">
                {observationResult.sample_elements.map((line, i) => (
                  <div key={i} className="truncate">
                    {line}
                  </div>
                ))}
              </div>
            )}
            {observationResult.accessibility_note && (
              <p className="text-[11px] text-warn-text">{observationResult.accessibility_note}</p>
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
  actionLabel,
  onAction,
}: {
  title: string;
  ok: boolean;
  note: string;
  actionLabel?: string;
  onAction: () => void;
}) {
  return (
    <div className="flex flex-col justify-between gap-2 rounded-lg border border-line bg-surface-subtle p-3.5">
      <div>
        <div className="flex items-center justify-between gap-2">
          <span className="text-xs font-semibold text-ink">{title}</span>
          {ok ? (
            <CheckCircle2 className="h-4 w-4 text-ok-text" />
          ) : (
            <ShieldAlert className="h-4 w-4 text-warn-text" />
          )}
        </div>
        <p className="mt-1.5 text-[11px] leading-relaxed text-ink-muted">{note}</p>
      </div>
      {actionLabel && (
        <button
          type="button"
          onClick={onAction}
          className="inline-flex items-center gap-1 self-start rounded-md border border-warn-border bg-warn-soft px-2.5 py-1 text-[11px] font-medium text-warn-text transition hover:bg-warn hover:text-accent-fg"
        >
          <span>{actionLabel}</span>
          <ExternalLink className="h-3 w-3" />
        </button>
      )}
    </div>
  );
}
