-- Filled from the saved recording on first library load, including older meetings.
ALTER TABLE meetings ADD COLUMN recording_duration_seconds REAL;
