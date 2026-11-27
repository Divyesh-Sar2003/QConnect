# QTONZ CONNECT — Local Database Schema (SQLite)

**Document:** 04 of 07 (Phase 1 deliverable)
**Status:** DRAFT — awaiting approval

---

## 1. Principles

1. **Every device has its own database. No two databases are expected to be identical.** Each holds exactly the conversations its employee is a member of, the peers it has met, and the policies it has received.
2. **The event log is the source of truth** for conversation state; `messages`, `reactions`, `read_markers`, `group_members` are materialized from `events` and can be rebuilt by replaying.
3. **Append-only where it matters**: `events`, `audit_log`, `policy_*` are never updated in place.
4. **Idempotent writes**: unique constraints on `(conversation_id, author_device, seq)` and on `events.id` make re-applying a received batch a no-op.
5. **Migrations are forward-only**, numbered SQL files embedded in the binary; `PRAGMA user_version` tracks the applied version. Every migration runs in a transaction; the app refuses to open a DB with a *higher* version than it knows (downgrade protection) and offers "restore from backup".

SQLite settings on open:

```sql
PRAGMA journal_mode = WAL;
PRAGMA synchronous = NORMAL;     -- durable at checkpoint; FULL for the commit that precedes an ACK (set per-transaction)
PRAGMA foreign_keys = ON;
PRAGMA busy_timeout = 5000;
PRAGMA temp_store = MEMORY;
```

Note on ACK durability: before sending `ACK` for received events, the commit uses `PRAGMA synchronous=FULL` semantics (we issue a `wal_checkpoint(PASSIVE)` is *not* needed; FULL fsyncs the WAL). This guarantees "ACKed ⇒ on disk".

Types: `BLOB` for IDs (16-byte UUID, 32-byte device/org IDs, 64-byte signatures), `INTEGER` ms-since-epoch for times, `TEXT` for human strings, `TEXT` JSON for flexible/rare structures.

---

## 2. DDL — migration `0001_initial.sql`

