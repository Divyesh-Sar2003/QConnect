/**
 * The rules of the chat list (round H, stages 5 and 7): which conversations a
 * section and a filter show and in which order, the counts on the filter chips,
 * what a row says about the latest message, how a time is shown, and how the
 * search box matches conversations by name. Kept free of the DOM so that it can be
 * tested with `node --test`.
 *
 * Notes to Self are the first entry of "All" whatever else is pinned or newer, and
 * are in no other filter: they are never unread, and they are neither a direct
 * conversation nor a group.
 */

/** What the rules need to know about a conversation. */
export interface ListedConversation {
  kind: string;
  unread_count: number;
  is_notes: boolean;
  /** Marked as unread on this computer (absent: not marked). */
  marked_unread?: boolean;
}

/** What the order needs on top of that. */
export interface OrderedConversation extends ListedConversation {
  is_pinned: boolean;
  last_message_ms: number | null;
}

/** The filters of the list. `groups` and `channels` are the rail's own entries. */
export const LIST_FILTERS = ["all", "unread", "direct", "groups", "channels"] as const;
export type ListFilter = (typeof LIST_FILTERS)[number];

/** The filter chips above the list of "Chats", in the order they are shown. */
export const CHIPS = ["all", "unread", "direct"] as const;
export type Chip = (typeof CHIPS)[number];
export const CHIP_LABELS: Record<Chip, string> = { all: "All", unread: "Unread", direct: "Direct" };

/** A conversation shows as unread: it has a count, or it was marked as unread. */
export function isUnread(c: ListedConversation): boolean {
  return !c.is_notes && (c.unread_count > 0 || c.marked_unread === true);
}

/** Notes to Self first; everything else keeps the order it came in. */
export function notesFirst<C extends ListedConversation>(conversations: C[]): C[] {
  return [...conversations.filter((c) => c.is_notes), ...conversations.filter((c) => !c.is_notes)];
}

/**
 * The order of the list: Notes to Self, then pinned conversations, then the rest,
 * each by its latest message, newest first; a conversation without a message comes
 * after those that have one. Conversations that compare equal keep the order they
 * came in. The core lists them in this order already: this holds it whatever order
 * an answer arrives in, and the input is not changed.
 */
export function orderConversations<C extends OrderedConversation>(conversations: C[]): C[] {
  const rank = (c: C) => (c.is_notes ? 0 : c.is_pinned ? 1 : 2);
  return conversations
    .map((c, i) => ({ c, i }))
    .sort(
      (a, b) =>
        rank(a.c) - rank(b.c) ||
        (b.c.last_message_ms ?? -Infinity) - (a.c.last_message_ms ?? -Infinity) ||
        a.i - b.i,
    )
    .map((x) => x.c);
}

/**
 * The conversations of a filter: `all` | `unread` | `direct` | `groups` |
 * `channels`. `dm` is the older name of `direct`; anything unknown is `all`.
 */
export function conversationsFor<C extends ListedConversation>(filter: string, conversations: C[]): C[] {
  switch (filter) {
    case "unread":
      return conversations.filter(isUnread);
    case "direct":
    case "dm":
      return conversations.filter((c) => !c.is_notes && c.kind === "dm");
    case "groups":
      return conversations.filter((c) => !c.is_notes && c.kind === "group");
    case "channels":
      return conversations.filter((c) => !c.is_notes && c.kind === "channel");
    default:
      return notesFirst(conversations);
  }
}

/** How many conversations each chip would show. */
export function chipCounts(conversations: ListedConversation[]): Record<Chip, number> {
  return {
    all: conversations.length,
    unread: conversationsFor("unread", conversations).length,
    direct: conversationsFor("direct", conversations).length,
  };
}

/** Unread messages in conversations that are not muted. One's own notes never count. */
export function unreadTotal(conversations: (ListedConversation & { is_muted: boolean })[]): number {
  return conversations.reduce((n, c) => n + (c.is_muted || c.is_notes ? 0 : c.unread_count), 0);
}

