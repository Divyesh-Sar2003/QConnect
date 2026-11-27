import { create } from "zustand";
import { api, errorMessage } from "../lib/ipc";
import type { BroadcastView } from "../lib/types";

interface BroadcastState {
  broadcasts: BroadcastView[];
  loaded: boolean;
  error: string | null;
  load: () => Promise<void>;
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

  // The event does not say what kind of conversation changed, and a broadcast that
  // has just arrived is not in the list yet, so every change reloads the list.
  onMessagesChanged: () => void get().load(),
}));

/** Broadcasts this employee has received and not read yet. */
export function unreadBroadcasts(list: BroadcastView[]): number {
  return list.reduce((n, b) => n + (!b.mine && b.unread_count > 0 && b.deleted_ms == null ? 1 : 0), 0);
}
