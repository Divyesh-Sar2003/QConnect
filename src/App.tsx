import { useEffect, useState } from "react";
import { HashRouter, Navigate, Route, Routes } from "react-router";
import { NavRail } from "./components/layout/NavRail";
import { ErrorBoundary } from "./components/layout/ErrorBoundary";
import { NetworkStatusBar } from "./components/layout/NetworkStatusBar";
import { useNetworkStore } from "./stores/network";
import { useSessionStore } from "./stores/session";
import { useUiStore } from "./stores/ui";
import { subscribeCoreEvents } from "./lib/events";
import { isTauri } from "./lib/ipc";
import { MessagesView } from "./views/MessagesView";
import { NetworkDevicesPage } from "./views/NetworkDevicesPage";
import { NetworkSettingsPage } from "./views/NetworkSettingsPage";
import { ProfilePage } from "./views/ProfilePage";
import { ActiveEmployeesView } from "./views/ActiveEmployeesView";
import { AdminPage } from "./views/AdminPage";
import { useIdentityStore } from "./stores/identity";
import { useChatStore } from "./stores/chat";
import { useBroadcastStore } from "./stores/broadcasts";
import { BroadcastsView } from "./views/BroadcastsView";
import { NotificationsView } from "./views/NotificationsView";
import { useNotificationStore } from "./stores/notifications";
import { StartupScreen } from "./views/StartupScreen";
import { WifiOff } from "lucide-react";
import { AppContextMenu } from "./components/layout/AppContextMenu";
import { SettingsLockGate } from "./components/layout/SettingsLockGate";

/**
 * The startup screen first, the application once the core is running. Nothing of the
 * application is mounted before that, because everything it does asks the core.
 */
export default function App() {
  const applyTheme = useUiStore((s) => s.applyTheme);
  // Outside the desktop shell there is no core to wait for.
  const [ready, setReady] = useState(() => !isTauri());
  useEffect(() => {
    applyTheme();
  }, [applyTheme]);
  return (
    <>
      {ready ? <MainApp /> : <StartupScreen onReady={() => setReady(true)} />}
      {/* The only right-click menu of the application, on every screen. */}
      <AppContextMenu ready={ready} />
    </>
  );
}

function MainApp() {
  const applyTheme = useUiStore((s) => s.applyTheme);
  const offline = useNetworkStore((s) => s.status != null && !s.status.lan_connected);
  const loadNetwork = useNetworkStore((s) => s.load);
  const loadSession = useSessionStore((s) => s.load);
  const loadIdentity = useIdentityStore((s) => s.load);
  const loadChat = useChatStore((s) => s.load);
  const loadBroadcasts = useBroadcastStore((s) => s.load);
  const loadNotifications = useNotificationStore((s) => s.load);

  useEffect(() => {
    applyTheme();
    if (!isTauri()) return;
    void loadSession();
    void loadNetwork();
    void loadIdentity();
    void loadChat();
    void loadBroadcasts();
    void loadNotifications();
    const unsub = subscribeCoreEvents();
    return () => {
      void unsub.then((f) => f());
    };
  }, [applyTheme, loadNetwork, loadSession, loadIdentity, loadChat, loadBroadcasts, loadNotifications]);

  return (
    <HashRouter>
      <div className="h-full w-full flex flex-col p-3 gap-3">
        <div className="flex-1 min-h-0 flex gap-3">
          <NavRail />
          <main className="flex-1 min-w-0 glass rounded-[var(--radius-tile)] overflow-hidden flex flex-col">
            {offline && (
              <div
                role="status"
                data-testid="offline-banner"
                className="shrink-0 flex items-center gap-2 px-5 py-2 text-[12.5px] bg-warning/12 text-warning border-b border-warning/25"
              >
                <WifiOff size={14} className="shrink-0" />
                <span>
                  Offline: no network connection. You are working with the conversations stored on this computer; what
                  you write is sent when the network is back.
                </span>
              </div>
            )}
            <div className="flex-1 min-h-0 flex">
            <ErrorBoundary>
            <Routes>
              <Route path="/" element={<Navigate to="/messages/all" replace />} />
              <Route path="/messages/:filter" element={<MessagesView />} />
              <Route path="/broadcasts" element={<BroadcastsView />} />
              <Route path="/notifications" element={<NotificationsView />} />
              <Route path="/employees" element={<ActiveEmployeesView />} />
              <Route path="/departments" element={<Navigate to="/employees" replace />} />
              <Route
                path="/network/devices"
                element={
                  <SettingsLockGate title="Network Devices">
                    <NetworkDevicesPage />
                  </SettingsLockGate>
                }
              />
              <Route
                path="/network/settings/*"
                element={
                  <SettingsLockGate title="Network Settings">
                    <NetworkSettingsPage />
                  </SettingsLockGate>
                }
              />
              <Route path="/profile" element={<ProfilePage />} />
              <Route path="/admin" element={<AdminPage />} />
              <Route path="*" element={<Navigate to="/messages/all" replace />} />
            </Routes>
            </ErrorBoundary>
            </div>
          </main>
        </div>
        <NetworkStatusBar />
      </div>
    </HashRouter>
  );
}
