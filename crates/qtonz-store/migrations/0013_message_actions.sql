-- QTONZ CONNECT — migration 0013 (round H, stage 4: message actions)
--
-- Additive: new columns with defaults and one new table. No message is removed.

-- A forwarded message names who wrote the original (docs/11 §4). NULL for every
-- message that is not a forward, and for everything stored before this migration.
ALTER TABLE messages ADD COLUMN forwarded_from_employee TEXT;
ALTER TABLE messages ADD COLUMN forwarded_from_name TEXT;

-- "Mark as unread": the Lamport value from which this employee wants the
-- conversation shown as unread again. Local to this device, never sent; NULL when
-- nothing is marked. Cleared when the conversation is read.
ALTER TABLE conversations ADD COLUMN marked_unread_from INTEGER;

-- "Delete chat": everything up to this Lamport value was removed from this device's
-- view when the chat was deleted here (the messages themselves are listed in
-- `hidden_messages`; this also hides the group's change notices up to that point).
-- Local to this device. `is_archived` (unused until now) keeps a deleted chat out of
-- the list until a new message arrives in it.
ALTER TABLE conversations ADD COLUMN cleared_lamport INTEGER NOT NULL DEFAULT 0;

-- Saved Messages: this employee's own collection, a snapshot of each saved message
-- that stays when the chat it came from is deleted on this device. Local only:
-- nothing about saving is sent to anyone. `attachments` is a JSON list of
-- {attachment_id (hex), name, size, mime}. When the original is deleted for
-- everyone, `text` becomes NULL, `attachments` '[]' and `deleted` 1.
CREATE TABLE saved_messages (
  message_id         BLOB    PRIMARY KEY,
  conversation_id    BLOB    NOT NULL,
  conversation_title TEXT    NOT NULL,
  conversation_kind  TEXT    NOT NULL,
  sender_employee    TEXT    NOT NULL,
  sender_name        TEXT    NOT NULL,
  text               TEXT,
  created_ms         INTEGER NOT NULL,
  saved_ms           INTEGER NOT NULL,
  attachments        TEXT    NOT NULL DEFAULT '[]',
  deleted            INTEGER NOT NULL DEFAULT 0
) WITHOUT ROWID;
CREATE INDEX idx_saved_messages_recent ON saved_messages(saved_ms DESC);

-- Saved Messages replaces "Starred": every star becomes a saved message, so nobody
-- loses one. The time of saving is not known for a star; the time of this migration
-- stands in for it, with the message's own time breaking the tie in the list.
-- Not a message this employee deleted "for me" (`hidden_messages`): it stays gone.
-- (That condition was added in place after a review, before this migration had
-- been part of any released installer: docs/11 section 8, finding 5.)
INSERT OR IGNORE INTO saved_messages
  (message_id, conversation_id, conversation_title, conversation_kind, sender_employee, sender_name,
   text, created_ms, saved_ms, attachments)
SELECT m.message_id, m.conversation_id,
       COALESCE(
         c.title,
         (SELECT u.display_name FROM conversation_members cm
            JOIN users u ON u.employee_id = cm.employee_id
           WHERE cm.conversation_id = c.conversation_id
             AND cm.employee_id != (SELECT employee_id FROM local_identity WHERE id = 1)
           LIMIT 1),
         'Conversation'),
       c.kind, m.sender_employee,
       COALESCE((SELECT u.display_name FROM users u WHERE u.employee_id = m.sender_employee), ''),
       m.text, m.created_ms,
       CAST(strftime('%s', 'now') AS INTEGER) * 1000,
       COALESCE(
         (SELECT json_group_array(json_object(
                   'attachment_id', lower(hex(a.attachment_id)),
                   'name', a.name, 'size', a.size, 'mime', a.mime))
            FROM attachments a WHERE a.message_id = m.message_id),
         '[]')
FROM messages m JOIN conversations c ON c.conversation_id = m.conversation_id
WHERE m.is_starred = 1 AND m.deleted_ms IS NULL
  AND NOT EXISTS (SELECT 1 FROM hidden_messages h WHERE h.message_id = m.message_id);
