-- QTONZ CONNECT — migration 0004 (enhancement E3, broadcasts)
--
-- A broadcast is a conversation of its own (`conversations.kind` is `broadcast_all`,
-- `broadcast_dept` or `broadcast_custom`) made by one signed event that names its
-- recipients. Its text is an ordinary row of `messages` whose id is the conversation
-- id, so search, reactions, deletion and read markers work as for any message.
--
-- Additive: no existing table or row is changed.

CREATE TABLE broadcasts (
  conversation_id    BLOB    PRIMARY KEY REFERENCES conversations(conversation_id) ON DELETE CASCADE,
  -- `everyone` | `departments` | `selected`
  audience           TEXT    NOT NULL,
  -- JSON array of department ids (audience `departments` only).
  departments        TEXT    NOT NULL DEFAULT '[]',
  sender_employee    TEXT    NOT NULL,
  sender_device      BLOB    NOT NULL,
  recipient_count    INTEGER NOT NULL,
  -- Directory version the sender resolved the audience against.
  directory_version  INTEGER NOT NULL DEFAULT 0,
  created_ms         INTEGER NOT NULL
) WITHOUT ROWID;
CREATE INDEX idx_broadcasts_recent ON broadcasts(created_ms DESC);

-- One row per addressed employee (never the sender).
--
-- `delivered_ms`: when THIS device first learned that one of the employee's devices
-- stores the broadcast: its acknowledgement, its sync frontier, or a read marker from
-- it. NULL means "not known here", not "not delivered".
-- `read_ms`: time of the employee's first read marker, by the clock of their device.
CREATE TABLE broadcast_recipients (
  conversation_id    BLOB    NOT NULL REFERENCES broadcasts(conversation_id) ON DELETE CASCADE,
  employee_id        TEXT    NOT NULL,
  delivered_ms       INTEGER,
  read_ms            INTEGER,
  PRIMARY KEY (conversation_id, employee_id)
) WITHOUT ROWID;
CREATE INDEX idx_broadcast_recipients_employee ON broadcast_recipients(employee_id);
