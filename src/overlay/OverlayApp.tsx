import { useCallback, useEffect, useRef, useState } from "react";
import { AnimatePresence, motion } from "framer-motion";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  AlertTriangle,
  MessageSquarePlus,
  OctagonX,
  Power,
  RotateCcw,
  Settings,
  Users,
  X,
} from "lucide-react";
import { tauriClient, toAssetUrl } from "../shared/tauriClient";
import type {
  ActionConfirmationPayload,
  AppConfig,
  CharacterPack,
  ClickIndicatorPayload,
  ConfirmationDecision,
  DashboardTab,
  OverlayEdgeInfo,
} from "../shared/types";
import { AvatarSprite } from "./components/AvatarSprite";
import { QuickActionPill } from "./components/QuickActionPill";
import { SpeechBubble } from "./components/SpeechBubble";
import { MiniChatInput } from "./components/MiniChatInput";

export function OverlayApp() {
  const [config, setConfig] = useState<AppConfig | null>(null);
  const [activePack, setActivePack] = useState<CharacterPack | null>(null);
  const [allPacks, setAllPacks] = useState<CharacterPack[]>([]);
  const [currentMoodId, setCurrentMoodId] = useState<string>("idle");

  const [edge, setEdge] = useState<OverlayEdgeInfo>({
    horizontal_side: "left",
    vertical_side: "above",
    window_x: 0,
    window_y: 0,
    window_width: 420,
    window_height: 520,
    scale_factor: 1,
  });

  const [pillOpen, setPillOpen] = useState(false);
  const [chatOpen, setChatOpen] = useState(false);
  const [chatFocusSeq, setChatFocusSeq] = useState(0);
  const [sttState, setSttState] = useState<string>("idle");
  const [contextMenuOpen, setContextMenuOpen] = useState(false);
  const [switchSubmenuOpen, setSwitchSubmenuOpen] = useState(false);

  const rootRef = useRef<HTMLDivElement | null>(null);

  const [bubbleText, setBubbleText] = useState<string>("");
  const [statusPill, setStatusPill] = useState<string | null>(null);
  const [streaming, setStreaming] = useState(false);
  const [speaking, setSpeaking] = useState(false);
  const [bubbleIsError, setBubbleIsError] = useState(false);
  const [errorSettingsTab, setErrorSettingsTab] = useState<DashboardTab | null>(null);
  const [bubbleHovered, setBubbleHovered] = useState(false);
  const [pendingConfirmation, setPendingConfirmation] =
    useState<ActionConfirmationPayload | null>(null);
  const [overlayNotice, setOverlayNotice] = useState<{
    text: string;
    tab?: DashboardTab;
  } | null>(null);
  const [clickBadge, setClickBadge] = useState<ClickIndicatorPayload | null>(null);

  const fadeTimerRef = useRef<number | null>(null);
  const noticeTimerRef = useRef<number | null>(null);
  const clickBadgeTimerRef = useRef<number | null>(null);
  const moveSaveTimerRef = useRef<number | null>(null);
  const activeRequestIdRef = useRef<string | null>(null);
  const pendingBubbleTextRef = useRef<string | null>(null);
  const bubbleRafRef = useRef<number | null>(null);
  const configRef = useRef<AppConfig | null>(null);
  const activePackRef = useRef<CharacterPack | null>(null);
  const sttStateRef = useRef<string>("idle");
  const pttPressStartRef = useRef<number | null>(null);
  const pttStartedOnDownRef = useRef<boolean>(false);

  useEffect(() => {
    configRef.current = config;
    const isDark = (config?.theme ?? "dark") === "dark";
    document.documentElement.classList.toggle("dark", isDark);
  }, [config]);

  useEffect(() => {
    activePackRef.current = activePack;
    if (!activePack) return;
    // Preload all mood sprites (and talking frames) so expression transitions are instant
    const preloaded: HTMLImageElement[] = [];
    for (const mood of activePack.moods) {
      if (mood.file_path) {
        const img = new Image();
        img.decoding = "async";
        img.src = toAssetUrl(mood.file_path);
        preloaded.push(img);
      }
      if (mood.talking_file_path) {
        const img = new Image();
        img.decoding = "async";
        img.src = toAssetUrl(mood.talking_file_path);
        preloaded.push(img);
      }
    }
    return () => {
      preloaded.length = 0;
    };
  }, [activePack]);

  // Report exact interactive DOM bounds to the Rust click-through hit-tester and track
  // active pointer gestures so empty transparent overlay areas pass clicks through cleanly.
  useEffect(() => {
    const root = rootRef.current;
    if (!root) return;

    let disposed = false;
    let rafId: number | null = null;
    let settleTimer: number | null = null;
    let lastSerialized = "";

    const collectAndSend = () => {
      if (disposed || !rootRef.current) return;
      const nodes = rootRef.current.querySelectorAll<HTMLElement>(
        '[data-peekchan-interactive="true"]',
      );
      const rects: Array<{ x: number; y: number; width: number; height: number }> = [];
      for (const el of nodes) {
        const r = el.getBoundingClientRect();
        if (r.width > 0.5 && r.height > 0.5) {
          rects.push({
            x: Math.round(r.x),
            y: Math.round(r.y),
            width: Math.round(r.width),
            height: Math.round(r.height),
          });
        }
      }
      const key = JSON.stringify(rects);
      if (key === lastSerialized) return;
      lastSerialized = key;
      void tauriClient.setOverlayInteractiveRects(rects).catch(() => {});
    };

    const scheduleSync = (withSettle: boolean) => {
      if (disposed) return;
      if (rafId === null) {
        rafId = window.requestAnimationFrame(() => {
          rafId = null;
          collectAndSend();
        });
      }
      if (withSettle) {
        if (settleTimer !== null) {
          window.clearTimeout(settleTimer);
        }
        settleTimer = window.setTimeout(() => {
          settleTimer = null;
          collectAndSend();
        }, 200);
      }
    };

    const observedElements = new Set<Element>();
    const resizeObserver = new ResizeObserver(() => {
      scheduleSync(false);
    });

    const syncObservedElements = () => {
      if (!rootRef.current) return;
      const current = new Set<Element>([rootRef.current]);
      rootRef.current
        .querySelectorAll('[data-peekchan-interactive="true"]')
        .forEach((el) => current.add(el));

      for (const prev of observedElements) {
        if (!current.has(prev)) {
          resizeObserver.unobserve(prev);
          observedElements.delete(prev);
        }
      }
      for (const el of current) {
        if (!observedElements.has(el)) {
          resizeObserver.observe(el);
          observedElements.add(el);
        }
      }
    };

    syncObservedElements();
    scheduleSync(true);

    const mutationObserver = new MutationObserver(() => {
      syncObservedElements();
      scheduleSync(true);
    });
    mutationObserver.observe(root, { childList: true, subtree: true });

    const onResize = () => scheduleSync(false);
    const onPointerDown = () => {
      void tauriClient.setOverlayPointerActive(true).catch(() => {});
    };
    const onPointerEnd = () => {
      void tauriClient.setOverlayPointerActive(false).catch(() => {});
    };
    const onBlur = () => {
      void tauriClient.setOverlayPointerActive(false).catch(() => {});
      setContextMenuOpen(false);
      setSwitchSubmenuOpen(false);
    };

    window.addEventListener("resize", onResize);
    window.addEventListener("pointerdown", onPointerDown, true);
    window.addEventListener("pointerup", onPointerEnd, true);
    window.addEventListener("pointercancel", onPointerEnd, true);
    window.addEventListener("blur", onBlur);

    return () => {
      disposed = true;
      if (rafId !== null) window.cancelAnimationFrame(rafId);
      if (settleTimer !== null) window.clearTimeout(settleTimer);
      mutationObserver.disconnect();
      resizeObserver.disconnect();
      window.removeEventListener("resize", onResize);
      window.removeEventListener("pointerdown", onPointerDown, true);
      window.removeEventListener("pointerup", onPointerEnd, true);
      window.removeEventListener("pointercancel", onPointerEnd, true);
      window.removeEventListener("blur", onBlur);
      void tauriClient.setOverlayPointerActive(false).catch(() => {});
    };
  }, [config?.overlay.avatar_size, edge.horizontal_side, edge.vertical_side]);

  // Close menus cleanly with Escape key
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      if (contextMenuOpen) {
        setContextMenuOpen(false);
        setSwitchSubmenuOpen(false);
      } else if (pillOpen && !chatOpen) {
        setPillOpen(false);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [contextMenuOpen, pillOpen, chatOpen]);

  useEffect(() => {
    sttStateRef.current = sttState;
  }, [sttState]);

  const showOverlayNotice = useCallback((text: string, tab?: DashboardTab) => {
    if (noticeTimerRef.current !== null) {
      window.clearTimeout(noticeTimerRef.current);
    }
    setOverlayNotice({ text, tab });
    noticeTimerRef.current = window.setTimeout(() => {
      setOverlayNotice(null);
      noticeTimerRef.current = null;
    }, 6500);
  }, []);

  const clearBubbleFade = useCallback(() => {
    if (fadeTimerRef.current !== null) {
      window.clearTimeout(fadeTimerRef.current);
      fadeTimerRef.current = null;
    }
  }, []);

  const scheduleBubbleFade = useCallback(
    (secs: number) => {
      clearBubbleFade();
      fadeTimerRef.current = window.setTimeout(() => {
        setBubbleText("");
        setStatusPill(null);
        setBubbleIsError(false);
        setErrorSettingsTab(null);
      }, secs * 1000);
    },
    [clearBubbleFade],
  );

  // Pause auto-fade while hovering speech bubble, actively streaming, waiting for confirmation, or while TTS is speaking
  useEffect(() => {
    if (bubbleHovered || streaming || speaking || pendingConfirmation) {
      clearBubbleFade();
    } else if (bubbleText && config) {
      scheduleBubbleFade(config.overlay.bubble_auto_fade_secs);
    }
  }, [
    bubbleHovered,
    streaming,
    speaking,
    pendingConfirmation,
    bubbleText,
    config,
    clearBubbleFade,
    scheduleBubbleFade,
  ]);

  useEffect(() => {
    let disposed = false;

    const load = async () => {
      try {
        const [cfg, pack, packs, edgeInfo, sttSt] = await Promise.all([
          tauriClient.getConfig(),
          tauriClient.getActiveCharacterPack(),
          tauriClient.listCharacterPacks(),
          tauriClient.getOverlayEdgeInfo(),
          tauriClient.getSttStatus().catch(() => null),
        ]);
        if (disposed) return;
        setConfig(cfg);
        setActivePack(pack);
        setAllPacks(packs);
        setCurrentMoodId(pack.default_mood);
        setEdge(edgeInfo);
        if (sttSt) {
          setSttState(sttSt.state);
        }
      } catch (err) {
        if (!disposed) {
          console.error("Failed to initialize overlay:", err);
        }
      }
    };
    void load();

    const unlisteners: Array<() => void> = [];

    void Promise.allSettled([
      tauriClient.onConfigUpdated((cfg) => setConfig(cfg)),
      tauriClient.onCharacterUpdated((pack) => {
        setActivePack(pack);
        setCurrentMoodId((prev) =>
          pack.moods.some((m) => m.id === prev) ? prev : pack.default_mood,
        );
      }),
      tauriClient.onCharacterListChanged(() => {
        void tauriClient
          .listCharacterPacks()
          .then((packs) => {
            if (!disposed) setAllPacks(packs);
          })
          .catch(() => {});
      }),
      tauriClient.onOverlayEdge((e) => setEdge(e)),
      tauriClient.onQuickChatSummon(() => {
        setContextMenuOpen(false);
        setSwitchSubmenuOpen(false);
        setChatOpen(true);
        setChatFocusSeq((n) => n + 1);
      }),
      tauriClient.onMoodChanged((moodId) => setCurrentMoodId(moodId)),
      tauriClient.onSttState((st) => {
        setSttState(st.state);
      }),
      tauriClient.onSttError((err) => {
        setSttState("idle");
        setStatusPill(null);
        setBubbleIsError(true);
        setErrorSettingsTab("voice");
        setBubbleText(err);
        scheduleBubbleFade(Math.max(12, configRef.current?.overlay.bubble_auto_fade_secs ?? 8));
      }),
      tauriClient.onTtsSpeaking((isSpeaking) => setSpeaking(isSpeaking)),
      tauriClient.onTtsError((err) => {
        setSpeaking(false);
        showOverlayNotice(`Voice unavailable: ${err}`, "voice");
      }),
      tauriClient.onStatusChanged((status) => setStatusPill(status)),
      tauriClient.onChatStart((payload) => {
        activeRequestIdRef.current = payload.request_id;
        pendingBubbleTextRef.current = null;
        if (bubbleRafRef.current !== null) {
          window.cancelAnimationFrame(bubbleRafRef.current);
          bubbleRafRef.current = null;
        }
        clearBubbleFade();
        setBubbleText("");
        setBubbleIsError(false);
        setErrorSettingsTab(null);
        setPendingConfirmation(null);
        setStreaming(true);
      }),
      tauriClient.onActionConfirmation((payload) => {
        clearBubbleFade();
        setPendingConfirmation(payload);
      }),
      tauriClient.onActionConfirmationResolved((id) => {
        setPendingConfirmation((prev) => (prev && prev.id === id ? null : prev));
      }),
      tauriClient.onChatDelta((payload) => {
        if (
          activeRequestIdRef.current &&
          payload.request_id !== activeRequestIdRef.current
        ) {
          return;
        }
        // Coalesce high-frequency SSE token deltas to display refresh rate (60 Hz)
        pendingBubbleTextRef.current = payload.full_text;
        if (bubbleRafRef.current === null) {
          bubbleRafRef.current = window.requestAnimationFrame(() => {
            bubbleRafRef.current = null;
            if (pendingBubbleTextRef.current !== null) {
              setBubbleIsError(false);
              setBubbleText(pendingBubbleTextRef.current);
              pendingBubbleTextRef.current = null;
            }
          });
        }
      }),
      tauriClient.onChatDone((payload) => {
        if (
          activeRequestIdRef.current &&
          payload.request_id !== activeRequestIdRef.current
        ) {
          return;
        }
        pendingBubbleTextRef.current = null;
        if (bubbleRafRef.current !== null) {
          window.cancelAnimationFrame(bubbleRafRef.current);
          bubbleRafRef.current = null;
        }
        setStreaming(false);
        setStatusPill(null);
        setBubbleText(payload.full_text);
        scheduleBubbleFade(configRef.current?.overlay.bubble_auto_fade_secs ?? 8);
      }),
      tauriClient.onChatCancelled((payload) => {
        if (
          activeRequestIdRef.current &&
          payload.request_id !== activeRequestIdRef.current
        ) {
          return;
        }
        pendingBubbleTextRef.current = null;
        if (bubbleRafRef.current !== null) {
          window.cancelAnimationFrame(bubbleRafRef.current);
          bubbleRafRef.current = null;
        }
        setStreaming(false);
        setStatusPill(null);
      }),
      tauriClient.onChatError((payload) => {
        if (
          activeRequestIdRef.current &&
          payload.request_id !== activeRequestIdRef.current
        ) {
          return;
        }
        pendingBubbleTextRef.current = null;
        if (bubbleRafRef.current !== null) {
          window.cancelAnimationFrame(bubbleRafRef.current);
          bubbleRafRef.current = null;
        }
        setStreaming(false);
        setStatusPill(null);
        setBubbleIsError(true);
        setErrorSettingsTab(
          payload.suggested_tab ?? (payload.missing_api_key ? "brain" : null),
        );
        setBubbleText(payload.error);
        scheduleBubbleFade(Math.max(12, configRef.current?.overlay.bubble_auto_fade_secs ?? 8));
      }),
      tauriClient.onEmergencyStop((msg) => {
        pendingBubbleTextRef.current = null;
        if (bubbleRafRef.current !== null) {
          window.cancelAnimationFrame(bubbleRafRef.current);
          bubbleRafRef.current = null;
        }
        setSttState("idle");
        setStreaming(false);
        setSpeaking(false);
        setStatusPill(null);
        setPendingConfirmation(null);
        setBubbleIsError(false);
        setErrorSettingsTab(null);
        setCurrentMoodId(
          resolveMoodForPack(activePackRef.current, ["surprised", "panicked", "shy"]),
        );
        setBubbleText(msg);
      }),
      tauriClient.onClickIndicator((payload) => {
        if (clickBadgeTimerRef.current !== null) {
          window.clearTimeout(clickBadgeTimerRef.current);
        }
        setClickBadge(payload);
        clickBadgeTimerRef.current = window.setTimeout(() => {
          setClickBadge(null);
          clickBadgeTimerRef.current = null;
        }, 1800);
      }),
      // Persist position automatically whenever the user drags the overlay window
      getCurrentWindow().onMoved(() => {
        if (moveSaveTimerRef.current !== null) {
          window.clearTimeout(moveSaveTimerRef.current);
        }
        moveSaveTimerRef.current = window.setTimeout(() => {
          moveSaveTimerRef.current = null;
          void tauriClient
            .saveOverlayPosition()
            .then((nextEdge) => {
              if (!disposed) setEdge(nextEdge);
            })
            .catch(() => {});
        }, 220);
      }),
    ]).then((results) => {
      for (const result of results) {
        if (result.status !== "fulfilled") continue;
        if (disposed) {
          result.value();
        } else {
          unlisteners.push(result.value);
        }
      }
    });

    return () => {
      disposed = true;
      unlisteners.forEach((fn) => fn());
      unlisteners.length = 0;
      pendingBubbleTextRef.current = null;
      if (bubbleRafRef.current !== null) {
        window.cancelAnimationFrame(bubbleRafRef.current);
        bubbleRafRef.current = null;
      }
      if (moveSaveTimerRef.current !== null) {
        window.clearTimeout(moveSaveTimerRef.current);
        moveSaveTimerRef.current = null;
      }
      if (noticeTimerRef.current !== null) {
        window.clearTimeout(noticeTimerRef.current);
        noticeTimerRef.current = null;
      }
      if (clickBadgeTimerRef.current !== null) {
        window.clearTimeout(clickBadgeTimerRef.current);
        clickBadgeTimerRef.current = null;
      }
      clearBubbleFade();
    };
  }, [clearBubbleFade, scheduleBubbleFade, showOverlayNotice]);

  const currentMood =
    activePack?.moods.find((m) => m.id === currentMoodId) ??
    activePack?.moods.find((m) => m.id === activePack.default_mood) ??
    activePack?.moods[0] ??
    null;

  const handleToggleMode = async () => {
    if (!config) return;
    const next = config.mode === "chat_only" ? "computer_use" : "chat_only";
    try {
      const updated = await tauriClient.setAppMode(next);
      setConfig(updated);
      setBubbleIsError(false);
      setErrorSettingsTab(null);
      setCurrentMoodId(
        next === "computer_use"
          ? resolveMoodForPack(activePack, ["determined", "proud", "happy"])
          : activePack?.default_mood ?? "idle",
      );
      setBubbleText(
        next === "computer_use"
          ? "Computer-Use Mode enabled! I'll ask before doing anything risky."
          : "Switched back to Chat-Only Mode~",
      );
      scheduleBubbleFade(config.overlay.bubble_auto_fade_secs);
    } catch (err) {
      showOverlayNotice(`Failed to switch mode: ${String(err)}`, "safety");
    }
  };

  const handleToggleMute = async () => {
    try {
      const updated = await tauriClient.toggleMute();
      setConfig(updated);
    } catch (err) {
      showOverlayNotice(`Failed to toggle mute: ${String(err)}`, "voice");
    }
  };

  const handleExitToSettings = async (targetTab?: DashboardTab) => {
    setPillOpen(false);
    setContextMenuOpen(false);
    setChatOpen(false);
    try {
      if (targetTab) {
        await tauriClient.emitNavigateTab(targetTab);
      }
      await tauriClient.exitOverlay();
    } catch (err) {
      showOverlayNotice(`Could not open configuration window: ${String(err)}`);
    }
  };

  const handleTalkPointerDown = async () => {
    const cfg = configRef.current;
    if (!cfg) return;
    if (cfg.voice.stt_mode === "hands_free_vad") {
      // Hands-Free VAD uses simple click toggle
      return;
    }
    if (sttStateRef.current === "recording_ptt") {
      // Second click will stop on pointerUp
      pttStartedOnDownRef.current = false;
      pttPressStartRef.current = performance.now();
      return;
    }
    pttStartedOnDownRef.current = true;
    pttPressStartRef.current = performance.now();
    try {
      await tauriClient.startVoiceInput(true);
    } catch (err) {
      pttStartedOnDownRef.current = false;
      setBubbleIsError(true);
      setErrorSettingsTab("voice");
      setBubbleText(String(err));
      scheduleBubbleFade(12);
    }
  };

  const handleTalkPointerUp = async () => {
    const cfg = configRef.current;
    if (!cfg) return;

    if (cfg.voice.stt_mode === "hands_free_vad") {
      const currentlyActive =
        sttStateRef.current === "vad_listening" ||
        sttStateRef.current === "vad_speech" ||
        sttStateRef.current === "paused_echo";
      try {
        await tauriClient.toggleHandsFreeVad(!currentlyActive);
      } catch (err) {
        setBubbleIsError(true);
        setErrorSettingsTab("voice");
        setBubbleText(String(err));
        scheduleBubbleFade(12);
      }
      return;
    }

    const heldMs =
      pttPressStartRef.current !== null ? performance.now() - pttPressStartRef.current : 0;
    pttPressStartRef.current = null;

    // If user held button (>260ms) OR clicked again while already recording, stop & transcribe!
    if (!pttStartedOnDownRef.current || heldMs >= 260) {
      pttStartedOnDownRef.current = false;
      try {
        await tauriClient.stopVoiceInput();
      } catch (err) {
        setBubbleIsError(true);
        setErrorSettingsTab("voice");
        setBubbleText(String(err));
      }
    }
  };

  const handleSendChat = async (userText: string) => {
    clearBubbleFade();
    setBubbleIsError(false);
    setErrorSettingsTab(null);
    try {
      const requestId = await tauriClient.sendChatMessage(userText);
      activeRequestIdRef.current = requestId;
    } catch (err) {
      setStreaming(false);
      setStatusPill(null);
      setBubbleIsError(true);
      setBubbleText(String(err));
    }
  };

  const handleAbortChat = async () => {
    try {
      await tauriClient.abortChat();
    } catch {
      // Best-effort abort
    }
    setPendingConfirmation(null);
    setStreaming(false);
    setStatusPill(null);
  };

  const handleConfirmDecision = async (
    confirmationId: string,
    decision: ConfirmationDecision,
  ) => {
    setPendingConfirmation(null);
    try {
      await tauriClient.respondActionConfirmation(confirmationId, decision);
    } catch (err) {
      showOverlayNotice(`Failed to send confirmation: ${String(err)}`, "safety");
    }
  };

  const handleResetPosition = async () => {
    setContextMenuOpen(false);
    try {
      const nextEdge = await tauriClient.resetOverlayPosition();
      setEdge(nextEdge);
    } catch (err) {
      showOverlayNotice(`Could not reset position: ${String(err)}`);
    }
  };

  const handleStopAndReset = async () => {
    setContextMenuOpen(false);
    await tauriClient.cancelVoiceInput().catch(() => {});
    setSttState("idle");
    await tauriClient.abortChat().catch(() => {});
    setStreaming(false);
    setStatusPill(null);
    setBubbleText("");
    setBubbleIsError(false);
    setErrorSettingsTab(null);
    if (activePack) {
      setCurrentMoodId(activePack.default_mood);
    }
  };

  const handleNewChat = async () => {
    setContextMenuOpen(false);
    setSwitchSubmenuOpen(false);
    try {
      await tauriClient.createChatSession();
      setStreaming(false);
      setStatusPill(null);
      setPendingConfirmation(null);
      setBubbleIsError(false);
      setErrorSettingsTab(null);
      setBubbleText("Started a fresh conversation! What shall we talk about?");
      setCurrentMoodId(resolveMoodForPack(activePack, ["happy", "idle"]));
      setChatOpen(true);
      setChatFocusSeq((n) => n + 1);
      scheduleBubbleFade(config?.overlay.bubble_auto_fade_secs ?? 8);
    } catch (err) {
      showOverlayNotice(`Could not start a new chat: ${String(err)}`);
    }
  };

  const listening =
    sttState === "recording_ptt" || sttState === "vad_speech";
  const vadActive =
    sttState === "vad_listening" ||
    sttState === "vad_speech" ||
    sttState === "paused_echo";

  const effectiveStatusPill =
    statusPill ??
    (clickBadge
      ? `${clickBadge.action.replace("_", " ")} @ (${clickBadge.x}, ${clickBadge.y})`
      : sttState === "recording_ptt"
        ? `Listening... (Release ${config?.voice.ptt_shortcut ?? "PTT"} or click Mic)`
        : sttState === "transcribing"
          ? "Transcribing voice..."
          : sttState === "vad_speech"
            ? "Listening (Hands-Free)..."
            : null);

  const handleAvatarSingleClick = useCallback(() => {
    setContextMenuOpen(false);
    setPillOpen((v) => !v);
  }, []);

  const handleAvatarDoubleClick = useCallback(() => {
    setPillOpen(false);
    setContextMenuOpen((v) => !v);
  }, []);

  const handleAvatarContextMenu = useCallback((e: React.MouseEvent) => {
    e.preventDefault();
    setPillOpen(false);
    setContextMenuOpen(true);
  }, []);

  const alignItems = edge.horizontal_side === "left" ? "items-end" : "items-start";
  const isBelow = edge.vertical_side === "below";

  const bubbleSection = (
    <AnimatePresence>
      {(bubbleText || effectiveStatusPill || pendingConfirmation) && (
        <SpeechBubble
          text={bubbleText}
          statusPill={effectiveStatusPill}
          streaming={streaming}
          isError={bubbleIsError}
          pendingConfirmation={pendingConfirmation}
          showBrainSettingsAction={errorSettingsTab !== null}
          settingsActionLabel={
            errorSettingsTab === "voice"
              ? "Open Voice Settings"
              : errorSettingsTab === "safety"
                ? "Open Safety Settings"
                : "Open Brain Settings"
          }
          horizontalSide={edge.horizontal_side}
          verticalSide={edge.vertical_side}
          showTail={!pillOpen && !chatOpen}
          onAbort={() => void handleAbortChat()}
          onConfirmDecision={(id, decision) =>
            void handleConfirmDecision(id, decision)
          }
          onOpenSettings={() =>
            void handleExitToSettings(errorSettingsTab ?? "brain")
          }
          onClose={() => {
            setBubbleText("");
            setStatusPill(null);
            setBubbleIsError(false);
            setErrorSettingsTab(null);
          }}
          onHoverChange={setBubbleHovered}
        />
      )}
    </AnimatePresence>
  );

  const controlsSection = (
    <div className={`flex flex-col gap-1.5 ${alignItems}`}>
      <AnimatePresence>
        {chatOpen && (
          <MiniChatInput
            listening={listening}
            vadActive={vadActive}
            pttShortcut={config?.voice.ptt_shortcut ?? "Alt+V"}
            streaming={streaming}
            showMicButton={!pillOpen}
            focusSeq={chatFocusSeq}
            onSubmit={(text) => void handleSendChat(text)}
            onAbort={() => void handleAbortChat()}
            onTalkPointerDown={() => void handleTalkPointerDown()}
            onTalkPointerUp={() => void handleTalkPointerUp()}
            onClose={() => setChatOpen(false)}
          />
        )}
      </AnimatePresence>

      <AnimatePresence>
        {pillOpen && config && (
          <QuickActionPill
            mode={config.mode}
            muted={config.voice.muted}
            chatOpen={chatOpen}
            listening={listening}
            vadActive={vadActive}
            echoMuted={sttState === "paused_echo"}
            sttMode={config.voice.stt_mode}
            pttShortcut={config.voice.ptt_shortcut}
            onToggleChat={() => setChatOpen((v) => !v)}
            onTalkPointerDown={() => void handleTalkPointerDown()}
            onTalkPointerUp={() => void handleTalkPointerUp()}
            onToggleMode={() => void handleToggleMode()}
            onExitToSettings={() => void handleExitToSettings()}
            onToggleMute={() => void handleToggleMute()}
          />
        )}
      </AnimatePresence>
    </div>
  );

  return (
    <div
      ref={rootRef}
      onClick={() => {
        if (contextMenuOpen) {
          setContextMenuOpen(false);
          setSwitchSubmenuOpen(false);
        }
      }}
      className={`relative flex h-full w-full flex-col ${
        isBelow ? "justify-start" : "justify-end"
      } ${alignItems} gap-1.5 p-2`}
    >
      {/* Non-blocking Overlay Warning Toast (e.g. TTS offline / voice model missing) */}
      <AnimatePresence>
        {overlayNotice && (
          <motion.div
            data-peekchan-interactive="true"
            initial={{ opacity: 0, y: isBelow ? -6 : 6, scale: 0.96 }}
            animate={{ opacity: 1, y: 0, scale: 1 }}
            exit={{ opacity: 0, scale: 0.96 }}
            className="pc-overlay-card-strong flex max-w-[330px] items-start gap-2 rounded-xl border-l-[3px] border-l-warn px-3 py-2 text-[11px] text-ink"
          >
            <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0 text-warn-text" />
            <div className="min-w-0 flex-1 space-y-1.5">
              <p className="leading-snug break-words">{overlayNotice.text}</p>
              {overlayNotice.tab && (
                <button
                  type="button"
                  onClick={() => {
                    const tab = overlayNotice.tab;
                    setOverlayNotice(null);
                    void handleExitToSettings(tab);
                  }}
                  className="inline-flex items-center gap-1 rounded-md border border-warn-border bg-warn-soft px-2 py-0.5 text-[10px] font-medium text-warn-text transition hover:bg-warn hover:text-accent-fg"
                >
                  <Settings className="h-2.5 w-2.5" />
                  <span>
                    {overlayNotice.tab === "voice"
                      ? "Open Voice Settings"
                      : overlayNotice.tab === "safety"
                        ? "Open Safety Settings"
                        : "Open Brain Settings"}
                  </span>
                </button>
              )}
            </div>
            <button
              type="button"
              onClick={() => setOverlayNotice(null)}
              aria-label="Dismiss notice"
              className="rounded p-0.5 text-ink-muted hover:text-ink"
            >
              <X className="h-3 w-3" />
            </button>
          </motion.div>
        )}
      </AnimatePresence>

      {/* When avatar is in lower screen half, bubble & controls render ABOVE avatar */}
      {!isBelow && bubbleSection}
      {!isBelow && controlsSection}

      {/* Avatar Sprite Anchor */}
      <div className="relative">
        <AvatarSprite
          mood={currentMood}
          size={config?.overlay.avatar_size ?? 200}
          opacity={config?.overlay.opacity ?? 1}
          flipHorizontal={config?.overlay.flip_horizontal ?? false}
          speaking={speaking}
          onSingleClick={handleAvatarSingleClick}
          onDoubleClick={handleAvatarDoubleClick}
          onContextMenu={handleAvatarContextMenu}
        />

        {/* Context Menu (Double-Click or Right-Click on Avatar) */}
        <AnimatePresence>
          {contextMenuOpen && (
            <motion.div
              data-peekchan-interactive="true"
              initial={{ opacity: 0, scale: 0.94 }}
              animate={{ opacity: 1, scale: 1 }}
              exit={{ opacity: 0, scale: 0.94 }}
              transition={{ duration: 0.12 }}
              onClick={(e) => e.stopPropagation()}
              className={`pc-overlay-card-strong absolute z-50 w-52 rounded-xl p-1.5 text-xs text-ink ${
                edge.horizontal_side === "left" ? "right-2" : "left-2"
              } ${isBelow ? "top-2" : "bottom-4"}`}
            >
              <ContextItem
                icon={<MessageSquarePlus className="h-3.5 w-3.5 text-accent-text" />}
                label="New Chat Session"
                onClick={() => void handleNewChat()}
              />

              <ContextItem
                icon={<Settings className="h-3.5 w-3.5 text-ink-secondary" />}
                label="Back to Config App"
                onClick={() => void handleExitToSettings()}
              />

              <ContextItem
                icon={<Users className="h-3.5 w-3.5 text-ink-secondary" />}
                label={`Switch Character (${allPacks.length})`}
                onClick={() => setSwitchSubmenuOpen((v) => !v)}
              />

              {switchSubmenuOpen && (
                <div className="my-1 ml-3 space-y-0.5 border-l border-line-strong pl-2">
                  {allPacks.map((pack) => (
                    <button
                      key={pack.id}
                      type="button"
                      onClick={() => {
                        void tauriClient
                          .setActiveCharacterPack(pack.id)
                          .catch((err) =>
                            showOverlayNotice(`Could not switch character: ${String(err)}`, "avatar"),
                          );
                        setContextMenuOpen(false);
                        setSwitchSubmenuOpen(false);
                      }}
                      className={`flex w-full items-center justify-between rounded-md px-2 py-1 text-left text-[11px] transition ${
                        pack.id === activePack?.id
                          ? "bg-accent-soft font-medium text-accent-text"
                          : "text-ink-secondary hover:bg-surface-hover hover:text-ink"
                      }`}
                    >
                      <span className="truncate">{pack.name}</span>
                      <span className="font-mono text-[10px] opacity-60">{pack.moods.length}</span>
                    </button>
                  ))}
                </div>
              )}

              <ContextItem
                icon={<OctagonX className="h-3.5 w-3.5 text-warn-text" />}
                label="Stop Speaking / Abort Task"
                onClick={() => void handleStopAndReset()}
              />

              <ContextItem
                icon={<RotateCcw className="h-3.5 w-3.5 text-ink-muted" />}
                label="Reset Position"
                onClick={() => void handleResetPosition()}
              />

              <div className="my-1 h-px bg-line" />

              <ContextItem
                icon={<Power className="h-3.5 w-3.5 text-danger-text" />}
                label="Quit PeekChan"
                danger
                onClick={() => void tauriClient.quitApp()}
              />
            </motion.div>
          )}
        </AnimatePresence>
      </div>

      {/* When avatar is dragged near top edge, controls & bubble flip BELOW avatar */}
      {isBelow && controlsSection}
      {isBelow && bubbleSection}
    </div>
  );
}

function resolveMoodForPack(
  pack: CharacterPack | null,
  preferred: string[],
): string {
  if (!pack || pack.moods.length === 0) return "idle";
  for (const id of preferred) {
    const found = pack.moods.find((m) => m.id.toLowerCase() === id.toLowerCase());
    if (found) return found.id;
  }
  return pack.default_mood || pack.moods[0].id;
}

function ContextItem({
  icon,
  label,
  danger,
  onClick,
}: {
  icon: React.ReactNode;
  label: string;
  danger?: boolean;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      onClick={onClick}
      className={`flex w-full items-center gap-2 rounded-lg px-2.5 py-1.5 text-left font-medium transition ${
        danger
          ? "text-danger-text hover:bg-danger-soft"
          : "text-ink hover:bg-surface-hover"
      }`}
    >
      {icon}
      <span>{label}</span>
    </button>
  );
}
