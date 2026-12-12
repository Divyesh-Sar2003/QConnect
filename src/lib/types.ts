/**
 * TypeScript mirrors of the Rust DTOs exposed over Tauri IPC.
 *
 * Source of truth: the `#[derive(TS)]` structs in `crates/qtonz-net` and
 * `crates/qtonz-core`. `npm run gen-types` regenerates `src/lib/bindings/` from Rust
 * via ts-rs so this file can be cross-checked; keep them in sync when adding fields.
 */

export type IfaceKind = "ethernet" | "wifi" | "virtual" | "loopback" | "other";

export interface NetInterface {
  index: number;
  name: string;
  friendly_name: string;
  kind: IfaceKind;
  mac: string | null;
  ipv4: string | null;
  prefix_len: number | null;
  netmask: string | null;
  broadcast: string | null;
  gateway: string | null;
  is_up: boolean;
  is_default: boolean;
  eligible: boolean;
  ineligible_reason: string | null;
}

export interface IfaceChange {
  added: NetInterface[];
  removed: NetInterface[];
  changed: NetInterface[];
  all: NetInterface[];
}

export type InterfaceMode = "auto" | "manual";

export interface InterfaceSelection {
  mode: InterfaceMode;
  include_virtual: boolean;
  disabled: string[];
  enabled: string[];
}

export interface BroadcastTarget {
  label: string;
  network: string;
  broadcast: string;
  enabled: boolean;
}

export interface ManualPeer {
  label: string;
  host: string;
  msg_port: number;
  file_port: number;
  /** UDP port the peer listens on for discovery; null = same as ours. */
  discovery_port: number | null;
  enabled: boolean;
}

export interface DiscoveryConfig {
  auto_discovery: boolean;
  udp_broadcast: boolean;
  reply_to_announce: boolean;
  manual_discovery: boolean;
  relay_enabled: boolean;
  discovery_port: number;
  messaging_port: number;
  file_port: number;
  interval_secs: number;
  interfaces: InterfaceSelection;
  broadcast_targets: BroadcastTarget[];
  manual_peers: ManualPeer[];
}

export interface ConfigIssue {
  field: string;
  message: string;
}

export type Theme = "system" | "light" | "dark";

export interface UiConfig {
  theme: Theme;
  start_minimized: boolean;
  launch_at_login: boolean;
  notifications_enabled: boolean;
  /** A short sound when a reaction notification arrives. */
  notification_sound: boolean;
  /** Bell count and desktop notification when someone reacts to my message. */
  reaction_notifications: boolean;
  /** Popups per kind of conversation, and for files. */
  notify_direct: boolean;
  notify_groups: boolean;
  notify_channels: boolean;
  notify_broadcasts: boolean;
  notify_files: boolean;
  /**
   * Accept pictures without asking, up to the size the organization allows and
   * never a program. Off unless the user switches it on.
   */
  auto_accept_images: boolean;
  /** Folder the user chose for received files; empty: Documents/Received Files. */
  download_dir: string;
  /**
   * Remove a broadcast from this computer once it has been here for more than
   * twelve hours and has been read. Off unless the user switches it on.
   */
  broadcast_auto_clear: boolean;
}

export interface LoggingConfig {
  level: string;
  keep_days: number;
}

export interface AppConfig {
  schema_version: number;
  device_name: string;
  ui: UiConfig;
  discovery: DiscoveryConfig;
  logging: LoggingConfig;
  admin: { accept_enrollment: boolean };
}

export interface ListenPorts {
  discovery: number;
  messaging: number;
  file: number;
}

export interface NetworkStatus {
  lan_connected: boolean;
  interfaces_total: number;
  interfaces_eligible: number;
  primary_ip: string | null;
  primary_interface: string | null;
  ports: ListenPorts;
  discovery_active: boolean;
  listener_bound: boolean;
  devices_online: number;
  devices_known: number;
  peers_online: number;
  pending_messages: number;
  active_transfers: number;
  uptime_secs: number;
  /** Cut down for a locked device: no addresses, interface names, ports or device counts. */
  restricted: boolean;
}

/** Module F2: what the page needs to draw the settings lock. Nothing secret. */
export interface SettingsLockStatus {
  /** False on a device that is not enrolled: nothing is locked there. */
  required: boolean;
  password_set: boolean;
  unlocked: boolean;
  seconds_left: number;
  lock_minutes: number;
  failed_attempts: number;
  /** Seconds until another password may be tried (0 = now). */
  retry_after_secs: number;
  /** This device holds the organization key and can set the password. */
  is_admin_device: boolean;
}

