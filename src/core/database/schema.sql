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

-- Devices on which a user signed in: they are let through while someone else
-- guesses passwords. Keyed hashes of the identifier chosen by the app.
CREATE TABLE known_devices (
  user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  hash BLOB NOT NULL,
  last_day INTEGER NOT NULL,
  PRIMARY KEY (user_id, hash)
) STRICT, WITHOUT ROWID;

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
  platform TEXT NOT NULL,
  -- Family of the tokens of the session that registered it. NULL = unknown.
  session TEXT
) STRICT;
CREATE INDEX devices_user ON devices(user_id);

-- Whatever ends a session: a sign-out, a new password, its age, a stolen token.
CREATE TRIGGER devices_leave_with_session AFTER DELETE ON refresh_tokens
WHEN NOT EXISTS (SELECT 1 FROM refresh_tokens WHERE family = OLD.family)
BEGIN
  DELETE FROM devices WHERE user_id = OLD.user_id AND (session IS NULL OR session = OLD.family);
END;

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
  seats INTEGER NOT NULL DEFAULT 0,
  -- Every settled report, confirmed or not.
  reports INTEGER NOT NULL DEFAULT 0
) STRICT;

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
  decided_at INTEGER,
  -- Someone recognised themselves: handled first.
  urgent INTEGER NOT NULL DEFAULT 0,
  -- Keyed hash of the sender's network, erased with the decision.
  network BLOB
) STRICT;
CREATE INDEX notices_photo ON notices(photo_id, decided_at);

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
  -- The hour first: what is counted together is written together.
  PRIMARY KEY (month, hour, route_id, stop_id)
) STRICT, WITHOUT ROWID;

-- Access to the public data with tokens that a user creates.
CREATE TABLE api_tokens (
  id TEXT PRIMARY KEY,
  user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  -- SHA-256 of the token, which itself is kept nowhere.
  hash BLOB NOT NULL UNIQUE,
  -- Its first characters, to recognise it.
  prefix TEXT NOT NULL,
  name TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  expires_at INTEGER NOT NULL,
  -- A day, not a time: enough to find a token that nobody uses.
  last_used_day INTEGER
) STRICT;
CREATE INDEX api_tokens_user ON api_tokens(user_id);

-- Units used today by all the tokens of an account, rounded up between two saves.
CREATE TABLE api_usage (
  user_id TEXT PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
  day INTEGER NOT NULL,
  used INTEGER NOT NULL
) STRICT, WITHOUT ROWID;

-- Requests to take part in the project, from the form of its site. No network
-- address, and no link with an account.
CREATE TABLE contributions (
  id TEXT PRIMARY KEY,
  kind TEXT NOT NULL,
  -- Of the form.
  language TEXT NOT NULL,
  -- GitHub username of a person, name of an institution.
  name TEXT NOT NULL,
  sector TEXT,
  contact TEXT,
  request TEXT,
  -- Words separated by spaces.
  wishes TEXT NOT NULL,
  languages TEXT NOT NULL,
  email TEXT,
  message TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  state TEXT NOT NULL,
  -- NULL while it is new.
  decided_at INTEGER,
  note TEXT NOT NULL
) STRICT;
CREATE INDEX contributions_state ON contributions(state, created_at);
