-- QTONZ CONNECT — migration 0006 (enhancement E6, reaction notifications)
--
-- The `notifications` table has existed since migration 0001 and was never written.
-- A notification of kind `reaction` says: `actor` reacted with `emoji` to the message
-- `message_id`, which this employee wrote. It is this device's own record; it is not
-- sent to anyone, and whether it has been read is known to this device only.
--
-- `dedupe_key` makes the same reaction notify once, however often its event is
-- received or the conversation's view is rebuilt from the log.
--
-- Additive: no existing row is changed.

ALTER TABLE notifications ADD COLUMN actor TEXT;
ALTER TABLE notifications ADD COLUMN emoji TEXT;
ALTER TABLE notifications ADD COLUMN dedupe_key TEXT;
CREATE UNIQUE INDEX idx_notifications_dedupe ON notifications(dedupe_key) WHERE dedupe_key IS NOT NULL;
