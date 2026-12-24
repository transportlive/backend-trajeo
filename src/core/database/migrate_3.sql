-- Version 2 to 3.
CREATE TABLE zones (
  id TEXT PRIMARY KEY,
  user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  name TEXT NOT NULL,
  lat REAL NOT NULL,
  lon REAL NOT NULL,
  radius INTEGER NOT NULL,
  created_at INTEGER NOT NULL
) STRICT;
CREATE INDEX zones_user ON zones(user_id);

CREATE TABLE commutes (
  id TEXT PRIMARY KEY,
  user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  name TEXT NOT NULL,
  from_stop TEXT NOT NULL,
  to_stop TEXT NOT NULL,
  -- JSON list; empty = every line.
  routes TEXT NOT NULL,
  -- Bit 0 = Monday.
  days INTEGER NOT NULL,
  from_minute INTEGER NOT NULL,
  to_minute INTEGER NOT NULL,
  created_at INTEGER NOT NULL
) STRICT;
CREATE INDEX commutes_user ON commutes(user_id);

-- JSON list of widgets, as the app sent it once checked.
CREATE TABLE dashboards (
  user_id TEXT PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
  widgets TEXT NOT NULL
) STRICT;

ALTER TABLE progress ADD COLUMN reports INTEGER NOT NULL DEFAULT 0;
-- Older reports are only known when someone agreed.
UPDATE progress SET reports = confirmed + seconded;