export interface AppInfo {
  app_version: string;
  protocol_version: number;
  os: string;
  arch: string;
  hostname: string;
  device_name: string;
  device_id: string;
  fingerprint: string;
  data_dir: string;
  config_path: string;
  logs_dir: string;
  db_path: string;
  enrollment_state: string;
}

export type PacketKind = "announce" | "probe" | "reply" | "relay";
export type DeviceTrust = "unauthorized" | "trusted" | "revoked";

export interface DeviceAddress {
  ip: string;
  msg_port: number;
  file_port: number;
  source: string;
  last_seen_ms: number;
}

export interface DiscoveredDevice {
  device_id: string;
  fingerprint: string;
  display_name: string;
  employee_id: string | null;
  org_id: string | null;
  addresses: DeviceAddress[];
  first_seen_ms: number;
  last_seen_ms: number;
  seen_count: number;
  last_kind: PacketKind | null;
  relayed_by: string | null;
  received_on: string | null;
  proto_version: number | null;
  trust: DeviceTrust;
  online: boolean;
  /** An authenticated TLS connection to this device is open. */
  connected: boolean;
}

export interface PacketCounts {
  announce: number;
  probe: number;
  reply: number;
  relay: number;
}

export interface DropCounts {
  malformed: number;
  foreign_org: number;
  bad_signature: number;
  own_echo: number;
  duplicate: number;
  rate_limited: number;
  incompatible_version: number;
}

export interface InterfaceStat {
  name: string;
  rx: number;
  tx: number;
  last_rx_ms: number;
  last_tx_ms: number;
}

export interface TargetStat {
  label: string;
  target: string;
  kind: string;
  sent: number;
  replies: number;
  last_sent_ms: number;
  last_reply_ms: number;
}

export interface DiscoveryStats {
  running: boolean;
  port: number;
  started_ms: number;
  sent: PacketCounts;
  received: PacketCounts;
  dropped: DropCounts;
  last_tx_ms: number;
  last_rx_ms: number;
  interfaces: InterfaceStat[];
  targets: TargetStat[];
}

export interface ClaimedPeer {
  device_id: string;
  fingerprint: string;
  org_id: string;
  employee_id: string | null;
  display_name: string | null;
  app_version: string;
  protocol_version: number;
  msg_port: number;
  file_port: number;
  capabilities: string[];
  /** True only for an authorized member of our organization (pinned key + signed authorization). */
  verified: boolean;
}

/* ------------------------------ identity / admin ------------------------------ */

export interface DocumentVersions {
  directory: number;
  revocation: number;
  policy: number;
}

export interface PendingSas {
  code: string;
  admin_fingerprint: string;
  admin_addr: string;
}

export interface IdentityStatus {
  state: "none" | "pending" | "enrolled";
  is_admin: boolean;
  org_id: string | null;
  org_name: string | null;
  employee_id: string | null;
  display_name: string | null;
  department_id: string | null;
  designation: string | null;
  device_id: string;
  fingerprint: string;
  key_protection: "os_keychain" | "local_file";
  accept_enrollment: boolean;
  /** This administrator device registers new employees by itself. */
  auto_register: boolean;
  versions: DocumentVersions;
  pending_sas: PendingSas | null;
  pending_message: string | null;
}

export interface CreateOrgRequest {
  org_name: string;
  display_name: string;
  department_id: string;
  department_name: string;
  designation: string;
  export_passphrase: string;
}

export interface CreateOrgResult {
  org_id: string;
  /** The ID allocated to the creator: always the first one. */
  employee_id: string;
  export_path: string;
}

/** No employee ID: the registration authority allocates it on approval (module F5). */
export interface JoinRequest {
  display_name: string;
  admin_host: string | null;
  admin_port: number | null;
  token: string | null;
  designation?: string | null;
}

/** The sign-up screen: asked once, sent until the administrator's computer answers. */
export interface SignupRequest {
  display_name: string;
  designation: string;
  admin_host: string | null;
  admin_port: number | null;
  token: string | null;
}

export interface EnrollmentRow {
  request_id: string;
  device_id: string;
  device_pubkey: number[];
  requested_employee: string | null;
  requested_name: string | null;
  device_name: string | null;
  platform: string | null;
  remote_addr: string | null;
  sas_code: string | null;
  state: string;
  decided_by: string | null;
  created_ms: number;
}

