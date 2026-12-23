-- The same transaction that purges Trash schedules file cleanup on this device.
ALTER TABLE local_deletion_cleanup ADD COLUMN pending_files TEXT;