```sql
-- ============================================================================
-- IDENTITY & ORGANIZATION
-- ============================================================================

-- Exactly one row: this installation.
CREATE TABLE local_identity (
  id                 INTEGER PRIMARY KEY CHECK (id = 1),
  device_id          BLOB    NOT NULL,                 -- SHA-256(device pubkey)
  device_pubkey      BLOB    NOT NULL,                 -- 32 bytes Ed25519
  device_name        TEXT    NOT NULL,                 -- "Siddharth-Laptop"
  org_id             BLOB,                             -- NULL until created/joined
  org_pubkey         BLOB,
  employee_id        TEXT,                             -- NULL until enrolled
  auth_cert          BLOB,                             -- our own DeviceAuthorization (CBOR), NULL until approved
  enrollment_state   TEXT    NOT NULL DEFAULT 'none',  -- none | pending | approved | revoked
  is_org_key_holder  INTEGER NOT NULL DEFAULT 0,       -- 1 if this device holds the org signing key (admin device)
  created_ms         INTEGER NOT NULL,
  updated_ms         INTEGER NOT NULL
);

-- Employees known to this device (from the admin-signed directory snapshot + local observations).
CREATE TABLE users (
  employee_id        TEXT    PRIMARY KEY,              -- "QT-0042"
  display_name       TEXT    NOT NULL,
  department_id      TEXT,                             -- FK departments (soft; may be unknown yet)
  designation        TEXT,
  email              TEXT,
  avatar_sha256      BLOB,                             -- attachment-style content address of profile image
  is_admin           INTEGER NOT NULL DEFAULT 0,       -- org-level admin role (from directory)
  status             TEXT    NOT NULL DEFAULT 'active',-- active | deactivated
  directory_version  INTEGER NOT NULL DEFAULT 0,       -- version of the directory snapshot this row came from
  updated_ms         INTEGER NOT NULL
);

CREATE TABLE departments (
  department_id      TEXT    PRIMARY KEY,              -- "DEV"
  name               TEXT    NOT NULL,
  description        TEXT,
  directory_version  INTEGER NOT NULL DEFAULT 0,
  updated_ms         INTEGER NOT NULL
);

-- Every device (ours and others) with a Device Authorization we have verified.
CREATE TABLE devices (
  device_id          BLOB    PRIMARY KEY,              -- 32 bytes
  pubkey             BLOB    NOT NULL,                 -- 32 bytes
  employee_id        TEXT    NOT NULL REFERENCES users(employee_id),
  device_name        TEXT    NOT NULL,
  platform           TEXT,                             -- windows | macos | linux
  auth_cert          BLOB    NOT NULL,                 -- signed DeviceAuthorization (CBOR)
  auth_serial        INTEGER NOT NULL,                 -- serial inside auth_cert; revocation references this
  auth_issued_ms     INTEGER NOT NULL,
  auth_expires_ms    INTEGER,                          -- NULL = no expiry
  status             TEXT    NOT NULL DEFAULT 'active',-- active | revoked | expired
  revoked_ms         INTEGER,
  revoked_reason     TEXT,
  first_seen_ms      INTEGER NOT NULL,
  last_seen_ms       INTEGER,
  updated_ms         INTEGER NOT NULL
);
CREATE INDEX idx_devices_employee ON devices(employee_id);
CREATE UNIQUE INDEX idx_devices_serial ON devices(auth_serial);

-- Trust decisions for peers (a view over devices + local overrides). Kept as its own table so the TLS
-- verifier does a single indexed lookup and so admins can locally block a device without a policy.
CREATE TABLE trusted_peers (
  device_id          BLOB    PRIMARY KEY REFERENCES devices(device_id) ON DELETE CASCADE,
  trust              TEXT    NOT NULL DEFAULT 'active',-- active | blocked_local | revoked_by_policy
  note               TEXT,
  updated_ms         INTEGER NOT NULL
);

-- Devices that announced themselves but are not authorized (enrollment candidates / strangers).
CREATE TABLE unknown_devices (
  device_id          BLOB    PRIMARY KEY,
  pubkey             BLOB,
  claimed_employee   TEXT,
  claimed_name       TEXT,
  last_ip            TEXT,
  last_ports         TEXT,                             -- JSON {"msg":37021,"file":37022}
  enroll_request     BLOB,                             -- CBOR EnrollmentRequest if one was received (admin devices)
  sas_code           TEXT,                             -- 6-digit code computed during pairing (admin devices)
  first_seen_ms      INTEGER NOT NULL,
  last_seen_ms       INTEGER NOT NULL,
  seen_count         INTEGER NOT NULL DEFAULT 1
);

-- ============================================================================
-- NETWORK: ADDRESSES, MANUAL PEERS, CONNECTION LOG
-- ============================================================================

CREATE TABLE peer_addresses (
  device_id          BLOB    NOT NULL,                 -- may reference devices or unknown_devices
  ip                 TEXT    NOT NULL,
  msg_port           INTEGER NOT NULL,
  file_port          INTEGER NOT NULL,
  source             TEXT    NOT NULL,                 -- discovery | relay | pex | manual | inbound
  first_seen_ms      INTEGER NOT NULL,
  last_seen_ms       INTEGER NOT NULL,
  last_connected_ms  INTEGER,
  success_count      INTEGER NOT NULL DEFAULT 0,
  fail_count         INTEGER NOT NULL DEFAULT 0,
  last_error         TEXT,
  PRIMARY KEY (device_id, ip, msg_port)
);
CREATE INDEX idx_peer_addresses_recent ON peer_addresses(device_id, last_connected_ms DESC, last_seen_ms DESC);

CREATE TABLE manual_peers (
  id                 INTEGER PRIMARY KEY AUTOINCREMENT,
  label              TEXT,
  host               TEXT    NOT NULL,                 -- IP or hostname
  msg_port           INTEGER NOT NULL DEFAULT 37021,
  file_port          INTEGER NOT NULL DEFAULT 37022,
  origin             TEXT    NOT NULL DEFAULT 'local', -- local | policy
  enabled            INTEGER NOT NULL DEFAULT 1,
  last_result        TEXT,                             -- last Test Connection outcome
  last_tested_ms     INTEGER,
  created_ms         INTEGER NOT NULL
);

CREATE TABLE connection_log (                          -- ring buffer, trimmed to last 5000 rows
  id                 INTEGER PRIMARY KEY AUTOINCREMENT,
  ts_ms              INTEGER NOT NULL,
  device_id          BLOB,
  remote_addr        TEXT,
  direction          TEXT    NOT NULL,                 -- dial | accept
  phase              TEXT    NOT NULL,                 -- tcp | tls | hello | established | closed
  outcome            TEXT    NOT NULL,                 -- ok | fail
  detail             TEXT,                             -- error text / close reason / rtt
  duration_ms        INTEGER
);
CREATE INDEX idx_connection_log_ts ON connection_log(ts_ms DESC);

-- ============================================================================
-- CONVERSATIONS
-- ============================================================================

CREATE TABLE conversations (
  conversation_id    BLOB    PRIMARY KEY,              -- 16 bytes (DM: UUIDv5 of pair; group: GroupCreated.id)
  kind               TEXT    NOT NULL,                 -- dm | group
  title              TEXT,                             -- groups: name; dm: NULL (derived from other member)
  description        TEXT,
  image_sha256       BLOB,
  created_ms         INTEGER NOT NULL,
  created_by         TEXT,                             -- employee_id
  lamport            INTEGER NOT NULL DEFAULT 0,       -- highest lamport seen in this conversation
  last_message_ms    INTEGER,                          -- denormalized for list sorting
  last_message_id    BLOB,
  unread_count       INTEGER NOT NULL DEFAULT 0,       -- denormalized; recomputed from read_markers on change
  is_muted           INTEGER NOT NULL DEFAULT 0,       -- local
  is_pinned          INTEGER NOT NULL DEFAULT 0,       -- local
  is_archived        INTEGER NOT NULL DEFAULT 0,       -- local
  updated_ms         INTEGER NOT NULL
);
CREATE INDEX idx_conversations_recent ON conversations(is_archived, last_message_ms DESC);

-- Current membership (materialized from events for groups; static for DMs).
CREATE TABLE conversation_members (
  conversation_id    BLOB    NOT NULL REFERENCES conversations(conversation_id) ON DELETE CASCADE,
  employee_id        TEXT    NOT NULL,
  role               TEXT    NOT NULL DEFAULT 'member',-- member | admin
  joined_lamport     INTEGER NOT NULL,
  joined_ms          INTEGER NOT NULL,
  left_lamport       INTEGER,                          -- NULL = current member
  left_ms            INTEGER,
  PRIMARY KEY (conversation_id, employee_id, joined_lamport)
);
CREATE INDEX idx_conversation_members_current ON conversation_members(conversation_id) WHERE left_lamport IS NULL;
CREATE INDEX idx_conversation_members_by_user ON conversation_members(employee_id) WHERE left_lamport IS NULL;

-- Group-specific settings (1:1 with conversations where kind='group'). Permissions as JSON.
CREATE TABLE groups (
  conversation_id    BLOB    PRIMARY KEY REFERENCES conversations(conversation_id) ON DELETE CASCADE,
  permissions        TEXT    NOT NULL DEFAULT '{}',    -- {"allow_member_invite":false,"allow_member_post":true,"share_history_on_join":false}
  version            INTEGER NOT NULL DEFAULT 0,       -- increments on every membership/meta event (for UI/diagnostics)
  updated_ms         INTEGER NOT NULL
);

-- ============================================================================
-- EVENT LOG (source of truth)
-- ============================================================================

CREATE TABLE events (
  id                 BLOB    PRIMARY KEY,              -- UUIDv7
  conversation_id    BLOB    NOT NULL,
  author_device      BLOB    NOT NULL,
  author_employee    TEXT    NOT NULL,
  seq                INTEGER NOT NULL,
  lamport            INTEGER NOT NULL,
  created_ms         INTEGER NOT NULL,
  kind               INTEGER NOT NULL,
  body               BLOB    NOT NULL,                 -- CBOR
  signature          BLOB    NOT NULL,
  received_ms        INTEGER NOT NULL,
  received_from      BLOB,                             -- device we got it from (NULL = authored locally)
  applied            INTEGER NOT NULL DEFAULT 0,       -- 1 once materialized
  UNIQUE (conversation_id, author_device, seq)
);
CREATE INDEX idx_events_conv_order ON events(conversation_id, lamport, created_ms, id);
CREATE INDEX idx_events_unapplied ON events(applied) WHERE applied = 0;

-- Per-(conversation, author device) contiguous frontier + known gaps.
CREATE TABLE sync_frontier (
  conversation_id    BLOB    NOT NULL,
  author_device      BLOB    NOT NULL,
  max_contiguous_seq INTEGER NOT NULL DEFAULT 0,
  missing_ranges     TEXT    NOT NULL DEFAULT '[]',    -- JSON [[from,to],...] inclusive
  updated_ms         INTEGER NOT NULL,
  PRIMARY KEY (conversation_id, author_device)
);

-- What we believe each remote device holds (from their SYNC_OFFER / ACKs); used to decide relays.
CREATE TABLE peer_frontier (
  device_id          BLOB    NOT NULL,
  conversation_id    BLOB    NOT NULL,
  author_device      BLOB    NOT NULL,
  max_seq            INTEGER NOT NULL,
  updated_ms         INTEGER NOT NULL,
  PRIMARY KEY (device_id, conversation_id, author_device)
);

-- Our own next seq per conversation (authoring counter). Fast-forwarded from peer frontiers if behind.
CREATE TABLE author_counters (
  conversation_id    BLOB    PRIMARY KEY,
  next_seq           INTEGER NOT NULL DEFAULT 1
);

-- Outbound store-and-forward queue: one row per (event, target device). Deleted on ACK.
CREATE TABLE sync_queue (
  event_id           BLOB    NOT NULL REFERENCES events(id) ON DELETE CASCADE,
  target_device      BLOB    NOT NULL,
  enqueued_ms        INTEGER NOT NULL,
  attempts           INTEGER NOT NULL DEFAULT 0,
  next_attempt_ms    INTEGER NOT NULL DEFAULT 0,
  last_error         TEXT,
  PRIMARY KEY (event_id, target_device)
);
CREATE INDEX idx_sync_queue_target ON sync_queue(target_device, next_attempt_ms);

-- ============================================================================
-- MATERIALIZED VIEWS OF THE EVENT LOG
-- ============================================================================

CREATE TABLE messages (
  message_id         BLOB    PRIMARY KEY,              -- = events.id of the MessageCreated event
  conversation_id    BLOB    NOT NULL REFERENCES conversations(conversation_id) ON DELETE CASCADE,
  sender_employee    TEXT    NOT NULL,
  sender_device      BLOB    NOT NULL,
  lamport            INTEGER NOT NULL,
  created_ms         INTEGER NOT NULL,
  text               TEXT,                             -- current text (after edits); NULL if deleted
  text_original      TEXT,                             -- as first sent (for "edited" tooltip); NULL if deleted
  mentions           TEXT,                             -- JSON [employee_id,...]
  reply_to           BLOB,                             -- message_id
  edited_ms          INTEGER,
  edited_lamport     INTEGER,                          -- for LWW
  deleted_ms         INTEGER,
  deleted_by         TEXT,
  has_attachments    INTEGER NOT NULL DEFAULT 0,
  is_starred         INTEGER NOT NULL DEFAULT 0,       -- local
  send_state         TEXT    NOT NULL DEFAULT 'stored',-- stored | pending | delivered_some | delivered_all  (own messages)
  received_ms        INTEGER NOT NULL
);
CREATE INDEX idx_messages_conv_order ON messages(conversation_id, lamport, created_ms, message_id);
CREATE INDEX idx_messages_starred ON messages(is_starred) WHERE is_starred = 1;
CREATE INDEX idx_messages_pending ON messages(send_state) WHERE send_state IN ('pending','delivered_some');

-- Full-text search over message text (external content table; kept in sync by triggers).
CREATE VIRTUAL TABLE messages_fts USING fts5(
  text,
  content='messages',
  content_rowid='rowid',
  tokenize='unicode61 remove_diacritics 2'
);
CREATE TRIGGER messages_ai AFTER INSERT ON messages BEGIN
  INSERT INTO messages_fts(rowid, text) VALUES (new.rowid, new.text);
END;
CREATE TRIGGER messages_ad AFTER DELETE ON messages BEGIN
  INSERT INTO messages_fts(messages_fts, rowid, text) VALUES('delete', old.rowid, old.text);
END;
CREATE TRIGGER messages_au AFTER UPDATE OF text ON messages BEGIN
  INSERT INTO messages_fts(messages_fts, rowid, text) VALUES('delete', old.rowid, old.text);
  INSERT INTO messages_fts(rowid, text) VALUES (new.rowid, new.text);
END;

CREATE TABLE reactions (
  message_id         BLOB    NOT NULL REFERENCES messages(message_id) ON DELETE CASCADE,
  employee_id        TEXT    NOT NULL,
  emoji              TEXT    NOT NULL,
  lamport            INTEGER NOT NULL,                 -- of the deciding event
  created_ms         INTEGER NOT NULL,
  PRIMARY KEY (message_id, employee_id, emoji)
);

-- Delivery receipts: device-level, derived from ACK frames (for our own messages).
CREATE TABLE message_receipts (
  message_id         BLOB    NOT NULL REFERENCES messages(message_id) ON DELETE CASCADE,
  device_id          BLOB    NOT NULL,
  employee_id        TEXT    NOT NULL,
  delivered_ms       INTEGER,
  PRIMARY KEY (message_id, device_id)
);

-- Read markers: employee-level, derived from ReadMarker events. One row per (conversation, employee).
CREATE TABLE read_markers (
  conversation_id    BLOB    NOT NULL REFERENCES conversations(conversation_id) ON DELETE CASCADE,
  employee_id        TEXT    NOT NULL,
  up_to_lamport      INTEGER NOT NULL,
  updated_ms         INTEGER NOT NULL,
  PRIMARY KEY (conversation_id, employee_id)
);

-- ============================================================================
-- ATTACHMENTS & TRANSFERS
-- ============================================================================

CREATE TABLE attachments (
  attachment_id      BLOB    NOT NULL,                 -- 32 bytes SHA-256 of content
  message_id         BLOB    NOT NULL REFERENCES messages(message_id) ON DELETE CASCADE,
  conversation_id    BLOB    NOT NULL,
  name               TEXT    NOT NULL,                 -- original display name
  safe_name          TEXT    NOT NULL,                 -- sanitized on-disk name
  size               INTEGER NOT NULL,
  mime               TEXT    NOT NULL,                 -- as declared by sender
  mime_sniffed       TEXT,                             -- as detected locally after download
  width              INTEGER,
  height             INTEGER,
  thumb              BLOB,                             -- small JPEG, optional
  local_path         TEXT,                             -- NULL until downloaded
  state              TEXT    NOT NULL DEFAULT 'remote',-- remote | downloading | ready | failed | too_large | blocked
  verified_ms        INTEGER,                          -- when SHA-256 matched
  PRIMARY KEY (attachment_id, message_id)
);
CREATE INDEX idx_attachments_by_id ON attachments(attachment_id);

CREATE TABLE transfers (
  transfer_id        BLOB    PRIMARY KEY,              -- UUIDv7
  attachment_id      BLOB    NOT NULL,
  conversation_id    BLOB    NOT NULL,
  direction          TEXT    NOT NULL,                 -- in | out
  peer_device        BLOB    NOT NULL,
  total_bytes        INTEGER NOT NULL,
  done_bytes         INTEGER NOT NULL DEFAULT 0,
  state              TEXT    NOT NULL,                 -- queued | active | paused | done | failed | cancelled
  error              TEXT,
  started_ms         INTEGER,
  finished_ms        INTEGER,
  updated_ms         INTEGER NOT NULL
);
CREATE INDEX idx_transfers_active ON transfers(state) WHERE state IN ('queued','active','paused');

-- ============================================================================
-- NOTIFICATIONS, SETTINGS
-- ============================================================================

CREATE TABLE notifications (
  id                 INTEGER PRIMARY KEY AUTOINCREMENT,
  ts_ms              INTEGER NOT NULL,
  kind               TEXT    NOT NULL,                 -- message | mention | file | admin | network
  conversation_id    BLOB,
  message_id         BLOB,
  title              TEXT    NOT NULL,
  body               TEXT,
  is_read            INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX idx_notifications_unread ON notifications(is_read, ts_ms DESC);

CREATE TABLE local_settings (
  key                TEXT    PRIMARY KEY,              -- "theme", "notifications.sound", "discovery.interval_secs"...
  value              TEXT    NOT NULL,                 -- JSON
  origin             TEXT    NOT NULL DEFAULT 'local', -- local | policy   (policy = locked by admin bundle)
  updated_ms         INTEGER NOT NULL
);

-- ============================================================================
-- ADMINISTRATION: POLICIES, REVOCATIONS, DIRECTORY, ACKS
-- ============================================================================

-- Every signed artefact from the org key that we have received, by kind+version (append-only).
CREATE TABLE policy_documents (
  kind               TEXT    NOT NULL,                 -- policy_bundle | revocation_list | directory_snapshot
  version            INTEGER NOT NULL,
  payload            BLOB    NOT NULL,                 -- signed CBOR
  issued_ms          INTEGER NOT NULL,
  issued_by_device   BLOB    NOT NULL,                 -- admin device that signed
  received_ms        INTEGER NOT NULL,
  received_from      BLOB,                             -- NULL if we authored it
  applied            INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY (kind, version)
);

-- Revocation entries (materialized from the latest revocation_list for fast lookups).
CREATE TABLE revocations (
  auth_serial        INTEGER PRIMARY KEY,              -- revoked DeviceAuthorization serial
  device_id          BLOB    NOT NULL,
  employee_id        TEXT    NOT NULL,
  reason             TEXT,
  revoked_ms         INTEGER NOT NULL,
  list_version       INTEGER NOT NULL
);

-- Which remote device has acknowledged which version of which kind (so admins can see propagation).
CREATE TABLE policy_acks (
  device_id          BLOB    NOT NULL,
  kind               TEXT    NOT NULL,
  version            INTEGER NOT NULL,
  acked_ms           INTEGER NOT NULL,
  PRIMARY KEY (device_id, kind)
);

-- Pending enrollment requests seen by this (admin) device.
CREATE TABLE enrollment_requests (
  request_id         BLOB    PRIMARY KEY,              -- UUIDv7
  device_id          BLOB    NOT NULL,
  device_pubkey      BLOB    NOT NULL,
  requested_employee TEXT,
  requested_name     TEXT,
  device_name        TEXT,
  platform           TEXT,
  remote_addr        TEXT,
  sas_code           TEXT,
  state              TEXT    NOT NULL DEFAULT 'pending',-- pending | approved | rejected | expired
  decided_ms         INTEGER,
  decided_by         TEXT,
  created_ms         INTEGER NOT NULL
);

-- ============================================================================
-- AUDIT
-- ============================================================================

CREATE TABLE audit_log (
  id                 INTEGER PRIMARY KEY AUTOINCREMENT,
  ts_ms              INTEGER NOT NULL,
  category           TEXT    NOT NULL,                 -- security | admin | network | sync | file
  action             TEXT    NOT NULL,                 -- peer_auth_failed | device_revoked | policy_applied | ...
  actor_device       BLOB,
  actor_employee     TEXT,
  subject            TEXT,                             -- free-form id (device_id hex, employee_id, conversation_id hex...)
  detail             TEXT,                             -- JSON
  severity           TEXT    NOT NULL DEFAULT 'info'   -- info | warn | critical
);
CREATE INDEX idx_audit_ts ON audit_log(ts_ms DESC);
CREATE INDEX idx_audit_cat ON audit_log(category, ts_ms DESC);

-- ============================================================================
-- SCHEMA META
-- ============================================================================
CREATE TABLE schema_meta (
  key   TEXT PRIMARY KEY,
  value TEXT NOT NULL
);
INSERT INTO schema_meta(key, value) VALUES ('created_by_app_version', '0.1.0');
PRAGMA user_version = 1;
```