export interface PendingEnrollment {
  row: EnrollmentRow;
  /** The designation the person typed when signing up; empty if none. */
  requested_designation: string;
  /** Why it was not registered automatically; empty with automatic registration off. */
  held_reason: string;
  live: boolean;
  seconds_left: number;
}

export interface AuthorizationRequest {
  employee_id: string;
  display_name: string;
  department_id: string;
  designation: string;
  roles: string[];
  device_name: string;
  platform: string;
  expires_days: number | null;
}

export interface AuthorizationSummary {
  serial: string;
  device_id: string;
  fingerprint: string;
  employee_id: string;
  display_name: string;
  department_id: string;
  designation: string;
  roles: string[];
  device_name: string;
  platform: string;
  issued_ms: number;
  expires_ms: number | null;
  issued_by: string;
}

export interface EmployeeRecord {
  employee_id: string;
  display_name: string;
  department_id: string;
  designation: string;
  email: string;
  is_admin: boolean;
  status: string;
  /** How often the display name has been changed (module F7). Set by the core. */
  name_revision?: number;
}

export interface DepartmentRecord {
  department_id: string;
  name: string;
  description: string;
}

export interface DeviceView {
  device_id: string;
  fingerprint: string;
  employee_id: string;
  display_name: string;
  device_name: string;
  platform: string | null;
  is_admin: boolean;
  status: string;
  trust: string;
  connected: boolean;
  revoked_reason: string | null;
  last_seen_ms: number | null;
  authorization: AuthorizationSummary | null;
}

export interface DirectoryView {
  org_name: string;
  employees: EmployeeRecord[];
  departments: DepartmentRecord[];
  channel_grants: ChannelGrant[];
  devices: DeviceView[];
  versions: DocumentVersions;
  /** The administrator device (hex id) that allocates employee IDs, if any. */
  registration_authority: string | null;
  is_registration_authority: boolean;
  /** The ID the next new employee will get. */
  next_employee_id: string;
  /** Every ID ever allocated, including those of deactivated employees. */
  registrations: RegistrationRecord[];
}

/** Module F5: proof that an employee ID was allocated once, by the registration authority. */
export interface RegistrationRecord {
  employee_id: string;
  registration_id: string;
  registered_ms: number;
  /** Device id (hex) of the authority that allocated it. */
  registered_by: string;
}

export interface PeerInfo {
  device_id: string;
  employee_id: string;
  display_name: string;
  device_name: string;
  is_admin: boolean;
  app_version: string;
  capabilities: string[];
  listen_ports: { msg: number; file: number };
  /** 0 online, 1 away, 2 busy, 3 do-not-disturb */
  presence: number;
  policy_version: number;
  revocation_version: number;
  directory_version: number;
}

export interface ConnectedPeer {
  info: PeerInfo;
  direction: string;
  remote: string;
  rtt_ms: number;
  connected_secs: number;
}

export interface PropagationRow {
  device_id: string;
  fingerprint: string;
  employee_id: string;
  device_name: string;
  connected: boolean;
  acked: DocumentVersions;
}

export interface PropagationView {
  current: DocumentVersions;
  rows: PropagationRow[];
}

export interface PreAuthResult {
  employee_id: string;
  token: string;
  expires_ms: number;
}

export interface AuditRow {
  id: number;
  ts_ms: number;
  category: string;
  action: string;
  actor_device: string | null;
  actor_employee: string | null;
  subject: string | null;
  detail: string | null;
  severity: string;
}

export interface TestStep {
  name: string;
  ok: boolean;
  duration_ms: number;
  detail: string;
}

export interface PeerTestResult {
  host: string;
  resolved: string[];
  steps: TestStep[];
  reachable: boolean;
  udp_reply: boolean;
  claimed: ClaimedPeer | null;
  summary: string;
}

export interface PortCheck {
  label: string;
  protocol: string;
  addr: string;
  ok: boolean;
  detail: string;
}

export interface PortSelfTest {
  checks: PortCheck[];
  all_ok: boolean;
}

export interface ConnectionLogEntry {
  id: number;
  ts_ms: number;
  device_id: string | null;
  remote_addr: string | null;
  direction: string;
  phase: string;
  outcome: string;
  detail: string | null;
  duration_ms: number | null;
}

export interface LoopbackTestResult {
  ok: boolean;
  sent_to: string[];
  echoed_from: string[];
  message: string;
}

export interface BroadcastTargetResult {
  label: string;
  target: string;
  replies: number;
  responders: string[];
}

