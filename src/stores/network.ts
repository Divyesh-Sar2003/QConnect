import { create } from "zustand";
import { api, errorMessage, isConfigIssues } from "../lib/ipc";
import { isOpen, useLockStore } from "./lock";
import { IS_ADMIN_APP } from "../lib/flavor";
import type {
  AppConfig,
  ConfigIssue,
  ConnectionLogEntry,
  DiscoveredDevice,
  DiscoveryStats,
  IfaceChange,
  NetInterface,
  NetworkStatus,
} from "../lib/types";

const CONNECTION_LOG_MAX = 300;

interface NetworkState {
  interfaces: NetInterface[];
  status: NetworkStatus | null;
  config: AppConfig | null;
  devices: DiscoveredDevice[];
  discoveryStats: DiscoveryStats | null;
  connections: ConnectionLogEntry[];
  loading: boolean;
  refreshing: boolean;
  probing: boolean;
  saving: boolean;
  error: string | null;
  issues: ConfigIssue[];
  lastChange: IfaceChange | null;

  load: () => Promise<void>;
  /** Drop what only an administrator session may see (the session ended). */
  clearGuarded: () => void;
  refreshInterfaces: () => Promise<void>;
  /** Send a probe round and refresh the device list. */
  probeNow: () => Promise<void>;
  forgetDevice: (deviceId: string) => Promise<void>;
  /** Returns true on success; on validation failure `issues` is populated. */
  saveConfig: (config: AppConfig) => Promise<boolean>;
  clearIssues: () => void;

  onInterfacesChanged: (c: IfaceChange) => void;
  onStatus: (s: NetworkStatus) => void;
  onConfig: (c: AppConfig) => void;
  onDevices: (d: DiscoveredDevice[]) => void;
  onDiscoveryStats: (s: DiscoveryStats) => void;
  onConnectionLogged: (e: ConnectionLogEntry) => void;
  loadConnections: () => Promise<void>;
}

export const useNetworkStore = create<NetworkState>((set, get) => ({
  interfaces: [],
  status: null,
  config: null,
  devices: [],
  discoveryStats: null,
  connections: [],
  loading: false,
  refreshing: false,
  probing: false,
  saving: false,
  error: null,
  issues: [],
  lastChange: null,

  load: async () => {
    set({ loading: true, error: null });
    try {
      // Interfaces, discovered devices and counters are answered only inside an
      // administrator session (module F2); status and preferences always.
      const lock = await api.lock.status();
      useLockStore.getState().onStatus(lock);
      // The employee application has no network screens and no commands for them.
      const open = IS_ADMIN_APP && isOpen(lock);
      const [status, config, interfaces, devices, discoveryStats] = await Promise.all([
        api.network.status(),
        api.config.get(),
        open ? api.network.listInterfaces() : Promise.resolve([]),
        open ? api.devices.list() : Promise.resolve([]),
        open ? api.discovery.stats() : Promise.resolve(null),
      ]);
      // An unchanged configuration keeps its object: forms that edit a copy of it
      // start over when the object changes, and a reload must not wipe what the
      // user has typed but not saved.
      const prev = get().config;
      const same = prev != null && JSON.stringify(prev) === JSON.stringify(config);
      set({ interfaces, status, config: same ? prev : config, devices, discoveryStats, loading: false });
    } catch (e) {
      set({ loading: false, error: errorMessage(e) });
    }
  },

  clearGuarded: () =>
    set({ interfaces: [], devices: [], discoveryStats: null, connections: [], lastChange: null, issues: [], error: null }),

  refreshInterfaces: async () => {
    set({ refreshing: true });
    try {
      const interfaces = await api.network.refreshInterfaces();
      const status = await api.network.status();
      set({ interfaces, status, refreshing: false, error: null });
    } catch (e) {
      set({ refreshing: false, error: errorMessage(e) });
    }
  },

  probeNow: async () => {
    set({ probing: true });
    try {
      await api.discovery.refresh();
      // Replies take a moment; re-read the list shortly after.
      await new Promise((r) => setTimeout(r, 1200));
      const [devices, discoveryStats, status] = await Promise.all([
        api.devices.list(),
        api.discovery.stats(),
        api.network.status(),
      ]);
      set({ devices, discoveryStats, status, probing: false, error: null });
    } catch (e) {
      set({ probing: false, error: errorMessage(e) });
    }
  },

  forgetDevice: async (deviceId) => {
    try {
      await api.devices.forget(deviceId);
      const devices = await api.devices.list();
      set({ devices });
    } catch (e) {
      set({ error: errorMessage(e) });
    }
  },

  saveConfig: async (config) => {
    set({ saving: true, issues: [] });
    try {
      const saved = await api.config.update(config);
      set({ config: saved, saving: false });
      return true;
    } catch (e) {
      if (isConfigIssues(e)) set({ issues: e, saving: false });
      else set({ error: errorMessage(e), saving: false });
      return false;
    }
  },

  clearIssues: () => set({ issues: [] }),

  onInterfacesChanged: (c) => set({ interfaces: c.all, lastChange: c }),
  onStatus: (status) => set({ status }),
  onConfig: (config) => set({ config }),
  onDevices: (devices) => set({ devices }),
  onDiscoveryStats: (discoveryStats) => set({ discoveryStats }),
  onConnectionLogged: (e) =>
    set((s) => ({ connections: [e, ...s.connections].slice(0, CONNECTION_LOG_MAX) })),
  loadConnections: async () => {
    try {
      const connections = await api.connections.recent(CONNECTION_LOG_MAX);
      set({ connections });
    } catch (e) {
      set({ error: errorMessage(e) });
    }
  },
}));