---

## 3. Table-by-table purpose (mapped to the spec's suggested list)

| Spec table | Implemented as | Notes |
|---|---|---|
| Users | `users`, `departments` | From admin directory snapshot; `is_admin` role |
| Devices | `devices`, `local_identity`, `unknown_devices` | Verified authorizations vs. strangers kept apart |
| TrustedPeers | `trusted_peers` | Single-lookup table used by TLS verifier; supports local block |
| Conversations | `conversations` | DM + group; denormalized unread/last-message |
| ConversationMembers | `conversation_members` | With membership *history* (joined/left lamport) |
| Messages | `messages` (+ `messages_fts`) | Materialized from `events`; FTS5 search |
| MessageReceipts | `message_receipts`, `read_markers` | Delivery (device) vs read (employee) |
| Attachments | `attachments`, `transfers` | Content-addressed; transfer progress separate |
| Groups | `groups` | Permissions JSON, version |
| GroupMembers | `conversation_members` (role) | Same table as DMs; `role = admin` |
| Notifications | `notifications` | Local inbox |
| LocalSettings | `local_settings` | Key/JSON; `origin=policy` marks admin-locked |
| SyncQueue | `sync_queue` (+ `sync_frontier`, `peer_frontier`, `author_counters`) | Store-and-forward + exact frontier tracking |
| AuditLogs | `audit_log` | Security/admin/network events |
| — (added) | `events` | **Source of truth** |
| — (added) | `peer_addresses`, `manual_peers`, `connection_log` | Discovery cache & diagnostics |
| — (added) | `policy_documents`, `revocations`, `policy_acks`, `enrollment_requests` | Decentralized administration |