export interface BroadcastTestResult {
  targets: BroadcastTargetResult[];
  total_replies: number;
  distinct_devices: number;
  duration_ms: number;
}

export interface FirewallGuidance {
  os: string;
  summary: string;
  commands: string[];
  needs_elevation: boolean;
  notes: string[];
}

/** One device of an employee, as this device knows it. */
export interface EmployeeDevice {
  device_id: string;
  fingerprint: string;
  device_name: string;
  platform: string | null;
  this_device: boolean;
  /** An authenticated connection to it exists right now. */
  connected: boolean;
  presence: PresenceShown;
  /** When this device last had a live connection to it; null if never. */
  last_seen_ms: number | null;
  connected_since_ms: number | null;
}

/** One row of Active Employees: every active employee has one, reachable or not. */
export interface EmployeeStatus {
  employee_id: string;
  display_name: string;
  department_id: string;
  department_name: string;
  designation: string;
  email: string;
  is_admin: boolean;
  is_self: boolean;
  /** Anything other than "offline" means a live connection exists at this moment. */
  presence: PresenceShown;
  last_seen_ms: number | null;
  devices: EmployeeDevice[];
}

export type CoreEvent =
  | { type: "interfaces_changed"; data: IfaceChange }
  | { type: "network_status"; data: NetworkStatus }
  | { type: "config_changed"; data: AppConfig }
  | { type: "devices_changed"; data: DiscoveredDevice[] }
  | { type: "discovery_stats"; data: DiscoveryStats }
  | { type: "connection_logged"; data: ConnectionLogEntry }
  | { type: "identity_changed"; data: IdentityStatus }
  | { type: "enrollments_changed"; data: PendingEnrollment[] }
  | { type: "peers_changed"; data: ConnectedPeer[] }
  | { type: "directory_changed" }
  /** An empty `conversation_id` means "everything changed" (after a restore). */
  | { type: "messages_changed"; data: { conversation_id: string; new_messages: number } }
  | { type: "typing"; data: { conversation_id: string; employee_id: string; typing: boolean } }
  | { type: "presence_changed"; data: OwnPresence }
  | { type: "transfers_changed"; data: TransferView[] }
  /** News about a file for the popup; the shell shows it, the page ignores it. */
  | { type: "file_notice"; data: NotificationContent }
  /** `new`: created by this change; `sound`: whether a sound is due for it. */
  | { type: "settings_lock"; data: SettingsLockStatus }
  | { type: "notifications_changed"; data: { unread: number; new: number; sound: boolean } };

/* ---- Enhancement E6: reaction notifications ---- */

/** Somebody reacted to a message this employee wrote. Kept on this device only. */
export interface NotificationView {
  id: number;
  ts_ms: number;
  kind: "reaction" | (string & {});
  conversation_id: string | null;
  message_id: string | null;
  /** Employee who reacted. */
  actor: string | null;
  actor_name: string;
  emoji: string | null;
  is_read: boolean;
  /** `null` if the conversation is no longer on this device. */
  conversation_kind: ConversationKind | null;
  conversation_title: string | null;
  source: MessageSource;
  /** Group or channel name, the other person, or "Broadcast". */
  place: string;
  message_text: string | null;
  message_deleted: boolean;
  message_has_files: boolean;
  /** The message, or the broadcast, was removed from this computer: nothing to go to. */
  message_hidden: boolean;
  /** The beginning of the message as it reads now; `null` if deleted or gone. */
  excerpt: string | null;
}

/* ---- Phase 7: presence, search ---- */

export type PresenceName = "online" | "away" | "busy" | "dnd";
/** What the UI shows for another employee; `offline` means no device of theirs is connected. */
export type PresenceShown = PresenceName | "offline";

export interface OwnPresence {
  manual: PresenceName;
  /** What peers see: an idle device set to `online` shows as `away`. */
  effective: PresenceName;
  idle: boolean;
}

/* ---- Enhancement E3: broadcasts ---- */

