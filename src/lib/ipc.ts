import { invoke } from "@tauri-apps/api/core";
import type * as T from "./types";
import { IS_ADMIN_APP } from "./flavor";
import type {
  AppConfig,
  AppInfo,
  BroadcastTestResult,
  ConfigIssue,
  ConnectionLogEntry,
  DiscoveredDevice,
  DiscoveryStats,
  FirewallGuidance,
  LoopbackTestResult,
  ManualPeer,
  NetInterface,
  NetworkStatus,
  PeerTestResult,
  PortSelfTest,
} from "./types";

/** True when running inside the Tauri shell (false in a plain browser tab). */
export function isTauri(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

export class NotInTauriError extends Error {
  constructor() {
    super("QTONZ CONNECT must run inside the desktop application (Tauri). Start it with `npm run tauri dev`.");
    this.name = "NotInTauriError";
  }
}

function call<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  if (!isTauri()) return Promise.reject(new NotInTauriError());
  return invoke<T>(cmd, args);
}

/**
 * Typed wrappers — one per Tauri command (`area_verb`).
 *
 * The groups written as `IS_ADMIN_APP ? {…} : absent` belong to the Admin application.
 * The employee application has neither the screens that call them nor the commands
 * behind them, and the build leaves these wrappers out of its files.
 */
/** Stands in for a group that this application does not have. Never called. */
const absent = undefined as never;

