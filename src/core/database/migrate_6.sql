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
