-- QTONZ CONNECT — migration 0010 (module F6, installation details)
--
-- Additive: no existing table or row is changed.

-- One row per application version that has run on this computer, written the first
-- time that version starts. The first start of a version after another one ran here
-- is what Profile shows as the last update.
CREATE TABLE app_versions (
  version            TEXT    PRIMARY KEY,
  build              TEXT    NOT NULL,
  first_run_ms       INTEGER NOT NULL
) WITHOUT ROWID;
