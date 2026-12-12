import { test } from "node:test";
import assert from "node:assert/strict";
import {
  CHIPS,
  CHIP_LABELS,
  DELETED_TEXT,
  chipCounts,
  conversationsFor,
  emptyText,
  fileLabel,
  isUnread,
  listChange,
  listTimeKind,
  matchesSearch,
  normalizeSearch,
  notesFirst,
  orderConversations,
  pendingFilesTotal,
  previewLine,
  rowPreview,
  searchConversations,
  unreadMarker,
  unreadTotal,
} from "./chatList.ts";

const c = (
  id: string,
  kind: string,
  unread = 0,
  more: { is_notes?: boolean; is_muted?: boolean; marked_unread?: boolean } = {},
) => ({
  id,
  kind,
  unread_count: unread,
  is_notes: more.is_notes ?? false,
  is_muted: more.is_muted ?? false,
  marked_unread: more.marked_unread ?? false,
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
  assert.deepEqual(ids(conversationsFor("direct", LIST)), ["asha", "bina"]);
  assert.deepEqual(ids(conversationsFor("unread", LIST)), ["pinned-group", "asha", "quiet"]);
  // Not even if a count were reported for them.
  const odd = [c("notes", "notes", 3, { is_notes: true }), c("asha", "dm", 1)];
  assert.deepEqual(ids(conversationsFor("unread", odd)), ["asha"]);
  assert.equal(isUnread(odd[0]), false);
});

test("Groups and Channels are separate, and the older name of Direct still works", () => {
  assert.deepEqual(ids(conversationsFor("groups", LIST)), ["pinned-group", "quiet"]);
  assert.deepEqual(ids(conversationsFor("channels", LIST)), ["releases"]);
  assert.deepEqual(ids(conversationsFor("dm", LIST)), ids(conversationsFor("direct", LIST)));
  // A kind this version does not know is in All only.
  const other = [...LIST, c("future", "poll", 1)];
  assert.equal(conversationsFor("all", other).length, 7);
  for (const f of ["direct", "groups", "channels"]) assert.ok(!ids(conversationsFor(f, other)).includes("future"));
  assert.ok(ids(conversationsFor("unread", other)).includes("future"));
});

test("a conversation marked as unread is unread without a count", () => {
  const marked = [c("asha", "dm", 0, { marked_unread: true }), c("bina", "dm")];
  assert.deepEqual(ids(conversationsFor("unread", marked)), ["asha"]);
  assert.deepEqual(unreadMarker(marked[0]), { kind: "dot" });
  assert.equal(unreadMarker(marked[1]), null);
  assert.deepEqual(unreadMarker(c("x", "dm", 7)), { kind: "count", text: "7" });
  // A count wins over the dot, and is capped.
  assert.deepEqual(unreadMarker(c("x", "dm", 250, { marked_unread: true })), { kind: "count", text: "99+" });
  assert.equal(unreadMarker(c("notes", "notes", 3, { is_notes: true })), null);
});

test("the chips are All, Unread and Direct, with what each would show", () => {
  assert.deepEqual([...CHIPS], ["all", "unread", "direct"]);
  assert.deepEqual(
    CHIPS.map((x) => CHIP_LABELS[x]),
    ["All", "Unread", "Direct"],
  );
  assert.deepEqual(chipCounts(LIST), { all: 6, unread: 3, direct: 2 });
  assert.deepEqual(chipCounts([]), { all: 0, unread: 0, direct: 0 });
  for (const chip of CHIPS) assert.equal(chipCounts(LIST)[chip], conversationsFor(chip, LIST).length);
});

test("every filter has its own words when it is empty", () => {
  assert.equal(emptyText("unread"), "No unread conversations.");
  const texts = ["all", "unread", "direct", "groups", "channels", "saved"].map(emptyText);
  assert.equal(new Set(texts).size, texts.length);
  assert.equal(emptyText("dm"), emptyText("direct"));
  assert.equal(emptyText("whatever"), emptyText("all"));
});

test("the unread total leaves out muted conversations and one's own notes", () => {
  assert.equal(unreadTotal(LIST), 3);
  assert.equal(unreadTotal([c("notes", "notes", 4, { is_notes: true }), c("asha", "dm", 1)]), 1);
  assert.equal(unreadTotal([]), 0);
});

