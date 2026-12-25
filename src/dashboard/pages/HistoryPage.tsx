import { useCallback, useDeferredValue, useEffect, useMemo, useRef, useState } from "react";
import { save } from "@tauri-apps/plugin-dialog";
import { useShallow } from "zustand/react/shallow";
import {
  Activity,
  Check,
  ChevronDown,
  ChevronRight,
  Copy,
  Download,
  History,
  MessageSquare,
  Search,
  ShieldCheck,
  Sparkles,
  Trash2,
  User,
} from "lucide-react";
import { useDashboardStore } from "../../shared/store";
import { tauriClient } from "../../shared/tauriClient";
import type { ActionAuditEntry, ChatHistoryEntry } from "../../shared/types";

type HistorySubTab = "chat" | "audit";

const HISTORY_PAGE_SIZE = 60;

export function HistoryPage() {
  const { pushToast } = useDashboardStore(
    useShallow((s) => ({
      pushToast: s.pushToast,
    })),
  );
  const [subTab, setSubTab] = useState<HistorySubTab>("chat");
  const [entries, setEntries] = useState<ChatHistoryEntry[]>([]);
  const [auditEntries, setAuditEntries] = useState<ActionAuditEntry[]>([]);
  const [query, setQuery] = useState("");
  const deferredQuery = useDeferredValue(query);
  const [visibleLimit, setVisibleLimit] = useState(HISTORY_PAGE_SIZE);
  const [loading, setLoading] = useState(true);
  const [confirmClear, setConfirmClear] = useState(false);
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [expandedAuditId, setExpandedAuditId] = useState<string | null>(null);

  const mountedRef = useRef(true);
  const chatSeqRef = useRef(0);
  const auditSeqRef = useRef(0);
  const confirmTimerRef = useRef<number | null>(null);
  const copiedTimerRef = useRef<number | null>(null);

  const clearConfirmTimer = useCallback(() => {
    if (confirmTimerRef.current !== null) {
      window.clearTimeout(confirmTimerRef.current);
      confirmTimerRef.current = null;
    }
  }, []);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      clearConfirmTimer();
      if (copiedTimerRef.current !== null) {
        window.clearTimeout(copiedTimerRef.current);
        copiedTimerRef.current = null;
      }
    };
  }, [clearConfirmTimer]);

  const refreshChat = useCallback(async () => {
    const seq = ++chatSeqRef.current;
    const chatList = await tauriClient.getChatHistory();
    if (mountedRef.current && seq === chatSeqRef.current) {
      setEntries(chatList);
    }
  }, []);

  const refreshAudit = useCallback(async () => {
    const seq = ++auditSeqRef.current;
    const auditList = await tauriClient.getActionAuditLog();
    if (mountedRef.current && seq === auditSeqRef.current) {
      setAuditEntries(auditList);
    }
  }, []);

  const loadAll = useCallback(async () => {
    try {
      await Promise.all([refreshChat(), refreshAudit()]);
    } catch (err) {
      if (mountedRef.current) {
        pushToast(`Failed to load history: ${String(err)}`, "error");
      }
    } finally {
      if (mountedRef.current) {
        setLoading(false);
      }
    }
  }, [pushToast, refreshAudit, refreshChat]);

  useEffect(() => {
    void loadAll();
    let disposed = false;
    const unlisteners: Array<() => void> = [];
    void Promise.allSettled([
      tauriClient.onHistoryUpdated(() => {
        void refreshChat().catch(() => {});
      }),
      tauriClient.onAuditLogUpdated(() => {
        void refreshAudit().catch(() => {});
      }),
    ]).then((results) => {
      const fns = results
        .filter((r): r is PromiseFulfilledResult<() => void> => r.status === "fulfilled")
        .map((r) => r.value);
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
  }, [loadAll, refreshAudit, refreshChat]);

  useEffect(() => {
    setVisibleLimit(HISTORY_PAGE_SIZE);
  }, [subTab, deferredQuery]);

  const filteredChat = useMemo(() => {
    const q = deferredQuery.trim().toLowerCase();
    const matched = q
      ? entries.filter(
          (e) =>
            e.text.toLowerCase().includes(q) ||
            (e.mood && e.mood.toLowerCase().includes(q)) ||
            (e.model && e.model.toLowerCase().includes(q)),
        )
      : entries;
    return [...matched].reverse();
  }, [entries, deferredQuery]);

  const filteredAudit = useMemo(() => {
    const q = deferredQuery.trim().toLowerCase();
    const matched = q
      ? auditEntries.filter(
          (a) =>
            a.tool_name.toLowerCase().includes(q) ||
            a.summary.toLowerCase().includes(q) ||
            a.status.toLowerCase().includes(q) ||
            a.arguments_json.toLowerCase().includes(q) ||
            a.result_preview.toLowerCase().includes(q),
        )
      : auditEntries;
    return [...matched].reverse();
  }, [auditEntries, deferredQuery]);

  const handleClear = async () => {
    if (subTab === "chat" && entries.length === 0) return;
    if (subTab === "audit" && auditEntries.length === 0) return;

    if (!confirmClear) {
      setConfirmClear(true);
      clearConfirmTimer();
      confirmTimerRef.current = window.setTimeout(() => {
        confirmTimerRef.current = null;
        if (mountedRef.current) setConfirmClear(false);
      }, 3800);
      return;
    }
    clearConfirmTimer();
    setConfirmClear(false);

    if (subTab === "chat") {
      try {
        await tauriClient.clearChatHistory();
        chatSeqRef.current++;
        if (mountedRef.current) setEntries([]);
        pushToast("Conversation history cleared", "info");
      } catch (err) {
        pushToast(`Failed to clear history: ${String(err)}`, "error");
      }
    } else {
      try {
        await tauriClient.clearActionAuditLog();
        auditSeqRef.current++;
        if (mountedRef.current) setAuditEntries([]);
        pushToast("Action audit log cleared", "info");
      } catch (err) {
        pushToast(`Failed to clear audit log: ${String(err)}`, "error");
      }
    }
  };

  const handleCopyMessage = async (id: string, text: string) => {
    try {
      await navigator.clipboard.writeText(text);
      if (!mountedRef.current) return;
      setCopiedId(id);
      if (copiedTimerRef.current !== null) {
        window.clearTimeout(copiedTimerRef.current);
      }
      copiedTimerRef.current = window.setTimeout(() => {
        copiedTimerRef.current = null;
        if (mountedRef.current) {
          setCopiedId((prev) => (prev === id ? null : prev));
        }
      }, 1500);
    } catch {
      pushToast("Could not access clipboard", "warning");
    }
  };

  const handleExport = async () => {
    try {
      const isChat = subTab === "chat";
      const dest = await save({
        title: isChat
          ? "Export PeekChan Conversation History"
          : "Export Computer-Use Action Audit Log",
        defaultPath: isChat ? "peekchan-history.md" : "peekchan-audit-log.md",
        filters: [
          { name: "Markdown Report", extensions: ["md"] },
          { name: "JSON Data", extensions: ["json"] },
        ],
      });
      if (!dest) return;
      if (isChat) {
        await tauriClient.exportChatHistory(dest);
        pushToast("Exported conversation history", "success");
      } else {
        await tauriClient.exportActionAuditLog(dest);
        pushToast("Exported action audit log", "success");
      }
    } catch (err) {
      pushToast(`Failed to export: ${String(err)}`, "error");
    }
  };

  const activeCount = subTab === "chat" ? entries.length : auditEntries.length;

  return (
    <div className="space-y-5">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h2 className="text-lg font-semibold tracking-tight text-ink">
            History &amp; Action Audit Log
          </h2>
          <p className="text-[13px] text-ink-secondary">
            {entries.length} message{entries.length === 1 ? "" : "s"} &middot;{" "}
            {auditEntries.length} audited computer-use action
            {auditEntries.length === 1 ? "" : "s"} stored locally.
          </p>
        </div>

        <div className="flex items-center gap-2">
          <button
            type="button"
            onClick={() => void handleExport()}
            disabled={activeCount === 0}
            className="inline-flex items-center gap-1.5 rounded-lg border border-line-strong bg-surface px-3 py-1.5 text-xs font-medium text-ink-secondary transition hover:bg-surface-hover hover:text-ink disabled:opacity-40"
          >
            <Download className="h-3.5 w-3.5" />
            <span>Export</span>
          </button>

          <button
            type="button"
            onClick={() => void handleClear()}
            disabled={activeCount === 0}
            className={`inline-flex items-center gap-1.5 rounded-lg border px-3 py-1.5 text-xs font-medium transition disabled:opacity-40 ${
              confirmClear
                ? "border-danger bg-danger text-accent-fg"
                : "border-danger-border bg-danger-soft text-danger-text hover:bg-danger hover:text-accent-fg"
            }`}
          >
            <Trash2 className="h-3.5 w-3.5" />
            <span>
              {confirmClear
                ? `Confirm Clear ${subTab === "chat" ? "Chat" : "Audit"}?`
                : `Clear ${subTab === "chat" ? "Chat" : "Audit"}`}
            </span>
          </button>
        </div>
      </div>

      {/* Sub-tab Switcher */}
      <div className="inline-flex rounded-lg border border-line bg-surface-subtle p-0.5">
        <button
          type="button"
          onClick={() => {
            clearConfirmTimer();
            setSubTab("chat");
            setConfirmClear(false);
          }}
          className={`inline-flex items-center gap-2 rounded-md px-3.5 py-1.5 text-xs font-medium transition ${
            subTab === "chat"
              ? "bg-surface-active text-ink shadow-[0_1px_2px_rgba(0,0,0,0.08)] ring-1 ring-line"
              : "text-ink-secondary hover:text-ink"
          }`}
        >
          <MessageSquare
            className={`h-3.5 w-3.5 ${subTab === "chat" ? "text-accent-text" : "text-ink-muted"}`}
          />
          <span>Conversation ({entries.length})</span>
        </button>

        <button
          type="button"
          onClick={() => {
            clearConfirmTimer();
            setSubTab("audit");
            setConfirmClear(false);
          }}
          className={`inline-flex items-center gap-2 rounded-md px-3.5 py-1.5 text-xs font-medium transition ${
            subTab === "audit"
              ? "bg-surface-active text-ink shadow-[0_1px_2px_rgba(0,0,0,0.08)] ring-1 ring-line"
              : "text-ink-secondary hover:text-ink"
          }`}
        >
          <ShieldCheck
            className={`h-3.5 w-3.5 ${subTab === "audit" ? "text-agent-text" : "text-ink-muted"}`}
          />
          <span>Audit Log ({auditEntries.length})</span>
        </button>
      </div>

      {/* Search Bar */}
      <div className="relative">
        <Search className="pointer-events-none absolute top-1/2 left-3.5 h-4 w-4 -translate-y-1/2 text-ink-muted" />
        <input
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          placeholder={
            subTab === "chat"
              ? "Search messages, moods, or model IDs..."
              : "Search tools, actions, statuses, or results..."
          }
          className="w-full rounded-lg border border-line-strong bg-surface py-2 pr-4 pl-10 text-[13px] text-ink placeholder-ink-muted outline-none focus:border-accent"
        />
      </div>

      {loading ? (
        <div className="rounded-xl border border-line bg-surface p-12 text-center text-xs text-ink-muted">
          Loading logs...
        </div>
      ) : subTab === "chat" ? (
        filteredChat.length === 0 ? (
          <div className="flex flex-col items-center justify-center rounded-xl border border-line bg-surface py-16 text-center">
            <History className="h-8 w-8 text-ink-muted/60" />
            <p className="mt-3 text-sm font-medium text-ink">
              {entries.length === 0 ? "No conversation history yet" : "No matching messages"}
            </p>
            <p className="mt-1 text-xs text-ink-muted">
              {entries.length === 0
                ? "Click Start PeekChan and send a message from the overlay to begin chatting."
                : "Try a different search keyword."}
            </p>
          </div>
        ) : (
          <div className="divide-y divide-line rounded-xl border border-line bg-surface">
            {filteredChat.slice(0, visibleLimit).map((entry) => {
              const isUser = entry.role === "user";
              const timeLabel = formatTimestamp(entry.timestamp);
              return (
                <div key={entry.id} className="flex items-start gap-3 p-4">
                  <div
                    className={`mt-0.5 flex h-7 w-7 shrink-0 items-center justify-center rounded-md border ${
                      isUser
                        ? "border-line bg-surface-subtle text-ink-secondary"
                        : "border-accent-border bg-accent-soft text-accent-text"
                    }`}
                  >
                    {isUser ? <User className="h-3.5 w-3.5" /> : <Sparkles className="h-3.5 w-3.5" />}
                  </div>
                  <div className="min-w-0 flex-1">
                    <div className="flex flex-wrap items-center gap-2 text-xs">
                      <span className="font-semibold text-ink">
                        {isUser ? "You" : "PeekChan"}
                      </span>
                      {entry.mood && (
                        <span className="rounded border border-accent-border bg-accent-soft px-1.5 py-0.5 font-mono text-[10px] text-accent-text">
                          {entry.mood}
                        </span>
                      )}
                      {entry.model && (
                        <span className="rounded border border-line bg-surface-subtle px-1.5 py-0.5 font-mono text-[10px] text-ink-muted">
                          {entry.model}
                        </span>
                      )}
                      <span className="ml-auto text-[11px] text-ink-muted">{timeLabel}</span>
                      <button
                        type="button"
                        onClick={() => void handleCopyMessage(entry.id, entry.text)}
                        title="Copy message"
                        aria-label="Copy message"
                        className="rounded p-1 text-ink-muted transition hover:bg-surface-hover hover:text-ink"
                      >
                        {copiedId === entry.id ? (
                          <Check className="h-3 w-3 text-ok-text" />
                        ) : (
                          <Copy className="h-3 w-3" />
                        )}
                      </button>
                    </div>
                    <p className="mt-1.5 text-[13px] leading-relaxed whitespace-pre-wrap text-ink">
                      {entry.text}
                    </p>
                  </div>
                </div>
              );
            })}
            {filteredChat.length > visibleLimit && (
              <div className="p-3 text-center">
                <button
                  type="button"
                  onClick={() => setVisibleLimit((n) => n + HISTORY_PAGE_SIZE)}
                  className="rounded-lg border border-line-strong bg-surface-subtle px-4 py-1.5 text-xs font-medium text-ink-secondary transition hover:bg-surface-hover hover:text-ink"
                >
                  Show more ({filteredChat.length - visibleLimit} remaining)
                </button>
              </div>
            )}
          </div>
        )
      ) : filteredAudit.length === 0 ? (
        <div className="flex flex-col items-center justify-center rounded-xl border border-line bg-surface py-16 text-center">
          <Activity className="h-8 w-8 text-ink-muted/60" />
          <p className="mt-3 text-sm font-medium text-ink">
            {auditEntries.length === 0
              ? "No Computer-Use actions recorded yet"
              : "No matching audit entries"}
          </p>
          <p className="mt-1 text-xs text-ink-muted">
            {auditEntries.length === 0
              ? "Every desktop observation, click, keystroke, confirmation, and kill-switch event is audited here."
              : "Try a different search keyword."}
          </p>
        </div>
      ) : (
        <div className="divide-y divide-line rounded-xl border border-line bg-surface">
          {filteredAudit.slice(0, visibleLimit).map((item) => {
            const statusClass =
              item.status === "executed"
                ? "border-ok-border bg-ok-soft text-ok-text"
                : item.status === "denied" || item.status === "blocked"
                  ? "border-warn-border bg-warn-soft text-warn-text"
                  : "border-danger-border bg-danger-soft text-danger-text";

            return (
              <div key={item.id} className="space-y-1.5 p-4 text-xs">
                <div className="flex flex-wrap items-center gap-2">
                  <span className="font-mono font-semibold text-agent-text">
                    {item.tool_name}
                  </span>
                  <span
                    className={`rounded border px-1.5 py-0.5 text-[10px] font-medium uppercase ${statusClass}`}
                  >
                    {item.status}
                  </span>
                  <span className="text-[11px] text-ink-muted">
                    {item.risk_level.replace("_", " ")} &middot; {item.confirmation}
                    {item.duration_ms > 0 ? ` · ${item.duration_ms}ms` : ""}
                  </span>
                  <span className="ml-auto text-[11px] text-ink-muted">
                    {formatTimestamp(item.timestamp)}
                  </span>
                </div>

                <p className="text-[13px] font-medium text-ink">{item.summary}</p>
                {item.result_preview && (
                  <p className="text-xs text-ink-secondary">{item.result_preview}</p>
                )}
                {item.arguments_json && item.arguments_json !== "{}" && (
                  <div className="pt-0.5">
                    <button
                      type="button"
                      onClick={() =>
                        setExpandedAuditId((prev) => (prev === item.id ? null : item.id))
                      }
                      className="inline-flex items-center gap-1 text-[11px] font-medium text-accent-text hover:underline"
                    >
                      {expandedAuditId === item.id ? (
                        <ChevronDown className="h-3 w-3" />
                      ) : (
                        <ChevronRight className="h-3 w-3" />
                      )}
                      <span>
                        {expandedAuditId === item.id ? "Hide arguments" : "Inspect arguments"}
                      </span>
                    </button>
                    {expandedAuditId === item.id && (
                      <pre className="mt-1.5 overflow-x-auto rounded-lg border border-line bg-surface-subtle p-2.5 font-mono text-[11px] text-ink-secondary">
                        {item.arguments_json}
                      </pre>
                    )}
                  </div>
                )}
              </div>
            );
          })}
          {filteredAudit.length > visibleLimit && (
            <div className="p-3 text-center">
              <button
                type="button"
                onClick={() => setVisibleLimit((n) => n + HISTORY_PAGE_SIZE)}
                className="rounded-lg border border-line-strong bg-surface-subtle px-4 py-1.5 text-xs font-medium text-ink-secondary transition hover:bg-surface-hover hover:text-ink"
              >
                Show more ({filteredAudit.length - visibleLimit} remaining)
              </button>
            </div>
          )}
        </div>
      )}
    </div>
  );
}

function formatTimestamp(iso: string): string {
  try {
    const d = new Date(iso);
    if (Number.isNaN(d.getTime())) return iso;
    return d.toLocaleString(undefined, {
      month: "short",
      day: "numeric",
      hour: "2-digit",
      minute: "2-digit",
    });
  } catch {
    return iso;
  }
}
