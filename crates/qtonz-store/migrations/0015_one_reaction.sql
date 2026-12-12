-- QTONZ CONNECT — migration 0015 (round H, stage 10: one reaction per person)
--
-- A person has at most one reaction on a message. Which one is in force is worked
-- out from the `reactions` rows when they are read (the row of that person that is
-- not removed and has the highest lamport, time, emoji), so the reactions
-- themselves need no change here: a message that carries several from one person
-- shows the winning one from now on, and the rows stay as the events wrote them.
--
-- The notifications do need one: until now there was one per person, message AND
-- emoji. Keep one per person and message — the one of the reaction in force if
-- there is one, otherwise the newest — and let it show the reaction in force.
-- Nothing is added; `dedupe_key` of the rows that stay is left as it is (new rows
-- are written with a key without the emoji, which cannot collide with an old one).

DELETE FROM notifications
WHERE kind = 'reaction' AND EXISTS (
  SELECT 1 FROM notifications o
  WHERE o.kind = 'reaction'
    AND o.message_id = notifications.message_id
    AND o.actor = notifications.actor
    AND o.id != notifications.id
    AND (
      o.emoji IS (SELECT r.emoji FROM reactions r
                  WHERE r.message_id = notifications.message_id AND r.employee_id = notifications.actor AND r.removed = 0
                  ORDER BY r.lamport DESC, r.created_ms DESC, r.emoji DESC LIMIT 1),
      o.ts_ms, o.id
    ) > (
      notifications.emoji IS (SELECT r.emoji FROM reactions r
                  WHERE r.message_id = notifications.message_id AND r.employee_id = notifications.actor AND r.removed = 0
                  ORDER BY r.lamport DESC, r.created_ms DESC, r.emoji DESC LIMIT 1),
      notifications.ts_ms, notifications.id
    )
);

UPDATE notifications
SET emoji = COALESCE(
  (SELECT r.emoji FROM reactions r
   WHERE r.message_id = notifications.message_id AND r.employee_id = notifications.actor AND r.removed = 0
   ORDER BY r.lamport DESC, r.created_ms DESC, r.emoji DESC LIMIT 1),
  emoji)
WHERE kind = 'reaction';
