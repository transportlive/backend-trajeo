CREATE TABLE users (
  id TEXT PRIMARY KEY,
  email TEXT NOT NULL UNIQUE,
  password TEXT NOT NULL,
  display_name TEXT NOT NULL,
  moderator INTEGER NOT NULL DEFAULT 0,
  created_at INTEGER NOT NULL,
  terms_version TEXT NOT NULL,
  terms_accepted_at INTEGER NOT NULL,
  gamification INTEGER NOT NULL DEFAULT 1,
  trust REAL NOT NULL DEFAULT 1.0,
  last_active_day INTEGER NOT NULL
) STRICT;

-- Only hashes. All tokens of one sign-in share a family.
CREATE TABLE refresh_tokens (
  hash BLOB PRIMARY KEY,
  user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  family TEXT NOT NULL,
  expires_at INTEGER NOT NULL,
  used INTEGER NOT NULL DEFAULT 0
) STRICT;
CREATE INDEX refresh_tokens_family ON refresh_tokens(family);
CREATE INDEX refresh_tokens_user ON refresh_tokens(user_id);

CREATE TABLE favorites (
  user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  kind TEXT NOT NULL CHECK (kind IN ('route', 'stop')),
  id TEXT NOT NULL,
  alerts INTEGER NOT NULL,
  delay_minutes INTEGER,
  -- Bit 0 = Monday.
  days INTEGER NOT NULL,
  from_minute INTEGER,
  to_minute INTEGER,
  created_at INTEGER NOT NULL,
  PRIMARY KEY (user_id, kind, id)
) STRICT, WITHOUT ROWID;

CREATE TABLE devices (
  push_token TEXT PRIMARY KEY,
  user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  platform TEXT NOT NULL
) STRICT;
CREATE INDEX devices_user ON devices(user_id);

-- Reports of signed-in riders, kept only until points are settled.
CREATE TABLE reports (
  user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  trip_id TEXT NOT NULL,
  day INTEGER NOT NULL,
  level INTEGER NOT NULL,
  at INTEGER NOT NULL,
  PRIMARY KEY (user_id, trip_id, day)
) STRICT, WITHOUT ROWID;

-- Two accounts that confirmed each other recently. Purged after a week.
CREATE TABLE confirmations (
  first_user TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  second_user TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  day INTEGER NOT NULL,
  PRIMARY KEY (first_user, second_user)
) STRICT, WITHOUT ROWID;

-- Counters only: no dates, no trips.
CREATE TABLE progress (
  user_id TEXT PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
  points INTEGER NOT NULL DEFAULT 0,
  confirmed INTEGER NOT NULL DEFAULT 0,
  seconded INTEGER NOT NULL DEFAULT 0,
  seats INTEGER NOT NULL DEFAULT 0
) STRICT;

CREATE TABLE photos (
  id TEXT PRIMARY KEY,
  user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  route_id TEXT NOT NULL,
  vehicle_model TEXT,
  status TEXT NOT NULL CHECK (status IN ('pending', 'approved', 'rejected', 'removed')),
  reason TEXT,
  license_version TEXT NOT NULL,
  license_accepted_at INTEGER NOT NULL,
  open_data INTEGER NOT NULL,
  created_at INTEGER NOT NULL,
  decided_at INTEGER
) STRICT;
CREATE INDEX photos_status ON photos(status, created_at);
CREATE INDEX photos_user ON photos(user_id);

-- Notices under article 16 of the DSA.
CREATE TABLE notices (
  id TEXT PRIMARY KEY,
  photo_id TEXT NOT NULL,
  reason TEXT NOT NULL,
  explanation TEXT NOT NULL,
  contact_name TEXT,
  contact_email TEXT,
  received_at INTEGER NOT NULL,
  decision TEXT,
  decision_reason TEXT,
  decided_at INTEGER
) STRICT;

CREATE TABLE moderation_log (
  id INTEGER PRIMARY KEY,
  at INTEGER NOT NULL,
  moderator TEXT NOT NULL,
  subject TEXT NOT NULL,
  decision TEXT NOT NULL,
  reason TEXT NOT NULL
) STRICT;

CREATE TABLE sent_notifications (
  user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  key TEXT NOT NULL,
  subject TEXT NOT NULL,
  day INTEGER NOT NULL,
  delay INTEGER NOT NULL,
  PRIMARY KEY (user_id, key)
) STRICT, WITHOUT ROWID;

-- Punctuality per month, route, stop and hour of day.
CREATE TABLE punctuality (
  month TEXT NOT NULL,
  route_id TEXT NOT NULL,
  stop_id TEXT NOT NULL,
  hour INTEGER NOT NULL,
  passages INTEGER NOT NULL,
  delay_sum INTEGER NOT NULL,
  on_time INTEGER NOT NULL,
  PRIMARY KEY (month, route_id, stop_id, hour)
) STRICT, WITHOUT ROWID;