test("files waiting for an answer are added up over the conversations", () => {
  assert.equal(pendingFilesTotal([{ pending_files: 2 }, { pending_files: 0 }, {}, { pending_files: 1 }]), 3);
  assert.equal(pendingFilesTotal([{ pending_files: -4 }]), 0);
  assert.equal(pendingFilesTotal([]), 0);
});

/* --------------------------------------------------------------------- order */

const o = (id: string, ms: number | null, more: { pinned?: boolean; notes?: boolean } = {}) => ({
  id,
  kind: more.notes ? "notes" : "dm",
  unread_count: 0,
  is_notes: more.notes ?? false,
  is_pinned: more.pinned ?? false,
  last_message_ms: ms,
});

test("the order is Notes to Self, then pinned, then by the latest message", () => {
  const list = [
    o("old", 100),
    o("empty", null),
    o("pinned-old", 50, { pinned: true }),
    o("new", 900),
    o("notes", 1, { notes: true }),
    o("pinned-new", 700, { pinned: true }),
    o("pinned-empty", null, { pinned: true }),
  ];
  assert.deepEqual(ids(orderConversations(list)), [
    "notes",
    "pinned-new",
    "pinned-old",
    "pinned-empty",
    "new",
    "old",
    "empty",
  ]);
  // The input is not changed.
  assert.equal(list[0].id, "old");
});

test("a new message moves its conversation up, a pin moves it above the unpinned", () => {
  const before = [o("a", 300), o("b", 200), o("c", 100)];
  assert.deepEqual(ids(orderConversations(before)), ["a", "b", "c"]);
  // A message arrives in c.
  assert.deepEqual(ids(orderConversations([o("a", 300), o("b", 200), o("c", 400)])), ["c", "a", "b"]);
  // b is pinned; then unpinned again it goes back to its place by time.
  assert.deepEqual(ids(orderConversations([o("a", 300), o("b", 200, { pinned: true }), o("c", 100)])), ["b", "a", "c"]);
  // A deleted chat is not in the list; when it comes back with a new message it is first.
  assert.deepEqual(ids(orderConversations([o("a", 300), o("c", 100)])), ["a", "c"]);
  assert.deepEqual(ids(orderConversations([o("a", 300), o("c", 100), o("b", 500)])), ["b", "a", "c"]);
});

test("conversations that compare equal keep the order they came in", () => {
  const same = [o("x", 5), o("y", 5), o("z", 5), o("p", null), o("q", null)];
  assert.deepEqual(ids(orderConversations(same)), ["x", "y", "z", "p", "q"]);
  assert.deepEqual(orderConversations([]), []);
});

test("a chat that left the list is forgotten, and closed if it was open", () => {
  const l = (...list: string[]) => list.map((conversation_id) => ({ conversation_id }));
  // Deleted while open.
  assert.deepEqual(listChange(l("a", "b", "c"), l("a", "c"), "b"), { gone: ["b"], closeActive: true });
  // Deleted while another one is open, or none.
  assert.deepEqual(listChange(l("a", "b", "c"), l("a", "c"), "a"), { gone: ["b"], closeActive: false });
  assert.deepEqual(listChange(l("a", "b"), l("a"), null), { gone: ["b"], closeActive: false });
  // It comes back, a new one arrives, the order changes: nothing is forgotten.
  assert.deepEqual(listChange(l("a", "c"), l("b", "c", "a"), "a"), { gone: [], closeActive: false });
  // Being opened before the list has it (from a notification at startup): left open.
  assert.deepEqual(listChange(l(), l("a"), "z"), { gone: [], closeActive: false });
  assert.deepEqual(listChange(l("a"), l("a", "b"), "z"), { gone: [], closeActive: false });
});

/* ------------------------------------------------------------------- preview */

const row = (more: Partial<Parameters<typeof rowPreview>[0]> = {}) => ({
  kind: "dm",
  is_notes: false,
  i_am_member: true,
  last_text: "See you at ten",
  last_sender: "QPL002",
  last_forwarded: false,
  last_file_count: 0,
  last_file_name: null,
  ...more,
});
const ME = { me: "QPL001", typing: false };

test("a direct conversation shows the text, and You: for one's own", () => {
  assert.equal(previewLine(rowPreview(row(), ME)), "See you at ten");
  assert.equal(previewLine(rowPreview(row({ last_sender: "QPL001" }), ME)), "You: See you at ten");
  // The other person's name is the title of the row: it is not repeated.
  assert.equal(rowPreview(row(), { ...ME, senderName: "Bina Shah" }).prefix, "");
});