---

## 4. Key queries (to validate the indexes)

```sql
-- Conversation list
SELECT c.*, (SELECT text FROM messages WHERE message_id = c.last_message_id) AS preview
FROM conversations c WHERE c.is_archived = 0 ORDER BY c.is_pinned DESC, c.last_message_ms DESC;

-- Page of messages (keyset pagination, newest first)
SELECT * FROM messages WHERE conversation_id = ?1 AND (lamport, created_ms, message_id) < (?2, ?3, ?4)
ORDER BY lamport DESC, created_ms DESC, message_id DESC LIMIT 50;

-- Unread count for one conversation (recomputed on ReadMarker / new message)
SELECT COUNT(*) FROM messages m
WHERE m.conversation_id = ?1 AND m.deleted_ms IS NULL AND m.sender_employee != ?2
  AND m.lamport > COALESCE((SELECT up_to_lamport FROM read_markers WHERE conversation_id = ?1 AND employee_id = ?2), 0);

-- Events to send to peer P for conversation C from author device D after seq S
SELECT * FROM events WHERE conversation_id = ?1 AND author_device = ?2 AND seq > ?3 ORDER BY seq LIMIT 256;

-- Outbound queue for a device that just connected
SELECT e.* FROM sync_queue q JOIN events e ON e.id = q.event_id
WHERE q.target_device = ?1 AND q.next_attempt_ms <= ?2 ORDER BY e.lamport, e.created_ms LIMIT 256;

-- Search
SELECT m.* FROM messages_fts f JOIN messages m ON m.rowid = f.rowid WHERE messages_fts MATCH ?1 ORDER BY rank LIMIT 100;

-- TLS verifier lookup (hot path, must be O(log n))
SELECT 1 FROM trusted_peers WHERE device_id = ?1 AND trust = 'active';
```