/** A broadcast as stored on this device, with what the directory says about it. */
export interface BroadcastView {
  /** Also the id of its one message. */
  conversation_id: string;
  kind: ConversationKind;
  audience: "everyone" | "departments" | "selected";
  departments: string[];
  department_names: string[];
  source: MessageSource;
  sender_employee: string;
  sender_name: string;
  /** Sent by this employee. */
  mine: boolean;
  created_ms: number;
  /** `null` once the sender deleted it. */
  text: string | null;
  edited_ms: number | null;
  deleted_ms: number | null;
  send_state: SendState;
  recipient_count: number;
  /** Recipients this device knows to have it. */
  delivered_count: number;
  /** Recipients whose read marker has arrived here. */
  read_count: number;
  /** 1 while this employee has not read it; always 0 for the sender. */
  unread_count: number;
  reactions: ReactionRow[];
  /** Files sent with it, with their state on this computer. Empty once deleted. */
  attachments: AttachmentRow[];
  /** As on a message: only for a broadcast this computer deleted for everyone. */
  deletion_targets: number;
  deletion_confirmed: number;
}

/* ---- Enhancement E9: startup screen ---- */

export type StartupStepName =
  | "config"
  | "database"
  | "networking"
  | "interfaces"
  | "trusted_peers"
  | "discovery"
  | "connections"
  | "sync"
  | "dashboard";

/** One step of the start, in the order carried out, with the latest known about it. */
export interface StartupStepView {
  step: StartupStepName;
  label: string;
  /** `null`: not begun yet. `warning`: finished, with something worth knowing. */
  state: "running" | "done" | "warning" | "skipped" | "failed" | null;
  /** What actually happened, in a few words. */
  detail: string;
}

export interface StartupSnapshot {
  steps: StartupStepView[];
  /** The core is running: the main screen can be shown. */
  ready: boolean;
  /** Set when the application could not start. */
  error: string | null;
}

/* ---- Enhancement E8: deletion ---- */

export interface DeletionTargetView {
  device_id: string;
  employee_id: string;
  display_name: string;
  device_name: string;
  connected: boolean;
  /** `null`: this computer has not been told, which is all it knows about one that is off. */
  confirmed_ms: number | null;
}

/** How far a deletion for everyone has got, as known to this computer. */
export interface DeletionStatus {
  message_id: string;
  conversation_id: string;
  deleted_by: string;
  deleted_by_name: string;
  kind: "author" | "group_admin";
  deleted_ms: number;
  /** Issued on this computer, so `targets` lists the other devices. */
  issued_here: boolean;
  confirmed: number;
  targets: DeletionTargetView[];
}

/** What to broadcast and to whom. */
export interface SendBroadcastRequest {
  audience: "everyone" | "departments" | "selected";
  /** Department ids (audience `departments`). */
  departments: string[];
  /** Employee ids (audience `selected`). */
  recipients: string[];
  /** May be empty when files are sent. */
  text: string;
  /** Paths on this computer; at most ten, no programs or scripts. */
  files: string[];
}

export interface BroadcastRecipientView {
  employee_id: string;
  display_name: string;
  department: string | null;
  /** A device of theirs is connected to this device right now. */
  connected: boolean;
  /** `null`: not known to this device (they may still have it through someone else). */
  delivered_ms: number | null;
  read_ms: number | null;
}

export interface BroadcastStatus {
  broadcast: BroadcastView;
  recipients: BroadcastRecipientView[];
}

export interface SearchHit {
  message: MessageRow;
  /** Matched words are wrapped in U+0001 … U+0002. */
  snippet: string;
  /** Kind of the conversation the message is in. */
  conversation_kind: ConversationKind;
  /** A group's name; `null` for a direct conversation. */
  conversation_title: string | null;
}

/* ---- Phase 6: conversations, messages, backups ---- */

/**
 * Stored conversation kind. `dm` and `group` exist today; the broadcast kinds arrive
 * with the broadcast modules. A newer build may write a kind this one does not know.
 */
export type ConversationKind =
  | "dm"
  | "group"
  | "channel"
  | "notes"
  | "broadcast_all"
  | "broadcast_dept"
  | "broadcast_custom"
  | (string & {});
/**
 * Where a message comes from, as the badges show it. Only a `dm` is `direct`;
 * `notes` are the employee's own Notes to Self.
 */
export type MessageSource =
  | "direct"
  | "group"
  | "channel"
  | "notes"
  | "department"
  | "everyone"
  | "selected"
  | "unknown";

/** A department channel to create (needs the channel permission). */
export interface CreateChannelRequest {
  department_id: string;
  name: string;
  description: string;
}

/**
 * Permission to create department channels, from the signed directory. A grant
 * without `revoked_ms` is in force; revoked ones are kept so that channels created
 * while they were in force stay valid.
 */
export interface ChannelGrant {
  employee_id: string;
  granted_ms: number;
  revoked_ms: number | null;
}

