/**
 * Pure rules of the menu of a row in the chat list (round H, stage 7): which
 * entries a conversation offers and what each is called. Kept free of the DOM so
 * that it can be tested with `node --test`.
 *
 * The menu is opened by a right click on the row, by the menu key, or by the
 * "More" button of the row. A conversation that offers nothing has no menu: a
 * right click there opens the application's Back / Refresh menu as anywhere else.
 */

/** The entries, in the order they are shown. There are no others. */
export const ROW_MENU_ITEMS = ["read", "pin", "mute", "delete"] as const;
export type RowMenuItem = (typeof ROW_MENU_ITEMS)[number];

/** What the rules need to know about the conversation. */
export interface RowMenuContext {
  kind: string;
  /** This employee's Notes to Self. */
  is_notes: boolean;
  unread_count: number;
  marked_unread: boolean;
  is_pinned: boolean;
  is_muted: boolean;
}

/** What choosing an entry asks the core for. */
export type RowMenuAction =
  | { do: "mark_unread" }
  | { do: "mark_read" }
  | { do: "pin"; on: boolean }
  | { do: "mute"; on: boolean }
  /** Asked first: the confirmation dialog of "Delete chat". */
  | { do: "confirm_delete" };

export interface RowMenuEntry {
  id: RowMenuItem;
  label: string;
  action: RowMenuAction;
  /** Shown apart from the others, in the colour of a deletion. */
  danger: boolean;
}

/** A broadcast has its own screen: it is never marked, pinned, muted or deleted as a chat. */
function isBroadcast(kind: string): boolean {
  return kind.startsWith("broadcast_");
}

/**
 * The entries of a conversation's menu. Notes to Self offer none: the core refuses
 * to mark them as unread, to pin, to mute and to delete them as a chat, and they
 * are never unread, so there is nothing to mark as read either. Nor does a
 * broadcast, which is not in the list at all.
 */
export function rowMenuEntries(c: RowMenuContext): RowMenuEntry[] {
  if (c.is_notes || c.kind === "notes" || isBroadcast(c.kind)) return [];
  const unread = c.unread_count > 0 || c.marked_unread;
  return [
    unread
      ? { id: "read", label: "Mark as read", action: { do: "mark_read" }, danger: false }
      : { id: "read", label: "Mark as unread", action: { do: "mark_unread" }, danger: false },
    c.is_pinned
      ? { id: "pin", label: "Unpin", action: { do: "pin", on: false }, danger: false }
      : { id: "pin", label: "Pin to the top", action: { do: "pin", on: true }, danger: false },
    c.is_muted
      ? { id: "mute", label: "Unmute", action: { do: "mute", on: false }, danger: false }
      : { id: "mute", label: "Mute", action: { do: "mute", on: true }, danger: false },
    { id: "delete", label: "Delete chat", action: { do: "confirm_delete" }, danger: true },
  ];
}

/** Whether a conversation has a menu at all (and so a "More" button). */
export function hasRowMenu(c: RowMenuContext): boolean {
  return rowMenuEntries(c).length > 0;
}

/**
 * Whether an action must first close the conversation when it is the open one. An
 * open conversation counts as being read, so a mark would be taken away at once;
 * and a deleted chat has nothing left to show.
 */
export function closesOpenChat(action: RowMenuAction): boolean {
  return action.do === "mark_unread";
}

/**
 * Where a menu opens for a pointer position, or — opened from the keyboard, where
 * the event has no position — just inside the row. Window coordinates.
 */
export function rowMenuAnchor(
  pointer: { x: number; y: number },
  row: { left: number; top: number; width: number; height: number },
): { x: number; y: number } {
  if (pointer.x === 0 && pointer.y === 0) {
    return { x: row.left + Math.min(row.width / 2, 24), y: row.top + Math.min(row.height, 24) };
  }
  return pointer;
}
