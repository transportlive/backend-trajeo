-- Kinds of accounts, what admins do, and the screens of merchants and
-- administrations. Every account that exists stays a plain one.
ALTER TABLE users ADD COLUMN kind TEXT NOT NULL DEFAULT 'user'
  CHECK (kind IN ('user', 'merchant', 'administration', 'admin'));
ALTER TABLE users ADD COLUMN suspended_at INTEGER;
CREATE INDEX users_kind ON users(kind);

-- What the admins did to accounts. Ids only: never an address or a name.
CREATE TABLE admin_log (
  id INTEGER PRIMARY KEY,
  at INTEGER NOT NULL,
  -- `operator` for a command run on the server.
  admin TEXT NOT NULL,
  account TEXT NOT NULL,
  action TEXT NOT NULL,
  reason TEXT NOT NULL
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
  answer TEXT NOT NULL DEFAULT ''
) STRICT;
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