export interface ConversationView {
  conversation_id: string;
  kind: ConversationKind;
  source: MessageSource;
  /** For a department channel: the name of its department. */
  department_name: string | null;
  title: string | null;
  members: string[];
  last_message_ms: number | null;
  last_text: string | null;
  last_sender: string | null;
  unread_count: number;
  is_muted: boolean;
  is_pinned: boolean;
  /** The picture of a group or channel as a `data:` URL, if one is set. */
  avatar: string | null;
  /** The latest message is a forward. */
  last_forwarded: boolean;
  /** How many files the latest message carries, and the name of the first. */
  last_file_count: number;
  last_file_name: string | null;
  /** Files in this conversation that wait for Accept or Decline on this computer. */
  pending_files: number;
  peer_employee: string | null;
  display_title: string;
  peer_connected: boolean;
  /** DM: the other side has read up to this Lamport value. Group: every other member has. */
  read_by_others: number;
  /** False for a group you left or were removed from: readable, but nothing can be sent. */
  i_am_member: boolean;
  /** Marked as unread on this computer; ends when the conversation is read again. */
  marked_unread: boolean;
  /** You may write here now: a member, and not in a group where only administrators post. */
  can_post: boolean;
  /**
   * Your own Notes to Self: nobody else is in it. First in the list; cannot be
   * deleted, muted, pinned or marked as unread; never unread; never notifies.
   */
  is_notes: boolean;
}

/* ---- Phase 8: groups ---- */

export interface GroupPermissionsView {
  /** Members (not only administrators) may add people. */
  allow_member_invite: boolean;
  /** Members may post; when false only administrators can. */
  allow_member_post: boolean;
  /** People who join receive what was said before they joined. */
  share_history_on_join: boolean;
}

export type GroupRole = "admin" | "member";

export interface GroupMemberView {
  employee_id: string;
  display_name: string;
  role: GroupRole;
}

export interface GroupInfo {
  conversation_id: string;
  name: string;
  description: string;
  created_by: string;
  created_ms: number;
  permissions: GroupPermissionsView;
  members: GroupMemberView[];
  /** null: you are no longer in the group. In a channel everybody is a member. */
  my_role: GroupRole | null;
  /** A channel has no permissions, roles or member management. */
  kind: "group" | "channel";
  /** Display name of `created_by`. */
  created_by_name: string;
  /** The picture as a `data:` URL, if one is set. */
  avatar: string | null;
  /** For a channel: the department its members are taken from. */
  department_name: string | null;
  /**
   * You may change the name, the description and the picture: a group
   * administrator; for a channel its creator or a holder of the permission to
   * create channels.
   */
  can_edit: boolean;
}

export interface CreateGroupRequest {
  name: string;
  description: string;
  /** Employee ids; you are added automatically. */
  members: string[];
  /** null: defaults, history sharing from the organization policy. */
  permissions: GroupPermissionsView | null;
}

/** A change to a group, shown as a line between the messages. */
export interface GroupNotice {
  id: string;
  lamport: number;
  created_ms: number;
  kind:
    | "created"
    | "renamed"
    | "description"
    | "permissions"
    | "picture"
    | "picture_removed"
    | "added"
    | "removed"
    | "left"
    | "admin_granted"
    | "admin_revoked";
  actor: string;
  target: string | null;
  text: string | null;
}

/** One person's reaction on a message. A person has at most one (docs/11 §10). */
export interface ReactionRow {
  employee_id: string;
  emoji: string;
}

/** `stored`: nobody to deliver to yet · `pending`: queued · `delivered_some` / `delivered_all`. */
export type SendState = "stored" | "pending" | "delivered_some" | "delivered_all";

export interface MessageRow {
  message_id: string;
  conversation_id: string;
  sender_employee: string;
  sender_device: string;
  lamport: number;
  created_ms: number;
  /** `null` once deleted. */
  text: string | null;
  reply_to: string | null;
  edited_ms: number | null;
  deleted_ms: number | null;
  /** In Saved Messages on this computer. */
  is_saved: boolean;
  send_state: SendState;
  delivered_devices: number;
  reactions: ReactionRow[];
  /** Sender / text of the replied-to message (text is null if deleted or not here yet). */
  reply_sender: string | null;
  reply_text: string | null;
  /** Employee ids mentioned in the text. */
  mentions: string[];
  /**
   * For a message this computer deleted for everyone: the other devices the deletion
   * was sent to, and how many have confirmed it. Both 0 for any other message.
   */
  deletion_targets: number;
  deletion_confirmed: number;
  /** Files sent with the message (empty once it is deleted). */
  attachments: AttachmentRow[];
  /**
   * For a forwarded message: who wrote the original, and their name as the
   * forwarding computer knew it. Both `null` for a message that is not a forward.
   */
  forwarded_from_employee: string | null;
  forwarded_from_name: string | null;
}