---

## 5. Materialization (event → tables)

`qtonz-sync::apply` runs inside the same transaction that inserts the event:

| kind | Effect |
|---|---|
| MessageCreated | insert `messages`, `attachments`; update `conversations.last_message_*`, `lamport`; recompute `unread_count`; create `notifications` row if not from self and not muted |
| MessageEdited | if `(lamport, created_ms, id)` > `messages.edited_lamport…` and not deleted → update `text`, `edited_*` |
| MessageDeleted | set `text=NULL`, `deleted_*`; delete `attachments` rows + files on disk (local policy: keep files until deletion is confirmed by user? No — delete to respect sender intent) |
| ReactionAdded/Removed | upsert/delete `reactions` using lamport comparison |
| ReadMarker | upsert `read_markers` with max(up_to_lamport); recompute unread if it is ours |
| GroupCreated | insert `conversations(kind=group)`, `groups`, `conversation_members` for each initial member |
| GroupUpdated | update `conversations.title/description/image`, `groups.permissions`, bump `groups.version` |
| MemberAdded | insert `conversation_members` row (new `joined_lamport`) |
| MemberRemoved | set `left_lamport/left_ms` on the current row |
| AdminGranted/Revoked | update `role`; reject if it would leave zero admins |

If replay is ever needed (corruption suspected): `DELETE` from all materialized tables, set `events.applied=0`, replay in `(conversation_id, lamport, created_ms, id)` order. Exposed as Admin ▸ Local diagnostics ▸ "Rebuild message index".

