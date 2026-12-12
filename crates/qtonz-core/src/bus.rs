//! Event bus: services publish `CoreEvent`s; the Tauri shell forwards them to the
//! WebView as `core://event`, the CLI prints them.

use crate::api::devices::DiscoveredDevice;
use crate::api::identity::{ConnectedPeer, IdentityStatus, PendingEnrollment};
use crate::api::network::NetworkStatus;
use crate::config::AppConfig;
use qtonz_net::discovery::DiscoveryStats;
use qtonz_net::ifaces::IfaceChange;
use qtonz_store::repo::peers::ConnectionLogEntry;
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;
use ts_rs::TS;

#[derive(Clone, Debug, Serialize, Deserialize, TS)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
#[ts(export)]
pub enum CoreEvent {
    InterfacesChanged(IfaceChange),
    NetworkStatus(NetworkStatus),
    ConfigChanged(AppConfig),
    /// One device was heard from (or forgotten); carries the full current list.
    DevicesChanged(Vec<DiscoveredDevice>),
    DiscoveryStats(DiscoveryStats),
    /// A connection attempt (inbound or outbound) was recorded.
    ConnectionLogged(ConnectionLogEntry),
    /// Enrollment state, organization membership or document versions changed.
    IdentityChanged(IdentityStatus),
    /// Pending enrollment requests on this (administrator) device changed.
    EnrollmentsChanged(Vec<PendingEnrollment>),
    /// The set of authenticated, connected peers changed.
    PeersChanged(Vec<ConnectedPeer>),
    /// The directory (employees/devices) changed.
    DirectoryChanged,
    /// Messages, reactions, read state or delivery state of a conversation changed.
    /// An empty `conversation_id` means "everything" (after a restore).
    MessagesChanged {
        conversation_id: String,
        /// Messages that arrived from other devices in this change.
        new_messages: u32,
    },
    /// Somebody started or stopped typing in a conversation (never stored).
    Typing {
        conversation_id: String,
        employee_id: String,
        typing: bool,
    },
    /// Downloads in progress changed (started, progressed, finished).
    TransfersChanged(Vec<crate::api::messaging::TransferView>),
    /// This device's own presence changed (chosen by the user, or idle detection).
    PresenceChanged(crate::api::messaging::OwnPresence),
    /// The settings lock opened, closed, or a wrong password was entered.
    SettingsLock(crate::lock::SettingsLockStatus),
    /// The notifications of this device changed (a reaction arrived, some were read).
    NotificationsChanged {
        /// Unread, as the bell shows it.
        unread: u32,
        /// Created by this change; 0 when notifications were only read.
        new: u32,
        /// Whether a sound is due for it (the preference is on, not Do not disturb).
        sound: bool,
    },
    /// News about a file for the desktop shell to announce (`docs/11` §6): a
    /// transfer finished or failed on this device, or the other person of a direct
    /// conversation declined a file. Already filtered by the user's preferences.
    FileNotice(crate::api::messaging::NotificationContent),
}

#[derive(Clone)]
pub struct EventBus {
    tx: broadcast::Sender<CoreEvent>,
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new()
    }
}

impl EventBus {
    pub fn new() -> Self {
        let (tx, _) = broadcast::channel(512);
        Self { tx }
    }
    pub fn emit(&self, ev: CoreEvent) {
        // No subscribers is not an error.
        let _ = self.tx.send(ev);
    }
    pub fn subscribe(&self) -> broadcast::Receiver<CoreEvent> {
        self.tx.subscribe()
    }
}