test("a group or channel names who wrote last by first name, never by id", () => {
  for (const kind of ["group", "channel"]) {
    const p = rowPreview(row({ kind }), { ...ME, senderName: "Bina Shah" });
    assert.equal(previewLine(p), "Bina: See you at ten");
    assert.equal(previewLine(rowPreview(row({ kind, last_sender: "QPL001" }), { ...ME, senderName: "You" })), "You: See you at ten");
    // Without a name nothing stands in for it.
    const unnamed = previewLine(rowPreview(row({ kind }), ME));
    assert.equal(unnamed, "See you at ten");
    assert.ok(!unnamed.includes("QPL"));
    assert.equal(rowPreview(row({ kind }), { ...ME, senderName: "   " }).prefix, "");
  }
});

test("a message that is only a file is named by its file", () => {
  const one = rowPreview(row({ last_text: "", last_file_count: 1, last_file_name: "report.pdf" }), ME);
  assert.deepEqual([one.file, one.text, one.tone], [true, "📎 report.pdf", "text"]);
  assert.equal(
    rowPreview(row({ last_text: "", last_file_count: 3, last_file_name: "report.pdf" }), ME).text,
    "📎 report.pdf and 2 more",
  );
  // The name is not known (an older core, or the row is not there): the old wording.
  assert.equal(rowPreview(row({ last_text: "" }), ME).text, "📎 File");
  assert.equal(rowPreview(row({ last_text: "", last_file_count: 2, last_file_name: " " }), ME).text, "📎 2 files");
  assert.equal(fileLabel(null, 0), "📎 File");
  // A file with a caption keeps the caption.
  assert.equal(
    previewLine(rowPreview(row({ kind: "group", last_text: "The draft", last_file_count: 1, last_file_name: "d.docx" }), { ...ME, senderName: "Bina" })),
    "Bina: 📎 The draft",
  );
});

test("a forward is marked, a deleted message says so and is no forward", () => {
  const f = rowPreview(row({ last_forwarded: true, last_sender: "QPL001" }), ME);
  assert.equal(f.forwarded, true);
  assert.equal(previewLine(f), "You: Forwarded: See you at ten");
  const gone = rowPreview(row({ last_text: null, last_forwarded: true, last_file_count: 1, last_file_name: "x.txt" }), ME);
  assert.deepEqual([gone.text, gone.tone, gone.forwarded, gone.file], [DELETED_TEXT, "deleted", false, false]);
  assert.equal(previewLine(rowPreview(row({ kind: "group", last_text: null }), { ...ME, senderName: "Bina Shah" })), `Bina: ${DELETED_TEXT}`);
});

test("typing takes the place of the preview, except in one's own notes", () => {
  const t = rowPreview(row(), { ...ME, typing: true });
  assert.deepEqual([t.text, t.tone, t.prefix], ["typing…", "typing", ""]);
  const notes = row({ kind: "notes", is_notes: true, last_sender: "QPL001", last_text: "Buy milk" });
  assert.equal(previewLine(rowPreview(notes, { ...ME, typing: true })), "Buy milk");
});

test("Notes to Self never say You:, and say what they are when empty or deleted", () => {
  const notes = (more = {}) => row({ kind: "notes", is_notes: true, last_sender: "QPL001", ...more });
  assert.equal(previewLine(rowPreview(notes({ last_text: "Buy milk" }), ME)), "Buy milk");
  assert.equal(rowPreview(notes({ last_text: "", last_file_count: 1, last_file_name: "list.txt" }), ME).text, "📎 list.txt");
  for (const empty of [notes({ last_text: null }), notes({ last_sender: null, last_text: null })]) {
    const p = rowPreview(empty, ME);
    assert.deepEqual([p.text, p.tone], ["Only you can see this", "empty"]);
  }
});

test("a conversation without a message says why", () => {
  const none = { last_sender: null, last_text: null };
  assert.equal(rowPreview(row(none), ME).text, "No messages yet");
  assert.equal(rowPreview(row({ ...none, kind: "group" }), ME).text, "No messages yet");
  assert.equal(rowPreview(row({ ...none, kind: "group", i_am_member: false }), ME).text, "You are no longer a member");
  assert.equal(
    rowPreview(row({ ...none, kind: "channel", i_am_member: false }), ME).text,
    "You are no longer in this department",
  );
  assert.equal(rowPreview(row(none), ME).tone, "empty");
});

