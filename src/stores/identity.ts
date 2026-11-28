import { create } from "zustand";
import { api, errorMessage } from "../lib/ipc";
import { IS_ADMIN_APP } from "../lib/flavor";
import type { ConnectedPeer, DirectoryView, IdentityStatus, PendingEnrollment } from "../lib/types";

interface IdentityState {
  status: IdentityStatus | null;
  pending: PendingEnrollment[];
  peers: ConnectedPeer[];
  directory: DirectoryView | null;
  error: string | null;

  load: () => Promise<void>;
  loadDirectory: () => Promise<void>;
  onStatus: (s: IdentityStatus) => void;
  onPending: (p: PendingEnrollment[]) => void;
  onPeers: (p: ConnectedPeer[]) => void;
}

export const useIdentityStore = create<IdentityState>((set) => ({
  status: null,
  pending: [],
  peers: [],
  directory: null,
  error: null,

  load: async () => {
    try {
      const [status, peers, directory] = await Promise.all([
        api.identity.status(),
        api.identity.connectedPeers(),
        api.identity.directory(),
      ]);
      // Requests to join are handled in the Admin application.
      const pending = IS_ADMIN_APP && status.is_admin ? await api.admin.pending() : [];
      set({ status, peers, directory, pending, error: null });
    } catch (e) {
      set({ error: errorMessage(e) });
    }
  },

  loadDirectory: async () => {
    try {
      set({ directory: await api.identity.directory() });
    } catch (e) {
      set({ error: errorMessage(e) });
    }
  },

  onStatus: (status) => set({ status }),
  onPending: (pending) => set({ pending }),
  onPeers: (peers) => set({ peers }),
}));
