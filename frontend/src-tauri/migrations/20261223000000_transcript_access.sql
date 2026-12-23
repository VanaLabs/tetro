-- SQLite stores rowid after the indexed keys, preserving insertion order for equal times.
CREATE INDEX transcripts_by_start ON transcripts(meeting_id, audio_start_time);
-- The last end time can be looked up without reading a meeting's text or scanning its rows.
CREATE INDEX transcripts_by_end ON transcripts(meeting_id, audio_end_time);
