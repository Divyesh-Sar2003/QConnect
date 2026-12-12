import { create } from "zustand";
import { api, errorMessage } from "../lib/ipc";
import { unreadTotal } from "../lib/chatList";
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

  onMessagesChanged: (conversationId: string) => void;
  onTyping: (conversationId: string, employeeId: string, typing: boolean) => void;
  pruneTyping: () => void;
  onPresence: (p: OwnPresence) => void;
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
      set({ conversations: await api.conversations.list() });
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
      const [conversations, presence, transfers, editWindowMin] = await Promise.all([
        api.conversations.list(),
        api.presence.get(),
        api.files.transfers(),
        // Not known before this computer is registered: no limit is assumed until it is.
        api.messages.editWindow().catch(() => 0),
      ]);
      set({ conversations, presence, transfers, editWindowMin, loaded: true });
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
      set({ conversations: await api.conversations.list() });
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

  onMessagesChanged: (conversationId) => {
    void api.conversations
      .list()
      .then((conversations) => set({ conversations }))
      .catch((e) => set({ error: errorMessage(e) }));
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
