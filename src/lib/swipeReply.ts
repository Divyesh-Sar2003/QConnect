/**
 * Pure rules of "swipe to reply" (round H, stage 5): given where a press started,
 * where the pointer is now and how long it has been down, is this a swipe, how far
 * does the bubble follow, and does letting go now mean "reply"? Kept free of the DOM
 * so that it can be tested with `node --test`; `useSwipeReply` feeds it Pointer
 * Events.
 *
 * A message is swiped towards the free side of the conversation: somebody else's
 * (on the left) to the right, one's own (on the right) to the left.
 */

/** Letting go at or past this distance replies. */
export const SWIPE_REPLY_THRESHOLD_PX = 64;
/** Movement inside this distance of the press decides nothing yet. */
export const SWIPE_DEAD_ZONE_PX = 10;
/** The bubble never follows further than this. */
export const SWIPE_MAX_OFFSET_PX = 92;
/**
 * A swipe is mostly horizontal: when the pointer leaves the dead zone, it must have
 * gone at least this many times further sideways than up or down.
 */
export const SWIPE_DIRECTION_RATIO = 1.6;
/**
 * A press that stays inside the dead zone this long is a press, not the start of a
 * swipe (it is what somebody does before selecting text or opening a menu).
 */
export const SWIPE_HOLD_MS = 600;

/** One horizontal scroll step larger than this is a mouse wheel, not a touchpad. */
export const WHEEL_STEP_MAX_PX = 48;
/** The touchpad gesture is over when no scroll step has arrived for this long. */
export const WHEEL_IDLE_MS = 160;

export interface Point {
  x: number;
  y: number;
}

/**
 * `undecided`: pressed, still inside the dead zone. `dragging`: it is a swipe and
 * the bubble follows. `cancelled`: it is something else (a scroll, a text
 * selection, a long press) and stays that until the pointer is released.
 */
export type SwipePhase = "undecided" | "dragging" | "cancelled";

export interface SwipeInput {
  start: Point;
  current: Point;
  /** Since the press. */
  elapsedMs: number;
  /** Which way this message is swiped: 1 to the right, -1 to the left. */
  toward: 1 | -1;
  /** The browser has started selecting text inside the message since the press. */
  selecting: boolean;
}

export interface SwipeState {
  phase: SwipePhase;
  /** How far the bubble is moved, in pixels, always towards `toward`; 0 at rest. */
  offset: number;
  /** 0 at rest, 1 at the threshold and beyond: how full the reply icon is. */
  progress: number;
  /** Letting go now replies. */
  willReply: boolean;
}

export const SWIPE_REST: SwipeState = { phase: "undecided", offset: 0, progress: 0, willReply: false };
const CANCELLED: SwipeState = { phase: "cancelled", offset: 0, progress: 0, willReply: false };

function follow(distance: number): SwipeState {
  // Up to the threshold the bubble follows the pointer; beyond it, at a third of
  // the pointer's speed, up to the limit: it resists instead of running away.
  const pulled = Math.max(0, distance);
  const offset =
    pulled <= SWIPE_REPLY_THRESHOLD_PX
      ? pulled
      : Math.min(SWIPE_MAX_OFFSET_PX, SWIPE_REPLY_THRESHOLD_PX + (pulled - SWIPE_REPLY_THRESHOLD_PX) / 3);
  return {
    phase: "dragging",
    offset,
    progress: Math.min(1, pulled / SWIPE_REPLY_THRESHOLD_PX),
    willReply: pulled >= SWIPE_REPLY_THRESHOLD_PX,
  };
}

/**
 * One pointer movement. `phase` is what the gesture was before it (start with
 * `undecided` at the press).
 */
export function swipeStep(phase: SwipePhase, input: SwipeInput): SwipeState {
  if (phase === "cancelled") return CANCELLED;
  // Selecting text always wins, also in the middle of a swipe.
  if (input.selecting) return CANCELLED;
  const dx = input.current.x - input.start.x;
  const dy = input.current.y - input.start.y;
  const along = dx * input.toward;

  if (phase === "dragging") {
    // Decided: from here only the sideways distance counts, so a hand that drifts
    // up or down does not lose the swipe. Pulling back past the start rests at 0.
    return follow(along - SWIPE_DEAD_ZONE_PX);
  }

  const ax = Math.abs(dx);
  const ay = Math.abs(dy);
  if (Math.max(ax, ay) <= SWIPE_DEAD_ZONE_PX) {
    return input.elapsedMs > SWIPE_HOLD_MS ? CANCELLED : SWIPE_REST;
  }
  // Out of the dead zone: decide once, by direction.
  if (ax < ay * SWIPE_DIRECTION_RATIO) return CANCELLED; // up, down or diagonal: scrolling
  if (along <= 0) return CANCELLED; // sideways, but the other way
  return follow(along - SWIPE_DEAD_ZONE_PX);
}

/** The pointer was released in this state: reply? */
export function swipeCommits(state: SwipeState): boolean {
  return state.phase === "dragging" && state.willReply;
}

/* --------------------------------------------- touchpad: two-finger scroll */

export interface WheelSwipe {
  /** Pixels scrolled towards `toward` in this gesture so far (never below 0). */
  travelled: number;
  offset: number;
  progress: number;
  willReply: boolean;
}

export const WHEEL_REST: WheelSwipe = { travelled: 0, offset: 0, progress: 0, willReply: false };

/**
 * One scroll step of a two-finger horizontal scroll over a message. The content
 * follows the fingers, so fingers moving right arrive as a negative `deltaX`.
 * Returns the gesture after the step, or `null` when the step is not part of a
 * sideways touchpad scroll (it is vertical, or a mouse wheel notch) and must be
 * left alone.
 */
export function wheelStep(
  before: WheelSwipe,
  step: { deltaX: number; deltaY: number; toward: 1 | -1 },
): WheelSwipe | null {
  const ax = Math.abs(step.deltaX);
  if (ax === 0 || ax > WHEEL_STEP_MAX_PX) return null;
  if (ax < Math.abs(step.deltaY) * SWIPE_DIRECTION_RATIO) return null;
  const travelled = Math.max(0, before.travelled + -step.deltaX * step.toward);
  const s = follow(travelled);
  return { travelled, offset: s.offset, progress: s.progress, willReply: s.willReply };
}
