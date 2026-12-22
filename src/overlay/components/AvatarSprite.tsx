import { useEffect, useRef } from "react";
import { AnimatePresence, motion } from "framer-motion";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { toAssetUrl } from "../../shared/tauriClient";
import type { ResolvedMood } from "../../shared/types";

const DRAG_THRESHOLD_PX = 5;

interface AvatarSpriteProps {
  mood: ResolvedMood | null;
  size: number;
  opacity: number;
  flipHorizontal: boolean;
  audioLevel: number;
  onSingleClick: () => void;
  onDoubleClick: () => void;
  onContextMenu: (e: React.MouseEvent) => void;
}

export function AvatarSprite({
  mood,
  size,
  opacity,
  flipHorizontal,
  audioLevel,
  onSingleClick,
  onDoubleClick,
  onContextMenu,
}: AvatarSpriteProps) {
  const pointerDownPos = useRef<{ x: number; y: number } | null>(null);
  const draggingRef = useRef(false);
  const clickTimerRef = useRef<number | null>(null);

  useEffect(() => {
    return () => {
      if (clickTimerRef.current !== null) {
        window.clearTimeout(clickTimerRef.current);
      }
    };
  }, []);

  const isTalking = audioLevel > 0.12;
  const activePath =
    isTalking && mood?.talking_file_path ? mood.talking_file_path : mood?.file_path ?? "";

  // Subtle audio-reactive anime bounce (0..5px vertical lift & tiny gentle scale)
  const bounceY = isTalking ? -Math.min(5, audioLevel * 7) : 0;
  const bounceScale = isTalking ? 1 + Math.min(0.035, audioLevel * 0.04) : 1;

  const handlePointerDown = (e: React.PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;
    pointerDownPos.current = { x: e.clientX, y: e.clientY };
    draggingRef.current = false;
  };

  const handlePointerMove = (e: React.PointerEvent<HTMLDivElement>) => {
    if (!pointerDownPos.current || draggingRef.current) return;
    const dx = e.clientX - pointerDownPos.current.x;
    const dy = e.clientY - pointerDownPos.current.y;
    if (Math.hypot(dx, dy) > DRAG_THRESHOLD_PX) {
      draggingRef.current = true;
      pointerDownPos.current = null;
      void getCurrentWindow().startDragging();
    }
  };

  const handlePointerUp = (e: React.PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;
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

  return (
    <div
      onPointerDown={handlePointerDown}
      onPointerMove={handlePointerMove}
      onPointerUp={handlePointerUp}
      onContextMenu={onContextMenu}
      style={{ width: size, height: size }}
      className="group relative flex shrink-0 cursor-grab items-end justify-center active:cursor-grabbing"
      title="Click for Quick Actions • Drag to move • Right-click for Menu"
    >
      <motion.div
        animate={
          isTalking
            ? { y: bounceY, scale: bounceScale }
            : { y: [0, -2.5, 0], scale: 1 }
        }
        transition={
          isTalking
            ? {
                type: "spring",
                stiffness: 420,
                damping: 22,
                mass: 0.6,
              }
            : {
                y: { duration: 3.6, repeat: Infinity, ease: "easeInOut" },
                scale: { duration: 0.2 },
              }
        }
        whileHover={{ scale: 1.03 }}
        className="flex h-full w-full items-end justify-center"
      >
        <AnimatePresence mode="wait">
          {activePath && (
            <motion.img
              key={activePath}
              src={toAssetUrl(activePath)}
              alt={mood?.id ?? "PeekChan"}
              draggable={false}
              initial={{ opacity: 0, scale: 0.94 }}
              animate={{ opacity, scale: 1 }}
              exit={{ opacity: 0, scale: 0.96 }}
              transition={{ duration: 0.14 }}
              style={{
                transform: flipHorizontal ? "scaleX(-1)" : undefined,
              }}
              className="pointer-events-none max-h-full max-w-full object-contain drop-shadow-[0_10px_18px_rgba(15,23,42,0.5)]"
            />
          )}
        </AnimatePresence>
      </motion.div>
    </div>
  );
}
