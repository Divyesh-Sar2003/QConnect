-- QTONZ CONNECT — migration 0001 (docs/04-database-schema.md §2)
-- Applied inside one transaction; user_version is set by the migrator.

-- ============================================================================
-- IDENTITY & ORGANIZATION
-- ============================================================================

CREATE TABLE local_identity (
  id                 INTEGER PRIMARY KEY CHECK (id = 1),
  device_id          BLOB    NOT NULL,
  device_pubkey      BLOB    NOT NULL,
  device_name        TEXT    NOT NULL,
  org_id             BLOB,
  org_pubkey         BLOB,
  employee_id        TEXT,
  auth_cert          BLOB,
  enrollment_state   TEXT    NOT NULL DEFAULT 'none',
  is_org_key_holder  INTEGER NOT NULL DEFAULT 0,
  created_ms         INTEGER NOT NULL,
  updated_ms         INTEGER NOT NULL
);

CREATE TABLE users (
  employee_id        TEXT    PRIMARY KEY,
  display_name       TEXT    NOT NULL,
  department_id      TEXT,
  designation        TEXT,
  email              TEXT,
  avatar_sha256      BLOB,
  is_admin           INTEGER NOT NULL DEFAULT 0,
  status             TEXT    NOT NULL DEFAULT 'active',
  directory_version  INTEGER NOT NULL DEFAULT 0,
  updated_ms         INTEGER NOT NULL
);

CREATE TABLE departments (
  department_id      TEXT    PRIMARY KEY,
  name               TEXT    NOT NULL,
  description        TEXT,
  directory_version  INTEGER NOT NULL DEFAULT 0,
  updated_ms         INTEGER NOT NULL
);

CREATE TABLE devices (
  device_id          BLOB    PRIMARY KEY,
  pubkey             BLOB    NOT NULL,
  employee_id        TEXT    NOT NULL REFERENCES users(employee_id),
  device_name        TEXT    NOT NULL,
  platform           TEXT,
  auth_cert          BLOB    NOT NULL,
  auth_serial        INTEGER NOT NULL,
  auth_issued_ms     INTEGER NOT NULL,
  auth_expires_ms    INTEGER,
  status             TEXT    NOT NULL DEFAULT 'active',
  revoked_ms         INTEGER,
  revoked_reason     TEXT,
  first_seen_ms      INTEGER NOT NULL,
  last_seen_ms       INTEGER,
  updated_ms         INTEGER NOT NULL
);
CREATE INDEX idx_devices_employee ON devices(employee_id);
CREATE UNIQUE INDEX idx_devices_serial ON devices(auth_serial);

CREATE TABLE trusted_peers (
  device_id          BLOB    PRIMARY KEY REFERENCES devices(device_id) ON DELETE CASCADE,
  trust              TEXT    NOT NULL DEFAULT 'active',
  note               TEXT,
  updated_ms         INTEGER NOT NULL
);

CREATE TABLE unknown_devices (
  device_id          BLOB    PRIMARY KEY,
  pubkey             BLOB,
  claimed_employee   TEXT,
  claimed_name       TEXT,
  last_ip            TEXT,
  last_ports         TEXT,
  enroll_request     BLOB,
  sas_code           TEXT,
  first_seen_ms      INTEGER NOT NULL,
  last_seen_ms       INTEGER NOT NULL,
  seen_count         INTEGER NOT NULL DEFAULT 1
);

-- ============================================================================
-- NETWORK: ADDRESSES, MANUAL PEERS, CONNECTION LOG
-- ============================================================================

CREATE TABLE peer_addresses (
  device_id          BLOB    NOT NULL,
  ip                 TEXT    NOT NULL,
  msg_port           INTEGER NOT NULL,
  file_port          INTEGER NOT NULL,
  source             TEXT    NOT NULL,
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
  host               TEXT    NOT NULL,
  msg_port           INTEGER NOT NULL DEFAULT 37021,
  file_port          INTEGER NOT NULL DEFAULT 37022,
  origin             TEXT    NOT NULL DEFAULT 'local',
  enabled            INTEGER NOT NULL DEFAULT 1,
  last_result        TEXT,
  last_tested_ms     INTEGER,
  created_ms         INTEGER NOT NULL
);

CREATE TABLE connection_log (
  id                 INTEGER PRIMARY KEY AUTOINCREMENT,
  ts_ms              INTEGER NOT NULL,
  device_id          BLOB,
  remote_addr        TEXT,
  direction          TEXT    NOT NULL,
  phase              TEXT    NOT NULL,
  outcome            TEXT    NOT NULL,
  detail             TEXT,
  duration_ms        INTEGER
);
CREATE INDEX idx_connection_log_ts ON connection_log(ts_ms DESC);

