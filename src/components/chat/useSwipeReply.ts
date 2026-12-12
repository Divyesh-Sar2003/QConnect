import { useCallback, useEffect, useRef, useState } from "react";
import {
  SWIPE_REST,
  WHEEL_IDLE_MS,
  WHEEL_REST,
  swipeCommits,
  swipeStep,
  wheelStep,
} from "../../lib/swipeReply";
import type { SwipePhase, SwipeState, WheelSwipe } from "../../lib/swipeReply";

/** What the bubble draws while it is being swiped. */
export interface SwipeView {
  /** A swipe is going on (the bubble follows without easing). */
  active: boolean;
  /** Pixels the bubble is moved towards its free side. */
  offset: number;
  /** 0 … 1: how full the reply icon is. */
  progress: number;
  /** Letting go now replies. */
  willReply: boolean;
}

const AT_REST: SwipeView = { active: false, offset: 0, progress: 0, willReply: false };

/** Things a press on which is a click, never the start of a swipe. */
const INTERACTIVE = "button, a, input, textarea, select, label, [role='button'], [role='menu'], [contenteditable='true'], [data-no-swipe]";

interface Gesture {
  pointerId: number;
  el: HTMLElement;
  x: number;
  y: number;
  at: number;
  phase: SwipePhase;
  /** The text selected inside the message when the press began. */
  selectedBefore: string;
  last: SwipeState;
}

/** The text selected inside `el` right now ("" when none). */
function selectedInside(el: Element): string {
  const sel = window.getSelection();
  if (!sel || sel.isCollapsed || !sel.anchorNode || !el.contains(sel.anchorNode)) return "";
  return sel.toString();
}

/**
 * Swipe to reply on one message (round H, stage 5): press and drag the message
 * sideways, or scroll sideways over it with two fingers on a touchpad. The rules
 * are in `lib/swipeReply`; this feeds them Pointer Events and wheel steps.
 *
 * `toward`: 1 for a message on the left (it goes right), -1 for one's own.
 * Returns the handlers for the message row and what to draw.
 */
export function useSwipeReply(enabled: boolean, toward: 1 | -1, onReply: () => void) {
  const [view, setView] = useState<SwipeView>(AT_REST);
  const gesture = useRef<Gesture | null>(null);
  /** A drag has just ended: the click the browser makes of it is not a click. */
  const swallowClick = useRef(false);
  const wheel = useRef<{ state: WheelSwipe; timer: number | undefined }>({ state: WHEEL_REST, timer: undefined });
  const reply = useRef(onReply);
  reply.current = onReply;

  const end = useCallback((commit: boolean) => {
    const g = gesture.current;
    gesture.current = null;
    if (g) {
      try {
        if (g.el.hasPointerCapture(g.pointerId)) g.el.releasePointerCapture(g.pointerId);
      } catch {
        // The pointer is gone already.
      }
      if (g.phase === "dragging") swallowClick.current = true;
      if (commit && swipeCommits(g.last)) reply.current();
    }
    setView((v) => (v === AT_REST ? v : AT_REST));
  }, []);

  // Escape lets go of a swipe without replying; so does anything that takes the
  // window away.
  useEffect(() => {
    if (!view.active) return;
    const key = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        end(false);
      }
    };
    const away = () => end(false);
    window.addEventListener("keydown", key, true);
    window.addEventListener("blur", away);
    return () => {
      window.removeEventListener("keydown", key, true);
      window.removeEventListener("blur", away);
    };
  }, [view.active, end]);

  useEffect(
    () => () => {
      window.clearTimeout(wheel.current.timer);
    },
    [],
  );

  // No longer possible (the message was deleted, editing began): let go.
  useEffect(() => {
    if (!enabled) end(false);
  }, [enabled, end]);

  const onPointerDown = (e: React.PointerEvent<HTMLElement>) => {
    swallowClick.current = false;
    if (!enabled || !e.isPrimary || e.button !== 0) return;
    if (e.target instanceof Element && e.target.closest(INTERACTIVE)) return;
    gesture.current = {
      pointerId: e.pointerId,
      el: e.currentTarget,
      x: e.clientX,
      y: e.clientY,
      at: e.timeStamp,
      phase: "undecided",
      selectedBefore: selectedInside(e.currentTarget),
      last: SWIPE_REST,
    };
  };

  const onPointerMove = (e: React.PointerEvent<HTMLElement>) => {
    const g = gesture.current;
    if (!g || g.pointerId !== e.pointerId || g.phase === "cancelled") return;
    // The button was let go where no "up" reached us.
    if (e.pointerType === "mouse" && e.buttons === 0) {
      end(false);
      return;
    }
    const selected = selectedInside(g.el);
    const next = swipeStep(g.phase, {
      start: { x: g.x, y: g.y },
      current: { x: e.clientX, y: e.clientY },
      elapsedMs: e.timeStamp - g.at,
      toward,
      selecting: selected !== "" && selected !== g.selectedBefore,
    });
    const was = g.phase;
    g.phase = next.phase;
    g.last = next;
    if (next.phase === "dragging") {
      if (was !== "dragging") {
        // From here every movement is ours, wherever the pointer goes.
        try {
          g.el.setPointerCapture(e.pointerId);
        } catch {
          // Not capturable: the swipe still works while the pointer is over the row.
        }
      }
      e.preventDefault();
      setView({ active: true, offset: next.offset, progress: next.progress, willReply: next.willReply });
    } else if (was === "dragging") {
      // Cancelled in the middle (a selection began): the bubble goes back.
      end(false);
    }
  };

  const onPointerUp = (e: React.PointerEvent<HTMLElement>) => {
    const g = gesture.current;
    if (!g || g.pointerId !== e.pointerId) return;
    end(true);
  };

  const onPointerCancel = (e: React.PointerEvent<HTMLElement>) => {
    if (gesture.current?.pointerId === e.pointerId) end(false);
  };

  const onClickCapture = (e: React.MouseEvent<HTMLElement>) => {
    if (!swallowClick.current) return;
    swallowClick.current = false;
    e.preventDefault();
    e.stopPropagation();
  };

  /** A context menu, or anything else that interrupts: no swipe. */
  const cancel = useCallback(() => end(false), [end]);

  const onWheel = (e: React.WheelEvent<HTMLElement>) => {
    const w = wheel.current;
    if (!enabled || e.shiftKey || e.ctrlKey || e.deltaMode !== 0 || gesture.current) return;
    const next = wheelStep(w.state, { deltaX: e.deltaX, deltaY: e.deltaY, toward });
    if (!next) return;
    // The scroll is over when its steps stop (momentum included): only then is it
    // decided, once, whether that was a reply.
    window.clearTimeout(w.timer);
    w.timer = window.setTimeout(() => {
      const fire = w.state.willReply;
      w.state = WHEEL_REST;
      setView((v) => (v === AT_REST ? v : AT_REST));
      if (fire) reply.current();
    }, WHEEL_IDLE_MS);
    w.state = next;
    if (next.offset > 0) {
      setView({ active: true, offset: next.offset, progress: next.progress, willReply: next.willReply });
    } else {
      setView((v) => (v === AT_REST ? v : AT_REST));
    }
  };

  return {
    view,
    cancel,
    handlers: { onPointerDown, onPointerMove, onPointerUp, onPointerCancel, onClickCapture, onWheel },
  };
}
