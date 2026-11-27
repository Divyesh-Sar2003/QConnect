-- QTONZ CONNECT — migration 0007 (enhancement E8, deletion)
--
-- Additive: no existing table or row is changed, and no message is removed by it.

-- "Delete for me": messages this employee no longer wants to see on this device.
-- Local only. Nothing about it is sent to anyone, and the message itself stays in the
-- event log and on every other device.
CREATE TABLE hidden_messages (
  message_id         BLOB    PRIMARY KEY,
  conversation_id    BLOB    NOT NULL,
  hidden_ms          INTEGER NOT NULL
) WITHOUT ROWID;
CREATE INDEX idx_hidden_messages_conversation ON hidden_messages(conversation_id);

-- "Delete for everyone": one row per deleted message, written when the deletion
-- event is applied. `kind` says under which rule it was allowed:
-- `author` (the sender deleted their own message) or `group_admin`.
CREATE TABLE message_deletions (
  message_id         BLOB    PRIMARY KEY,
  conversation_id    BLOB    NOT NULL,
  event_id           BLOB    NOT NULL,
  deleted_by         TEXT    NOT NULL,
  kind               TEXT    NOT NULL,
  deleted_ms         INTEGER NOT NULL
) WITHOUT ROWID;
CREATE INDEX idx_message_deletions_event ON message_deletions(event_id);

-- Kept only on the device that issued a deletion: the devices it was queued for and,
-- for each, when that device confirmed that it stores the deletion (its
-- acknowledgement, or its sync frontier). `confirmed_ms` NULL means "this device has
-- not been told", which is all that can be said about a computer that is off.
CREATE TABLE deletion_targets (
  event_id           BLOB    NOT NULL,
  device_id          BLOB    NOT NULL,
  employee_id        TEXT    NOT NULL,
  confirmed_ms       INTEGER,
  PRIMARY KEY (event_id, device_id)
) WITHOUT ROWID;
