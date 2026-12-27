-- The recording's timestamps are usable as soon as the meeting is committed.
-- Cleared only in the transaction that moves them into meeting_marks.
ALTER TABLE meetings ADD COLUMN pending_marks TEXT;
