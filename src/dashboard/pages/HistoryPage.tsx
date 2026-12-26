import { useCallback, useDeferredValue, useEffect, useMemo, useRef, useState } from "react";
import { save } from "@tauri-apps/plugin-dialog";
import { useShallow } from "zustand/react/shallow";
import {
  Activity,
  Brain,
  Check,
  ChevronDown,
  ChevronRight,
  Copy,
  Download,
  History,
  MessageSquare,
  MessageSquarePlus,
  Pencil,
  Pin,
  Plus,
  Search,
  ShieldCheck,
  Sparkles,
  Trash2,
  User,
  X,
} from "lucide-react";
import { useDashboardStore } from "../../shared/store";
import { tauriClient } from "../../shared/tauriClient";
import type {
  ActionAuditEntry,
  ChatHistoryEntry,
  ChatSearchHit,
  ChatSessionSummary,
  MemoryCategory,
  MemoryEntry,
} from "../../shared/types";

type HistorySubTab = "chat" | "memory" | "audit";

const HISTORY_PAGE_SIZE = 60;
const MEMORY_CATEGORIES: MemoryCategory[] = [
  "profile",
  "preference",
  "project",
  "rule",
  "fact",
];

export function HistoryPage() {
  const { config, patchConfig, patchConfigDebounced, pushToast } = useDashboardStore(
    useShallow((s) => ({
      config: s.config,
      patchConfig: s.patchConfig,
      patchConfigDebounced: s.patchConfigDebounced,
      pushToast: s.pushToast,
    })),
  );

  const [subTab, setSubTab] = useState<HistorySubTab>("chat");
  const [sessions, setSessions] = useState<ChatSessionSummary[]>([]);
  const [activeSessionId, setActiveSessionId] = useState<string>("");
  const [entries, setEntries] = useState<ChatHistoryEntry[]>([]);
  const [memories, setMemories] = useState<MemoryEntry[]>([]);
  const [auditEntries, setAuditEntries] = useState<ActionAuditEntry[]>([]);

  const [query, setQuery] = useState("");
  const deferredQuery = useDeferredValue(query);
  const [searchAllSessions, setSearchAllSessions] = useState(false);
  const [globalSearchHits, setGlobalSearchHits] = useState<ChatSearchHit[]>([]);
  const [visibleLimit, setVisibleLimit] = useState(HISTORY_PAGE_SIZE);
  const [loading, setLoading] = useState(true);
  const [confirmClear, setConfirmClear] = useState(false);
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [expandedAuditId, setExpandedAuditId] = useState<string | null>(null);

  // Session rename / delete state
  const [renamingSessionId, setRenamingSessionId] = useState<string | null>(null);
  const [renameDraft, setRenameDraft] = useState("");
  const [confirmDeleteSessionId, setConfirmDeleteSessionId] = useState<string | null>(null);

  // Memory management state
  const [memoryCategoryFilter, setMemoryCategoryFilter] = useState<string>("all");
  const [newMemoryCategory, setNewMemoryCategory] = useState<MemoryCategory>("fact");
  const [newMemoryContent, setNewMemoryContent] = useState("");
  const [newMemoryPinned, setNewMemoryPinned] = useState(false);
  const [savingMemory, setSavingMemory] = useState(false);
  const [editingMemoryId, setEditingMemoryId] = useState<string | null>(null);
  const [editMemoryCategory, setEditMemoryCategory] = useState<MemoryCategory>("fact");
  const [editMemoryContent, setEditMemoryContent] = useState("");

  const mountedRef = useRef(true);
  const chatSeqRef = useRef(0);
  const memorySeqRef = useRef(0);
  const auditSeqRef = useRef(0);
  const searchSeqRef = useRef(0);
  const confirmTimerRef = useRef<number | null>(null);
  const deleteSessionTimerRef = useRef<number | null>(null);
  const copiedTimerRef = useRef<number | null>(null);

  const clearConfirmTimer = useCallback(() => {
    if (confirmTimerRef.current !== null) {
      window.clearTimeout(confirmTimerRef.current);
      confirmTimerRef.current = null;
    }
  }, []);

  const clearDeleteSessionTimer = useCallback(() => {
    if (deleteSessionTimerRef.current !== null) {
      window.clearTimeout(deleteSessionTimerRef.current);
      deleteSessionTimerRef.current = null;
    }
  }, []);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      clearConfirmTimer();
      clearDeleteSessionTimer();
      if (copiedTimerRef.current !== null) {
        window.clearTimeout(copiedTimerRef.current);
        copiedTimerRef.current = null;
      }
    };
  }, [clearConfirmTimer, clearDeleteSessionTimer]);

  const refreshChat = useCallback(async () => {
    const seq = ++chatSeqRef.current;
    const [sessionList, activeId, chatList] = await Promise.all([
      tauriClient.listChatSessions(),
      tauriClient.getActiveSessionId(),
      tauriClient.getChatHistory(),
    ]);
    if (mountedRef.current && seq === chatSeqRef.current) {
      setSessions(sessionList);
      setActiveSessionId(activeId);
      setEntries(chatList);
    }
  }, []);

  const refreshMemories = useCallback(async () => {
    const seq = ++memorySeqRef.current;
    const memList = await tauriClient.listMemories();
    if (mountedRef.current && seq === memorySeqRef.current) {
      setMemories(memList);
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
      await Promise.all([refreshChat(), refreshMemories(), refreshAudit()]);
    } catch (err) {
      if (mountedRef.current) {
        pushToast(`Failed to load history: ${String(err)}`, "error");
      }
    } finally {
      if (mountedRef.current) {
        setLoading(false);
      }
    }
  }, [pushToast, refreshAudit, refreshChat, refreshMemories]);

  useEffect(() => {
    void loadAll();
    let disposed = false;
    const unlisteners: Array<() => void> = [];
    void Promise.allSettled([
      tauriClient.onHistoryUpdated(() => {
        void refreshChat().catch(() => {});
      }),
      tauriClient.onMemoryUpdated(() => {
        void refreshMemories().catch(() => {});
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
  }, [loadAll, refreshAudit, refreshChat, refreshMemories]);

  // Cross-session SQLite FTS5 search when toggled on
  useEffect(() => {
    const trimmed = deferredQuery.trim();
    if (subTab !== "chat" || !searchAllSessions || !trimmed) {
      setGlobalSearchHits([]);
      return;
    }
    const seq = ++searchSeqRef.current;
    void tauriClient
      .searchChatMessages(trimmed, 60)
      .then((hits) => {
        if (mountedRef.current && seq === searchSeqRef.current) {
          setGlobalSearchHits(hits);
        }
      })
      .catch(() => {
        if (mountedRef.current && seq === searchSeqRef.current) {
          setGlobalSearchHits([]);
        }
      });
  }, [subTab, searchAllSessions, deferredQuery]);

  useEffect(() => {
    setVisibleLimit(HISTORY_PAGE_SIZE);
  }, [subTab, deferredQuery, activeSessionId, memoryCategoryFilter, searchAllSessions]);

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

  const filteredMemories = useMemo(() => {
    const q = deferredQuery.trim().toLowerCase();
    return memories.filter((m) => {
      if (memoryCategoryFilter !== "all" && m.category !== memoryCategoryFilter) {
        return false;
      }
      if (!q) return true;
      return (
        m.content.toLowerCase().includes(q) ||
        m.category.toLowerCase().includes(q) ||
        m.source.toLowerCase().includes(q)
      );
    });
  }, [memories, memoryCategoryFilter, deferredQuery]);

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

  // ── Session Actions ────────────────────────────────────────────────────────

  const handleCreateSession = async () => {
    try {
      await tauriClient.createChatSession();
      setSearchAllSessions(false);
      await refreshChat();
      pushToast("Started a new conversation session", "success");
    } catch (err) {
      pushToast(`Failed to create session: ${String(err)}`, "error");
    }
  };

  const handleSwitchSession = async (sessionId: string) => {
    if (sessionId === activeSessionId) return;
    try {
      await tauriClient.switchChatSession(sessionId);
      setSearchAllSessions(false);
      await refreshChat();
    } catch (err) {
      pushToast(`Failed to switch session: ${String(err)}`, "error");
    }
  };

  const handleCommitRename = async (sessionId: string) => {
    const trimmed = renameDraft.trim();
    setRenamingSessionId(null);
    if (!trimmed) return;
    try {
      await tauriClient.renameChatSession(sessionId, trimmed);
      await refreshChat();
      pushToast("Renamed session", "success");
    } catch (err) {
      pushToast(`Failed to rename session: ${String(err)}`, "error");
    }
  };

  const handleDeleteSession = async (sessionId: string) => {
    if (confirmDeleteSessionId !== sessionId) {
      setConfirmDeleteSessionId(sessionId);
      clearDeleteSessionTimer();
      deleteSessionTimerRef.current = window.setTimeout(() => {
        deleteSessionTimerRef.current = null;
        if (mountedRef.current) {
          setConfirmDeleteSessionId((prev) => (prev === sessionId ? null : prev));
        }
      }, 3800);
      return;
    }
    clearDeleteSessionTimer();
    setConfirmDeleteSessionId(null);
    try {
      await tauriClient.deleteChatSession(sessionId);
      await refreshChat();
      pushToast("Deleted conversation session", "info");
    } catch (err) {
      pushToast(`Failed to delete session: ${String(err)}`, "error");
    }
  };

  // ── Memory Actions ─────────────────────────────────────────────────────────

  const handleAddMemory = async () => {
    const trimmed = newMemoryContent.trim();
    if (!trimmed) return;
    setSavingMemory(true);
    try {
      await tauriClient.addMemory(newMemoryCategory, trimmed, newMemoryPinned);
      if (mountedRef.current) {
        setNewMemoryContent("");
        setNewMemoryPinned(false);
      }
      await refreshMemories();
      pushToast("Saved to PeekChan's long-term memory", "success");
    } catch (err) {
      pushToast(`Failed to save memory: ${String(err)}`, "error");
    } finally {
      if (mountedRef.current) setSavingMemory(false);
    }
  };

  const handleTogglePinMemory = async (mem: MemoryEntry) => {
    try {
      await tauriClient.updateMemory({ id: mem.id, pinned: !mem.pinned });
      await refreshMemories();
    } catch (err) {
      pushToast(`Failed to update pin: ${String(err)}`, "error");
    }
  };

  const handleSaveEditMemory = async (id: string) => {
    const trimmed = editMemoryContent.trim();
    if (!trimmed) return;
    try {
      await tauriClient.updateMemory({
        id,
        category: editMemoryCategory,
        content: trimmed,
      });
      setEditingMemoryId(null);
      await refreshMemories();
      pushToast("Updated memory entry", "success");
    } catch (err) {
      pushToast(`Failed to update memory: ${String(err)}`, "error");
    }
  };

  const handleDeleteMemory = async (id: string) => {
    try {
      await tauriClient.deleteMemory(id);
      await refreshMemories();
      pushToast("Removed memory entry", "info");
    } catch (err) {
      pushToast(`Failed to delete memory: ${String(err)}`, "error");
    }
  };

  // ── Shared Clear / Copy / Export Actions ───────────────────────────────────

  const activeCount =
    subTab === "chat"
      ? entries.length
      : subTab === "memory"
        ? memories.length
        : auditEntries.length;

  const handleClear = async () => {
    if (activeCount === 0) return;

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
        await tauriClient.clearChatHistory(activeSessionId || undefined);
        await refreshChat();
        pushToast("Cleared current session messages", "info");
      } catch (err) {
        pushToast(`Failed to clear history: ${String(err)}`, "error");
      }
    } else if (subTab === "memory") {
      try {
        await tauriClient.clearMemories();
        memorySeqRef.current++;
        if (mountedRef.current) setMemories([]);
        pushToast("All long-term memories cleared", "info");
      } catch (err) {
        pushToast(`Failed to clear memories: ${String(err)}`, "error");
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
      const title =
        subTab === "chat"
          ? "Export PeekChan Conversation Session"
          : subTab === "memory"
            ? "Export PeekChan Long-Term Memory"
            : "Export Computer-Use Action Audit Log";
      const defaultPath =
        subTab === "chat"
          ? "peekchan-history.md"
          : subTab === "memory"
            ? "peekchan-memory.md"
            : "peekchan-audit-log.md";

      const dest = await save({
        title,
        defaultPath,
        filters: [
          { name: "Markdown Report", extensions: ["md"] },
          { name: "JSON Data", extensions: ["json"] },
        ],
      });
      if (!dest) return;

      if (subTab === "chat") {
        await tauriClient.exportChatHistory(dest, activeSessionId || undefined);
        pushToast("Exported conversation session", "success");
      } else if (subTab === "memory") {
        await tauriClient.exportMemories(dest);
        pushToast("Exported long-term memories", "success");
      } else {
        await tauriClient.exportActionAuditLog(dest);
        pushToast("Exported action audit log", "success");
      }
    } catch (err) {
      pushToast(`Failed to export: ${String(err)}`, "error");
    }
  };

  const activeSession = sessions.find((s) => s.id === activeSessionId) ?? sessions[0] ?? null;

  return (
    <div className="space-y-5">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h2 className="text-lg font-semibold tracking-tight text-ink">
            History, Memory &amp; Audit Log
          </h2>
          <p className="text-[13px] text-ink-secondary">
            {sessions.length} session{sessions.length === 1 ? "" : "s"} &middot;{" "}
            {memories.length} saved memor{memories.length === 1 ? "y" : "ies"} &middot;{" "}
            {auditEntries.length} audited action{auditEntries.length === 1 ? "" : "s"} stored in
            local SQLite.
          </p>
        </div>

        <div className="flex items-center gap-2">
          {subTab === "chat" && (
            <button
              type="button"
              onClick={() => void handleCreateSession()}
              className="inline-flex items-center gap-1.5 rounded-lg bg-accent px-3 py-1.5 text-xs font-medium text-accent-fg shadow-[inset_0_1px_0_rgba(255,255,255,0.14)] transition hover:bg-accent-hover"
            >
              <MessageSquarePlus className="h-3.5 w-3.5" />
              <span>New Chat</span>
            </button>
          )}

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
                ? `Confirm Clear ${
                    subTab === "chat"
                      ? "Session"
                      : subTab === "memory"
                        ? "Memories"
                        : "Audit"
                  }?`
                : `Clear ${
                    subTab === "chat"
                      ? "Session"
                      : subTab === "memory"
                        ? "Memories"
                        : "Audit"
                  }`}
            </span>
          </button>
        </div>
      </div>

      {/* Sub-tab Switcher */}
      <div className="inline-flex flex-wrap rounded-lg border border-line bg-surface-subtle p-0.5">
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
          <span>Conversations ({sessions.length})</span>
        </button>

        <button
          type="button"
          onClick={() => {
            clearConfirmTimer();
            setSubTab("memory");
            setConfirmClear(false);
          }}
          className={`inline-flex items-center gap-2 rounded-md px-3.5 py-1.5 text-xs font-medium transition ${
            subTab === "memory"
              ? "bg-surface-active text-ink shadow-[0_1px_2px_rgba(0,0,0,0.08)] ring-1 ring-line"
              : "text-ink-secondary hover:text-ink"
          }`}
        >
          <Brain
            className={`h-3.5 w-3.5 ${subTab === "memory" ? "text-accent-text" : "text-ink-muted"}`}
          />
          <span>Long-Term Memory ({memories.length})</span>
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

      {/* Session Switcher Strip (Conversation Sub-tab) */}
      {subTab === "chat" && sessions.length > 0 && (
        <div className="space-y-2 rounded-xl border border-line bg-surface p-3.5">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <span className="text-[11px] font-medium text-ink-muted">
              Active Session:{" "}
              <strong className="font-semibold text-ink">
                {activeSession?.title ?? "New Chat"}
              </strong>
            </span>
            <label className="inline-flex cursor-pointer items-center gap-1.5 text-[11px] text-ink-secondary">
              <input
                type="checkbox"
                checked={searchAllSessions}
                onChange={(e) => setSearchAllSessions(e.target.checked)}
                className="h-3.5 w-3.5 rounded accent-accent"
              />
              <span>Search across all sessions (FTS5)</span>
            </label>
          </div>

          <div className="flex gap-2 overflow-x-auto pb-1">
            {sessions.map((s) => {
              const isActive = s.id === activeSessionId;
              const isRenaming = renamingSessionId === s.id;
              return (
                <div
                  key={s.id}
                  className={`group flex shrink-0 items-center gap-1.5 rounded-lg border px-2.5 py-1.5 text-xs transition ${
                    isActive
                      ? "border-accent-border bg-accent-soft text-accent-text"
                      : "border-line bg-surface-subtle text-ink-secondary hover:border-line-strong hover:text-ink"
                  }`}
                >
                  {isRenaming ? (
                    <form
                      onSubmit={(e) => {
                        e.preventDefault();
                        void handleCommitRename(s.id);
                      }}
                      className="flex items-center gap-1"
                    >
                      <input
                        autoFocus
                        value={renameDraft}
                        onChange={(e) => setRenameDraft(e.target.value)}
                        onBlur={() => void handleCommitRename(s.id)}
                        onKeyDown={(e) => {
                          if (e.key === "Escape") setRenamingSessionId(null);
                        }}
                        className="w-32 rounded border border-accent bg-surface px-1.5 py-0.5 text-xs text-ink outline-none"
                      />
                    </form>
                  ) : (
                    <button
                      type="button"
                      onClick={() => void handleSwitchSession(s.id)}
                      className="flex max-w-[180px] items-center gap-1.5 text-left"
                    >
                      <span className="truncate font-medium">{s.title}</span>
                      <span className="rounded bg-surface px-1.5 py-0.5 font-mono text-[10px] text-ink-muted">
                        {s.message_count}
                      </span>
                    </button>
                  )}

                  {!isRenaming && (
                    <button
                      type="button"
                      title="Rename session"
                      aria-label={`Rename session ${s.title}`}
                      onClick={() => {
                        setRenamingSessionId(s.id);
                        setRenameDraft(s.title);
                      }}
                      className="rounded p-0.5 text-ink-muted opacity-70 transition hover:bg-surface hover:text-ink hover:opacity-100"
                    >
                      <Pencil className="h-3 w-3" />
                    </button>
                  )}

                  {sessions.length > 1 && !isRenaming && (
                    <button
                      type="button"
                      title={
                        confirmDeleteSessionId === s.id
                          ? "Click again to confirm delete"
                          : "Delete session"
                      }
                      aria-label={`Delete session ${s.title}`}
                      onClick={() => void handleDeleteSession(s.id)}
                      className={`rounded p-0.5 transition ${
                        confirmDeleteSessionId === s.id
                          ? "bg-danger text-accent-fg"
                          : "text-ink-muted opacity-70 hover:bg-danger-soft hover:text-danger-text hover:opacity-100"
                      }`}
                    >
                      <Trash2 className="h-3 w-3" />
                    </button>
                  )}
                </div>
              );
            })}
          </div>
        </div>
      )}

      {/* Long-Term Memory Controls & Add Form (Memory Sub-tab) */}
      {subTab === "memory" && config && (
        <div className="space-y-4 rounded-xl border border-line bg-surface p-5">
          <div className="grid grid-cols-1 gap-3 md:grid-cols-3">
            <label className="flex cursor-pointer items-start justify-between gap-3 rounded-lg border border-line bg-surface-subtle p-3">
              <div>
                <p className="text-xs font-semibold text-ink">Enable Long-Term Memory</p>
                <p className="mt-0.5 text-[11px] text-ink-muted">
                  Inject pinned and relevant memories into every conversation.
                </p>
              </div>
              <input
                type="checkbox"
                checked={config.memory.enabled}
                onChange={(e) =>
                  void patchConfig((c) => ({
                    ...c,
                    memory: { ...c.memory, enabled: e.target.checked },
                  }))
                }
                className="mt-0.5 h-4 w-4 shrink-0 accent-accent"
              />
            </label>

            <label className="flex cursor-pointer items-start justify-between gap-3 rounded-lg border border-line bg-surface-subtle p-3">
              <div>
                <p className="text-xs font-semibold text-ink">Auto-Remember Tools</p>
                <p className="mt-0.5 text-[11px] text-ink-muted">
                  Allow PeekChan to save or forget durable facts via built-in memory tools.
                </p>
              </div>
              <input
                type="checkbox"
                disabled={!config.memory.enabled}
                checked={config.memory.auto_remember_tools}
                onChange={(e) =>
                  void patchConfig((c) => ({
                    ...c,
                    memory: { ...c.memory, auto_remember_tools: e.target.checked },
                  }))
                }
                className="mt-0.5 h-4 w-4 shrink-0 accent-accent disabled:opacity-50"
              />
            </label>

            <label className="flex cursor-pointer items-start justify-between gap-3 rounded-lg border border-line bg-surface-subtle p-3">
              <div>
                <p className="text-xs font-semibold text-ink">Cross-Session Recall</p>
                <p className="mt-0.5 text-[11px] text-ink-muted">
                  Surface relevant snippets from earlier chats using local SQLite FTS5.
                </p>
              </div>
              <input
                type="checkbox"
                disabled={!config.memory.enabled}
                checked={config.memory.episodic_recall_enabled}
                onChange={(e) =>
                  void patchConfig((c) => ({
                    ...c,
                    memory: { ...c.memory, episodic_recall_enabled: e.target.checked },
                  }))
                }
                className="mt-0.5 h-4 w-4 shrink-0 accent-accent disabled:opacity-50"
              />
            </label>
          </div>

          <div className="flex flex-wrap items-center justify-between gap-3 rounded-lg border border-line bg-surface-subtle px-3.5 py-2.5 text-xs">
            <span className="font-medium text-ink-secondary">
              Max memories injected per turn:{" "}
              <strong className="font-mono text-ink">
                {config.memory.max_injected_memories}
              </strong>
            </span>
            <input
              type="range"
              min={3}
              max={30}
              step={1}
              disabled={!config.memory.enabled}
              value={config.memory.max_injected_memories}
              onChange={(e) => {
                const max = Number(e.target.value);
                patchConfigDebounced((c) => ({
                  ...c,
                  memory: { ...c.memory, max_injected_memories: max },
                }));
              }}
              className="pc-range w-44 disabled:opacity-50"
            />
          </div>

          {/* Add New Memory Form */}
          <form
            onSubmit={(e) => {
              e.preventDefault();
              void handleAddMemory();
            }}
            className="flex flex-col gap-2 sm:flex-row sm:items-center"
          >
            <select
              value={newMemoryCategory}
              onChange={(e) => setNewMemoryCategory(e.target.value as MemoryCategory)}
              aria-label="Memory category"
              className="rounded-lg border border-line-strong bg-surface-subtle px-2.5 py-2 text-xs font-medium text-ink outline-none focus:border-accent"
            >
              {MEMORY_CATEGORIES.map((cat) => (
                <option key={cat} value={cat} className="bg-surface text-ink">
                  {cat}
                </option>
              ))}
            </select>

            <input
              type="text"
              value={newMemoryContent}
              onChange={(e) => setNewMemoryContent(e.target.value)}
              placeholder="Add a fact PeekChan should always remember (e.g. Call me Alex; I write Rust)..."
              className="min-w-0 flex-1 rounded-lg border border-line-strong bg-surface-subtle px-3 py-2 text-xs text-ink placeholder-ink-muted outline-none focus:border-accent"
            />

            <label className="inline-flex cursor-pointer items-center gap-1.5 rounded-lg border border-line bg-surface-subtle px-2.5 py-2 text-xs text-ink-secondary">
              <input
                type="checkbox"
                checked={newMemoryPinned}
                onChange={(e) => setNewMemoryPinned(e.target.checked)}
                className="h-3.5 w-3.5 rounded accent-accent"
              />
              <span>Pin</span>
            </label>

            <button
              type="submit"
              disabled={savingMemory || !newMemoryContent.trim()}
              className="inline-flex items-center justify-center gap-1.5 rounded-lg bg-accent px-3.5 py-2 text-xs font-medium text-accent-fg transition hover:bg-accent-hover disabled:opacity-40"
            >
              <Plus className="h-3.5 w-3.5" />
              <span>Add</span>
            </button>
          </form>

          {/* Category Filter Chips */}
          <div className="flex flex-wrap items-center gap-1.5">
            {["all", ...MEMORY_CATEGORIES].map((cat) => (
              <button
                key={cat}
                type="button"
                onClick={() => setMemoryCategoryFilter(cat)}
                className={`rounded-md border px-2.5 py-1 text-[11px] font-medium capitalize transition ${
                  memoryCategoryFilter === cat
                    ? "border-accent-border bg-accent-soft text-accent-text"
                    : "border-line bg-surface-subtle text-ink-muted hover:text-ink"
                }`}
              >
                {cat}
              </button>
            ))}
          </div>
        </div>
      )}

      {/* Search Bar */}
      <div className="relative">
        <Search className="pointer-events-none absolute top-1/2 left-3.5 h-4 w-4 -translate-y-1/2 text-ink-muted" />
        <input
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          placeholder={
            subTab === "chat"
              ? searchAllSessions
                ? "Full-text search across all conversation sessions..."
                : "Search messages, moods, or model IDs in this session..."
              : subTab === "memory"
                ? "Filter remembered facts by keyword or category..."
                : "Search tools, actions, statuses, or results..."
          }
          className="w-full rounded-lg border border-line-strong bg-surface py-2 pr-4 pl-10 text-[13px] text-ink placeholder-ink-muted outline-none focus:border-accent"
        />
      </div>

      {loading ? (
        <div className="rounded-xl border border-line bg-surface p-12 text-center text-xs text-ink-muted">
          Loading local database...
        </div>
      ) : subTab === "chat" ? (
        searchAllSessions && deferredQuery.trim() ? (
          globalSearchHits.length === 0 ? (
            <div className="flex flex-col items-center justify-center rounded-xl border border-line bg-surface py-16 text-center">
              <Search className="h-8 w-8 text-ink-muted/60" />
              <p className="mt-3 text-sm font-medium text-ink">No cross-session matches</p>
              <p className="mt-1 text-xs text-ink-muted">
                Try a different keyword (FTS5 indexes words of 3+ characters).
              </p>
            </div>
          ) : (
            <div className="divide-y divide-line rounded-xl border border-line bg-surface">
              {globalSearchHits.map((hit) => {
                const entry = hit.message;
                const isUser = entry.role === "user";
                return (
                  <div key={entry.id} className="flex items-start gap-3 p-4">
                    <div
                      className={`mt-0.5 flex h-7 w-7 shrink-0 items-center justify-center rounded-md border ${
                        isUser
                          ? "border-line bg-surface-subtle text-ink-secondary"
                          : "border-accent-border bg-accent-soft text-accent-text"
                      }`}
                    >
                      {isUser ? (
                        <User className="h-3.5 w-3.5" />
                      ) : (
                        <Sparkles className="h-3.5 w-3.5" />
                      )}
                    </div>
                    <div className="min-w-0 flex-1">
                      <div className="flex flex-wrap items-center gap-2 text-xs">
                        <span className="font-semibold text-ink">
                          {isUser ? "You" : "PeekChan"}
                        </span>
                        {entry.session_id && (
                          <button
                            type="button"
                            onClick={() => void handleSwitchSession(entry.session_id!)}
                            className="rounded border border-accent-border bg-accent-soft px-1.5 py-0.5 text-[10px] font-medium text-accent-text transition hover:bg-accent hover:text-accent-fg"
                          >
                            {hit.session_title}
                          </button>
                        )}
                        <span className="ml-auto text-[11px] text-ink-muted">
                          {formatTimestamp(entry.timestamp)}
                        </span>
                      </div>
                      <p className="mt-1.5 text-[13px] leading-relaxed whitespace-pre-wrap text-ink">
                        {entry.text}
                      </p>
                    </div>
                  </div>
                );
              })}
            </div>
          )
        ) : filteredChat.length === 0 ? (
          <div className="flex flex-col items-center justify-center rounded-xl border border-line bg-surface py-16 text-center">
            <History className="h-8 w-8 text-ink-muted/60" />
            <p className="mt-3 text-sm font-medium text-ink">
              {entries.length === 0 ? "No messages in this session yet" : "No matching messages"}
            </p>
            <p className="mt-1 text-xs text-ink-muted">
              {entries.length === 0
                ? "Click Start PeekChan or press your Quick-Chat hotkey to start talking."
                : "Try a different search keyword or enable cross-session search."}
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
      ) : subTab === "memory" ? (
        filteredMemories.length === 0 ? (
          <div className="flex flex-col items-center justify-center rounded-xl border border-line bg-surface py-16 text-center">
            <Brain className="h-8 w-8 text-ink-muted/60" />
            <p className="mt-3 text-sm font-medium text-ink">
              {memories.length === 0 ? "No long-term memories saved yet" : "No matching memories"}
            </p>
            <p className="mt-1 max-w-md text-xs text-ink-muted">
              {memories.length === 0
                ? "Add key facts above or simply tell PeekChan your name, preferences, or current project—she'll remember them across sessions."
                : "Try another keyword or switch category filter to All."}
            </p>
          </div>
        ) : (
          <div className="divide-y divide-line rounded-xl border border-line bg-surface">
            {filteredMemories.map((mem) => {
              const isEditing = editingMemoryId === mem.id;
              return (
                <div key={mem.id} className="flex items-start gap-3 p-4">
                  <button
                    type="button"
                    onClick={() => void handleTogglePinMemory(mem)}
                    title={mem.pinned ? "Unpin memory" : "Pin memory (always injected)"}
                    aria-label={mem.pinned ? "Unpin memory" : "Pin memory"}
                    className={`mt-0.5 flex h-7 w-7 shrink-0 items-center justify-center rounded-md border transition ${
                      mem.pinned
                        ? "border-accent-border bg-accent-soft text-accent-text"
                        : "border-line bg-surface-subtle text-ink-muted hover:text-ink"
                    }`}
                  >
                    <Pin className="h-3.5 w-3.5" />
                  </button>

                  <div className="min-w-0 flex-1 space-y-1.5">
                    {isEditing ? (
                      <div className="flex flex-col gap-2 sm:flex-row sm:items-center">
                        <select
                          value={editMemoryCategory}
                          onChange={(e) =>
                            setEditMemoryCategory(e.target.value as MemoryCategory)
                          }
                          className="rounded-md border border-line-strong bg-surface-subtle px-2 py-1 text-xs text-ink outline-none focus:border-accent"
                        >
                          {MEMORY_CATEGORIES.map((cat) => (
                            <option key={cat} value={cat} className="bg-surface text-ink">
                              {cat}
                            </option>
                          ))}
                        </select>
                        <input
                          autoFocus
                          value={editMemoryContent}
                          onChange={(e) => setEditMemoryContent(e.target.value)}
                          onKeyDown={(e) => {
                            if (e.key === "Enter") {
                              e.preventDefault();
                              void handleSaveEditMemory(mem.id);
                            } else if (e.key === "Escape") {
                              setEditingMemoryId(null);
                            }
                          }}
                          className="min-w-0 flex-1 rounded-md border border-accent bg-surface-subtle px-2.5 py-1 text-xs text-ink outline-none"
                        />
                        <div className="flex items-center gap-1">
                          <button
                            type="button"
                            onClick={() => void handleSaveEditMemory(mem.id)}
                            className="rounded-md bg-accent px-2.5 py-1 text-xs font-medium text-accent-fg hover:bg-accent-hover"
                          >
                            Save
                          </button>
                          <button
                            type="button"
                            onClick={() => setEditingMemoryId(null)}
                            className="rounded-md p-1 text-ink-muted hover:bg-surface-hover hover:text-ink"
                          >
                            <X className="h-3.5 w-3.5" />
                          </button>
                        </div>
                      </div>
                    ) : (
                      <>
                        <div className="flex flex-wrap items-center gap-2 text-xs">
                          <span className="rounded border border-accent-border bg-accent-soft px-1.5 py-0.5 font-mono text-[10px] font-medium uppercase text-accent-text">
                            {mem.category}
                          </span>
                          {mem.pinned && (
                            <span className="rounded border border-ok-border bg-ok-soft px-1.5 py-0.5 text-[10px] font-medium text-ok-text">
                              Pinned
                            </span>
                          )}
                          <span className="rounded border border-line bg-surface-subtle px-1.5 py-0.5 font-mono text-[10px] text-ink-muted">
                            {mem.source}
                          </span>
                          <span className="ml-auto text-[11px] text-ink-muted">
                            {formatTimestamp(mem.updated_at)}
                          </span>
                          <button
                            type="button"
                            title="Edit memory"
                            aria-label="Edit memory"
                            onClick={() => {
                              setEditingMemoryId(mem.id);
                              setEditMemoryCategory(
                                (MEMORY_CATEGORIES.includes(mem.category as MemoryCategory)
                                  ? mem.category
                                  : "fact") as MemoryCategory,
                              );
                              setEditMemoryContent(mem.content);
                            }}
                            className="rounded p-1 text-ink-muted transition hover:bg-surface-hover hover:text-ink"
                          >
                            <Pencil className="h-3 w-3" />
                          </button>
                          <button
                            type="button"
                            title="Delete memory"
                            aria-label="Delete memory"
                            onClick={() => void handleDeleteMemory(mem.id)}
                            className="rounded p-1 text-ink-muted transition hover:bg-danger-soft hover:text-danger-text"
                          >
                            <Trash2 className="h-3 w-3" />
                          </button>
                        </div>
                        <p className="text-[13px] leading-relaxed text-ink">{mem.content}</p>
                      </>
                    )}
                  </div>
                </div>
              );
            })}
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
