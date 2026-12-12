import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { CoreEvent } from "./types";
import { useNetworkStore } from "../stores/network";
import { useIdentityStore } from "../stores/identity";
import { useChatStore } from "../stores/chat";
import { useBroadcastStore } from "../stores/broadcasts";
import { useNotificationStore } from "../stores/notifications";
import { useLockStore } from "../stores/lock";

export const CORE_EVENT = "core://event";

/** Subscribe to the Rust core's event bus and dispatch into stores. */
export async function subscribeCoreEvents(): Promise<UnlistenFn> {
  return listen<CoreEvent>(CORE_EVENT, ({ payload }) => {
    const net = useNetworkStore.getState();
    const id = useIdentityStore.getState();
    const chat = useChatStore.getState();
    switch (payload.type) {
      case "interfaces_changed":
        net.onInterfacesChanged(payload.data);
        break;
      case "network_status":
        net.onStatus(payload.data);
        break;
      case "config_changed":
        net.onConfig(payload.data);
        // The bell follows the reaction-notification preference.
        void useNotificationStore.getState().load();
        // Automatic clearing may have been switched on: the list is looked at again.
        void useBroadcastStore.getState().load();
        break;
      case "settings_lock":
        useLockStore.getState().onStatus(payload.data);
        break;
      case "notifications_changed":
        useNotificationStore.getState().onChanged(payload.data);
        break;
      case "devices_changed":
        net.onDevices(payload.data);
        break;
      case "discovery_stats":
        net.onDiscoveryStats(payload.data);
        break;
      case "connection_logged":
        net.onConnectionLogged(payload.data);
        break;
      case "identity_changed":
        // Enrolling or leaving changes which conversations exist.
        if (id.status?.state !== payload.data.state) {
          void chat.load();
          void useBroadcastStore.getState().load();
          void useNotificationStore.getState().load();
        }
        id.onStatus(payload.data);
        break;
      case "enrollments_changed":
        id.onPending(payload.data);
        break;
      case "peers_changed":
        id.onPeers(payload.data);
        break;
      case "directory_changed":
        void id.loadDirectory();
        break;
      case "messages_changed":
        chat.onMessagesChanged(payload.data.conversation_id);
        useBroadcastStore.getState().onMessagesChanged(payload.data.conversation_id);
        break;
      case "typing":
        chat.onTyping(payload.data.conversation_id, payload.data.employee_id, payload.data.typing);
        break;
      case "presence_changed":
        chat.onPresence(payload.data);
        break;
      case "transfers_changed":
        chat.onTransfers(payload.data);
        break;
    }
  });
}
