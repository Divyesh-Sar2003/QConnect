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
import { SettingsPage } from "./views/SettingsPage";
import { LEGACY_REDIRECTS } from "./lib/navigation";
import { ActiveEmployeesView } from "./views/ActiveEmployeesView";
import { AdminPage } from "./views/AdminPage";
import { useIdentityStore } from "./stores/identity";
import { useChatStore } from "./stores/chat";
import { useBroadcastStore } from "./stores/broadcasts";
import { BroadcastsView } from "./views/BroadcastsView";
import { NotificationsView } from "./views/NotificationsView";
import { FilesView } from "./views/FilesView";
import { useNotificationStore } from "./stores/notifications";
import { StartupScreen } from "./views/StartupScreen";
import { WifiOff } from "lucide-react";
import { AppContextMenu } from "./components/layout/AppContextMenu";
import { SettingsLockGate } from "./components/layout/SettingsLockGate";
import { APP_TITLE, IS_ADMIN_APP } from "./lib/flavor";
import { SignUp } from "./components/onboarding/SignUp";
import { NotificationBridge } from "./components/layout/NotificationBridge";
import { AppBadge } from "./components/layout/AppBadge";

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
    document.title = APP_TITLE;
  }, [applyTheme]);
  return (
    <>
      {ready ? <MainApp /> : <StartupScreen onReady={() => setReady(true)} />}
      {/* The right-click menu of the application, on every screen (a message has its own). */}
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
  const identity = useIdentityStore((s) => s.status);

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

  // The employee application before it is registered: the sign-up screen and
  // nothing else. The Admin application keeps its own first-run screens.
  if (!IS_ADMIN_APP && isTauri()) {
    // Not known yet whether this computer is registered: neither screen, for the
    // moment it takes to ask, rather than a glimpse of the wrong one.
    if (identity == null) return <div className="brand-screen h-full w-full" />;
    if (identity.state !== "enrolled") return <SignUp />;
  }

  return (
    <HashRouter>
      <NotificationBridge />
      <AppBadge />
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
              <Route path="/files" element={<FilesView />} />
              <Route path="/employees" element={<ActiveEmployeesView />} />
              {/* Paths of screens that no longer exist lead to what took their place. */}
              {Object.entries(LEGACY_REDIRECTS).map(([from, to]) => (
                <Route key={from} path={from} element={<Navigate to={to} replace />} />
              ))}
              {/* Network configuration and administration: the Admin application only. */}
              {IS_ADMIN_APP && (
              <>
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
              <Route path="/admin" element={<AdminPage />} />
              </>
              )}
              <Route path="/profile" element={<ProfilePage />} />
              <Route path="/settings" element={<SettingsPage />} />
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