/** Files waiting for Accept or Decline, over all conversations. */
export function pendingFilesTotal(conversations: { pending_files?: number }[]): number {
  return conversations.reduce((n, c) => n + Math.max(0, c.pending_files ?? 0), 0);
}

/** What a list says when a filter has nothing to show. */
export function emptyText(filter: string): string {
  switch (filter) {
    case "unread":
      return "No unread conversations.";
    case "direct":
    case "dm":
      return "No direct conversations yet. Start one with the pencil button.";
    case "groups":
      return "No groups yet. Create one with the pencil button.";
    case "channels":
      return "No department channels yet. They appear here when one is created for your department.";
    case "saved":
      return "No saved messages. Right-click a message and choose “Move to Saved Messages”. They stay on this computer.";
    default:
      return "No conversations yet. Start one with the pencil button.";
  }
}

/**
 * What a new list means for what is kept beside it. A conversation that was in
 * the list and no longer is was deleted as a chat on this computer (or left the
 * device): what is remembered of it is dropped, so that it shows only its new
 * messages when it comes back, and it is closed if it was the open one. A
 * conversation that was never in the list (it is being opened before the list
 * arrived) is left alone.
 */
export function listChange(
  before: { conversation_id: string }[],
  after: { conversation_id: string }[],
  activeId: string | null,
): { gone: string[]; closeActive: boolean } {
  const now = new Set(after.map((c) => c.conversation_id));
  const gone = before.map((c) => c.conversation_id).filter((id) => !now.has(id));
  return { gone, closeActive: activeId != null && gone.includes(activeId) };
}

/* ------------------------------------------------------------------ the row */

/** What the unread marker of a row is: a count, a dot (marked, nothing counted), or nothing. */
export type UnreadMarker = { kind: "count"; text: string } | { kind: "dot" } | null;

export function unreadMarker(c: ListedConversation): UnreadMarker {
  if (c.is_notes) return null;
  if (c.unread_count > 0) return { kind: "count", text: c.unread_count > 99 ? "99+" : String(c.unread_count) };
  if (c.marked_unread) return { kind: "dot" };
  return null;
}

/** What the preview needs to know about a conversation's latest message. */
export interface PreviewSource {
  kind: string;
  is_notes: boolean;
  i_am_member: boolean;
  /** `null` with a sender: deleted for everyone. Empty: a message without text. */
  last_text: string | null;
  last_sender: string | null;
  last_forwarded?: boolean;
  last_file_count?: number;
  last_file_name?: string | null;
}

export interface RowPreview {
  /** "You: ", "Asha: " or nothing. */
  prefix: string;
  /** The latest message is a forward: shown as a marker before the text. */
  forwarded: boolean;
  /** The latest message carries a file: its text begins with the paper clip. */
  file: boolean;
  text: string;
  /** How the text is to be drawn. */
  tone: "text" | "typing" | "deleted" | "empty";
}

export const DELETED_TEXT = "This message was deleted";

/** "📎 report.pdf", "📎 report.pdf and 2 more", or "📎 File" when the name is not known. */
export function fileLabel(name: string | null | undefined, count: number): string {
  const first = name?.trim();
  if (!first) return count > 1 ? `📎 ${count} files` : "📎 File";
  return count > 1 ? `📎 ${first} and ${count - 1} more` : `📎 ${first}`;
}

/** The first word of a name, for "Asha: …" in a group. */
export function firstName(name: string): string {
  return name.trim().split(/\s+/)[0] ?? "";
}

/**
 * The second line of a row. `senderName` is the directory's name of the latest
 * sender; it is used in a group or channel only. An employee id is never shown.
 */
