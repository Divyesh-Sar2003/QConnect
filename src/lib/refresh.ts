/**
 * "Refresh" of the right-click menu (enhancement F1).
 *
 * Asks the Rust core again for everything the screens show. The page itself is not
 * reloaded and no component is remounted, so what the user is in the middle of — a
 * half-typed message, an open form, the scroll position — stays as it is.
 */
import { useBroadcastStore } from "../stores/broadcasts";
import { useChatStore } from "../stores/chat";
import { useIdentityStore } from "../stores/identity";
import { isOpen, useLockStore } from "../stores/lock";
import { useNetworkStore } from "../stores/network";
import { useNotificationStore } from "../stores/notifications";
import { useSessionStore } from "../stores/session";
import { useUiStore } from "../stores/ui";
import { isTauri } from "./ipc";
import { IS_ADMIN_APP } from "./flavor";

let running: Promise<void> | null = null;

/** Reload the data of the application's screens. Calls made while one is running join it. */
export function refreshApp(): Promise<void> {
  if (!isTauri()) return Promise.resolve();
  running ??= (async () => {
    try {
      const chat = useChatStore.getState();
      const active = chat.activeId;
      // Each store reports its own failure; one failing must not stop the others.
      await Promise.allSettled([
        useSessionStore.getState().load(),
        // The lock first: what the network store may ask for depends on it.
        useLockStore
          .getState()
          .load()
          .then(() =>
            Promise.allSettled([
              useNetworkStore.getState().load(),
              IS_ADMIN_APP && isOpen(useLockStore.getState().status)
                ? useNetworkStore.getState().loadConnections()
                : Promise.resolve(),
            ]),
          ),
        useIdentityStore.getState().load(),
        chat.load(),
        active ? chat.refresh(active) : Promise.resolve(),
        chat.loadStarred(),
        useBroadcastStore.getState().load(),
        useNotificationStore.getState().load(),
      ]);
      // Screens that fetch for themselves watch this number.
      useUiStore.getState().bumpRefresh();
    } finally {
      running = null;
    }
  })();
  return running;
}
