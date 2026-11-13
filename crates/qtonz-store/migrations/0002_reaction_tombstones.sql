-- QTONZ CONNECT — migration 0002
-- A removed reaction must be remembered (with the lamport of the removal) so that an
-- older "add" arriving later cannot resurrect it (docs/02 §6.5).
ALTER TABLE reactions ADD COLUMN removed INTEGER NOT NULL DEFAULT 0;
