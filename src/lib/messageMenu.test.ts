import { test } from "node:test";
import assert from "node:assert/strict";
import {
  MESSAGE_MENU_ITEMS,
  REASON_CANNOT_POST,
  REASON_DELETED,
  REASON_NOT_MEMBER,
  REASON_NOTES_UNREAD,
  REASON_NOT_MINE,
  REASON_NO_TEXT,
  editWindowClosed,
  forwardedLabel,
  messageCopyText,
  messageMenu,
  textToCopy,
} from "./messageMenu.ts";
import type { MessageMenuContext, MessageMenuItem } from "./messageMenu.ts";

const NOW = 1_800_000_000_000;
const base: MessageMenuContext = {
  deleted: false,
  mine: true,
  hasText: true,
  saved: false,
  member: true,
  canPost: true,
  createdMs: NOW - 60_000,
  editWindowMin: 60,
  now: NOW,
};
const entry = (c: Partial<MessageMenuContext>, id: MessageMenuItem) => {
  const found = messageMenu({ ...base, ...c }).find((e) => e.id === id);
  assert.ok(found);
  return found;
};
const usable = (c: Partial<MessageMenuContext>) =>
  messageMenu({ ...base, ...c })
    .filter((e) => e.enabled)
    .map((e) => e.id);

test("the menu has exactly these eight entries in this order", () => {
  assert.deepEqual(
    messageMenu(base).map((e) => e.label),
    [
      "Reply",
      "Forward",
      "Edit Message",
      "Mark as Unread",
      "Move to Saved Messages",
      "Copy Message",
      "Copy Text",
      "Delete Message",
    ],
  );
  assert.deepEqual(
    messageMenu(base).map((e) => e.id),
    [...MESSAGE_MENU_ITEMS],
  );
  // One's own fresh message with text: everything can be used.
  assert.equal(usable({}).length, 8);
  assert.ok(messageMenu(base).every((e) => e.reason === null));
});

test("a saved message offers to be removed from Saved Messages", () => {
  assert.equal(entry({ saved: true }, "save").label, "Remove from Saved Messages");
  assert.equal(entry({ saved: true }, "save").enabled, true);
  assert.equal(entry({ saved: false }, "save").label, "Move to Saved Messages");
});

test("only the sender edits, only a message with text, only inside the policy's window", () => {
  assert.deepEqual(entry({ mine: false }, "edit"), {
    id: "edit",
    label: "Edit Message",
    enabled: false,
    reason: REASON_NOT_MINE,
  });
  assert.equal(entry({ hasText: false }, "edit").reason, REASON_NO_TEXT);
  assert.equal(entry({ member: false }, "edit").reason, REASON_NOT_MEMBER);
  // Sixty minutes: fifty-nine is inside, sixty-one is not.
  assert.equal(entry({ createdMs: NOW - 59 * 60_000 }, "edit").enabled, true);
  const late = entry({ createdMs: NOW - 61 * 60_000 }, "edit");
  assert.equal(late.enabled, false);
  assert.match(late.reason ?? "", /no longer be edited \(the limit is 60 minutes\)/);
  assert.match(entry({ createdMs: NOW - 5 * 60_000, editWindowMin: 1 }, "edit").reason ?? "", /1 minute\)/);
  // No limit set by the organization.
  assert.equal(entry({ createdMs: NOW - 9_000 * 60_000, editWindowMin: 0 }, "edit").enabled, true);
  assert.equal(editWindowClosed(NOW - 60 * 60_000, 60, NOW), false, "exactly at the limit is still inside");
  assert.equal(editWindowClosed(NOW - 60 * 60_000 - 1, 60, NOW), true);
  // Somebody else's message: the rest is still there.
  assert.deepEqual(usable({ mine: false }), ["reply", "forward", "unread", "save", "copy_message", "copy_text", "delete"]);
});

test("nothing but Delete on a deleted message, for the same reason everywhere", () => {
  const menu = messageMenu({ ...base, deleted: true, hasText: false, saved: true });
  assert.deepEqual(
    menu.filter((e) => e.enabled).map((e) => e.id),
    ["delete"],
  );
  for (const e of menu) if (e.id !== "delete") assert.equal(e.reason, REASON_DELETED, e.id);
  // The saved label does not claim a deleted message can be "removed".
  assert.equal(menu.find((e) => e.id === "save")?.label, "Move to Saved Messages");
});

test("where one cannot write, Reply is off and the rest stays", () => {
  assert.equal(entry({ canPost: false }, "reply").reason, REASON_CANNOT_POST);
  assert.equal(entry({ member: false, canPost: false }, "reply").reason, REASON_NOT_MEMBER);
  assert.deepEqual(usable({ mine: false, member: false, canPost: false }), [
    "forward",
    "unread",
    "save",
    "copy_message",
    "copy_text",
    "delete",
  ]);
  // A file without a caption: no text to copy or edit, the message itself can be copied.
  assert.equal(entry({ hasText: false }, "copy_text").reason, REASON_NO_TEXT);
  assert.equal(entry({ hasText: false }, "copy_message").enabled, true);
});

test("Copy Message is sender, date and time, text, then the file names", () => {
  assert.equal(
    messageCopyText({ sender: "Asha Rao", when: "12/12/2026, 10:42", text: "  See you at 3  ", files: [] }),
    "Asha Rao, 12/12/2026, 10:42: See you at 3",
  );
  assert.equal(
    messageCopyText({ sender: "Asha Rao", when: "12/12/2026, 10:42", text: "Two files", files: ["a.pdf", "b.png"] }),
    "Asha Rao, 12/12/2026, 10:42: Two files\n[File: a.pdf]\n[File: b.png]",
  );
  assert.equal(
    messageCopyText({ sender: "Asha Rao", when: "12/12/2026, 10:42", text: "", files: ["a.pdf"] }),
    "Asha Rao, 12/12/2026, 10:42:\n[File: a.pdf]",
  );
  assert.equal(messageCopyText({ sender: "A", when: "now", text: null, files: [] }), "A, now:");
});

test("Copy Text takes the selection inside the message, else the whole text", () => {
  assert.equal(textToCopy("the whole text", "whole"), "whole");
  assert.equal(textToCopy("the whole text", null), "the whole text");
  assert.equal(textToCopy("the whole text", ""), "the whole text");
  assert.equal(textToCopy("the whole text", "  \n"), "the whole text", "a selection of blanks is no selection");
  assert.equal(textToCopy(null, null), "");
});

test("a forward is labelled with a name, never an employee id", () => {
  assert.equal(forwardedLabel("Carol Dsouza", "Carol", false), "Forwarded from Carol Dsouza", "the directory wins");
  assert.equal(forwardedLabel(null, "Carol", false), "Forwarded from Carol", "not in the directory: the carried name");
  assert.equal(forwardedLabel(null, "  ", false), "Forwarded");
  assert.equal(forwardedLabel(null, null, false), "Forwarded");
  assert.equal(forwardedLabel("Carol Dsouza", "Carol", true), "Forwarded from you");
});

test("in Notes to Self a message cannot be marked as unread; the rest is as anywhere", () => {
  const unread = entry({ notes: true }, "unread");
  assert.equal(unread.enabled, false);
  assert.equal(unread.reason, REASON_NOTES_UNREAD);
  assert.deepEqual(usable({ notes: true }), ["reply", "forward", "edit", "save", "copy_message", "copy_text", "delete"]);
  assert.equal(entry({ notes: false }, "unread").enabled, true);
});