-- ============================================================================
-- CONVERSATIONS
-- ============================================================================

CREATE TABLE conversations (
  conversation_id    BLOB    PRIMARY KEY,
  kind               TEXT    NOT NULL,
  title              TEXT,
  description        TEXT,
  image_sha256       BLOB,
  created_ms         INTEGER NOT NULL,
  created_by         TEXT,
  lamport            INTEGER NOT NULL DEFAULT 0,
  last_message_ms    INTEGER,
  last_message_id    BLOB,
  unread_count       INTEGER NOT NULL DEFAULT 0,
  is_muted           INTEGER NOT NULL DEFAULT 0,
  is_pinned          INTEGER NOT NULL DEFAULT 0,
  is_archived        INTEGER NOT NULL DEFAULT 0,
  updated_ms         INTEGER NOT NULL
);
CREATE INDEX idx_conversations_recent ON conversations(is_archived, last_message_ms DESC);

CREATE TABLE conversation_members (
  conversation_id    BLOB    NOT NULL REFERENCES conversations(conversation_id) ON DELETE CASCADE,
  employee_id        TEXT    NOT NULL,
  role               TEXT    NOT NULL DEFAULT 'member',
  joined_lamport     INTEGER NOT NULL,
  joined_ms          INTEGER NOT NULL,
  left_lamport       INTEGER,
  left_ms            INTEGER,
  PRIMARY KEY (conversation_id, employee_id, joined_lamport)
);
CREATE INDEX idx_conversation_members_current ON conversation_members(conversation_id) WHERE left_lamport IS NULL;
CREATE INDEX idx_conversation_members_by_user ON conversation_members(employee_id) WHERE left_lamport IS NULL;

CREATE TABLE groups (
  conversation_id    BLOB    PRIMARY KEY REFERENCES conversations(conversation_id) ON DELETE CASCADE,
  permissions        TEXT    NOT NULL DEFAULT '{}',
  version            INTEGER NOT NULL DEFAULT 0,
  updated_ms         INTEGER NOT NULL
);

-- ============================================================================
-- EVENT LOG (source of truth)
-- ============================================================================

CREATE TABLE events (
  id                 BLOB    PRIMARY KEY,
  conversation_id    BLOB    NOT NULL,
  author_device      BLOB    NOT NULL,
  author_employee    TEXT    NOT NULL,
  seq                INTEGER NOT NULL,
  lamport            INTEGER NOT NULL,
  created_ms         INTEGER NOT NULL,
  kind               INTEGER NOT NULL,
  body               BLOB    NOT NULL,
  signature          BLOB    NOT NULL,
  received_ms        INTEGER NOT NULL,
  received_from      BLOB,
  applied            INTEGER NOT NULL DEFAULT 0,
  UNIQUE (conversation_id, author_device, seq)
);
CREATE INDEX idx_events_conv_order ON events(conversation_id, lamport, created_ms, id);
CREATE INDEX idx_events_unapplied ON events(applied) WHERE applied = 0;

CREATE TABLE sync_frontier (
  conversation_id    BLOB    NOT NULL,
  author_device      BLOB    NOT NULL,
  max_contiguous_seq INTEGER NOT NULL DEFAULT 0,
  missing_ranges     TEXT    NOT NULL DEFAULT '[]',
  updated_ms         INTEGER NOT NULL,
  PRIMARY KEY (conversation_id, author_device)
);

CREATE TABLE peer_frontier (
  device_id          BLOB    NOT NULL,
  conversation_id    BLOB    NOT NULL,
  author_device      BLOB    NOT NULL,
  max_seq            INTEGER NOT NULL,
  updated_ms         INTEGER NOT NULL,
  PRIMARY KEY (device_id, conversation_id, author_device)
);

CREATE TABLE author_counters (
  conversation_id    BLOB    PRIMARY KEY,
  next_seq           INTEGER NOT NULL DEFAULT 1
);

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
  message_id         BLOB    PRIMARY KEY,
  conversation_id    BLOB    NOT NULL REFERENCES conversations(conversation_id) ON DELETE CASCADE,
  sender_employee    TEXT    NOT NULL,
  sender_device      BLOB    NOT NULL,
  lamport            INTEGER NOT NULL,
  created_ms         INTEGER NOT NULL,
  text               TEXT,
  text_original      TEXT,
  mentions           TEXT,
  reply_to           BLOB,
  edited_ms          INTEGER,
  edited_lamport     INTEGER,
  deleted_ms         INTEGER,
  deleted_by         TEXT,
  has_attachments    INTEGER NOT NULL DEFAULT 0,
  is_starred         INTEGER NOT NULL DEFAULT 0,
  send_state         TEXT    NOT NULL DEFAULT 'stored',
  received_ms        INTEGER NOT NULL
);
CREATE INDEX idx_messages_conv_order ON messages(conversation_id, lamport, created_ms, message_id);
CREATE INDEX idx_messages_starred ON messages(is_starred) WHERE is_starred = 1;
CREATE INDEX idx_messages_pending ON messages(send_state) WHERE send_state IN ('pending','delivered_some');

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
  lamport            INTEGER NOT NULL,
  created_ms         INTEGER NOT NULL,
  PRIMARY KEY (message_id, employee_id, emoji)
);

