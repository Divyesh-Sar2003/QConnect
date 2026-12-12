/**
 * The settings lock (module F2). The lock itself is in the Rust core: this store only
 * mirrors its state so the screens know what to draw. Without an administrator
 * session the core does not answer the guarded commands, whatever the page does.
 */
import { create } from "zustand";
import { api, errorMessage } from "../lib/ipc";
import type { SettingsLockStatus } from "../lib/types";
import { formatLeft, isOpen, secondsLeft } from "../lib/lockTime";
import { IS_ADMIN_APP } from "../lib/flavor";

export { formatLeft, isOpen, secondsLeft };

interface LockState {
  status: SettingsLockStatus | null;
  /** When `status` arrived, to count the remaining time down between updates. */
  receivedAt: number;
  busy: boolean;
  error: string | null;

  load: () => Promise<void>;
  /** Resolves to true when the session opened; otherwise `error` says why not. */
  unlock: (password: string) => Promise<boolean>;
  lockNow: () => Promise<void>;
  touch: () => Promise<void>;
  onStatus: (s: SettingsLockStatus) => void;
  clearError: () => void;
}

export const useLockStore = create<LockState>((set, get) => ({
  status: null,
  receivedAt: 0,
  busy: false,
  error: null,

  load: async () => {
    try {
      get().onStatus(await api.lock.status());
    } catch (e) {
      set({ error: errorMessage(e) });
    }
  },

  unlock: async (password) => {
    set({ busy: true, error: null });
    try {
      get().onStatus(await api.lock.unlock(password));
      set({ busy: false });
      return isOpen(get().status);
    } catch (e) {
      set({ busy: false, error: errorMessage(e) });
      void get().load();
      return false;
    }
  },

  lockNow: async () => {
    try {
      get().onStatus(await api.lock.lockNow());
    } catch (e) {
      set({ error: errorMessage(e) });
    }
  },

  touch: async () => {
    try {
      get().onStatus(await api.lock.touch());
    } catch {
      /* the next status event corrects the picture */
    }
  },

  onStatus: (status) => {
    const was = isOpen(get().status);
    set({ status, receivedAt: Date.now() });
    const now = isOpen(status);
    if (was === now) return;
    // Imported here, not at the top: the network store imports this one.
    void import("./network").then(({ useNetworkStore }) => {
      const net = useNetworkStore.getState();
      if (now) {
        void net.load();
        // The connection log is an Admin screen: the employee application has
        // neither the screen nor the command, and asking for it there put an
        // error in the status bar.
        if (IS_ADMIN_APP) void net.loadConnections();
      } else {
        net.clearGuarded();
        void net.load();
      }
    });
    void import("./identity").then(({ useIdentityStore }) => void useIdentityStore.getState().load());
  },

  clearError: () => set({ error: null }),
}));
