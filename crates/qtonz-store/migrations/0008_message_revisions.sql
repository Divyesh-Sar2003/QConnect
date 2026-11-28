-- QTONZ CONNECT — migration 0008 (module F4, edit history)
--
-- Additive: no existing table or row is changed.

-- Every text a message has had. One row per edit event that this device has
-- received, whether or not it won against a concurrent edit, plus one row for the
-- text the message was first sent with (`event_id` = the message id, `lamport` 0).
--
-- No revision number is stored: it is the position of the row when the rows of a
-- message are ordered by (lamport, edited_ms, text), which is the order the conflict
-- rule uses. Every device that holds the same edits therefore shows the same numbers.
--
-- Rows of a message are removed when the message is deleted for everyone.
CREATE TABLE message_revisions (
  message_id         BLOB    NOT NULL,
  event_id           BLOB    NOT NULL,
  lamport            INTEGER NOT NULL,
  edited_ms          INTEGER NOT NULL,
  text               TEXT    NOT NULL,
  PRIMARY KEY (message_id, event_id)
) WITHOUT ROWID;
