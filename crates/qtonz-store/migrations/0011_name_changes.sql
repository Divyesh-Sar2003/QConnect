-- QTONZ CONNECT — migration 0011 (module F7, display name change)
--
-- Additive: no existing table or row is changed.

-- The newest name change of each employee that this device has accepted, with the
-- signed record as it was received, so that it can be handed on unchanged.
CREATE TABLE name_changes (
  employee_id        TEXT    PRIMARY KEY,
  display_name       TEXT    NOT NULL,
  revision           INTEGER NOT NULL,
  changed_ms         INTEGER NOT NULL,
  device_id          BLOB    NOT NULL,
  record             BLOB    NOT NULL
) WITHOUT ROWID;

-- Every accepted change, for Administration: who, from what, to what, when, on
-- which device, and when it reached this device.
CREATE TABLE name_change_history (
  id                 INTEGER PRIMARY KEY AUTOINCREMENT,
  employee_id        TEXT    NOT NULL,
  revision           INTEGER NOT NULL,
  old_name           TEXT    NOT NULL,
  new_name           TEXT    NOT NULL,
  changed_ms         INTEGER NOT NULL,
  device_id          BLOB    NOT NULL,
  received_ms        INTEGER NOT NULL,
  UNIQUE (employee_id, revision, device_id)
);
