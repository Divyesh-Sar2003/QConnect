-- QTONZ CONNECT — migration 0003 (enhancement E1, Active Employees)
--
-- What this device last knew, from an authenticated connection, about each other
-- device. Kept so that "last seen" survives a restart. It is this device's own
-- observation: nothing here is received from, or sent to, anyone.
--
-- `devices.last_seen_ms` is not used for this: it is also updated by discovery
-- packets, which are not proof that the device was really there.
CREATE TABLE device_presence (
  device_id          BLOB    PRIMARY KEY,
  -- When the current or most recent authenticated connection was established.
  last_connected_ms  INTEGER,
  -- The last moment that connection was known to be alive.
  last_seen_ms       INTEGER NOT NULL,
  -- `online` | `away` | `busy` | `dnd`: the presence it reported last.
  last_presence      TEXT    NOT NULL DEFAULT 'online'
) WITHOUT ROWID;
