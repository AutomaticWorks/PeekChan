import { memo, useEffect, useRef, useState } from "react";
import { motion } from "framer-motion";
import {
  AlertCircle,
  Check,
  Copy,
  Hand,
  Maximize2,
  Minimize2,
  Settings,
  ShieldAlert,
  Square,
  X,
} from "lucide-react";
import type {
  ActionConfirmationPayload,
  ConfirmationDecision,
} from "../../shared/types";

interface SpeechBubbleProps {
  text: string;
  statusPill: string | null;
  streaming?: boolean;
  isError?: boolean;
  showBrainSettingsAction?: boolean;
  settingsActionLabel?: string;
  pendingConfirmation?: ActionConfirmationPayload | null;
  horizontalSide: "left" | "right";
  verticalSide: "above" | "below";
  showTail?: boolean;
  onClose: () => void;
  onAbort?: () => void;
  onOpenSettings?: () => void;
  onConfirmDecision?: (
    confirmationId: string,
    decision: ConfirmationDecision,
  ) => void;
  onHoverChange?: (hovering: boolean) => void;
}

export const SpeechBubble = memo(function SpeechBubble({
  text,
  statusPill,
  streaming = false,
  isError = false,
  showBrainSettingsAction = false,
  settingsActionLabel = "Open Brain Settings",
  pendingConfirmation = null,
  horizontalSide,
  verticalSide,
  showTail = true,
  onClose,
  onAbort,
  onOpenSettings,
  onConfirmDecision,
  onHoverChange,
}: SpeechBubbleProps) {
  const [copied, setCopied] = useState(false);
  const [expanded, setExpanded] = useState(false);
  const scrollRef = useRef<HTMLDivElement | null>(null);
  const stickToBottomRef = useRef(true);
  const copyTimerRef = useRef<number | null>(null);
  const onHoverChangeRef = useRef(onHoverChange);

  useEffect(() => {
    onHoverChangeRef.current = onHoverChange;
  }, [onHoverChange]);

  // Reset hover state and pending copy timer on unmount so dismissing the bubble
  // while hovered never leaves OverlayApp's auto-fade paused indefinitely.
  useEffect(() => {
    return () => {
      onHoverChangeRef.current?.(false);
      if (copyTimerRef.current !== null) {
        window.clearTimeout(copyTimerRef.current);
        copyTimerRef.current = null;
      }
    };
  }, []);

  const canExpand = text.length > 140;
  useEffect(() => {
    if (!canExpand) {
      setExpanded(false);
    }
  }, [canExpand]);

  useEffect(() => {
    if (streaming) {
      stickToBottomRef.current = true;
    }
  }, [streaming]);

  // Auto-scroll smoothly as streaming tokens arrive unless the user scrolled up to read
  useEffect(() => {
    if (streaming && stickToBottomRef.current && scrollRef.current) {
      scrollRef.current.scrollTop = scrollRef.current.scrollHeight;
    }
  }, [text, streaming]);

  const handleScroll = () => {
    const el = scrollRef.current;
    if (!el) return;
    stickToBottomRef.current =
      el.scrollHeight - el.scrollTop - el.clientHeight <= 24;
  };

  const handleCopy = async () => {
    try {
      await navigator.clipboard.writeText(text);
      setCopied(true);
      if (copyTimerRef.current !== null) {
        window.clearTimeout(copyTimerRef.current);
      }
      copyTimerRef.current = window.setTimeout(() => {
        setCopied(false);
        copyTimerRef.current = null;
      }, 1400);
    } catch {
      // Clipboard may be unavailable
    }
  };

  const tailAlign = horizontalSide === "left" ? "self-end" : "self-start";

  const riskBadgeClass =
    pendingConfirmation?.risk_level === "critical"
      ? "bg-rose-500/20 text-rose-300 ring-rose-400/35"
      : pendingConfirmation?.risk_level === "destructive"
        ? "bg-amber-500/20 text-amber-300 ring-amber-400/35"
        : "bg-sky-500/20 text-sky-300 ring-sky-400/35";

  return (
    <motion.div
      initial={{ opacity: 0, scale: 0.9, y: verticalSide === "above" ? 8 : -8 }}
      animate={{ opacity: 1, scale: 1, y: 0 }}
      exit={{ opacity: 0, scale: 0.92, y: verticalSide === "above" ? 6 : -6 }}
      transition={{ type: "spring", stiffness: 420, damping: 28 }}
      onMouseEnter={() => onHoverChange?.(true)}
      onMouseLeave={() => onHoverChange?.(false)}
      className={`flex max-w-[340px] flex-col gap-1.5 ${tailAlign}`}
    >
      {statusPill && (
        <div
          className={`inline-flex items-center gap-1.5 rounded-full border border-sky-400/30 bg-slate-900/92 px-3 py-1 text-[11px] font-medium text-sky-300 shadow-lg backdrop-blur-md ${tailAlign}`}
        >
          <span className="h-1.5 w-1.5 animate-pulse rounded-full bg-sky-400" />
          <span>{statusPill}</span>
          {streaming && onAbort && (
            <button
              type="button"
              onClick={onAbort}
              title="Stop generating / abort task"
              aria-label="Stop generating or abort task"
              className="ml-1 inline-flex h-4 w-4 items-center justify-center rounded-full bg-rose-500/20 text-rose-300 hover:bg-rose-500/35"
            >
              <Square className="h-2.5 w-2.5 fill-current" />
            </button>
          )}
        </div>
      )}

      {/* Inline Human-in-the-Loop Action Confirmation / Mouse-Grab Pause Card */}
      {pendingConfirmation && onConfirmDecision && (
        <div
          role="alertdialog"
          aria-label={pendingConfirmation.title}
          className={`rounded-2xl border p-3 text-xs shadow-2xl shadow-slate-950/70 backdrop-blur-xl ${
            pendingConfirmation.is_mouse_grab
              ? "border-amber-400/50 bg-slate-950/96 text-amber-50"
              : pendingConfirmation.risk_level === "critical"
                ? "border-rose-400/50 bg-slate-950/96 text-rose-50"
                : "border-amber-400/40 bg-slate-950/95 text-slate-100"
          }`}
        >
          <div className="flex items-center justify-between gap-2">
            <div className="flex items-center gap-1.5 font-semibold">
              {pendingConfirmation.is_mouse_grab ? (
                <Hand className="h-3.5 w-3.5 text-amber-400" />
              ) : (
                <ShieldAlert className="h-3.5 w-3.5 text-amber-400" />
              )}
              <span>{pendingConfirmation.title}</span>
            </div>
            <span
              className={`rounded-full px-2 py-0.5 text-[10px] font-semibold uppercase ring-1 ${riskBadgeClass}`}
            >
              {pendingConfirmation.is_mouse_grab
                ? "paused"
                : pendingConfirmation.risk_level.replace("_", " ")}
            </span>
          </div>

          <p className="mt-1.5 text-[12px] leading-snug text-slate-300">
            {pendingConfirmation.description}
          </p>

          {pendingConfirmation.detail && (
            <div className="mt-2 max-h-16 overflow-y-auto rounded-lg border border-slate-800 bg-slate-900/90 px-2 py-1.5 font-mono text-[11px] break-all text-sky-200">
              {pendingConfirmation.detail}
            </div>
          )}

          <div className="mt-2.5 flex flex-wrap items-center gap-1.5">
            <button
              type="button"
              onClick={() =>
                onConfirmDecision(pendingConfirmation.id, "allow_once")
              }
              className="flex-1 rounded-xl bg-emerald-500/20 px-2.5 py-1.5 text-[11px] font-semibold text-emerald-300 ring-1 ring-emerald-400/40 transition hover:bg-emerald-500/30"
            >
              {pendingConfirmation.is_mouse_grab ? "Resume" : "Allow Once"}
            </button>

            {pendingConfirmation.allow_session_scope &&
              !pendingConfirmation.is_mouse_grab && (
                <button
                  type="button"
                  onClick={() =>
                    onConfirmDecision(pendingConfirmation.id, "allow_session")
                  }
                  className="flex-1 rounded-xl bg-sky-500/20 px-2.5 py-1.5 text-[11px] font-semibold text-sky-300 ring-1 ring-sky-400/35 transition hover:bg-sky-500/30"
                >
                  Allow Session
                </button>
              )}

            <button
              type="button"
              onClick={() => onConfirmDecision(pendingConfirmation.id, "deny")}
              className="flex-1 rounded-xl bg-rose-500/20 px-2.5 py-1.5 text-[11px] font-semibold text-rose-300 ring-1 ring-rose-400/35 transition hover:bg-rose-500/30"
            >
              {pendingConfirmation.is_mouse_grab ? "Cancel Task" : "Deny"}
            </button>
          </div>
        </div>
      )}

      {text && (
        <div
          className={`group relative rounded-2xl border px-3.5 py-2.5 text-[13px] leading-relaxed shadow-2xl shadow-slate-950/60 backdrop-blur-xl ${
            isError
              ? "border-rose-400/40 bg-slate-950/94 text-rose-100"
              : "border-sky-400/30 bg-slate-900/92 text-slate-100"
          }`}
        >
          {/* Directional speech tail pointing toward PeekChan (only when directly adjacent) */}
          {showTail && (
            <span
              aria-hidden="true"
              className={`pointer-events-none absolute h-2.5 w-2.5 rotate-45 border ${
                isError
                  ? "border-rose-400/40 bg-slate-950/94"
                  : "border-sky-400/30 bg-slate-900/92"
              } ${
                horizontalSide === "left" ? "right-6" : "left-6"
              } ${
                verticalSide === "above"
                  ? "-bottom-[6px] border-t-0 border-l-0"
                  : "-top-[6px] border-r-0 border-b-0"
              }`}
            />
          )}

          {/* Hover- and focus-revealed compact bubble controls */}
          <div className="pointer-events-none absolute -top-2.5 right-2 flex items-center gap-0.5 rounded-full border border-slate-700/80 bg-slate-900/95 px-1 py-0.5 opacity-0 shadow-lg transition-opacity group-hover:pointer-events-auto group-hover:opacity-100 group-focus-within:pointer-events-auto group-focus-within:opacity-100">
            {streaming && !statusPill && onAbort && (
              <button
                type="button"
                onClick={onAbort}
                title="Stop response"
                aria-label="Stop response"
                className="rounded-full p-1 text-rose-300 hover:bg-rose-500/20"
              >
                <Square className="h-2.5 w-2.5 fill-current" />
              </button>
            )}
            <button
              type="button"
              onClick={handleCopy}
              title="Copy reply"
              aria-label={copied ? "Copied reply" : "Copy reply"}
              className="rounded-full p-1 text-slate-400 hover:bg-slate-800 hover:text-sky-300"
            >
              {copied ? (
                <Check className="h-3 w-3 text-emerald-400" />
              ) : (
                <Copy className="h-3 w-3" />
              )}
            </button>
            {canExpand && (
              <button
                type="button"
                onClick={() => setExpanded((v) => !v)}
                title={expanded ? "Collapse" : "Expand"}
                aria-label={expanded ? "Collapse speech bubble" : "Expand speech bubble"}
                aria-expanded={expanded}
                className="rounded-full p-1 text-slate-400 hover:bg-slate-800 hover:text-sky-300"
              >
                {expanded ? (
                  <Minimize2 className="h-3 w-3" />
                ) : (
                  <Maximize2 className="h-3 w-3" />
                )}
              </button>
            )}
            <button
              type="button"
              onClick={onClose}
              title="Dismiss bubble"
              aria-label="Dismiss bubble"
              className="rounded-full p-1 text-slate-400 hover:bg-slate-800 hover:text-rose-300"
            >
              <X className="h-3 w-3" />
            </button>
          </div>

          <div
            ref={scrollRef}
            onScroll={handleScroll}
            role={isError ? "alert" : "status"}
            aria-live="polite"
            className={`select-text overflow-y-auto pr-1 whitespace-pre-wrap ${
              expanded && canExpand ? "max-h-52" : "max-h-28"
            }`}
          >
            {isError && (
              <AlertCircle className="mr-1.5 mb-0.5 inline-block h-3.5 w-3.5 text-rose-400" />
            )}
            <span>{text}</span>
            {streaming && (
              <span className="ml-0.5 inline-block h-3.5 w-1.5 animate-pulse rounded-xs bg-sky-400 align-middle" />
            )}
          </div>

          {showBrainSettingsAction && onOpenSettings && (
            <div className="mt-2">
              <button
                type="button"
                onClick={onOpenSettings}
                className="inline-flex items-center gap-1.5 rounded-xl bg-sky-500/20 px-2.5 py-1 text-[11px] font-semibold text-sky-300 ring-1 ring-sky-400/30 transition hover:bg-sky-500/30"
              >
                <Settings className="h-3 w-3" />
                <span>{settingsActionLabel}</span>
              </button>
            </div>
          )}
        </div>
      )}
    </motion.div>
  );
});