/* ---- Round H, stage 4: forwarding, Saved Messages ---- */

/** What became of a forward. */
export interface ForwardOutcome {
  sent: { conversation_id: string; message_id: string }[];
  failed: { conversation_id: string; reason: string }[];
  /** Files left out because they are not on this computer. */
  skipped_files: string[];
}

/** A file of a saved message. */
export interface SavedAttachment {
  /** SHA-256 of the file, hex. */
  attachment_id: string;
  name: string;
  size: number;
  mime: string;
  /** The file is on this computer now and can be opened from here. */
  available: boolean;
}

/** One entry of Saved Messages: a snapshot kept on this computer. */
export interface SavedRow {
  message_id: string;
  conversation_id: string;
  /** What the conversation was called when the message was saved. */
  conversation_title: string;
  conversation_kind: string;
  sender_employee: string;
  /** The sender's name when the message was saved (empty if it was not known). */
  sender_name: string;
  /** `null` once the message was deleted for everyone. */
  text: string | null;
  created_ms: number;
  saved_ms: number;
  /** The original was deleted for everyone after it was saved. */
  deleted: boolean;
  attachments: SavedAttachment[];
  /** The message can still be shown in its conversation on this computer. */
  can_open: boolean;
}

/* ---- Phase 10: organization policy, key import ---- */

/** The organization's policy, signed by the organization key and sent to every device. */
export interface PolicyBundle {
  /** Stored but not applied: ports are set per device. */
  discovery_port: number | null;
  messaging_port: number | null;
  file_port: number | null;
  /** Networks every device also announces to, as CIDR. */
  broadcast_targets: string[];
  /** Peers every device also probes, `host` or `host:port`. */
  seed_peers: string[];
  /** Ignored: files have no size limit. */
  max_file_mb: number;
  /** Images up to this size are fetched without asking (0 = never). */
  auto_download_mb: number;
  /** Default for new groups: people who join see earlier messages. */
  share_history_on_join: boolean;
  /** Minutes a message stays editable (0 = always). */
  message_edit_window_min: number;
  require_admin_passphrase: boolean;
  enrollment_requires_admin_online: boolean;
  /** Always null in the page: the hash of the settings password stays in the core. */
  settings_password_hash: string | null;
  /** Minutes without administrator activity before the network settings lock (1 to 60). */
  settings_lock_minutes: number;
}

export interface ImportOrgKeyRequest {
  path: string;
  passphrase: string;
  employee_id: string | null;
  display_name: string | null;
  department_id: string | null;
  designation: string | null;
}

/* ---- Phase 9: files ---- */

/** `remote`: only the description is here · `downloading` · `local`: on this computer, verified · `failed`. */
/**
 * Where a file stands on this computer (docs/11 §6): `remote` waits for Accept;
 * `declined`; `downloading` (accepted: waiting for a slot or being transferred);
 * `paused` and `interrupted` keep what has arrived; `cancelled` discarded it;
 * `failed`; `local` is here and verified.
 */
export type AttachmentState =
  | "remote"
  | "declined"
  | "downloading"
  | "paused"
  | "interrupted"
  | "cancelled"
  | "failed"
  | "local";

export type FileResponseStatus = "accepted" | "declined" | "completed" | "failed" | "cancelled";

/** What one recipient answered about a file, as known to this computer. */
export interface FileResponseRow {
  employee_id: string;
  status: FileResponseStatus;
  /** When they answered, by the clock of their computer. */
  created_ms: number;
}

export interface AttachmentRow {
  /** SHA-256 of the file, hex. */
  attachment_id: string;
  message_id: string;
  conversation_id: string;
  /** The sender's name for the file. */
  name: string;
  size: number;
  /** Declared by the sender. */
  mime: string;
  /** Determined from the content once the file is here. */
  mime_sniffed: string | null;
  width: number | null;
  height: number | null;
  /** Small JPEG preview as a data URL, for images. */
  thumb: string | null;
  state: AttachmentState;
  local_path: string | null;
  /** The user's copy in Received Files, if one was made. */
  received_path: string | null;
  /** When the verified download finished here; null for a file this computer sent. */
  downloaded_ms: number | null;
  /** Why the copy into Received Files could not be made (the file itself is here). */
  copy_error: string | null;
  /** Why the last attempt failed or was interrupted. */
  transfer_error: string | null;
  /** Bytes kept from a transfer that stopped (paused, interrupted, failed). */
  partial_bytes: number;
  /** What the recipients answered. */
  responses: FileResponseRow[];
}

