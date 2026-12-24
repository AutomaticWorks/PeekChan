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
  onSubmit,
  onAbort,
  onTalkPointerDown,
  onTalkPointerUp,
  onClose,
}: MiniChatInputProps) {
  const [value, setValue] = useState("");
  const inputRef = useRef<HTMLInputElement | null>(null);
  const micBtnRef = useRef<HTMLButtonElement | null>(null);

  useEffect(() => {
    inputRef.current?.focus();
  }, []);

  // Update mic glow directly on DOM ref while listening so 20 Hz mic-level events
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
        el.style.boxShadow = `0 0 ${Math.round(6 + level * 14)}px rgba(244, 63, 94, ${
          0.45 + level * 0.45
        })`;
      })
      .then((fn) => {
        if (disposed) {
          fn();
        } else {
          unlisten = fn;
        }
      });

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

  return (
    <motion.form
      initial={{ opacity: 0, y: 6, scale: 0.95 }}
      animate={{ opacity: 1, y: 0, scale: 1 }}
      exit={{ opacity: 0, y: 6, scale: 0.95 }}
      transition={{ duration: 0.14 }}
      onSubmit={(e) => {
        e.preventDefault();
        handleSend();
      }}
      className="flex w-full max-w-[330px] items-center gap-1.5 rounded-2xl border border-sky-400/35 bg-slate-900/95 px-2.5 py-1.5 shadow-2xl shadow-slate-950/70 backdrop-blur-xl"
    >
      {showMicButton && (
        <button
          ref={micBtnRef}
          type="button"
          onPointerDown={(e) => {
            e.stopPropagation();
            onTalkPointerDown();
          }}
          onPointerUp={(e) => {
            e.stopPropagation();
            onTalkPointerUp();
          }}
          title={
            listening
              ? "Release or click to transcribe"
              : `Hold/click to talk (or press ${pttShortcut})`
          }
          className={`flex h-7 w-7 shrink-0 items-center justify-center rounded-xl transition ${
            listening
              ? "bg-rose-500 text-white"
              : vadActive
                ? "bg-emerald-500/85 text-white"
                : "text-slate-300 hover:bg-slate-800 hover:text-sky-300"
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
        placeholder={streaming ? "Type to interrupt PeekChan..." : placeholder}
        className="min-w-0 flex-1 bg-transparent text-xs text-slate-100 placeholder-slate-400 outline-none"
      />

      {streaming && !value.trim() && onAbort ? (
        <button
          type="button"
          onClick={onAbort}
          title="Stop response"
          className="flex h-7 w-7 shrink-0 items-center justify-center rounded-xl bg-rose-500 text-white transition hover:bg-rose-400"
        >
          <Square className="h-3 w-3 fill-current" />
        </button>
      ) : (
        <button
          type="submit"
          disabled={!value.trim()}
          className="flex h-7 w-7 shrink-0 items-center justify-center rounded-xl bg-sky-500 text-white transition hover:bg-sky-400 disabled:opacity-40"
        >
          <Send className="h-3.5 w-3.5" />
        </button>
      )}

      <button
        type="button"
        onClick={onClose}
        title="Close input"
        className="flex h-6 w-6 shrink-0 items-center justify-center rounded-lg text-slate-400 hover:bg-slate-800 hover:text-slate-200"
      >
        <X className="h-3.5 w-3.5" />
      </button>
    </motion.form>
  );
});
