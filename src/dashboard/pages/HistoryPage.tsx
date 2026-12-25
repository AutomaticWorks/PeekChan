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
  const { config, pushToast } = useDashboardStore(
    useShallow((s) => ({
      config: s.config,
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

  const isDark = (config?.theme ?? "dark") === "dark";
  const cardBg = isDark
    ? "border-slate-800/80 bg-slate-900/60"
    : "border-slate-200 bg-white";
  const inputBg = isDark
    ? "border-slate-700 bg-slate-950 text-slate-100"
    : "border-slate-300 bg-slate-50 text-slate-900";
  const activeCount = subTab === "chat" ? entries.length : auditEntries.length;

  return (
    <div className="space-y-5">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h2 className="text-xl font-bold tracking-tight">History &amp; Action Audit Log</h2>
          <p className="text-sm text-slate-400">
            {entries.length} message{entries.length === 1 ? "" : "s"} &bull; {auditEntries.length}{" "}
            audited computer-use action{auditEntries.length === 1 ? "" : "s"} stored locally.
          </p>
        </div>

        <div className="flex items-center gap-2">
          <button
            type="button"
            onClick={() => void handleExport()}
            disabled={activeCount === 0}
            className={`inline-flex items-center gap-1.5 rounded-xl border px-3 py-2 text-xs font-medium transition disabled:opacity-40 ${
              isDark
                ? "border-slate-700 bg-slate-900 text-slate-200 hover:bg-slate-800"
                : "border-slate-300 bg-white text-slate-700 hover:bg-slate-100"
            }`}
          >
            <Download className="h-3.5 w-3.5" />
            <span>Export</span>
          </button>

          <button
            type="button"
            onClick={() => void handleClear()}
            disabled={activeCount === 0}
            className={`inline-flex items-center gap-1.5 rounded-xl border px-3 py-2 text-xs font-medium transition disabled:opacity-40 ${
              confirmClear
                ? "border-rose-500 bg-rose-500 text-white"
                : isDark
                  ? "border-rose-500/30 bg-rose-500/10 text-rose-400 hover:bg-rose-500/20"
                  : "border-rose-300 bg-rose-50 text-rose-700 hover:bg-rose-100"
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
      <div
        className={`inline-flex rounded-xl border p-1 ${
          isDark
            ? "border-slate-800 bg-slate-900/70"
            : "border-slate-200 bg-slate-100/80"
        }`}
      >
        <button
          type="button"
          onClick={() => {
            clearConfirmTimer();
            setSubTab("chat");
            setConfirmClear(false);
          }}
          className={`inline-flex items-center gap-2 rounded-lg px-3.5 py-1.5 text-xs font-semibold transition ${
            subTab === "chat"
              ? isDark
                ? "bg-sky-500/20 text-sky-300 ring-1 ring-sky-400/30"
                : "bg-white text-sky-700 shadow-xs ring-1 ring-slate-200"
              : "text-slate-400 hover:text-slate-200"
          }`}
        >
          <MessageSquare className="h-3.5 w-3.5" />
          <span>Conversation ({entries.length})</span>
        </button>

        <button
          type="button"
          onClick={() => {
            clearConfirmTimer();
            setSubTab("audit");
            setConfirmClear(false);
          }}
          className={`inline-flex items-center gap-2 rounded-lg px-3.5 py-1.5 text-xs font-semibold transition ${
            subTab === "audit"
              ? isDark
                ? "bg-indigo-500/20 text-indigo-300 ring-1 ring-indigo-400/30"
                : "bg-white text-indigo-700 shadow-xs ring-1 ring-slate-200"
              : "text-slate-400 hover:text-slate-200"
          }`}
        >
          <ShieldCheck className="h-3.5 w-3.5" />
          <span>Audit Log ({auditEntries.length})</span>
        </button>
      </div>

      {/* Search Bar */}
      <div className="relative">
        <Search className="pointer-events-none absolute top-1/2 left-3.5 h-4 w-4 -translate-y-1/2 text-slate-400" />
        <input
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          placeholder={
            subTab === "chat"
              ? "Search messages, moods, or model IDs..."
              : "Search tools, actions, statuses, or results..."
          }
          className={`w-full rounded-xl border py-2.5 pr-4 pl-10 text-sm outline-none focus:border-sky-500 ${inputBg}`}
        />
      </div>

      {loading ? (
        <div className={`rounded-2xl border p-12 text-center text-sm text-slate-400 ${cardBg}`}>
          Loading logs...
        </div>
      ) : subTab === "chat" ? (
        filteredChat.length === 0 ? (
          <div
            className={`flex flex-col items-center justify-center rounded-2xl border py-16 text-center ${cardBg}`}
          >
            <History className="h-10 w-10 text-slate-500" />
            <p className="mt-3 text-sm font-medium">
              {entries.length === 0 ? "No conversation history yet" : "No matching messages"}
            </p>
            <p className="mt-1 text-xs text-slate-400">
              {entries.length === 0
                ? "Click Start PeekChan and send a message from the overlay to begin chatting."
                : "Try a different search keyword."}
            </p>
          </div>
        ) : (
          <div
            className={`divide-y rounded-2xl border ${cardBg} ${
              isDark ? "divide-slate-800/70" : "divide-slate-200"
            }`}
          >
            {filteredChat.slice(0, visibleLimit).map((entry) => {
              const isUser = entry.role === "user";
              const timeLabel = formatTimestamp(entry.timestamp);
              return (
                <div key={entry.id} className="flex items-start gap-3 p-4">
                  <div
                    className={`mt-0.5 flex h-8 w-8 shrink-0 items-center justify-center rounded-xl ${
                      isUser
                        ? "bg-slate-700/60 text-slate-200"
                        : "bg-sky-500/15 text-sky-400 ring-1 ring-sky-400/25"
                    }`}
                  >
                    {isUser ? <User className="h-4 w-4" /> : <Sparkles className="h-4 w-4" />}
                  </div>
                  <div className="min-w-0 flex-1">
                    <div className="flex flex-wrap items-center gap-2 text-xs">
                      <span className="font-semibold">{isUser ? "You" : "PeekChan"}</span>
                      {entry.mood && (
                        <span className="rounded-md bg-sky-500/15 px-1.5 py-0.5 font-mono text-[10px] text-sky-400">
                          mood:{entry.mood}
                        </span>
                      )}
                      {entry.model && (
                        <span
                          className={`rounded-md px-1.5 py-0.5 font-mono text-[10px] ${
                            isDark
                              ? "bg-slate-800/70 text-slate-400"
                              : "bg-slate-100 text-slate-600"
                          }`}
                        >
                          {entry.model}
                        </span>
                      )}
                      <span className="ml-auto text-[11px] text-slate-500">{timeLabel}</span>
                      <button
                        type="button"
                        onClick={() => void handleCopyMessage(entry.id, entry.text)}
                        title="Copy message"
                        aria-label="Copy message"
                        className={`rounded-md p-1 transition ${
                          isDark
                            ? "text-slate-500 hover:bg-slate-800 hover:text-sky-300"
                            : "text-slate-400 hover:bg-slate-100 hover:text-sky-600"
                        }`}
                      >
                        {copiedId === entry.id ? (
                          <Check className="h-3 w-3 text-emerald-400" />
                        ) : (
                          <Copy className="h-3 w-3" />
                        )}
                      </button>
                    </div>
                    <p className="mt-1.5 text-sm leading-relaxed whitespace-pre-wrap">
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
                  className={`rounded-xl px-4 py-1.5 text-xs font-semibold transition ${
                    isDark
                      ? "bg-slate-800 text-sky-300 hover:bg-slate-700"
                      : "bg-slate-100 text-sky-700 hover:bg-slate-200"
                  }`}
                >
                  Show more ({filteredChat.length - visibleLimit} remaining)
                </button>
              </div>
            )}
          </div>
        )
      ) : filteredAudit.length === 0 ? (
        <div
          className={`flex flex-col items-center justify-center rounded-2xl border py-16 text-center ${cardBg}`}
        >
          <Activity className="h-10 w-10 text-slate-500" />
          <p className="mt-3 text-sm font-medium">
            {auditEntries.length === 0
              ? "No Computer-Use actions recorded yet"
              : "No matching audit entries"}
          </p>
          <p className="mt-1 text-xs text-slate-400">
            {auditEntries.length === 0
              ? "Every desktop observation, click, keystroke, confirmation, and kill-switch event is audited here."
              : "Try a different search keyword."}
          </p>
        </div>
      ) : (
        <div
          className={`divide-y rounded-2xl border ${cardBg} ${
            isDark ? "divide-slate-800/70" : "divide-slate-200"
          }`}
        >
          {filteredAudit.slice(0, visibleLimit).map((item) => {
            const statusClass =
              item.status === "executed"
                ? "bg-emerald-500/15 text-emerald-400"
                : item.status === "denied" || item.status === "blocked"
                  ? "bg-amber-500/15 text-amber-400"
                  : "bg-rose-500/15 text-rose-400";

            return (
              <div key={item.id} className="space-y-1.5 p-4 text-xs">
                <div className="flex flex-wrap items-center gap-2">
                  <span className="font-mono font-semibold text-indigo-400">{item.tool_name}</span>
                  <span className={`rounded-full px-2 py-0.5 text-[10px] font-semibold uppercase ${statusClass}`}>
                    {item.status}
                  </span>
                  <span className="text-[11px] text-slate-400">
                    {item.risk_level.replace("_", " ")} &bull; {item.confirmation}
                    {item.duration_ms > 0 ? ` • ${item.duration_ms}ms` : ""}
                  </span>
                  <span className="ml-auto text-[11px] text-slate-500">
                    {formatTimestamp(item.timestamp)}
                  </span>
                </div>

                <p className="text-sm font-medium">{item.summary}</p>
                {item.result_preview && (
                  <p className="text-xs text-slate-400">{item.result_preview}</p>
                )}
                {item.arguments_json && item.arguments_json !== "{}" && (
                  <div className="pt-0.5">
                    <button
                      type="button"
                      onClick={() =>
                        setExpandedAuditId((prev) => (prev === item.id ? null : item.id))
                      }
                      className="inline-flex items-center gap-1 text-[11px] font-medium text-sky-400 hover:underline"
                    >
                      {expandedAuditId === item.id ? (
                        <ChevronDown className="h-3 w-3" />
                      ) : (
                        <ChevronRight className="h-3 w-3" />
                      )}
                      <span>{expandedAuditId === item.id ? "Hide arguments" : "Inspect arguments"}</span>
                    </button>
                    {expandedAuditId === item.id && (
                      <pre
                        className={`mt-1.5 overflow-x-auto rounded-lg border p-2 font-mono text-[11px] ${
                          isDark
                            ? "border-slate-800 bg-slate-950/80 text-slate-300"
                            : "border-slate-200 bg-slate-50 text-slate-700"
                        }`}
                      >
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
                className={`rounded-xl px-4 py-1.5 text-xs font-semibold transition ${
                  isDark
                    ? "bg-slate-800 text-indigo-300 hover:bg-slate-700"
                    : "bg-slate-100 text-indigo-700 hover:bg-slate-200"
                }`}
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
