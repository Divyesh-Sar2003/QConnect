-- QTONZ CONNECT — migration 0005 (enhancement E4b, department channels)
--
-- A department channel is a standing conversation (`conversations.kind` = `channel`)
-- for one department. Its members are not written by events: they are the active
-- employees of that department in this device's copy of the signed directory, and
-- `conversation_members` is refreshed from it whenever the directory changes.
--
-- Additive: no existing table or row is changed.

CREATE TABLE channels (
  conversation_id    BLOB    PRIMARY KEY REFERENCES conversations(conversation_id) ON DELETE CASCADE,
  department_id      TEXT    NOT NULL,
  created_by         TEXT    NOT NULL,
  created_ms         INTEGER NOT NULL
) WITHOUT ROWID;
CREATE INDEX idx_channels_department ON channels(department_id);

-- Who may create channels, copied from the signed directory each time it is applied.
-- A grant is never deleted from the directory, only marked revoked, so that a channel
-- created while the grant was in force stays valid for a device that first sees it
-- much later.
CREATE TABLE channel_grants (
  employee_id        TEXT    NOT NULL,
  granted_ms         INTEGER NOT NULL,
  revoked_ms         INTEGER,
  PRIMARY KEY (employee_id, granted_ms)
) WITHOUT ROWID;
