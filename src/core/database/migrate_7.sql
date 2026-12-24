-- A phone belongs to the session that registered it, and leaves with it. NULL:
-- registered before, by a session that nobody wrote down.
ALTER TABLE devices ADD COLUMN session TEXT;

CREATE TRIGGER devices_leave_with_session AFTER DELETE ON refresh_tokens
WHEN NOT EXISTS (SELECT 1 FROM refresh_tokens WHERE family = OLD.family)
BEGIN
  DELETE FROM devices WHERE user_id = OLD.user_id AND (session IS NULL OR session = OLD.family);
END;
