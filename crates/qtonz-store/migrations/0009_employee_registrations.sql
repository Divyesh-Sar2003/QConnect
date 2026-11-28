-- QTONZ CONNECT — migration 0009 (module F5, automatic employee IDs)
--
-- Additive: no existing table or row is changed.

-- Every employee ID this device has ever seen allocated, with the random
-- registration id that came with it. Rows are never changed or removed: a later
-- directory that attaches the same employee ID to a different registration is a
-- duplicate allocation, and is refused.
CREATE TABLE employee_registrations (
  employee_id        TEXT    PRIMARY KEY,
  registration_id    TEXT    NOT NULL,
  registered_ms      INTEGER NOT NULL,
  registered_by      TEXT    NOT NULL,
  first_seen_version INTEGER NOT NULL
) WITHOUT ROWID;
