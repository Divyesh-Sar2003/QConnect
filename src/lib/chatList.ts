/**
 * Which conversations a filter of the chat list shows, and in which order (round H,
 * stage 5). Kept free of the DOM so that it can be tested with `node --test`.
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
}

/** Notes to Self first; everything else keeps the order it came in. */
export function notesFirst<C extends ListedConversation>(conversations: C[]): C[] {
  return [...conversations.filter((c) => c.is_notes), ...conversations.filter((c) => !c.is_notes)];
}

/** The conversations of a filter: `all` | `unread` | `dm` | `groups`. */
export function conversationsFor<C extends ListedConversation>(filter: string, conversations: C[]): C[] {
  switch (filter) {
    case "unread":
      return conversations.filter((c) => !c.is_notes && c.unread_count > 0);
    case "dm":
      return conversations.filter((c) => !c.is_notes && c.kind === "dm");
    case "groups":
      return conversations.filter((c) => !c.is_notes && (c.kind === "group" || c.kind === "channel"));
    default:
      return notesFirst(conversations);
  }
}

/** Unread messages in conversations that are not muted. One's own notes never count. */
export function unreadTotal(conversations: (ListedConversation & { is_muted: boolean })[]): number {
  return conversations.reduce((n, c) => n + (c.is_muted || c.is_notes ? 0 : c.unread_count), 0);
}
