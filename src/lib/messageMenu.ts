/**
 * Pure rules of the menu of a message (round H, stage 4): which entries there are,
 * which can be used on a given message and why not, and what "Copy Message" and
 * "Copy Text" put on the clipboard. Kept free of the DOM so that it can be tested
 * with `node --test`.
 */

/** The entries, in the order they are shown. There are no others. */
export const MESSAGE_MENU_ITEMS = [
  "reply",
  "forward",
  "edit",
  "unread",
  "save",
  "copy_message",
  "copy_text",
  "delete",
] as const;
export type MessageMenuItem = (typeof MESSAGE_MENU_ITEMS)[number];

/** What the rules need to know about the message and its conversation. */
export interface MessageMenuContext {
  /** Deleted for everyone: only a tombstone is left. */
  deleted: boolean;
  /** Written by this employee. */
  mine: boolean;
  hasText: boolean;
  /** In Saved Messages already. */
  saved: boolean;
  /** This employee is a member of the conversation. */
  member: boolean;
  /** This employee may write in the conversation now. */
  canPost: boolean;
  /** The conversation is this employee's Notes to Self (absent: it is not). */
  notes?: boolean;
  createdMs: number;
  /** Minutes a message stays editable by the organization policy; 0: no limit. */
  editWindowMin: number;
  now: number;
}

export interface MessageMenuEntry {
  id: MessageMenuItem;
  label: string;
  enabled: boolean;
  /** Why it cannot be used, shown as its tooltip. `null` when it can. */
  reason: string | null;
}

export const REASON_DELETED = "This message was deleted";
export const REASON_NOT_MEMBER = "You are no longer in this conversation";
export const REASON_CANNOT_POST = "You cannot write in this conversation";
export const REASON_NOT_MINE = "Only the sender can edit a message";
export const REASON_NO_TEXT = "This message has no text";
export const REASON_NOTES_UNREAD = "Notes to Self are never unread";

/** Whether the policy's edit window has closed for a message sent at `createdMs`. */
export function editWindowClosed(createdMs: number, editWindowMin: number, now: number): boolean {
  return editWindowMin > 0 && now - createdMs > editWindowMin * 60_000;
}

function label(id: MessageMenuItem, saved: boolean): string {
  switch (id) {
    case "reply":
      return "Reply";
    case "forward":
      return "Forward";
    case "edit":
      return "Edit Message";
    case "unread":
      return "Mark as Unread";
    case "save":
      return saved ? "Remove from Saved Messages" : "Move to Saved Messages";
    case "copy_message":
      return "Copy Message";
    case "copy_text":
      return "Copy Text";
    case "delete":
      return "Delete Message";
  }
}

/** Why an entry cannot be used on this message; `null` when it can. */
function reasonFor(id: MessageMenuItem, c: MessageMenuContext): string | null {
  // On a deleted message nothing is left to act on but removing it from this view.
  if (id === "delete") return null;
  if (c.deleted) return REASON_DELETED;
  switch (id) {
    case "reply":
      return !c.member ? REASON_NOT_MEMBER : !c.canPost ? REASON_CANNOT_POST : null;
    case "edit":
      if (!c.mine) return REASON_NOT_MINE;
      if (!c.hasText) return REASON_NO_TEXT;
      if (!c.member) return REASON_NOT_MEMBER;
      if (editWindowClosed(c.createdMs, c.editWindowMin, c.now)) {
        return `This message can no longer be edited (the limit is ${c.editWindowMin} minute${c.editWindowMin === 1 ? "" : "s"})`;
      }
      return null;
    case "unread":
      return c.notes ? REASON_NOTES_UNREAD : null;
    case "copy_text":
      return c.hasText ? null : REASON_NO_TEXT;
    // A message that is saved can always be taken out again; the rest only need
    // the message to be there.
    default:
      return null;
  }
}

/** The eight entries for a message, each usable or with the reason it is not. */
export function messageMenu(c: MessageMenuContext): MessageMenuEntry[] {
  return MESSAGE_MENU_ITEMS.map((id) => {
    const reason = reasonFor(id, c);
    return { id, label: label(id, c.saved && !c.deleted), enabled: reason == null, reason };
  });
}

/**
 * "Copy Message": who wrote it, when, and what — `Sender name, date time: text` —
 * with the names of its files on the lines after it.
 */
export function messageCopyText(m: { sender: string; when: string; text: string | null; files: string[] }): string {
  const text = (m.text ?? "").trim();
  const head = `${m.sender}, ${m.when}:`;
  const lines = [text ? `${head} ${text}` : head, ...m.files.map((f) => `[File: ${f}]`)];
  return lines.join("\n");
}

/**
 * "Copy Text": what is selected inside the message if anything is, otherwise the
 * whole text.
 */
export function textToCopy(text: string | null, selectedInside: string | null): string {
  const selected = selectedInside ?? "";
  return selected.trim() ? selected : (text ?? "");
}

/**
 * The line above a forwarded message: who wrote the original. The directory's name
 * when it lists them, otherwise the name the forward carried, otherwise nothing more
 * than "Forwarded". An employee id is never shown.
 */
export function forwardedLabel(directoryName: string | null, carriedName: string | null, isMe: boolean): string {
  if (isMe) return "Forwarded from you";
  const name = (directoryName ?? "").trim() || (carriedName ?? "").trim();
  return name ? `Forwarded from ${name}` : "Forwarded";
}