export function rowPreview(
  c: PreviewSource,
  ctx: { me: string; typing: boolean; senderName?: string | null },
): RowPreview {
  const plain = (text: string, tone: RowPreview["tone"]): RowPreview => ({
    prefix: "",
    forwarded: false,
    file: false,
    text,
    tone,
  });
  const files = Math.max(0, c.last_file_count ?? 0);
  // A message without text that is not deleted is a file, whatever the count says.
  const body = (): Pick<RowPreview, "file" | "text"> => {
    const text = c.last_text ?? "";
    if (text === "") return { file: true, text: fileLabel(c.last_file_name, files) };
    return files > 0 ? { file: true, text: `📎 ${text}` } : { file: false, text };
  };

  if (c.is_notes) {
    // One's own notes: no "You:", no typing, and a deleted note leaves nothing to say.
    if (!c.last_sender || c.last_text == null) return plain("Only you can see this", "empty");
    return { prefix: "", forwarded: c.last_forwarded === true, ...body(), tone: "text" };
  }
  if (ctx.typing) return plain("typing…", "typing");
  if (!c.last_sender) {
    if (c.kind === "channel" && !c.i_am_member) return plain("You are no longer in this department", "empty");
    if (c.kind === "group" && !c.i_am_member) return plain("You are no longer a member", "empty");
    return plain("No messages yet", "empty");
  }
  const multi = c.kind === "group" || c.kind === "channel";
  const prefix =
    c.last_sender === ctx.me
      ? "You: "
      : multi && ctx.senderName && firstName(ctx.senderName)
        ? `${firstName(ctx.senderName)}: `
        : "";
  if (c.last_text == null) return { prefix, forwarded: false, file: false, text: DELETED_TEXT, tone: "deleted" };
  return { prefix, forwarded: c.last_forwarded === true, ...body(), tone: "text" };
}

/** The whole preview as one line of text (for a tooltip and for the tests). */
export function previewLine(p: RowPreview): string {
  return `${p.prefix}${p.forwarded ? "Forwarded: " : ""}${p.text}`;
}

/* ------------------------------------------------------------------ the time */

/**
 * How the time of a row is shown: the time for today, the weekday for the six
 * days before, otherwise a date — with the year when it is not this year. A time
 * on a later day than today (another computer's clock is ahead) is a date.
 */
export type ListTimeKind = "none" | "time" | "weekday" | "date" | "date_year";

export function listTimeKind(ms: number | null | undefined, now: number): ListTimeKind {
  if (!ms) return "none";
  const d = new Date(ms);
  const n = new Date(now);
  // Whole calendar days, by the local calendar; rounding absorbs a daylight-saving hour.
  const days = Math.round(
    (new Date(n.getFullYear(), n.getMonth(), n.getDate()).getTime() -
      new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime()) /
      86_400_000,
  );
  if (days === 0) return "time";
  if (days >= 1 && days <= 6) return "weekday";
  return d.getFullYear() === n.getFullYear() ? "date" : "date_year";
}

/* ---------------------------------------------------------------- the search */

/**
 * A text as the search compares it: without accents, in lower case, with every run
 * of white space as one space and none at the ends. "Zoë  Müller" is "zoe muller".
 */
export function normalizeSearch(text: string): string {
  return text
    .normalize("NFKD")
    .replace(/\p{M}+/gu, "")
    .toLowerCase()
    .replace(/ß/g, "ss")
    .replace(/\s+/g, " ")
    .trim();
}

/** Whether every word of the query is somewhere in one of the texts. */
export function matchesSearch(query: string, texts: (string | null | undefined)[]): boolean {
  const words = normalizeSearch(query).split(" ").filter(Boolean);
  if (!words.length) return false;
  const hay = texts.map((t) => normalizeSearch(t ?? "")).join("\n");
  return words.every((w) => hay.includes(w));
}

/** What the search knows a conversation by. */
export interface SearchableConversation {
  /** The other person's name, or the name of the group or channel. */
  display_title: string;
  /** For a department channel: the name of its department. */
  department_name?: string | null;
}

/**
 * The conversations whose name matches the query. Those whose name begins with
 * the query come first; within that they keep the order of the list.
 */
export function searchConversations<C extends SearchableConversation>(query: string, conversations: C[]): C[] {
  const q = normalizeSearch(query);
  if (!q) return [];
  const found = conversations.filter((c) => matchesSearch(q, [c.display_title, c.department_name]));
  const starts = (c: C) => normalizeSearch(c.display_title).startsWith(q);
  return [...found.filter(starts), ...found.filter((c) => !starts(c))];
}

/** The full-text search of messages needs at least this many characters. */
export const MESSAGE_SEARCH_MIN = 2;
