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
      ? "border-danger-border bg-danger-soft text-danger-text"
      : pendingConfirmation?.risk_level === "destructive"
        ? "border-warn-border bg-warn-soft text-warn-text"
        : "border-accent-border bg-accent-soft text-accent-text";

  return (
    <motion.div
      data-peekchan-interactive="true"
      initial={{ opacity: 0, scale: 0.94, y: verticalSide === "above" ? 6 : -6 }}
      animate={{ opacity: 1, scale: 1, y: 0 }}
      exit={{ opacity: 0, scale: 0.95, y: verticalSide === "above" ? 4 : -4 }}
      transition={{ type: "spring", stiffness: 420, damping: 30 }}
      onMouseEnter={() => onHoverChange?.(true)}
      onMouseLeave={() => onHoverChange?.(false)}
      className={`flex max-w-[340px] flex-col gap-1.5 ${tailAlign}`}
    >
      {statusPill && (
        <div
          className={`pc-overlay-card inline-flex items-center gap-1.5 rounded-full px-3 py-1 text-[11px] font-medium text-ink-secondary ${tailAlign}`}
        >
          <span className="h-1.5 w-1.5 animate-pulse rounded-full bg-accent" />
          <span>{statusPill}</span>
          {streaming && onAbort && (
            <button
              type="button"
              onClick={onAbort}
              title="Stop generating / abort task"
              aria-label="Stop generating or abort task"
              className="ml-1 inline-flex h-4 w-4 items-center justify-center rounded-full bg-danger-soft text-danger-text transition hover:bg-danger hover:text-accent-fg"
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
          className={`pc-overlay-card-strong rounded-xl border-l-[3px] p-3 text-xs text-ink ${
            pendingConfirmation.risk_level === "critical"
              ? "border-l-danger"
              : "border-l-warn"
          }`}
        >
          <div className="flex items-center justify-between gap-2">
            <div className="flex items-center gap-1.5 font-semibold text-ink">
              {pendingConfirmation.is_mouse_grab ? (
                <Hand className="h-3.5 w-3.5 text-warn-text" />
              ) : (
                <ShieldAlert className="h-3.5 w-3.5 text-warn-text" />
              )}
              <span>{pendingConfirmation.title}</span>
            </div>
            <span
              className={`rounded border px-1.5 py-0.5 text-[10px] font-medium uppercase ${riskBadgeClass}`}
            >
              {pendingConfirmation.is_mouse_grab
                ? "paused"
                : pendingConfirmation.risk_level.replace("_", " ")}
            </span>
          </div>

          <p className="mt-1.5 text-[12px] leading-snug text-ink-secondary">
            {pendingConfirmation.description}
          </p>

          {pendingConfirmation.detail && (
            <div className="mt-2 max-h-16 overflow-y-auto rounded-md border border-line bg-surface-subtle px-2 py-1.5 font-mono text-[11px] break-all text-ink">
              {pendingConfirmation.detail}
            </div>
          )}

          <div className="mt-2.5 flex flex-wrap items-center gap-1.5">
            <button
              type="button"
              onClick={() =>
                onConfirmDecision(pendingConfirmation.id, "allow_once")
              }
              className="flex-1 rounded-lg border border-ok-border bg-ok-soft px-2.5 py-1.5 text-[11px] font-medium text-ok-text transition hover:bg-ok hover:text-accent-fg"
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
                  className="flex-1 rounded-lg border border-accent-border bg-accent-soft px-2.5 py-1.5 text-[11px] font-medium text-accent-text transition hover:bg-accent hover:text-accent-fg"
                >
                  Allow Session
                </button>
              )}

            <button
              type="button"
              onClick={() => onConfirmDecision(pendingConfirmation.id, "deny")}
              className="flex-1 rounded-lg border border-danger-border bg-danger-soft px-2.5 py-1.5 text-[11px] font-medium text-danger-text transition hover:bg-danger hover:text-accent-fg"
            >
              {pendingConfirmation.is_mouse_grab ? "Cancel Task" : "Deny"}
            </button>
          </div>
        </div>
      )}

      {text && (
        <div
          className={`pc-overlay-card group relative rounded-xl px-3.5 py-2.5 text-[13px] leading-relaxed text-ink ${
            isError ? "border-l-[3px] border-l-danger" : ""
          }`}
        >
          {/* Directional speech tail pointing toward PeekChan */}
          {showTail && (
            <span
              aria-hidden="true"
              style={{
                backgroundColor: "var(--pc-overlay-bg)",
                borderColor: "var(--pc-overlay-border)",
              }}
              className={`pointer-events-none absolute h-2.5 w-2.5 rotate-45 border ${
                horizontalSide === "left" ? "right-6" : "left-6"
              } ${
                verticalSide === "above"
                  ? "-bottom-[6px] border-t-0 border-l-0"
                  : "-top-[6px] border-r-0 border-b-0"
              }`}
            />
          )}

          {/* Hover- and focus-revealed compact bubble controls */}
          <div className="pc-overlay-card-strong pointer-events-none absolute -top-2.5 right-2 flex items-center gap-0.5 rounded-full px-1 py-0.5 opacity-0 transition-opacity group-hover:pointer-events-auto group-hover:opacity-100 group-focus-within:pointer-events-auto group-focus-within:opacity-100">
            {streaming && !statusPill && onAbort && (
              <button
                type="button"
                onClick={onAbort}
                title="Stop response"
                aria-label="Stop response"
                className="rounded-full p-1 text-danger-text hover:bg-danger-soft"
              >
                <Square className="h-2.5 w-2.5 fill-current" />
              </button>
            )}
            <button
              type="button"
              onClick={handleCopy}
              title="Copy reply"
              aria-label={copied ? "Copied reply" : "Copy reply"}
              className="rounded-full p-1 text-ink-muted hover:bg-surface-hover hover:text-ink"
            >
              {copied ? (
                <Check className="h-3 w-3 text-ok-text" />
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
                className="rounded-full p-1 text-ink-muted hover:bg-surface-hover hover:text-ink"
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
              className="rounded-full p-1 text-ink-muted hover:bg-danger-soft hover:text-danger-text"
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
              <AlertCircle className="mr-1.5 mb-0.5 inline-block h-3.5 w-3.5 text-danger-text" />
            )}
            <span>{text}</span>
            {streaming && (
              <span className="ml-0.5 inline-block h-3.5 w-1.5 animate-pulse rounded-[2px] bg-accent align-middle" />
            )}
          </div>

          {showBrainSettingsAction && onOpenSettings && (
            <div className="mt-2">
              <button
                type="button"
                onClick={onOpenSettings}
                className="inline-flex items-center gap-1.5 rounded-lg border border-accent-border bg-accent-soft px-2.5 py-1 text-[11px] font-medium text-accent-text transition hover:bg-accent hover:text-accent-fg"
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
