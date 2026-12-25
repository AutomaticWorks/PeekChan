import { memo, useEffect, useRef } from "react";
import { motion } from "framer-motion";
import {
  MessageSquare,
  Mic,
  Monitor,
  Settings,
  Volume2,
  VolumeX,
} from "lucide-react";
import type { AppMode, SttMode } from "../../shared/types";

interface QuickActionPillProps {
  mode: AppMode;
  muted: boolean;
  chatOpen: boolean;
  listening: boolean;
  vadActive: boolean;
  echoMuted: boolean;
  sttMode: SttMode;
  pttShortcut: string;
  onToggleChat: () => void;
  onTalkPointerDown: () => void;
  onTalkPointerUp: () => void;
  onToggleMode: () => void;
  onExitToSettings: () => void;
  onToggleMute: () => void;
}

export const QuickActionPill = memo(function QuickActionPill({
  mode,
  muted,
  chatOpen,
  listening,
  vadActive,
  echoMuted,
  sttMode,
  pttShortcut,
  onToggleChat,
  onTalkPointerDown,
  onTalkPointerUp,
  onToggleMode,
  onExitToSettings,
  onToggleMute,
}: QuickActionPillProps) {
  const pointerActiveRef = useRef(false);
  const keyActiveRef = useRef(false);
  const onTalkPointerUpRef = useRef(onTalkPointerUp);

  useEffect(() => {
    onTalkPointerUpRef.current = onTalkPointerUp;
  }, [onTalkPointerUp]);

  useEffect(() => {
    return () => {
      if (pointerActiveRef.current || keyActiveRef.current) {
        pointerActiveRef.current = false;
        keyActiveRef.current = false;
        onTalkPointerUpRef.current();
      }
    };
  }, []);

  const talkLabel =
    sttMode === "hands_free_vad"
      ? vadActive
        ? echoMuted
          ? "Hands-Free VAD (Echo-muted while speaking)"
          : "Stop Hands-Free Listening"
        : "Start Hands-Free Listening"
      : listening
        ? "Release / Click to Transcribe"
        : `Talk (Hold/Click or press ${pttShortcut})`;

  const talkActive = listening || vadActive;
  const talkActiveClass = listening
    ? "bg-rose-500 text-white animate-pulse"
    : echoMuted
      ? "bg-amber-500/80 text-white"
      : "bg-emerald-500 text-white";

  const handleTalkPointerDown = (e: React.PointerEvent<HTMLButtonElement>) => {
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

  const releaseTalkPointer = (e: React.PointerEvent<HTMLButtonElement>) => {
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

  const handleTalkKeyDown = (e: React.KeyboardEvent<HTMLButtonElement>) => {
    if ((e.key !== "Enter" && e.key !== " ") || e.repeat) return;
    e.preventDefault();
    e.stopPropagation();
    keyActiveRef.current = true;
    onTalkPointerDown();
  };

  const handleTalkKeyUp = (e: React.KeyboardEvent<HTMLButtonElement>) => {
    if ((e.key !== "Enter" && e.key !== " ") || !keyActiveRef.current) return;
    e.preventDefault();
    e.stopPropagation();
    keyActiveRef.current = false;
    onTalkPointerUp();
  };

  const handleTalkBlur = () => {
    if (!keyActiveRef.current) return;
    keyActiveRef.current = false;
    onTalkPointerUp();
  };

  return (
    <motion.div
      role="toolbar"
      aria-label="PeekChan quick actions"
      initial={{ opacity: 0, scale: 0.88, y: 8 }}
      animate={{ opacity: 1, scale: 1, y: 0 }}
      exit={{ opacity: 0, scale: 0.9, y: 6 }}
      transition={{ type: "spring", stiffness: 450, damping: 28 }}
      className="flex items-center gap-1 rounded-full border border-sky-400/30 bg-slate-900/90 p-1.5 shadow-2xl shadow-slate-950/60 backdrop-blur-xl"
    >
      <PillButton
        active={chatOpen}
        toggle
        label="Chat"
        onClick={onToggleChat}
      >
        <MessageSquare className="h-3.5 w-3.5" />
      </PillButton>

      <button
        type="button"
        title={talkLabel}
        aria-label={talkLabel}
        aria-pressed={talkActive}
        onPointerDown={handleTalkPointerDown}
        onPointerUp={releaseTalkPointer}
        onPointerCancel={releaseTalkPointer}
        onClick={(e) => e.stopPropagation()}
        onKeyDown={handleTalkKeyDown}
        onKeyUp={handleTalkKeyUp}
        onBlur={handleTalkBlur}
        className={`flex h-8 w-8 items-center justify-center rounded-full transition active:scale-90 ${
          talkActive
            ? talkActiveClass
            : "text-slate-200 hover:bg-slate-800 hover:text-sky-300"
        }`}
      >
        <Mic className="h-3.5 w-3.5" />
      </button>

      <PillButton
        active={mode === "computer_use"}
        toggle
        activeClass="bg-indigo-500 text-white"
        label={mode === "computer_use" ? "Mode: Computer Use" : "Mode: Chat-Only"}
        onClick={onToggleMode}
      >
        <Monitor className="h-3.5 w-3.5" />
      </PillButton>

      <PillButton
        active={muted}
        toggle
        activeClass="bg-amber-500/80 text-white"
        label={muted ? "Unmute Voice" : "Mute Voice"}
        onClick={onToggleMute}
      >
        {muted ? <VolumeX className="h-3.5 w-3.5" /> : <Volume2 className="h-3.5 w-3.5" />}
      </PillButton>

      <div className="mx-0.5 h-4 w-px bg-slate-700/80" />

      <PillButton
        active={false}
        label="Settings / Exit Overlay"
        onClick={onExitToSettings}
      >
        <Settings className="h-3.5 w-3.5" />
      </PillButton>
    </motion.div>
  );
});

function PillButton({
  active,
  toggle = false,
  activeClass = "bg-sky-500 text-white",
  label,
  onClick,
  children,
}: {
  active: boolean;
  toggle?: boolean;
  activeClass?: string;
  label: string;
  onClick: () => void;
  children: React.ReactNode;
}) {
  return (
    <button
      type="button"
      title={label}
      aria-label={label}
      aria-pressed={toggle ? active : undefined}
      onClick={(e) => {
        e.stopPropagation();
        onClick();
      }}
      className={`flex h-8 w-8 items-center justify-center rounded-full transition active:scale-90 ${
        active
          ? activeClass
          : "text-slate-200 hover:bg-slate-800 hover:text-sky-300"
      }`}
    >
      {children}
    </button>
  );
}