---

## 6. Backup and restore

- **Automatic**: on startup if the last backup is older than 24 h, and before every migration. Uses SQLite Online Backup API (`rusqlite::backup`) so it is consistent while the app runs. Files `backups/qtonz-YYYYMMDD-HHMM.db`, keep 7 newest (configurable).
- **Manual**: Settings ▸ Data ▸ "Back up now" / "Restore…". Restore closes the engine, swaps files, re-opens, then **fast-forwards `author_counters` from peer frontiers at the next handshake** (doc 02 §6.4) so restoring an old backup never re-uses sequence numbers.
- Attachments directory is **not** included in the DB backup (size); the restore UI warns that attachments missing on disk will be re-fetched from peers that hold them (content-addressed, so this is automatic when a holder is online).
- The private key is **never** inside the DB or the backup; it stays in the keychain-wrapped identity file. A backup restored to a *different* machine therefore does **not** impersonate the original — it is a read-only copy of history until the admin enrolls that machine as a new device.

---

## 7. Retention / purge (admin policy, optional)

`policy_bundle.retention = { max_age_days: null | N, max_db_mb: null | N, purge_attachments_first: true }`. Purging deletes `events`/`messages` older than N days in lamport order and records a `purge_marker` in `sync_frontier.missing_ranges` as *intentionally absent* (so peers do not keep offering them). Default: no purge.

