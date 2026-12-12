-- QTONZ CONNECT — migration 0012 (round H stage 3, group and channel pictures)
--
-- Additive: one nullable column; no existing row is changed.

-- The picture of a group or a department channel: a small JPEG (at most 24 KiB)
-- taken from the signed event that set it. NULL: no picture.
ALTER TABLE conversations ADD COLUMN avatar BLOB;