CREATE TABLE message_receipts (
  message_id         BLOB    NOT NULL REFERENCES messages(message_id) ON DELETE CASCADE,
  device_id          BLOB    NOT NULL,
  employee_id        TEXT    NOT NULL,
  delivered_ms       INTEGER,
  PRIMARY KEY (message_id, device_id)
);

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
  attachment_id      BLOB    NOT NULL,
  message_id         BLOB    NOT NULL REFERENCES messages(message_id) ON DELETE CASCADE,
  conversation_id    BLOB    NOT NULL,
  name               TEXT    NOT NULL,
  safe_name          TEXT    NOT NULL,
  size               INTEGER NOT NULL,
  mime               TEXT    NOT NULL,
  mime_sniffed       TEXT,
  width              INTEGER,
  height             INTEGER,
  thumb              BLOB,
  local_path         TEXT,
  state              TEXT    NOT NULL DEFAULT 'remote',
  verified_ms        INTEGER,
  PRIMARY KEY (attachment_id, message_id)
);
CREATE INDEX idx_attachments_by_id ON attachments(attachment_id);

CREATE TABLE transfers (
  transfer_id        BLOB    PRIMARY KEY,
  attachment_id      BLOB    NOT NULL,
  conversation_id    BLOB    NOT NULL,
  direction          TEXT    NOT NULL,
  peer_device        BLOB    NOT NULL,
  total_bytes        INTEGER NOT NULL,
  done_bytes         INTEGER NOT NULL DEFAULT 0,
  state              TEXT    NOT NULL,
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
  kind               TEXT    NOT NULL,
  conversation_id    BLOB,
  message_id         BLOB,
  title              TEXT    NOT NULL,
  body               TEXT,
  is_read            INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX idx_notifications_unread ON notifications(is_read, ts_ms DESC);

CREATE TABLE local_settings (
  key                TEXT    PRIMARY KEY,
  value              TEXT    NOT NULL,
  origin             TEXT    NOT NULL DEFAULT 'local',
  updated_ms         INTEGER NOT NULL
);

-- ============================================================================
-- ADMINISTRATION: POLICIES, REVOCATIONS, DIRECTORY, ACKS
-- ============================================================================

CREATE TABLE policy_documents (
  kind               TEXT    NOT NULL,
  version            INTEGER NOT NULL,
  payload            BLOB    NOT NULL,
  issued_ms          INTEGER NOT NULL,
  issued_by_device   BLOB    NOT NULL,
  received_ms        INTEGER NOT NULL,
  received_from      BLOB,
  applied            INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY (kind, version)
);

CREATE TABLE revocations (
  auth_serial        INTEGER PRIMARY KEY,
  device_id          BLOB    NOT NULL,
  employee_id        TEXT    NOT NULL,
  reason             TEXT,
  revoked_ms         INTEGER NOT NULL,
  list_version       INTEGER NOT NULL
);

CREATE TABLE policy_acks (
  device_id          BLOB    NOT NULL,
  kind               TEXT    NOT NULL,
  version            INTEGER NOT NULL,
  acked_ms           INTEGER NOT NULL,
  PRIMARY KEY (device_id, kind)
);

CREATE TABLE enrollment_requests (
  request_id         BLOB    PRIMARY KEY,
  device_id          BLOB    NOT NULL,
  device_pubkey      BLOB    NOT NULL,
  requested_employee TEXT,
  requested_name     TEXT,
  device_name        TEXT,
  platform           TEXT,
  remote_addr        TEXT,
  sas_code           TEXT,
  state              TEXT    NOT NULL DEFAULT 'pending',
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
  category           TEXT    NOT NULL,
  action             TEXT    NOT NULL,
  actor_device       BLOB,
  actor_employee     TEXT,
  subject            TEXT,
  detail             TEXT,
  severity           TEXT    NOT NULL DEFAULT 'info'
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