---

## 8. Migrations after `0001_initial.sql`

Each is additive: no existing table or row is rewritten.

| Migration | Adds |
|---|---|
| `0002_reaction_tombstones.sql` | removed reactions are kept as tombstones so that a late "add" cannot bring one back |
| `0003_device_presence.sql` (E1) | `device_presence`: when this device last had an authenticated connection to each device |
| `0004_broadcasts.sql` (E3) | `broadcasts` (one row per broadcast: audience, departments, sender, recipient count, directory version) and `broadcast_recipients` (one row per addressed employee: `delivered_ms`, `read_ms`) |
| `0005_channels.sql` (E4b) | `channels` (one row per department channel: its department, creator, creation time) and `channel_grants` (who may create channels, copied from the signed directory each time it is applied; revoked grants are kept) |
| `0006_reaction_notifications.sql` (E6) | columns `actor`, `emoji` and `dedupe_key` on `notifications`, with a unique index on the key: one notification per message, person and emoji. The table is this device's own record and is never synchronized |
| `0007_deletions.sql` (E8) | `hidden_messages` (delete for me; local, never synchronized), `message_deletions` (which event deleted a message and under which rule) and `deletion_targets` (on the issuing device: each device the deletion was sent to and when it confirmed) |

A broadcast is a row of `conversations` with `kind` `broadcast_all`, `broadcast_dept` or
`broadcast_custom`. Its members are in `conversation_members` (sender `admin`,
recipients `member`), and its text is the row of `messages` whose `message_id` equals
the conversation id, so full-text search, reactions, deletion and read markers need
nothing new. `broadcast_recipients.delivered_ms` is this device's own knowledge (an
acknowledgement, a sync frontier or a read marker from that employee); `NULL` means
"not known here".

A department channel is a row of `conversations` with `kind` `channel` and its name
in `title`. Its rows in `conversation_members` are not written by events: they are
rewritten from `users` (active employees of the channel's department) whenever a
directory is applied, and the rows of people who left the department are deleted.

A database written by a newer build is refused by an older one (rule 5), so after
installing a build with migration 0004 the previous build can no longer open that
data directory.
