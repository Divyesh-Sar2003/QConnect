import { test } from "node:test";
import assert from "node:assert/strict";
import { ROW_MENU_ITEMS, closesOpenChat, hasRowMenu, rowMenuAnchor, rowMenuEntries } from "./chatRowMenu.ts";
import type { RowMenuContext } from "./chatRowMenu.ts";

const conv = (more: Partial<RowMenuContext> = {}): RowMenuContext => ({
  kind: "dm",
  is_notes: false,
  unread_count: 0,
  marked_unread: false,
  is_pinned: false,
  is_muted: false,
  ...more,
});
const labels = (c: RowMenuContext) => rowMenuEntries(c).map((e) => e.label);

test("a conversation offers read, pin, mute and delete, in that order", () => {
  assert.deepEqual([...ROW_MENU_ITEMS], ["read", "pin", "mute", "delete"]);
  for (const kind of ["dm", "group", "channel", "something-newer"]) {
    const entries = rowMenuEntries(conv({ kind }));
    assert.deepEqual(
      entries.map((e) => e.id),
      [...ROW_MENU_ITEMS],
    );
    assert.deepEqual(labels(conv({ kind })), ["Mark as unread", "Pin to the top", "Mute", "Delete chat"]);
    // Only the deletion is set apart.
    assert.deepEqual(
      entries.map((e) => e.danger),
      [false, false, false, true],
    );
  }
});

test("each entry says what it would do now", () => {
  const read = conv({ unread_count: 3 });
  assert.equal(labels(read)[0], "Mark as read");
  assert.deepEqual(rowMenuEntries(read)[0].action, { do: "mark_read" });
  // Marked as unread without a count: the mark is what "read" takes away.
  const marked = conv({ marked_unread: true });
  assert.equal(labels(marked)[0], "Mark as read");
  assert.deepEqual(rowMenuEntries(conv())[0].action, { do: "mark_unread" });

  assert.deepEqual(labels(conv({ is_pinned: true, is_muted: true })), ["Mark as unread", "Unpin", "Unmute", "Delete chat"]);
  assert.deepEqual(rowMenuEntries(conv({ is_pinned: true }))[1].action, { do: "pin", on: false });
  assert.deepEqual(rowMenuEntries(conv())[1].action, { do: "pin", on: true });
  assert.deepEqual(rowMenuEntries(conv({ is_muted: true }))[2].action, { do: "mute", on: false });
  assert.deepEqual(rowMenuEntries(conv())[2].action, { do: "mute", on: true });
  // Deleting always asks first.
  assert.deepEqual(rowMenuEntries(conv())[3].action, { do: "confirm_delete" });
});

test("Notes to Self offer nothing the core refuses, so they have no menu", () => {
  for (const notes of [
    conv({ kind: "notes", is_notes: true }),
    // Whatever else is reported for them.
    conv({ kind: "notes", is_notes: true, unread_count: 2, marked_unread: true, is_pinned: true, is_muted: true }),
    // Either sign is enough.
    conv({ kind: "notes", is_notes: false }),
    conv({ kind: "dm", is_notes: true }),
  ]) {
    assert.deepEqual(rowMenuEntries(notes), []);
    assert.equal(hasRowMenu(notes), false);
  }
  assert.equal(hasRowMenu(conv()), true);
});

test("a broadcast is never handled as a chat", () => {
  for (const kind of ["broadcast_all", "broadcast_dept", "broadcast_custom"]) {
    assert.deepEqual(rowMenuEntries(conv({ kind })), []);
  }
});

test("marking the open conversation as unread closes it first", () => {
  assert.equal(closesOpenChat({ do: "mark_unread" }), true);
  assert.equal(closesOpenChat({ do: "mark_read" }), false);
  assert.equal(closesOpenChat({ do: "pin", on: true }), false);
  assert.equal(closesOpenChat({ do: "mute", on: true }), false);
  // Deleting closes it when it is confirmed, not when the dialog opens.
  assert.equal(closesOpenChat({ do: "confirm_delete" }), false);
});

test("the menu opens at the pointer, or inside the row from the keyboard", () => {
  const rowRect = { left: 100, top: 200, width: 300, height: 60 };
  assert.deepEqual(rowMenuAnchor({ x: 250, y: 230 }, rowRect), { x: 250, y: 230 });
  assert.deepEqual(rowMenuAnchor({ x: 0, y: 0 }, rowRect), { x: 124, y: 224 });
  // A narrow, low row: never outside it.
  assert.deepEqual(rowMenuAnchor({ x: 0, y: 0 }, { left: 10, top: 20, width: 30, height: 16 }), { x: 25, y: 36 });
});
