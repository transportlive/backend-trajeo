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
  last_active_day INTEGER NOT NULL,
  -- What the account may do. Being a moderator is something else.
  kind TEXT NOT NULL DEFAULT 'user'
    CHECK (kind IN ('user', 'merchant', 'administration', 'admin')),
  -- NULL unless an admin suspended it.
  suspended_at INTEGER,
  -- Of the e-mails, set by the app.
  language TEXT NOT NULL DEFAULT 'fr' CHECK (language IN ('fr', 'nl', 'en')),
  -- When its owner opened a link sent to the address. NULL: nobody proved it.
  email_verified_at INTEGER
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

CREATE INDEX users_kind ON users(kind);

-- What the admins did to accounts. Of the account, its id only: never an address or a name.
CREATE TABLE admin_log (
  id INTEGER PRIMARY KEY,
  at INTEGER NOT NULL,
  -- `operator` for a command run on the server.
  admin TEXT NOT NULL,
  account TEXT NOT NULL,
  action TEXT NOT NULL,
  reason TEXT NOT NULL,
  -- The name that the admin had then: he may change it, or leave.
  admin_name TEXT NOT NULL DEFAULT ''
) STRICT;
CREATE INDEX admin_log_account ON admin_log(account);

-- Nobody rewrites it, whatever the code does: lines only leave after a year.
CREATE TRIGGER admin_log_is_not_changed BEFORE UPDATE ON admin_log
BEGIN
  SELECT RAISE(ABORT, 'the log is not changed');
END;
CREATE TRIGGER admin_log_is_kept BEFORE DELETE ON admin_log
WHEN OLD.at > unixepoch() - 365 * 86400
BEGIN
  SELECT RAISE(ABORT, 'the log is kept for a year');
END;

-- How many accounts an admin opened on a day. One line of the log says it afterwards.
CREATE TABLE admin_reads (
  day INTEGER NOT NULL,
  admin TEXT NOT NULL,
  opened INTEGER NOT NULL,
  PRIMARY KEY (day, admin)
) STRICT, WITHOUT ROWID;

-- An administration that asks for its kind of account. One request a person.
CREATE TABLE administration_requests (
  user_id TEXT PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
  organisation TEXT NOT NULL,
  position TEXT NOT NULL,
  email TEXT NOT NULL,
  reason TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  state TEXT NOT NULL CHECK (state IN ('new', 'accepted', 'refused')),
  -- NULL while it is new.
  decided_at INTEGER,
  -- What the admin answers to the person.
  answer TEXT NOT NULL DEFAULT '',
  -- An answer is for the request that was read, not for another one sent since.
  request_id TEXT NOT NULL DEFAULT ''
) STRICT;
CREATE UNIQUE INDEX administration_requests_id ON administration_requests(request_id);
CREATE INDEX administration_requests_state ON administration_requests(state, created_at);

-- Screens of merchants and administrations.
CREATE TABLE boards (
  id TEXT PRIMARY KEY,
  user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  name TEXT NOT NULL,
  content TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL,
  -- SHA-256 of the secret of its display link, which itself is kept nowhere.
  link_hash BLOB UNIQUE,
  link_created_at INTEGER,
  -- A day, not a time: enough to find a link that nobody uses.
  link_used_day INTEGER
) STRICT;
CREATE INDEX boards_user ON boards(user_id);

-- Televisions connected to a board with a code that they showed.
CREATE TABLE televisions (
  id TEXT PRIMARY KEY,
  board_id TEXT NOT NULL REFERENCES boards(id) ON DELETE CASCADE,
  name TEXT NOT NULL,
  -- SHA-256 of the secret that it had while it waited, until it has used the next one.
  waiting_hash BLOB UNIQUE,
  -- SHA-256 of the secret with which it shows the board, once it came for it.
  hash BLOB UNIQUE,
  created_at INTEGER NOT NULL,
  -- A day, not a time.
  used_day INTEGER
) STRICT;
CREATE INDEX televisions_board ON televisions(board_id);

-- Totals of a day for the whole service. Nothing about an account.
CREATE TABLE usage_days (
  day INTEGER NOT NULL,
  name TEXT NOT NULL,
  value INTEGER NOT NULL,
  PRIMARY KEY (day, name)
) STRICT, WITHOUT ROWID;

-- Counted as they happen: afterwards, only the last day of each account is known.
CREATE TRIGGER accounts_are_counted AFTER INSERT ON users
BEGIN
  INSERT INTO usage_days VALUES (NEW.last_active_day, 'new_accounts', 1)
    ON CONFLICT DO UPDATE SET value = value + 1;
  INSERT INTO usage_days VALUES (NEW.last_active_day, 'active_accounts', 1)
    ON CONFLICT DO UPDATE SET value = value + 1;
END;
CREATE TRIGGER active_accounts_are_counted AFTER UPDATE OF last_active_day ON users
WHEN NEW.last_active_day > OLD.last_active_day
BEGIN
  INSERT INTO usage_days VALUES (NEW.last_active_day, 'active_accounts', 1)
    ON CONFLICT DO UPDATE SET value = value + 1;
END;

-- Is the service sending e-mails, and the last day on which the admins were reminded of
-- the requests that wait. One row, written at each start.
CREATE TABLE mail_state (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  is_on INTEGER NOT NULL DEFAULT 0,
  reminded_day INTEGER NOT NULL DEFAULT 0
) STRICT;
INSERT INTO mail_state (id) VALUES (1);

-- E-mails that wait. The text and the secret of a link are made when the message
-- leaves: neither is ever here. A row goes away as soon as its message is sent.
CREATE TABLE mails (
  -- Never given twice: the end of one message must not touch the next.
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  -- The same at each attempt, so that a server can tell a message sent twice.
  message_id TEXT NOT NULL,
  kind TEXT NOT NULL,
  -- Which part of the limit of the day it uses, see `Share`.
  part TEXT NOT NULL,
  -- NULL for a forgotten password, which may be about no account, and for an account
  -- that an admin deleted.
  user_id TEXT REFERENCES users(id) ON DELETE CASCADE,
  address TEXT NOT NULL,
  language TEXT NOT NULL,
  -- What the text needs, in JSON: a reason, a number.
  content TEXT NOT NULL,
  attempts INTEGER NOT NULL DEFAULT 0,
  next_at INTEGER NOT NULL,
  -- Of no use afterwards.
  expires_at INTEGER NOT NULL
) STRICT;
CREATE INDEX mails_next ON mails(next_at);
CREATE INDEX mails_user ON mails(user_id);

-- What left in the last 24 hours, for the limits. Of the mailbox and of the account,
-- keyed hashes.
CREATE TABLE mail_sendings (
  id INTEGER PRIMARY KEY,
  at INTEGER NOT NULL,
  mailbox BLOB NOT NULL,
  -- NULL when the account is gone.
  account BLOB,
  part TEXT NOT NULL
) STRICT;
CREATE INDEX mail_sendings_at ON mail_sendings(at);
CREATE INDEX mail_sendings_mailbox ON mail_sendings(mailbox, at);
CREATE INDEX mail_sendings_account ON mail_sendings(account, at);

-- Links sent by e-mail, each good once. Only the hash of their secret.
CREATE TABLE mail_links (
  hash BLOB PRIMARY KEY,
  -- Hash of what replaced the secret when the link was opened: the browser keeps the
  -- address of the page, which opens nothing any more.
  opened BLOB UNIQUE,
  user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  purpose TEXT NOT NULL CHECK (purpose IN ('password', 'address')),
  expires_at INTEGER NOT NULL
) STRICT;
CREATE INDEX mail_links_user ON mail_links(user_id, purpose);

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
