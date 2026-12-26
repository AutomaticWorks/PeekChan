import { memo, useEffect, useRef, useState } from "react";
import { motion } from "framer-motion";
import { Mic, Send, Square, X } from "lucide-react";
import { tauriClient } from "../../shared/tauriClient";

interface MiniChatInputProps {
  placeholder?: string;
  listening: boolean;
  vadActive?: boolean;
  pttShortcut?: string;
  streaming?: boolean;
  showMicButton?: boolean;
  focusSeq?: number;
  onSubmit: (text: string) => void;
  onAbort?: () => void;
  onTalkPointerDown: () => void;
  onTalkPointerUp: () => void;
  onClose: () => void;
}

export const MiniChatInput = memo(function MiniChatInput({
  placeholder = "Ask PeekChan anything...",
  listening,
  vadActive = false,
  pttShortcut = "Alt+V",
  streaming = false,
  showMicButton = true,
  focusSeq = 0,
  onSubmit,
  onAbort,
  onTalkPointerDown,
  onTalkPointerUp,
  onClose,
}: MiniChatInputProps) {
  const [value, setValue] = useState("");
  const inputRef = useRef<HTMLInputElement | null>(null);
  const micBtnRef = useRef<HTMLButtonElement | null>(null);
  const pointerActiveRef = useRef(false);
  const keyActiveRef = useRef(false);
  const onTalkPointerUpRef = useRef(onTalkPointerUp);

  useEffect(() => {
    onTalkPointerUpRef.current = onTalkPointerUp;
  }, [onTalkPointerUp]);

  useEffect(() => {
    if (!showMicButton && (pointerActiveRef.current || keyActiveRef.current)) {
      pointerActiveRef.current = false;
      keyActiveRef.current = false;
      onTalkPointerUpRef.current();
    }
  }, [showMicButton]);

  useEffect(() => {
    return () => {
      if (pointerActiveRef.current || keyActiveRef.current) {
        pointerActiveRef.current = false;
        keyActiveRef.current = false;
        onTalkPointerUpRef.current();
      }
    };
  }, []);

  useEffect(() => {
    inputRef.current?.focus();
  }, [focusSeq]);

  // Update subtle tactile ring on DOM ref while listening so 20 Hz mic-level events
  // never re-render MiniChatInput or OverlayApp.
  useEffect(() => {
    if (!listening || !showMicButton) {
      if (micBtnRef.current) {
        micBtnRef.current.style.boxShadow = "";
      }
      return;
    }

    let disposed = false;
    let unlisten: (() => void) | undefined;
    void tauriClient
      .onMicLevel((level) => {
        const el = micBtnRef.current;
        if (!el) return;
        el.style.boxShadow = `0 0 0 ${Math.round(1 + level * 3)}px rgba(188, 77, 84, ${
          0.32 + level * 0.35
        })`;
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
      if (micBtnRef.current) {
        micBtnRef.current.style.boxShadow = "";
      }
    };
  }, [listening, showMicButton]);

  const handleSend = () => {
    const trimmed = value.trim();
    if (!trimmed) return;
    onSubmit(trimmed);
    setValue("");
  };

  const micLabel = listening
    ? "Release or click to transcribe"
    : vadActive
      ? "Stop hands-free listening"
      : `Hold/click to talk (or press ${pttShortcut})`;

  const handleMicPointerDown = (e: React.PointerEvent<HTMLButtonElement>) => {
    if (e.button !== 0 || !e.isPrimary) return;
    e.stopPropagation();
    pointerActiveRef.current = true;
    try {
      e.currentTarget.setPointerCapture(e.pointerId);
    } catch {
      // Synthetic or unsupported pointer capture
    }
    onTalkPointerDown();
  };

  const releaseMicPointer = (e: React.PointerEvent<HTMLButtonElement>) => {
    if (!pointerActiveRef.current) return;
    e.stopPropagation();
    pointerActiveRef.current = false;
    if (e.currentTarget.hasPointerCapture(e.pointerId)) {
      try {
        e.currentTarget.releasePointerCapture(e.pointerId);
      } catch {
        // Ignore if capture already released
      }
    }
    onTalkPointerUp();
  };

  const handleMicKeyDown = (e: React.KeyboardEvent<HTMLButtonElement>) => {
    if ((e.key !== "Enter" && e.key !== " ") || e.repeat) return;
    e.preventDefault();
    e.stopPropagation();
    keyActiveRef.current = true;
    onTalkPointerDown();
  };

  const handleMicKeyUp = (e: React.KeyboardEvent<HTMLButtonElement>) => {
    if ((e.key !== "Enter" && e.key !== " ") || !keyActiveRef.current) return;
    e.preventDefault();
    e.stopPropagation();
    keyActiveRef.current = false;
    onTalkPointerUp();
  };

  const handleMicBlur = () => {
    if (!keyActiveRef.current) return;
    keyActiveRef.current = false;
    onTalkPointerUp();
  };

  return (
    <motion.form
      data-peekchan-interactive="true"
      initial={{ opacity: 0, y: 5, scale: 0.96 }}
      animate={{ opacity: 1, y: 0, scale: 1 }}
      exit={{ opacity: 0, y: 5, scale: 0.96 }}
      transition={{ duration: 0.13 }}
      onSubmit={(e) => {
        e.preventDefault();
        handleSend();
      }}
      className="pc-overlay-card-strong flex w-full max-w-[330px] items-center gap-1.5 rounded-xl px-2.5 py-1.5"
    >
      {showMicButton && (
        <button
          ref={micBtnRef}
          type="button"
          onPointerDown={handleMicPointerDown}
          onPointerUp={releaseMicPointer}
          onPointerCancel={releaseMicPointer}
          onClick={(e) => e.stopPropagation()}
          onKeyDown={handleMicKeyDown}
          onKeyUp={handleMicKeyUp}
          onBlur={handleMicBlur}
          title={micLabel}
          aria-label={micLabel}
          aria-pressed={listening || vadActive}
          className={`flex h-7 w-7 shrink-0 items-center justify-center rounded-lg transition ${
            listening
              ? "bg-danger text-accent-fg"
              : vadActive
                ? "bg-ok text-accent-fg"
                : "text-ink-secondary hover:bg-surface-hover hover:text-ink"
          }`}
        >
          <Mic className="h-3.5 w-3.5" />
        </button>
      )}

      <input
        ref={inputRef}
        type="text"
        value={value}
        onChange={(e) => setValue(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Escape") onClose();
        }}
        aria-label="Message PeekChan"
        placeholder={streaming ? "Type to interrupt PeekChan..." : placeholder}
        className="min-w-0 flex-1 bg-transparent text-xs text-ink placeholder-ink-muted outline-none"
      />

      {streaming && !value.trim() && onAbort ? (
        <button
          type="button"
          onClick={onAbort}
          title="Stop response"
          aria-label="Stop response"
          className="flex h-7 w-7 shrink-0 items-center justify-center rounded-lg bg-danger text-accent-fg transition hover:brightness-110"
        >
          <Square className="h-3 w-3 fill-current" />
        </button>
      ) : (
        <button
          type="submit"
          disabled={!value.trim()}
          title="Send message"
          aria-label="Send message"
          className="flex h-7 w-7 shrink-0 items-center justify-center rounded-lg bg-accent text-accent-fg transition hover:bg-accent-hover disabled:opacity-40"
        >
          <Send className="h-3.5 w-3.5" />
        </button>
      )}

      <button
        type="button"
        onClick={onClose}
        title="Close input"
        aria-label="Close chat input"
        className="flex h-6 w-6 shrink-0 items-center justify-center rounded-md text-ink-muted hover:bg-surface-hover hover:text-ink"
      >
        <X className="h-3.5 w-3.5" />
      </button>
    </motion.form>
  );
});