/* ---------------------------------------------------------------------- time */

test("the time of a row: the time today, the weekday this week, a date before", () => {
  const at = (y: number, m: number, d: number, h = 12, min = 0) => new Date(y, m - 1, d, h, min).getTime();
  const now = at(2026, 12, 12, 15, 30); // a Saturday
  assert.equal(listTimeKind(null, now), "none");
  assert.equal(listTimeKind(0, now), "none");
  assert.equal(listTimeKind(undefined, now), "none");
  assert.equal(listTimeKind(at(2026, 12, 12, 0, 0), now), "time");
  assert.equal(listTimeKind(at(2026, 12, 12, 15, 29), now), "time");
  // Yesterday, one minute before midnight, is not "today" although it is hours ago.
  assert.equal(listTimeKind(at(2026, 12, 11, 23, 59), now), "weekday");
  assert.equal(listTimeKind(at(2026, 12, 6, 0, 1), now), "weekday");
  // Seven days back would be the same weekday as today: a date.
  assert.equal(listTimeKind(at(2026, 12, 5, 23, 59), now), "date");
  assert.equal(listTimeKind(at(2026, 1, 3), now), "date");
  assert.equal(listTimeKind(at(2025, 12, 31), now), "date_year");
  // Late on the same day, and a later day (another computer's clock is ahead).
  assert.equal(listTimeKind(at(2026, 12, 12, 23, 59), now), "time");
  assert.equal(listTimeKind(at(2026, 12, 13, 0, 5), now), "date");
  assert.equal(listTimeKind(at(2027, 1, 1), now), "date_year");
  // Across a new year, the days just before are still weekdays.
  assert.equal(listTimeKind(at(2026, 12, 30), at(2027, 1, 2)), "weekday");
});

/* -------------------------------------------------------------------- search */

test("the search ignores case, accents and extra spaces", () => {
  assert.equal(normalizeSearch("  Zoë   MÜLLER "), "zoe muller");
  assert.equal(normalizeSearch("Señor Ångström"), "senor angstrom");
  assert.equal(normalizeSearch("Straße"), "strasse");
  assert.equal(normalizeSearch("ＦＵＬＬ　width"), "full width");
  assert.equal(normalizeSearch(""), "");
  assert.ok(matchesSearch("zoe", ["Zoë Müller"]));
  assert.ok(matchesSearch("MULLER zo", ["Zoë Müller"]), "every word, in any order");
  assert.ok(matchesSearch("müll", ["Zoe Muller"]), "an accent in the query matches a plain name");
  assert.ok(!matchesSearch("zoe smith", ["Zoë Müller"]));
  assert.ok(!matchesSearch("   ", ["Zoë Müller"]), "an empty query matches nothing");
  assert.ok(matchesSearch("design it", ["Design", "IT"]), "words may be in different fields");
  assert.ok(matchesSearch("a", [null, undefined, "Asha"]));
});

test("conversations are found by title or person name, names that begin with it first", () => {
  const list = [
    { id: "notes", display_title: "Notes to Self" },
    { id: "design", display_title: "Design team", department_name: null },
    { id: "andre", display_title: "André Stone" },
    { id: "renee", display_title: "Renée Dubois" },
    { id: "it", display_title: "Announcements", department_name: "Engineering" },
  ];
  assert.deepEqual(ids(searchConversations("ren", list)), ["renee"]);
  assert.deepEqual(ids(searchConversations("RENEE d", list)), ["renee"]);
  // "re": Renée begins with it and comes first; André, earlier in the list, only contains it.
  assert.deepEqual(ids(searchConversations("re", list)), ["renee", "andre"]);
  assert.deepEqual(ids(searchConversations("e", list)), ["notes", "design", "andre", "renee", "it"]);
  assert.deepEqual(ids(searchConversations("notes", list)), ["notes"]);
  // A channel is found by its department as well.
  assert.deepEqual(ids(searchConversations("engineering", list)), ["it"]);
  assert.deepEqual(searchConversations("", list), []);
  assert.deepEqual(searchConversations("  ", list), []);
  assert.deepEqual(searchConversations("xyz", list), []);
});
