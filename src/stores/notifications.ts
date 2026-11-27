import { create } from "zustand";
import { api, errorMessage } from "../lib/ipc";
import type { NotificationView } from "../lib/types";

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

/**
 * A short two-note chime, made here so that no sound file has to be shipped. The
 * core decides whether one is due (preference on, not Do not disturb).
 */
function chime() {
  try {
    const ctx = new AudioContext();
    const now = ctx.currentTime;
    for (const [i, hz] of [880, 1320].entries()) {
      const osc = ctx.createOscillator();
      const gain = ctx.createGain();
      osc.type = "sine";
      osc.frequency.value = hz;
      const at = now + i * 0.11;
      gain.gain.setValueAtTime(0.0001, at);
      gain.gain.exponentialRampToValueAtTime(0.12, at + 0.02);
      gain.gain.exponentialRampToValueAtTime(0.0001, at + 0.22);
      osc.connect(gain).connect(ctx.destination);
      osc.start(at);
      osc.stop(at + 0.25);
    }
    setTimeout(() => void ctx.close(), 800);
  } catch {
    // No audio device, or the system refuses: a notification without a sound.
  }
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
    if (data.sound) chime();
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
