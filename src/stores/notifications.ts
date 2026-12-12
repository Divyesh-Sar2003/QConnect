import { create } from "zustand";
import { api, errorMessage } from "../lib/ipc";
import type { NotificationView } from "../lib/types";
import { playSound } from "../lib/sounds";

interface NotificationState {
  items: NotificationView[];
  /** As the bell shows it: 0 while reaction notifications are switched off. */
  unread: number;
  loaded: boolean;
  error: string | null;
  load: () => Promise<void>;
  /** The core says the notifications changed. */
  onChanged: (data: { unread: number; new: number; sound: boolean }) => void;
  markRead: (id: number | null) => Promise<void>;
}

export const useNotificationStore = create<NotificationState>((set, get) => ({
  items: [],
  unread: 0,
  loaded: false,
  error: null,

  load: async () => {
    try {
      const [items, unread] = await Promise.all([api.notifications.list(), api.notifications.unread()]);
      set({ items, unread, loaded: true, error: null });
    } catch (e) {
      set({ error: errorMessage(e), loaded: true });
    }
  },

  onChanged: (data) => {
    set({ unread: data.unread });
    if (data.sound) playSound("reaction");
    void get().load();
  },

  markRead: async (id) => {
    try {
      await api.notifications.markRead(id);
      await get().load();
    } catch (e) {
      set({ error: errorMessage(e) });
    }
  },
}));
