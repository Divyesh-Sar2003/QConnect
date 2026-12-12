import { create } from "zustand";
import { api, errorMessage } from "../lib/ipc";
import { isUnreadBroadcast } from "../lib/broadcastClear";
import { chooseReaction } from "../lib/reactions";
import type { BroadcastView } from "../lib/types";

interface BroadcastState {
  broadcasts: BroadcastView[];
  loaded: boolean;
  error: string | null;
  load: () => Promise<void>;
  /**
   * Choose an emoji on a broadcast: one reaction per person (docs/11 §10). Shown at
   * once; the core's answer confirms it or puts back what was there.
   */
  react: (conversationId: string, emoji: string, me: string | null) => Promise<void>;
  /** Remove one broadcast from this computer. Nothing is sent. */
  remove: (conversationId: string) => Promise<void>;
  /** Remove every broadcast from this computer; resolves to how many were removed. */
  clear: () => Promise<number>;
  /** A conversation changed; reload if it is, or may be, a broadcast. */
  onMessagesChanged: (conversationId: string) => void;
}

export const useBroadcastStore = create<BroadcastState>((set, get) => ({
  broadcasts: [],
  loaded: false,
  error: null,

  load: async () => {
    try {
      set({ broadcasts: await api.broadcasts.list(), loaded: true, error: null });
    } catch (e) {
      set({ error: errorMessage(e), loaded: true });
    }
  },

  react: async (conversationId, emoji, me) => {
    const before = get().broadcasts.find((b) => b.conversation_id === conversationId);
    if (!before) return;
    const { remove, reactions } = chooseReaction(before.reactions, me, emoji);
    set((s) => ({
      broadcasts: s.broadcasts.map((b) => (b.conversation_id === conversationId ? { ...b, reactions } : b)),
    }));
    try {
      // The one message of a broadcast carries the broadcast's own id.
      await api.messages.react(conversationId, conversationId, emoji, remove);
    } catch (e) {
      set({ error: errorMessage(e) });
      await get().load();
    }
  },

  remove: async (conversationId) => {
    try {
      await api.broadcasts.remove(conversationId);
      set((s) => ({ broadcasts: s.broadcasts.filter((b) => b.conversation_id !== conversationId), error: null }));
    } catch (e) {
      set({ error: errorMessage(e) });
    }
    await get().load();
  },

  clear: async () => {
    let removed = 0;
    try {
      removed = await api.broadcasts.clear();
      set({ error: null });
    } catch (e) {
      set({ error: errorMessage(e) });
    }
    await get().load();
    return removed;
  },

  // The event does not say what kind of conversation changed, and a broadcast that
  // has just arrived is not in the list yet, so every change reloads the list.
  onMessagesChanged: () => void get().load(),
}));

/** Broadcasts this employee has received and not read yet. */
export function unreadBroadcasts(list: BroadcastView[]): number {
  return list.reduce((n, b) => n + (isUnreadBroadcast(b) ? 1 : 0), 0);
}
