import { test } from "node:test";
import assert from "node:assert/strict";
import {
  SWIPE_DEAD_ZONE_PX,
  SWIPE_HOLD_MS,
  SWIPE_MAX_OFFSET_PX,
  SWIPE_REPLY_THRESHOLD_PX,
  SWIPE_REST,
  WHEEL_REST,
  WHEEL_STEP_MAX_PX,
  swipeCommits,
  swipeStep,
  wheelStep,
} from "./swipeReply.ts";
import type { SwipeInput, SwipePhase, SwipeState } from "./swipeReply.ts";

const START = { x: 400, y: 300 };
const at = (dx: number, dy = 0, more: Partial<SwipeInput> = {}): SwipeInput => ({
  start: START,
  current: { x: START.x + dx, y: START.y + dy },
  elapsedMs: 120,
  toward: 1,
  selecting: false,
  ...more,
});
/** A gesture as a list of movements, each seeing the phase the one before left. */
const run = (moves: SwipeInput[]): SwipeState => {
  let phase: SwipePhase = "undecided";
  let state = SWIPE_REST;
  for (const m of moves) {
    state = swipeStep(phase, m);
    phase = state.phase;
  }
  return state;
};

test("inside the dead zone nothing is decided and nothing moves", () => {
  for (const [dx, dy] of [
    [0, 0],
    [SWIPE_DEAD_ZONE_PX, 0],
    [-SWIPE_DEAD_ZONE_PX, 0],
    [6, 6],
    [0, SWIPE_DEAD_ZONE_PX],
  ]) {
    const s = swipeStep("undecided", at(dx, dy));
    assert.deepEqual(s, SWIPE_REST, `${dx},${dy}`);
    assert.equal(swipeCommits(s), false);
  }
});

test("a press held still is a press, not a swipe, and stays one", () => {
  const held = swipeStep("undecided", at(2, 1, { elapsedMs: SWIPE_HOLD_MS + 1 }));
  assert.equal(held.phase, "cancelled");
  // Moving sideways afterwards does not turn it into a swipe.
  const later = run([at(2, 1, { elapsedMs: SWIPE_HOLD_MS + 1 }), at(120, 0, { elapsedMs: 900 })]);
  assert.equal(later.phase, "cancelled");
  assert.equal(later.offset, 0);
  assert.equal(swipeCommits(later), false);
  // Exactly at the limit it is still undecided.
  assert.equal(swipeStep("undecided", at(2, 1, { elapsedMs: SWIPE_HOLD_MS })).phase, "undecided");
});

test("the bubble follows the pointer from the edge of the dead zone", () => {
  const s = swipeStep("undecided", at(SWIPE_DEAD_ZONE_PX + 20));
  assert.equal(s.phase, "dragging");
  assert.equal(s.offset, 20);
  assert.equal(s.willReply, false);
  assert.ok(s.progress > 0.3 && s.progress < 0.32);
  assert.equal(swipeCommits(s), false, "letting go before the threshold does nothing");
});

test("the threshold: one pixel short does nothing, at it replies", () => {
  const short = swipeStep("undecided", at(SWIPE_DEAD_ZONE_PX + SWIPE_REPLY_THRESHOLD_PX - 1));
  assert.equal(short.phase, "dragging");
  assert.equal(short.willReply, false);
  assert.ok(short.progress < 1);
  assert.equal(swipeCommits(short), false);

  const reached = swipeStep("undecided", at(SWIPE_DEAD_ZONE_PX + SWIPE_REPLY_THRESHOLD_PX));
  assert.equal(reached.willReply, true);
  assert.equal(reached.progress, 1);
  assert.equal(reached.offset, SWIPE_REPLY_THRESHOLD_PX);
  assert.equal(swipeCommits(reached), true);
});

test("past the threshold the bubble resists and stops at the limit", () => {
  const a = swipeStep("dragging", at(SWIPE_DEAD_ZONE_PX + SWIPE_REPLY_THRESHOLD_PX + 30));
  assert.equal(a.offset, SWIPE_REPLY_THRESHOLD_PX + 10);
  const far = swipeStep("dragging", at(2000));
  assert.equal(far.offset, SWIPE_MAX_OFFSET_PX);
  assert.equal(far.progress, 1);
  assert.equal(swipeCommits(far), true);
});

test("coming back under the threshold takes the reply back", () => {
  const s = run([at(40), at(SWIPE_DEAD_ZONE_PX + SWIPE_REPLY_THRESHOLD_PX + 5), at(50)]);
  assert.equal(s.phase, "dragging");
  assert.equal(s.willReply, false);
  assert.equal(swipeCommits(s), false);
  // Pulled back past where it started: at rest, still the same swipe.
  const back = run([at(40), at(-30)]);
  assert.equal(back.phase, "dragging");
  assert.equal(back.offset, 0);
  assert.equal(back.progress, 0);
  const again = run([at(40), at(-30), at(SWIPE_DEAD_ZONE_PX + SWIPE_REPLY_THRESHOLD_PX)]);
  assert.equal(swipeCommits(again), true);
});

