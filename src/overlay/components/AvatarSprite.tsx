import { memo, useEffect, useRef, useState } from "react";
import { AnimatePresence, motion, useMotionValue, useSpring } from "framer-motion";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { tauriClient, toAssetUrl } from "../../shared/tauriClient";
import type { ResolvedMood } from "../../shared/types";

const DRAG_THRESHOLD_PX = 5;
const TALKING_THRESHOLD = 0.12;

interface AvatarSpriteProps {
  mood: ResolvedMood | null;
  size: number;
  opacity: number;
  flipHorizontal: boolean;
  speaking: boolean;
  onSingleClick: () => void;
  onDoubleClick: () => void;
  onContextMenu: (e: React.MouseEvent) => void;
}

export const AvatarSprite = memo(function AvatarSprite({
  mood,
  size,
  opacity,
  flipHorizontal,
  speaking,
  onSingleClick,
  onDoubleClick,
  onContextMenu,
}: AvatarSpriteProps) {
  const pointerDownPos = useRef<{ x: number; y: number } | null>(null);
  const draggingRef = useRef(false);
  const clickTimerRef = useRef<number | null>(null);
  const [isTalking, setIsTalking] = useState(false);

  // Drive 20 Hz audio-reactive bounce through Framer Motion values + springs
  // so speaking never triggers React re-renders of the overlay tree.
  const rawBounceY = useMotionValue(0);
  const rawBounceScale = useMotionValue(1);
  const smoothBounceY = useSpring(rawBounceY, {
    stiffness: 420,
    damping: 22,
    mass: 0.6,
  });
  const smoothBounceScale = useSpring(rawBounceScale, {
    stiffness: 420,
    damping: 22,
    mass: 0.6,
  });

  // Keep a single persistent audio-level listener so speaking never incurs
  // async listen/unlisten churn and the first audio frame animates immediately.
  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;

    void tauriClient
      .onAudioLevel((level) => {
        const talking = level > TALKING_THRESHOLD;
        rawBounceY.set(talking ? -Math.min(5, level * 7) : 0);
        rawBounceScale.set(talking ? 1 + Math.min(0.035, level * 0.04) : 1);
        setIsTalking((prev) => (prev === talking ? prev : talking));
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
  }, [rawBounceY, rawBounceScale]);

  useEffect(() => {
    if (!speaking) {
      rawBounceY.set(0);
      rawBounceScale.set(1);
      setIsTalking(false);
    }
  }, [speaking, rawBounceY, rawBounceScale]);

  useEffect(() => {
    return () => {
      if (clickTimerRef.current !== null) {
        window.clearTimeout(clickTimerRef.current);
      }
    };
  }, []);

  const activePath =
    isTalking && mood?.talking_file_path ? mood.talking_file_path : mood?.file_path ?? "";

  const handlePointerDown = (e: React.PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0 || !e.isPrimary) return;
    pointerDownPos.current = { x: e.clientX, y: e.clientY };
    draggingRef.current = false;
  };

  const handlePointerMove = (e: React.PointerEvent<HTMLDivElement>) => {
    if (!pointerDownPos.current || draggingRef.current) return;
    if ((e.buttons & 1) === 0) {
      pointerDownPos.current = null;
      return;
    }
    const dx = e.clientX - pointerDownPos.current.x;
    const dy = e.clientY - pointerDownPos.current.y;
    if (Math.hypot(dx, dy) > DRAG_THRESHOLD_PX) {
      draggingRef.current = true;
      pointerDownPos.current = null;
      if (clickTimerRef.current !== null) {
        window.clearTimeout(clickTimerRef.current);
        clickTimerRef.current = null;
      }
      void getCurrentWindow()
        .startDragging()
        .catch(() => {})
        .finally(() => {
          void tauriClient.setOverlayPointerActive(false).catch(() => {});
        });
    }
  };

  const handlePointerUp = (e: React.PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0 || !e.isPrimary) return;
    const wasDragging = draggingRef.current;
    pointerDownPos.current = null;
    draggingRef.current = false;
    if (wasDragging) return;

    // Distinguish single-click vs double-click cleanly
    if (clickTimerRef.current !== null) {
      window.clearTimeout(clickTimerRef.current);
      clickTimerRef.current = null;
      onDoubleClick();
    } else {
      clickTimerRef.current = window.setTimeout(() => {
        clickTimerRef.current = null;
        onSingleClick();
      }, 210);
    }
  };

  const handlePointerCancel = () => {
    pointerDownPos.current = null;
    draggingRef.current = false;
  };

  const handleKeyDown = (e: React.KeyboardEvent<HTMLDivElement>) => {
    if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      e.stopPropagation();
      onSingleClick();
    } else if (e.key === "ContextMenu" || (e.shiftKey && e.key === "F10")) {
      e.preventDefault();
      e.stopPropagation();
      onDoubleClick();
    }
  };

  return (
    <div
      data-peekchan-interactive="true"
      role="button"
      tabIndex={0}
      aria-label="PeekChan avatar — click for quick actions, double-click or right-click for menu"
      onPointerDown={handlePointerDown}
      onPointerMove={handlePointerMove}
      onPointerUp={handlePointerUp}
      onPointerCancel={handlePointerCancel}
      onClick={(e) => e.stopPropagation()}
      onKeyDown={handleKeyDown}
      onContextMenu={onContextMenu}
      style={{ width: size, height: size }}
      className="group relative flex shrink-0 cursor-grab items-end justify-center rounded-xl focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent active:cursor-grabbing"
    >
      <motion.div
        animate={speaking ? { y: 0 } : { y: [0, -2.5, 0] }}
        transition={
          speaking
            ? { duration: 0.15 }
            : { y: { duration: 3.6, repeat: Infinity, ease: "easeInOut" } }
        }
        whileHover={{ scale: 1.03 }}
        className="flex h-full w-full items-end justify-center will-change-transform"
      >
        <motion.div
          style={{ y: smoothBounceY, scale: smoothBounceScale }}
          className="flex h-full w-full items-end justify-center will-change-transform"
        >
          <div
            style={{ transform: flipHorizontal ? "scaleX(-1)" : undefined }}
            className="flex h-full w-full items-end justify-center"
          >
            <AnimatePresence mode="wait">
              {activePath && (
                <motion.img
                  key={mood?.file_path ?? "none"}
                  src={toAssetUrl(activePath)}
                  alt={mood?.id ?? "PeekChan"}
                  draggable={false}
                  decoding="async"
                  initial={{ opacity: 0, scale: 0.94 }}
                  animate={{ opacity, scale: 1 }}
                  exit={{ opacity: 0, scale: 0.96 }}
                  transition={{ duration: 0.14 }}
                  className="pointer-events-none max-h-full max-w-full object-contain drop-shadow-[0_8px_14px_rgba(0,0,0,0.32)]"
                />
              )}
            </AnimatePresence>
          </div>
        </motion.div>
      </motion.div>
    </div>
  );
});