/** A file this computer received, as the Received Files screen lists it. */
export interface ReceivedFileView extends AttachmentRow {
  sender_name: string;
  /** The person, group or channel it came in; "Notes to Self"; "Broadcast". */
  conversation_title: string;
  source: MessageSource;
  /** Neither the copy in Received Files nor the application's own is on disk. */
  missing: boolean;
  /** The copy in Received Files is gone while the application still holds the file. */
  copy_missing: boolean;
  /** Where "Show in folder" leads; null when `missing`. */
  location: string | null;
  /** The message is still shown in its conversation on this computer. */
  can_jump: boolean;
  is_program: boolean;
}

/** Where received files are placed. */
export interface ReceivedDirInfo {
  path: string;
  /** `Received Files` in the operating system's Documents folder. */
  default_path: string;
  /** The user chose a folder of their own. */
  custom: boolean;
}

export interface TransferView {
  attachment_id: string;
  message_id: string;
  conversation_id: string;
  name: string;
  total_bytes: number;
  done_bytes: number;
  state: "queued" | "active";
  /** Measured rate, smoothed; 0 until the first sample. Transfers are not throttled. */
  bytes_per_sec: number;
}

export interface SyncStatus {
  pending_events: number;
  events_total: number;
  conversations: number;
}

export interface BackupInfo {
  path: string;
  file_name: string;
  size_bytes: number;
  modified_ms: number;
}

/* ---- Module F4: edit history ---- */

/** One text a message has had. Revision 0 is the text it was first sent with. */
export interface MessageRevision {
  revision: number;
  original: boolean;
  /** The text the message shows now. */
  current: boolean;
  text: string;
  edited_ms: number;
}

/* ---- Module F6: Profile, installation details and device identity ---- */

export type InstallKind =
  | "windows_setup"
  | "windows_msi"
  | "macos_bundle"
  | "linux_deb"
  | "linux_rpm"
  | "linux_app_image"
  | "development"
  | "portable";

/** Read from the running system; a value that cannot be determined is null. */
export interface InstallationInfo {
  app_name: string;
  app_version: string;
  /** Git commit of the build; empty when it was built without git. */
  build_commit: string;
  build_ms: number | null;
  protocol_version: number;
  os_name: string;
  os_version: string;
  arch: string;
  install_kind: InstallKind;
  install_kind_label: string;
  install_dir: string;
  /** When the installation folder was created; null if not installed or not recorded. */
  installed_ms: number | null;
  /** When the application first ran on this computer. */
  first_run_ms: number | null;
  /** When the running version first started here after an earlier one; null = no update yet. */
  last_update_ms: number | null;
  previous_version: string | null;
  data_dir: string;
  logs_dir: string;
  enrollment_state: string;
  engine_running: boolean;
  connected_devices: number;
  uptime_secs: number;
}

export interface DeviceIdentityInfo {
  device_id: string;
  fingerprint: string;
  device_name: string;
  os_name: string;
  /** `none` | `pending` | `enrolled` */
  registration: string;
  /** `none` | `active` | `expired` | `revoked` */
  authorization_status: string;
  authorization: AuthorizationSummary | null;
  key_protection: string;
  created_ms: number | null;
  connected_devices: number;
}

/* ---- Module F7: display name change ---- */

/** One name change an employee made, as Administration lists it. */
export interface NameChangeView {
  employee_id: string;
  old_name: string;
  new_name: string;
  revision: number;
  /** When the employee made the change, by the clock of their device. */
  changed_ms: number;
  device_id: string;
  device_name: string;
  /** When this device received it. */
  received_ms: number;
}

/* ---- Round H: notification popups ---- */

/** One card of the notification popup, as the shell hands it over. */
export interface NotificationContent {
  conversation_id: string;
  source: string;
  title: string;
  body: string;
  /** `direct` | `group` | `channel` | `broadcast` | `mention` | `reply` | `reaction` | `file` */
  category: string;
  category_label: string;
  sender: string;
  place: string;
  message_id: string | null;
  sound: boolean;
  key: string;
}