test("mostly vertical movement is never a swipe", () => {
  for (const [dx, dy] of [
    [0, 40],
    [0, -40],
    [12, 40],
    [30, 30], // a diagonal
    [30, 20], // sideways, but not clearly
    [-30, -25],
  ]) {
    const s = swipeStep("undecided", at(dx, dy));
    assert.equal(s.phase, "cancelled", `${dx},${dy}`);
    assert.equal(s.offset, 0);
  }
  // Once it was a scroll it stays one, however far sideways the pointer goes.
  const s = run([at(4, 30), at(200, 30)]);
  assert.equal(s.phase, "cancelled");
  assert.equal(swipeCommits(s), false);
  // Clearly sideways with a little drift is a swipe.
  assert.equal(swipeStep("undecided", at(30, 12)).phase, "dragging");
});

test("after the swipe is decided, drifting up or down does not lose it", () => {
  const s = run([at(30, 2), at(SWIPE_DEAD_ZONE_PX + SWIPE_REPLY_THRESHOLD_PX, 90)]);
  assert.equal(s.phase, "dragging");
  assert.equal(swipeCommits(s), true);
});

test("the other way is not a swipe, and each side has its own way", () => {
  // Somebody else's message goes right: a pull to the left is nothing.
  assert.equal(swipeStep("undecided", at(-40)).phase, "cancelled");
  // One's own message goes left.
  const mine = swipeStep("undecided", at(-(SWIPE_DEAD_ZONE_PX + SWIPE_REPLY_THRESHOLD_PX), 0, { toward: -1 }));
  assert.equal(mine.phase, "dragging");
  assert.equal(mine.offset, SWIPE_REPLY_THRESHOLD_PX, "the offset is a distance, never negative");
  assert.equal(swipeCommits(mine), true);
  assert.equal(swipeStep("undecided", at(40, 0, { toward: -1 })).phase, "cancelled");
});

test("a text selection cancels the swipe, before and during it", () => {
  const before = swipeStep("undecided", at(40, 0, { selecting: true }));
  assert.equal(before.phase, "cancelled");
  const during = run([at(40), at(SWIPE_DEAD_ZONE_PX + SWIPE_REPLY_THRESHOLD_PX + 20, 0, { selecting: true })]);
  assert.equal(during.phase, "cancelled");
  assert.equal(during.offset, 0);
  assert.equal(swipeCommits(during), false);
  // And it does not come back when the selection is gone.
  const after = run([at(40, 0, { selecting: true }), at(200)]);
  assert.equal(after.phase, "cancelled");
});

test("a cancelled gesture never replies", () => {
  const s = swipeStep("cancelled", at(500));
  assert.deepEqual(s, { phase: "cancelled", offset: 0, progress: 0, willReply: false });
  assert.equal(swipeCommits(s), false);
  assert.equal(swipeCommits(SWIPE_REST), false, "a click is not a swipe");
});

test("two-finger scroll: fingers moving the message's way pull it", () => {
  // Fingers to the right arrive as negative deltaX.
  let w = WHEEL_REST;
  for (let i = 0; i < 4; i++) {
    const next = wheelStep(w, { deltaX: -10, deltaY: 1, toward: 1 });
    assert.ok(next);
    w = next;
  }
  assert.equal(w.travelled, 40);
  assert.equal(w.offset, 40);
  assert.equal(w.willReply, false);
  for (let i = 0; i < 3; i++) w = wheelStep(w, { deltaX: -10, deltaY: 0, toward: 1 }) ?? w;
  assert.equal(w.travelled, 70);
  assert.equal(w.willReply, true);
  assert.ok(w.offset <= SWIPE_MAX_OFFSET_PX);
  // Back again: the reply is taken back, and it never goes below rest.
  for (let i = 0; i < 20; i++) w = wheelStep(w, { deltaX: 10, deltaY: 0, toward: 1 }) ?? w;
  assert.deepEqual(w, WHEEL_REST);
  // One's own message is pulled the other way.
  const mine = wheelStep(WHEEL_REST, { deltaX: 20, deltaY: 0, toward: -1 });
  assert.equal(mine?.travelled, 20);
});

test("two-finger scroll: vertical scrolling and mouse wheel notches are left alone", () => {
  assert.equal(wheelStep(WHEEL_REST, { deltaX: 0, deltaY: 30, toward: 1 }), null);
  assert.equal(wheelStep(WHEEL_REST, { deltaX: -5, deltaY: 30, toward: 1 }), null);
  assert.equal(wheelStep(WHEEL_REST, { deltaX: -10, deltaY: 10, toward: 1 }), null, "a diagonal");
  // Shift + wheel, or a tilting wheel: one large step.
  assert.equal(wheelStep(WHEEL_REST, { deltaX: -(WHEEL_STEP_MAX_PX + 1), deltaY: 0, toward: 1 }), null);
  assert.equal(wheelStep(WHEEL_REST, { deltaX: -120, deltaY: 0, toward: 1 }), null);
});
