-- Round H, stage 6: accepting a file before it is transferred, and Received Files
-- (docs/11 §6).
--
-- `attachments.state` gains values; the column is free text, so nothing is changed
-- here for that: `remote` now reads "waiting for this device to accept", and
-- `declined`, `paused`, `interrupted` and `cancelled` join `downloading`, `local`
-- and `failed`.

-- Where the user's own copy was placed (Documents/Received Files/<conversation>/…).
-- NULL: not downloaded through a transfer on this device, or the copy could not be
-- made (`copy_error` says why).
ALTER TABLE attachments ADD COLUMN received_path TEXT;
-- When the verified download finished on this device. NULL for a file this device
-- sent, and for one it holds only because another message brought the same bytes.
ALTER TABLE attachments ADD COLUMN downloaded_ms INTEGER;
ALTER TABLE attachments ADD COLUMN copy_error TEXT;
-- Why the last attempt ended as `failed` or `interrupted`.
ALTER TABLE attachments ADD COLUMN transfer_error TEXT;
-- Bytes of the partial file when the transfer last stopped (paused, interrupted,
-- failed); what a resume starts from.
ALTER TABLE attachments ADD COLUMN partial_bytes INTEGER NOT NULL DEFAULT 0;

CREATE INDEX idx_attachments_downloaded ON attachments(downloaded_ms) WHERE downloaded_ms IS NOT NULL;

-- What each recipient answered about a file of a message (event kind 9,
-- `FileResponse`): the answer with the highest (lamport, created_ms, event_id)
-- of an employee stands.
CREATE TABLE file_responses (
  attachment_id      BLOB    NOT NULL,
  message_id         BLOB    NOT NULL,
  employee_id        TEXT    NOT NULL,
  conversation_id    BLOB    NOT NULL,
  -- accepted | declined | completed | failed | cancelled
  status             TEXT    NOT NULL,
  lamport            INTEGER NOT NULL,
  created_ms         INTEGER NOT NULL,
  event_id           BLOB    NOT NULL,
  PRIMARY KEY (attachment_id, message_id, employee_id)
);
CREATE INDEX idx_file_responses_message ON file_responses(message_id);
CREATE INDEX idx_file_responses_conversation ON file_responses(conversation_id);