export const api = {
  appInfo: () => call<AppInfo>("app_info"),
  /** Profile: installation details and device identity, both read-only (module F6). */
  installationInfo: () => call<T.InstallationInfo>("installation_info"),
  deviceIdentity: () => call<T.DeviceIdentityInfo>("device_identity"),

  /** Self-update from an internal server; `supported` is false in ordinary builds. */
  update: {
    check: () =>
      call<{ supported: boolean; current: string; available: string | null; notes: string | null }>("update_check"),
    install: () => call<void>("update_install"),
  },

  network: {
    listInterfaces: !IS_ADMIN_APP ? absent : () => call<NetInterface[]>("network_list_interfaces"),
    refreshInterfaces: !IS_ADMIN_APP ? absent : () => call<NetInterface[]>("network_refresh_interfaces"),
    status: () => call<NetworkStatus>("network_status"),
    firewallGuidance: !IS_ADMIN_APP ? absent : () => call<FirewallGuidance>("platform_firewall_guidance"),
  },

  devices: IS_ADMIN_APP
    ? {
    list: () => call<DiscoveredDevice[]>("devices_list"),
    forget: (deviceId: string) => call<boolean>("devices_forget", { deviceId }),
      }
    : absent,

  discovery: IS_ADMIN_APP
    ? {
    /** Send a probe round now; resolves to the number of packets sent. */
    refresh: () => call<number>("discovery_refresh"),
    stats: () => call<DiscoveryStats>("discovery_stats"),
    loopbackTest: () => call<LoopbackTestResult>("diag_loopback"),
    broadcastTest: () => call<BroadcastTestResult>("diag_broadcast"),
    portTest: () => call<PortSelfTest>("diag_ports"),
      }
    : absent,

  peers: IS_ADMIN_APP
    ? {
    /** DNS → TCP → QCP HELLO → UDP probe against one manual peer entry. */
    test: (peer: ManualPeer) => call<PeerTestResult>("peers_test", { peer }),
      }
    : absent,

  connections: IS_ADMIN_APP
    ? {
    recent: (limit = 200) => call<ConnectionLogEntry[]>("connections_recent", { limit }),
      }
    : absent,

  identity: {
    status: () => call<T.IdentityStatus>("identity_status"),
    reset: !IS_ADMIN_APP ? absent : () => call<void>("identity_reset"),
    createOrg: !IS_ADMIN_APP ? absent : (req: T.CreateOrgRequest) => call<T.CreateOrgResult>("org_create", { req }),
    exportOrgKey: !IS_ADMIN_APP ? absent : (passphrase: string, path: string | null = null) =>
      call<string>("org_export_key", { passphrase, path }),
    /** The join form with a pairing code: the Admin application. Employees sign up. */
    enrollStart: !IS_ADMIN_APP ? absent : (req: T.JoinRequest) => call<void>("enroll_start", { req }),
    enrollCancel: !IS_ADMIN_APP ? absent : () => call<void>("enroll_cancel"),
    /** Name and designation, once. Rejects with the reason when they cannot be used. */
    signupStart: (req: T.SignupRequest) => call<void>("signup_start", { req }),
    signupCancel: () => call<void>("signup_cancel"),
    /** What is waiting to be registered, or `null`. */
    signupProfile: () => call<T.SignupRequest | null>("signup_profile"),
    /** Change your own display name (module F7). Rejects with the reason when it is refused. */
    changeDisplayName: (name: string) => call<void>("identity_change_display_name", { name }),
    connectedPeers: () => call<T.ConnectedPeer[]>("peers_connected"),
    directory: () => call<T.DirectoryView>("directory_view"),
    /** Every active employee with live presence, last seen and devices. */
    employees: () => call<T.EmployeeStatus[]>("employees_active"),
  },

  admin: IS_ADMIN_APP
    ? {
    pending: () => call<T.PendingEnrollment[]>("admin_pending"),
    approve: (requestId: string, req: T.AuthorizationRequest) =>
      call<T.AuthorizationSummary>("admin_approve", { requestId, req }),
    reject: (requestId: string, reason: string) => call<void>("admin_reject", { requestId, reason }),
    revokeDevice: (deviceId: string, reason: string) => call<void>("admin_revoke_device", { deviceId, reason }),
    blockDevice: (deviceId: string, blocked: boolean) => call<void>("admin_block_device", { deviceId, blocked }),
    setEmployeeStatus: (employeeId: string, active: boolean) =>
      call<void>("admin_set_employee_status", { employeeId, active }),
    createPreauth: (rec: T.EmployeeRecord, validDays: number) =>
      call<T.PreAuthResult>("admin_create_preauth", { rec, validDays }),
    setAcceptEnrollment: (accept: boolean) => call<void>("admin_set_accept_enrollment", { accept }),
    /** Register new employees without an administrator confirming each one. */
    setAutoRegister: (on: boolean) => call<void>("admin_set_auto_register", { on }),
    propagation: () => call<T.PropagationView>("propagation_view"),
    upsertEmployee: (rec: T.EmployeeRecord) => call<void>("admin_upsert_employee", { rec }),
    upsertDepartment: (rec: T.DepartmentRecord) => call<void>("admin_upsert_department", { rec }),
    /** Only a department nobody belongs to can be removed. */
    removeDepartment: (departmentId: string) => call<void>("admin_remove_department", { departmentId }),
    /** Grant or withdraw the permission to create department channels. */
    setChannelCreator: (employeeId: string, allowed: boolean) =>
      call<void>("admin_set_channel_creator", { employeeId, allowed }),
    /** Display-name changes this device has received, newest first. */
    nameChanges: (limit = 200) => call<T.NameChangeView[]>("admin_name_changes", { limit }),
    /** Make this administrator device the one that allocates employee IDs. */
    takeRegistrationAuthority: () => call<void>("admin_take_registration_authority"),
    policy: () => call<T.PolicyBundle>("policy_current"),
    /** Set or replace the settings password; resolves to the new policy version. */
    setSettingsPassword: (password: string) => call<number>("admin_set_settings_password", { password }),
    /** Signs and publishes; resolves to the new version. */
    publishPolicy: (bundle: T.PolicyBundle) => call<number>("admin_publish_policy", { bundle }),
    /** Read a connected device's security log. That device records the read. */
    pullAudit: (deviceId: string, limit = 200) => call<T.AuditRow[]>("admin_pull_audit", { deviceId, limit }),
    importOrgKey: (req: T.ImportOrgKeyRequest) => call<void>("org_import_key", { req }),
    /** Writes the diagnostics report; resolves to its path. */
    diagnosticsExport: () => call<string>("diagnostics_export"),
    audit: (category: string | null = null, limit = 200) => call<T.AuditRow[]>("audit_recent", { category, limit }),
      }
    : absent,

  conversations: {
    list: () => call<T.ConversationView[]>("conversations_list"),
    /** Open (or create) the direct conversation with an employee; resolves to its id. */
    openDm: (employeeId: string) => call<string>("conversations_open_dm", { employeeId }),
    markRead: (conversationId: string) => call<void>("conversations_mark_read", { conversationId }),
    /** Mark as unread, or take the mark away. This computer only: nobody is told. */
    markUnread: (conversationId: string, unread: boolean) =>
      call<void>("conversations_mark_unread", { conversationId, unread }),
    /** Delete the chat from this computer only. It returns when a new message arrives. */
    delete: (conversationId: string) => call<void>("conversations_delete", { conversationId }),
    /** Mute / pin apply to this device only. */
    setMuted: (conversationId: string, muted: boolean) =>
      call<void>("conversations_set_muted", { conversationId, muted }),
    setPinned: (conversationId: string, pinned: boolean) =>
      call<void>("conversations_set_pinned", { conversationId, pinned }),
    /** Typing indicator: reaches connected members only, never stored. */
    setTyping: (conversationId: string, typing: boolean) => call<void>("typing_set", { conversationId, typing }),
  },

  files: {
    /** Send a file from this computer; resolves to the message id. */
    send: (conversationId: string, path: string, caption = "") =>
      call<string>("files_send", { conversationId, path, caption }),
    /**
     * Accept a file: start fetching it. Also continues a paused or interrupted
     * transfer and tries a failed one again. Progress arrives as `transfers_changed`.
     */
    download: (messageId: string, attachmentId: string) => call<void>("files_download", { messageId, attachmentId }),
    /** Decline on this computer; the sender is told. It can still be accepted later. */
    decline: (messageId: string, attachmentId: string) => call<void>("files_decline", { messageId, attachmentId }),
    /** Pause a running transfer; what has arrived is kept. */
    pause: (attachmentId: string) => call<void>("files_pause", { attachmentId }),
    /**
     * Cancel and discard what has arrived. `messageId` names the message for a
     * transfer that is not running (paused, interrupted, failed).
     */
    cancel: (attachmentId: string, messageId: string | null = null) =>
      call<void>("files_cancel", { attachmentId, messageId }),
    /** Every file received on this computer, the most recently downloaded first. */
    received: () => call<T.ReceivedFileView[]>("files_received"),
    receivedDir: () => call<T.ReceivedDirInfo>("files_received_dir"),
    openReceivedFolder: () => call<void>("files_open_received_folder"),
    /** "Download again": put the copy back into Received Files. */
    restoreReceived: (messageId: string, attachmentId: string) =>
      call<void>("files_restore_received", { messageId, attachmentId }),
    transfers: () => call<T.TransferView[]>("files_transfers"),
    /** Rejects for programs and scripts: those are only shown in their folder. */
    open: (messageId: string, attachmentId: string) => call<void>("files_open", { messageId, attachmentId }),
    reveal: (messageId: string, attachmentId: string) => call<void>("files_reveal", { messageId, attachmentId }),
    list: (conversationId: string) => call<T.AttachmentRow[]>("files_list", { conversationId }),
  },

  groups: {
    /** Resolves to the new group's conversation id. */
    create: (req: T.CreateGroupRequest) => call<string>("groups_create", { req }),
    info: (conversationId: string) => call<T.GroupInfo>("groups_info", { conversationId }),
    /**
     * Group administrators; for a channel its creator or a holder of the permission to
     * create channels (no permissions there). Pass only what changes.
     */
    update: (
      conversationId: string,
      change: { name?: string; description?: string; permissions?: T.GroupPermissionsView },
    ) =>
      call<void>("groups_update", {
        conversationId,
        name: change.name ?? null,
        description: change.description ?? null,
        permissions: change.permissions ?? null,
      }),
    /**
     * Set the picture of a group or channel from an image file on this computer, or
     * remove it with `null`. The same people as for the name.
     */
    setPicture: (conversationId: string, path: string | null) =>
      call<void>("groups_set_picture", { conversationId, path }),
    addMember: (conversationId: string, employeeId: string) =>
      call<void>("groups_add_member", { conversationId, employeeId }),
    /** Remove someone, or leave by passing your own employee id. */
    removeMember: (conversationId: string, employeeId: string) =>
      call<void>("groups_remove_member", { conversationId, employeeId }),
    setAdmin: (conversationId: string, employeeId: string, admin: boolean) =>
      call<void>("groups_set_admin", { conversationId, employeeId, admin }),
    notices: (conversationId: string) => call<T.GroupNotice[]>("groups_notices", { conversationId }),
  },

  presence: {
    get: () => call<T.OwnPresence>("presence_get"),
    set: (presence: T.PresenceName) => call<T.OwnPresence>("presence_set", { presence }),
  },

  messages: {
    list: (conversationId: string, beforeLamport: number | null = null, limit = 100) =>
      call<T.MessageRow[]>("messages_list", { conversationId, beforeLamport, limit }),
    /** Resolves to the new message id. Offline recipients get it when they connect. */
    send: (conversationId: string, text: string, replyTo: string | null = null, mentions: string[] = []) =>
      call<string>("messages_send", { conversationId, text, replyTo, mentions }),
    edit: (conversationId: string, messageId: string, text: string) =>
      call<void>("messages_edit", { conversationId, messageId, text }),
    /** Every text the message has had, oldest first; empty if it was never edited. */
    history: (messageId: string) => call<T.MessageRevision[]>("messages_history", { messageId }),
    /** Delete for everyone: the author, or in a group one of its administrators. */
    delete: (conversationId: string, messageId: string) =>
      call<void>("messages_delete", { conversationId, messageId }),
    /** Delete for me: hidden on this computer only; nothing is sent. */
    deleteForMe: (messageId: string) => call<void>("messages_delete_for_me", { messageId }),
    /** `null` if the message has not been deleted for everyone. */
    deletionStatus: (messageId: string) => call<T.DeletionStatus | null>("messages_deletion_status", { messageId }),
    react: (conversationId: string, messageId: string, emoji: string, remove = false) =>
      call<void>("messages_react", { conversationId, messageId, emoji, remove }),
    /** A new message in each target, marked as forwarded. Files not on this computer are left out. */
    forward: (messageId: string, targets: string[]) =>
      call<T.ForwardOutcome>("messages_forward", { messageId, targets }),
    /** Show the conversation as unread from this message on. This computer only. */
    markUnread: (messageId: string) => call<void>("messages_mark_unread", { messageId }),
    /** Minutes a message stays editable by the organization policy; 0: no limit. */
    editWindow: () => call<number>("messages_edit_window"),
    search: (query: string, conversationId: string | null = null, limit = 50) =>
      call<T.SearchHit[]>("messages_search", { query, conversationId, limit }),
  },

  /** Notes to Self: a conversation with nobody else in it. */
  notes: {
    /** Open (or create) it; resolves to its conversation id. */
    open: () => call<string>("notes_open"),
  },

  /** Saved Messages: kept on this computer, never sent to anyone. */
  saved: {
    list: () => call<T.SavedRow[]>("saved_list"),
    add: (messageId: string) => call<void>("saved_add", { messageId }),
    remove: (messageId: string) => call<void>("saved_remove", { messageId }),
  },

  startup: {
    /** Answered before the core runs; every other call needs the core. */
    status: () => call<T.StartupSnapshot>("startup_status"),
    quit: () => call<void>("startup_quit"),
  },

  notifications: {
    /** Newest first. */
    list: () => call<T.NotificationView[]>("notifications_list"),
    unread: () => call<number>("notifications_unread"),
    /** One notification, or all of them with `null`. */
    markRead: (id: number | null) => call<void>("notifications_mark_read", { id }),
  },

  channels: {
    /** Resolves to the id of the new channel. Refused without the channel permission. */
    create: (req: T.CreateChannelRequest) => call<string>("channels_create", { req }),
    canCreate: () => call<boolean>("channels_can_create"),
  },

  broadcasts: {
    /** Sent and received, newest first. */
    list: () => call<T.BroadcastView[]>("broadcasts_list"),
    /**
     * To everyone, to departments or to chosen people; resolves to the id of the
     * broadcast. The recipients are fixed when it is sent.
     */
    send: (req: T.SendBroadcastRequest) => call<string>("broadcasts_send", { req }),
    status: (conversationId: string) => call<T.BroadcastStatus>("broadcasts_status", { conversationId }),
    /** Remove one broadcast from this computer's list. Nothing is sent; it does not come back. */
    remove: (conversationId: string) => call<void>("broadcasts_remove", { conversationId }),
    /** Remove every broadcast from this computer's list; resolves to how many were removed. */
    clear: () => call<number>("broadcasts_clear"),
  },

  storage: {
    syncStatus: () => call<T.SyncStatus>("sync_status"),
    backups: () => call<T.BackupInfo[]>("backup_list"),
    backupNow: () => call<T.BackupInfo>("backup_now"),
    restore: (path: string) => call<void>("backup_restore", { path }),
  },

  config: {
    get: () => call<AppConfig>("config_get"),
    /** Rejects with `ConfigIssue[]` when validation fails. */
    update: (config: AppConfig) => call<AppConfig>("config_update", { config }),
    validate: (config: AppConfig) => call<ConfigIssue[]>("config_validate", { config }),
  },

  /** Module F2: the administrator session that opens Network Settings and Network Devices. */
  lock: {
    status: () => call<T.SettingsLockStatus>("settings_lock_status"),
    /** Rejects with a message on a wrong password or during a waiting time. */
    unlock: !IS_ADMIN_APP ? absent : (password: string) => call<T.SettingsLockStatus>("settings_unlock", { password }),
    lockNow: !IS_ADMIN_APP ? absent : () => call<T.SettingsLockStatus>("settings_lock_now"),
    /** Activity on a guarded screen: renews an open session, never opens one. */
    touch: !IS_ADMIN_APP ? absent : () => call<T.SettingsLockStatus>("settings_lock_touch"),
  },
};

export function isConfigIssues(e: unknown): e is ConfigIssue[] {
  return Array.isArray(e) && e.every((i) => i && typeof i.field === "string" && typeof i.message === "string");
}

export function errorMessage(e: unknown): string {
  if (e instanceof Error) return e.message;
  if (typeof e === "string") return e;
  if (isConfigIssues(e)) return e.map((i) => `${i.field}: ${i.message}`).join("; ");
  try {
    return JSON.stringify(e);
  } catch {
    return String(e);
  }
}
