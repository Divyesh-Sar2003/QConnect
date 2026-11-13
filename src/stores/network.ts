import { create } from "zustand";
import { api, errorMessage, isConfigIssues } from "../lib/ipc";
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

export const useNetworkStore = create<NetworkState>((set) => ({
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
      const [interfaces, status, config, devices, discoveryStats] = await Promise.all([
        api.network.listInterfaces(),
        api.network.status(),
        api.config.get(),
        api.devices.list(),
        api.discovery.stats(),
      ]);
      set({ interfaces, status, config, devices, discoveryStats, loading: false });
    } catch (e) {
      set({ loading: false, error: errorMessage(e) });
    }
  },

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
