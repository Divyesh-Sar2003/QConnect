import { create } from "zustand";
import { api, errorMessage } from "../lib/ipc";
import { listChange, orderConversations, unreadTotal } from "../lib/chatList";
import { chooseReaction } from "../lib/reactions";
import type {
  ConnectedPeer,
  ConversationView,
  CreateGroupRequest,
  GroupInfo,
  GroupNotice,
  MessageRow,
  OwnPresence,
  SavedRow,
  PresenceName,
  PresenceShown,
  TransferView,
} from "../lib/types";

/** Messages fetched per page. */
export const PAGE = 80;
/** A typing signal is shown for this long unless refreshed or stopped. */
const TYPING_TTL_MS = 6000;

interface ChatState {
  conversations: ConversationView[];
  loaded: boolean;
  /** Loaded window per conversation, oldest first. */
  messages: Record<string, MessageRow[]>;
  hasMore: Record<string, boolean>;
  activeId: string | null;
  /** Message to scroll to and highlight once it is on screen. */
  focusMessageId: string | null;
  /** conversation → employee → expiry time (ms). */
  typing: Record<string, Record<string, number>>;
  /** Saved Messages, the most recently saved first. */
  saved: SavedRow[];
  /** Minutes a message stays editable by the organization policy; 0: no limit. */
  editWindowMin: number;
  presence: OwnPresence | null;
  error: string | null;
  /** Details and change notices of the groups and channels that have been opened. */
  groups: Record<string, GroupInfo>;
  notices: Record<string, GroupNotice[]>;
  /** Downloads in progress on this device. */
  transfers: TransferView[];
  onTransfers: (t: TransferView[]) => void;

  refreshGroup: (conversationId: string) => Promise<void>;
  createGroup: (req: CreateGroupRequest) => Promise<boolean>;
  load: () => Promise<void>;
  open: (conversationId: string, focusMessageId?: string | null) => Promise<void>;
  openDm: (employeeId: string) => Promise<void>;
  close: () => void;
  refresh: (conversationId: string) => Promise<void>;
  loadOlder: (conversationId: string) => Promise<void>;
  loadSaved: () => Promise<void>;
  clearFocus: () => void;
  setError: (e: string | null) => void;
  setPresence: (p: PresenceName) => Promise<void>;

  /** Ask the core for the list again. An answer older than one already shown is dropped. */
  reloadList: () => Promise<void>;
  /** The row menu of the chat list (docs/11 §7). Each is for this computer only. */
  markUnread: (conversationId: string) => Promise<void>;
  markRead: (conversationId: string) => Promise<void>;
  setPinned: (conversationId: string, pinned: boolean) => Promise<void>;
  setMuted: (conversationId: string, muted: boolean) => Promise<void>;
  deleteChat: (conversationId: string) => Promise<void>;
  /**
   * Choose an emoji on a message: one reaction per person, so another emoji takes
   * the place of the one before and the same one again takes it back (docs/11 §10).
   * Shown at once; the core's answer confirms it or puts back what was there.
   */
  react: (conversationId: string, messageId: string, emoji: string, me: string | null) => Promise<void>;

  onMessagesChanged: (conversationId: string) => void;
  onTyping: (conversationId: string, employeeId: string, typing: boolean) => void;
  pruneTyping: () => void;
  onPresence: (p: OwnPresence) => void;
}

/**
 * The list is asked for from several places at once (a change event, an action of
 * the user, a refresh), and the answers may come back in another order than the
 * questions. Each question is numbered; an answer is shown only if no later
 * question has been answered already, so an old list never replaces a newer one.
 */
let listAsked = 0;
let listShown = 0;

/**
 * What a new list changes in the store: the list in its order, and nothing kept of
 * a chat that is no longer in it (see `listChange`).
 */
function withList(s: ChatState, list: ConversationView[]): Partial<ChatState> {
  const conversations = orderConversations(list);
  const { gone, closeActive } = listChange(s.conversations, conversations, s.activeId);
  if (!gone.length) return { conversations };
  const messages = { ...s.messages };
  const hasMore = { ...s.hasMore };
  const typing = { ...s.typing };
  for (const id of gone) {
    delete messages[id];
    delete hasMore[id];
    delete typing[id];
  }
  return {
    conversations,
    messages,
    hasMore,
    typing,
    ...(closeActive ? { activeId: null, focusMessageId: null } : {}),
  };
}

