import assert from "node:assert/strict";
import { test } from "node:test";
import { badgeTooltip, badgeTotal, overlayText } from "./appBadge.ts";

test("the circle shows the count, and 9+ beyond nine", () => {
  assert.equal(overlayText(0), null);
  assert.equal(overlayText(null), null);
  assert.equal(overlayText(undefined), null);
  assert.equal(overlayText(-3), null);
  assert.equal(overlayText(Number.NaN), null);
  assert.equal(overlayText(1), "1");
  assert.equal(overlayText(9), "9");
  assert.equal(overlayText(10), "9+");
  assert.equal(overlayText(250), "9+");
  assert.equal(overlayText(2.9), "2");
});

test("the tooltip names the application and the count", () => {
  assert.equal(badgeTooltip("QTONZ CONNECT", 0), "QTONZ CONNECT");
  assert.equal(badgeTooltip("QTONZ CONNECT", 3), "QTONZ CONNECT (3 unread)");
  assert.equal(badgeTooltip("QTONZ CONNECT Admin", -1), "QTONZ CONNECT Admin");
});

test("the total is chats plus broadcasts and never negative", () => {
  assert.equal(badgeTotal(0, 0), 0);
  assert.equal(badgeTotal(2, 1), 3);
  assert.equal(badgeTotal(-5, 1), 1);
  assert.equal(badgeTotal(Number.NaN, 4), 4);
});
