import { test } from "node:test";
import assert from "node:assert/strict";
import { conversationsFor, notesFirst, unreadTotal } from "./chatList.ts";

const c = (id: string, kind: string, unread = 0, more: { is_notes?: boolean; is_muted?: boolean } = {}) => ({
  id,
  kind,
  unread_count: unread,
  is_notes: more.is_notes ?? false,
  is_muted: more.is_muted ?? false,
});
const ids = (list: { id: string }[]) => list.map((x) => x.id);

// As the core hands them over when all is well: notes first, then pinned, then newest.
const LIST = [
  c("notes", "notes", 0, { is_notes: true }),
  c("pinned-group", "group", 2),
  c("asha", "dm", 1),
  c("releases", "channel"),
  c("bina", "dm"),
  c("quiet", "group", 5, { is_muted: true }),
];

test("All shows everything with Notes to Self first", () => {
  assert.deepEqual(ids(conversationsFor("all", LIST)), ["notes", "pinned-group", "asha", "releases", "bina", "quiet"]);
  // An unknown filter is All.
  assert.equal(conversationsFor("whatever", LIST)[0].id, "notes");
});

test("no order the list arrives in moves Notes to Self down", () => {
  const shuffled = [LIST[2], LIST[1], LIST[5], LIST[0], LIST[4], LIST[3]];
  const shown = conversationsFor("all", shuffled);
  assert.equal(shown[0].id, "notes");
  // The others keep their order.
  assert.deepEqual(ids(shown.slice(1)), ["asha", "pinned-group", "quiet", "bina", "releases"]);
  assert.deepEqual(ids(notesFirst(shuffled)), ids(shown));
  // Without notes nothing changes, and the input is not touched.
  const none = LIST.slice(1);
  assert.deepEqual(notesFirst(none), none);
  assert.equal(shuffled[0].id, "asha");
});

test("Notes to Self are in no other filter", () => {
  assert.deepEqual(ids(conversationsFor("dm", LIST)), ["asha", "bina"]);
  assert.deepEqual(ids(conversationsFor("groups", LIST)), ["pinned-group", "releases", "quiet"]);
  assert.deepEqual(ids(conversationsFor("unread", LIST)), ["pinned-group", "asha", "quiet"]);
  // Not even if a count were reported for them.
  const odd = [c("notes", "notes", 3, { is_notes: true }), c("asha", "dm", 1)];
  assert.deepEqual(ids(conversationsFor("unread", odd)), ["asha"]);
});

test("the unread total leaves out muted conversations and one's own notes", () => {
  assert.equal(unreadTotal(LIST), 3);
  assert.equal(unreadTotal([c("notes", "notes", 4, { is_notes: true }), c("asha", "dm", 1)]), 1);
  assert.equal(unreadTotal([]), 0);
});
