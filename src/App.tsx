import { useEffect } from "react";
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
import { DirectoryView } from "./views/DirectoryView";
import { AdminPage } from "./views/AdminPage";
import { useIdentityStore } from "./stores/identity";
import { useChatStore } from "./stores/chat";

export default function App() {
  const applyTheme = useUiStore((s) => s.applyTheme);
  const loadNetwork = useNetworkStore((s) => s.load);
  const loadSession = useSessionStore((s) => s.load);
  const loadIdentity = useIdentityStore((s) => s.load);
  const loadChat = useChatStore((s) => s.load);

  useEffect(() => {
    applyTheme();
    if (!isTauri()) return;
    void loadSession();
    void loadNetwork();
    void loadIdentity();
    void loadChat();
    const unsub = subscribeCoreEvents();
    return () => {
      void unsub.then((f) => f());
    };
  }, [applyTheme, loadNetwork, loadSession, loadIdentity, loadChat]);

  return (
    <HashRouter>
      <div className="h-full w-full flex flex-col p-3 gap-3">
        <div className="flex-1 min-h-0 flex gap-3">
          <NavRail />
          <main className="flex-1 min-w-0 glass rounded-[var(--radius-tile)] overflow-hidden flex">
            <ErrorBoundary>
            <Routes>
              <Route path="/" element={<Navigate to="/messages/all" replace />} />
              <Route path="/messages/:filter" element={<MessagesView />} />
              <Route path="/departments" element={<DirectoryView />} />
              <Route path="/network/devices" element={<NetworkDevicesPage />} />
              <Route path="/network/settings/*" element={<NetworkSettingsPage />} />
              <Route path="/profile" element={<ProfilePage />} />
              <Route path="/admin" element={<AdminPage />} />
              <Route path="*" element={<Navigate to="/messages/all" replace />} />
            </Routes>
            </ErrorBoundary>
          </main>
        </div>
        <NetworkStatusBar />
      </div>
    </HashRouter>
  );
}
