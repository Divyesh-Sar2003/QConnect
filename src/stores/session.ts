import { create } from "zustand";
import { api, errorMessage } from "../lib/ipc";
import type { AppInfo } from "../lib/types";

interface SessionState {
  info: AppInfo | null;
  error: string | null;
  load: () => Promise<void>;
}

export const useSessionStore = create<SessionState>((set) => ({
  info: null,
  error: null,
  load: async () => {
    try {
      const info = await api.appInfo();
      set({ info, error: null });
    } catch (e) {
      set({ error: errorMessage(e) });
    }
  },
}));
