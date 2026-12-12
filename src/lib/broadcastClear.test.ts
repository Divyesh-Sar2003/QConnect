// Run with `npm test` (Node's own test runner; no extra packages).
import assert from "node:assert/strict";
import { test } from "node:test";
import { clearCounts, clearQuestion, clearUnreadLine, isUnreadBroadcast, type ClearableBroadcast } from "./broadcastClear.ts";

const b = (mine: boolean, unread: number, deleted: number | null = null): ClearableBroadcast => ({
  mine,
  unread_count: unread,
  deleted_ms: deleted,
});

test("unread is a received broadcast that was not read and not deleted", () => {
  assert.equal(isUnreadBroadcast(b(false, 1)), true);
  assert.equal(isUnreadBroadcast(b(false, 0)), false);
  assert.equal(isUnreadBroadcast(b(true, 1)), false, "one's own is never unread");
  assert.equal(isUnreadBroadcast(b(false, 1, 5)), false, "deleted by its sender");
});

test("the confirmation counts every broadcast and the unread ones", () => {
  const list = [b(true, 0), b(false, 1), b(false, 0), b(false, 2), b(false, 1, 9)];
  const c = clearCounts(list);
  assert.deepEqual(c, { total: 5, unread: 2 });
  assert.equal(clearQuestion(c), "Remove all 5 broadcasts from this computer?");
  assert.equal(clearUnreadLine(c), "2 of them are unread: you have not read them yet.");
});

test("the wording for one, for all unread, for none unread and for an empty list", () => {
  assert.equal(clearQuestion({ total: 1, unread: 0 }), "Remove the 1 broadcast from this computer?");
  assert.equal(clearUnreadLine({ total: 1, unread: 1 }), "You have not read it yet.");
  assert.equal(clearUnreadLine({ total: 4, unread: 1 }), "1 of them is unread: you have not read it yet.");
  assert.equal(clearUnreadLine({ total: 3, unread: 3 }), "You have not read any of them yet (3 unread).");
  assert.equal(clearUnreadLine({ total: 3, unread: 0 }), null);
  assert.deepEqual(clearCounts([]), { total: 0, unread: 0 });
});
