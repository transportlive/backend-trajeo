-- Switch of a commute: its owner is told when the usual departure is cancelled.
CREATE TABLE commute_rules (
  commute_id TEXT PRIMARY KEY REFERENCES commutes(id) ON DELETE CASCADE,
  user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  minutes_before INTEGER NOT NULL,
  -- Usual time, minutes since midnight. NULL = the start of the commute.
  departure INTEGER,
  quiet_from INTEGER,
  quiet_to INTEGER,
  show_places INTEGER NOT NULL,
  language TEXT NOT NULL,
  created_at INTEGER NOT NULL
) STRICT;
CREATE INDEX commute_rules_user ON commute_rules(user_id);

-- What was found about the departure of a day. Purged after 48 hours, and gone when the
-- switch is turned off.
CREATE TABLE commute_news (
  id TEXT PRIMARY KEY,
  user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  commute_id TEXT NOT NULL REFERENCES commute_rules(commute_id) ON DELETE CASCADE,
  day INTEGER NOT NULL,
  leaves INTEGER NOT NULL,
  arrives INTEGER NOT NULL,
  -- Until when it can still change.
  ends INTEGER NOT NULL,
  -- Bits: what was told, and what is to be told.
  said INTEGER NOT NULL,
  waiting INTEGER NOT NULL,
  is_hidden INTEGER NOT NULL,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL,
  -- JSON: the trip, and the next departure.
  story TEXT NOT NULL,
  UNIQUE (commute_id, day)
) STRICT;
CREATE INDEX commute_news_user ON commute_news(user_id);
CREATE INDEX commute_news_ends ON commute_news(ends);