export const useChatStore = create<ChatState>((set, get) => ({
  conversations: [],
  loaded: false,
  messages: {},
  hasMore: {},
  activeId: null,
  focusMessageId: null,
  typing: {},
  saved: [],
  editWindowMin: 0,
  presence: null,
  error: null,
  groups: {},
  notices: {},
  transfers: [],
  onTransfers: (transfers) => set({ transfers }),

  refreshGroup: async (conversationId) => {
    try {
      const [info, notices] = await Promise.all([api.groups.info(conversationId), api.groups.notices(conversationId)]);
      set((s) => ({
        groups: { ...s.groups, [conversationId]: info },
        notices: { ...s.notices, [conversationId]: notices },
      }));
    } catch {
      // Not a group or channel, or its creating event has not arrived yet.
    }
  },

  createGroup: async (req) => {
    try {
      const id = await api.groups.create(req);
      await get().reloadList();
      await get().open(id);
      return true;
    } catch (e) {
      set({ error: errorMessage(e) });
      return false;
    }
  },

  load: async () => {
    try {
      // Notes to Self exist from the first time the list is shown. Refused while
      // this computer is not registered: then there is no list either.
      await api.notes.open().catch(() => undefined);
      const [, presence, transfers, editWindowMin] = await Promise.all([
        get().reloadList(),
        api.presence.get(),
        api.files.transfers(),
        // Not known before this computer is registered: no limit is assumed until it is.
        api.messages.editWindow().catch(() => 0),
      ]);
      set({ presence, transfers, editWindowMin, loaded: true });
    } catch (e) {
      set({ error: errorMessage(e), loaded: true });
    }
  },

  open: async (conversationId, focusMessageId = null) => {
    set({ activeId: conversationId, focusMessageId });
    if (!get().messages[conversationId]) await get().refresh(conversationId);
  },

  openDm: async (employeeId) => {
    try {
      const id = await api.conversations.openDm(employeeId);
      await get().reloadList();
      await get().open(id);
    } catch (e) {
      set({ error: errorMessage(e) });
    }
  },

  close: () => set({ activeId: null, focusMessageId: null }),

  refresh: async (conversationId) => {
    try {
      // Keep the window the user has scrolled back to, plus room for new arrivals.
      const have = get().messages[conversationId]?.length ?? 0;
      const limit = Math.min(500, Math.max(PAGE, have + 20));
      const rows = await api.messages.list(conversationId, null, limit);
      const known = get().conversations.find((c) => c.conversation_id === conversationId);
      if (!known || known.kind === "group" || known.kind === "channel") void get().refreshGroup(conversationId);
      set((s) => ({
        messages: { ...s.messages, [conversationId]: rows },
        hasMore: { ...s.hasMore, [conversationId]: rows.length >= limit },
      }));
    } catch (e) {
      set({ error: errorMessage(e) });
    }
  },

  loadOlder: async (conversationId) => {
    const current = get().messages[conversationId] ?? [];
    if (!current.length || !get().hasMore[conversationId]) return;
    try {
      const older = await api.messages.list(conversationId, current[0].lamport, PAGE);
      set((s) => {
        const now = s.messages[conversationId] ?? [];
        const known = new Set(now.map((m) => m.message_id));
        return {
          messages: { ...s.messages, [conversationId]: [...older.filter((m) => !known.has(m.message_id)), ...now] },
          hasMore: { ...s.hasMore, [conversationId]: older.length >= PAGE },
        };
      });
    } catch (e) {
      set({ error: errorMessage(e) });
    }
  },

  loadSaved: async () => {
    try {
      set({ saved: await api.saved.list() });
    } catch (e) {
      set({ error: errorMessage(e) });
    }
  },

  clearFocus: () => set({ focusMessageId: null }),
  setError: (error) => set({ error }),

  setPresence: async (p) => {
    try {
      set({ presence: await api.presence.set(p) });
    } catch (e) {
      set({ error: errorMessage(e) });
    }
  },

  reloadList: async () => {
    const asked = ++listAsked;
    try {
      const list = await api.conversations.list();
      // A later question was answered first: that list is newer than this one.
      if (asked < listShown) return;
      listShown = asked;
      set((s) => withList(s, list));
    } catch (e) {
      set({ error: errorMessage(e) });
    }
  },

  markUnread: async (conversationId) => {
    try {
      // An open conversation counts as being read: the mark would not stay.
      if (get().activeId === conversationId) get().close();
      await api.conversations.markUnread(conversationId, true);
    } catch (e) {
      set({ error: errorMessage(e) });
    }
    await get().reloadList();
  },

  markRead: async (conversationId) => {
    try {
      // Takes a mark away, and reads what is unread (the others learn that it was
      // read only if there was something they had not been told of).
      await api.conversations.markRead(conversationId);
    } catch (e) {
      set({ error: errorMessage(e) });
    }
    await get().reloadList();
  },

  setPinned: async (conversationId, pinned) => {
    try {
      await api.conversations.setPinned(conversationId, pinned);
    } catch (e) {
      set({ error: errorMessage(e) });
    }
    await get().reloadList();
  },

  setMuted: async (conversationId, muted) => {
    try {
      await api.conversations.setMuted(conversationId, muted);
    } catch (e) {
      set({ error: errorMessage(e) });
    }
    await get().reloadList();
  },

  deleteChat: async (conversationId) => {
    try {
      if (get().activeId === conversationId) get().close();
      await api.conversations.delete(conversationId);
    } catch (e) {
      set({ error: errorMessage(e) });
    }
    await get().reloadList();
  },

  react: async (conversationId, messageId, emoji, me) => {
    const before = get().messages[conversationId]?.find((m) => m.message_id === messageId);
    const { remove, reactions } = chooseReaction(before?.reactions ?? [], me, emoji);
    if (before) {
      set((s) => ({
        messages: {
          ...s.messages,
          [conversationId]: (s.messages[conversationId] ?? []).map((m) =>
            m.message_id === messageId ? { ...m, reactions } : m,
          ),
        },
      }));
    }
    try {
      await api.messages.react(conversationId, messageId, emoji, remove);
    } catch (e) {
      set({ error: errorMessage(e) });
      // What the store really holds, in place of the guess.
      await get().refresh(conversationId);
    }
  },

  onMessagesChanged: (conversationId) => {
    void get().reloadList();
    const { messages, refresh, loadSaved } = get();
    if (conversationId === "") {
      // Everything changed (restore): reload whatever is on screen.
      for (const id of Object.keys(messages)) void refresh(id);
    } else if (messages[conversationId]) {
      void refresh(conversationId);
    }
    void loadSaved();
    // A message that arrived ends that sender's typing indicator.
    if (conversationId) set((s) => ({ typing: { ...s.typing, [conversationId]: {} } }));
  },

  onTyping: (conversationId, employeeId, typing) =>
    set((s) => {
      const conv = { ...(s.typing[conversationId] ?? {}) };
      if (typing) conv[employeeId] = Date.now() + TYPING_TTL_MS;
      else delete conv[employeeId];
      return { typing: { ...s.typing, [conversationId]: conv } };
    }),

  pruneTyping: () =>
    set((s) => {
      const now = Date.now();
      let changed = false;
      const next: ChatState["typing"] = {};
      for (const [conv, people] of Object.entries(s.typing)) {
        const kept = Object.fromEntries(Object.entries(people).filter(([, until]) => until > now));
        if (Object.keys(kept).length !== Object.keys(people).length) changed = true;
        next[conv] = kept;
      }
      return changed ? { typing: next } : s;
    }),

  onPresence: (presence) => set({ presence }),
}));

/** Sum of unread messages in conversations that are not muted (never one's own notes). */
export function totalUnread(conversations: ConversationView[]): number {
  return unreadTotal(conversations);
}

/**
 * Presence of an employee from their connected devices: online if any device is
 * online, otherwise busy, do-not-disturb, away; offline when none is connected.
 */
export function employeePresence(peers: ConnectedPeer[], employeeId: string | null): PresenceShown {
  if (!employeeId) return "offline";
  const mine = peers.filter((p) => p.info.employee_id === employeeId).map((p) => p.info.presence);
  if (!mine.length) return "offline";
  if (mine.includes(0)) return "online";
  if (mine.includes(2)) return "busy";
  if (mine.includes(3)) return "dnd";
  return "away";
}

export const PRESENCE_LABEL: Record<PresenceShown, string> = {
  online: "Online",
  away: "Away",
  busy: "Busy",
  dnd: "Do not disturb",
  offline: "Offline",
};
