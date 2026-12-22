import { useEffect, useRef, useState } from "react";
import { motion } from "framer-motion";
import { Mic, Send, Square, X } from "lucide-react";

interface MiniChatInputProps {
  placeholder?: string;
  listening: boolean;
  vadActive?: boolean;
  micLevel?: number;
  pttShortcut?: string;
  streaming?: boolean;
  showMicButton?: boolean;
  onSubmit: (text: string) => void;
  onAbort?: () => void;
  onTalkPointerDown: () => void;
  onTalkPointerUp: () => void;
  onClose: () => void;
}

export function MiniChatInput({
  placeholder = "Ask PeekChan anything...",
  listening,
  vadActive = false,
  micLevel = 0,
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

  useEffect(() => {
    inputRef.current?.focus();
  }, []);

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
          style={
            listening
              ? {
                  boxShadow: `0 0 ${Math.round(6 + micLevel * 14)}px rgba(244, 63, 94, ${
                    0.45 + micLevel * 0.45
                  })`,
                }
              : undefined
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
}
