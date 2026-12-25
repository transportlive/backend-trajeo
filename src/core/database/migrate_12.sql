-- Language of the e-mails, set by the app.
ALTER TABLE users ADD COLUMN language TEXT NOT NULL DEFAULT 'fr'
  CHECK (language IN ('fr', 'nl', 'en'));
-- When its owner opened a link sent to the address of the account. NULL for the
-- accounts made before: they go on as they were.
ALTER TABLE users ADD COLUMN email_verified_at INTEGER;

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
  id INTEGER PRIMARY KEY,
  -- The same at each attempt, so that a server can tell a message sent twice.
  message_id TEXT NOT NULL,
  kind TEXT NOT NULL,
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

-- What left in the last 24 hours, for the limits. Of the mailbox, a keyed hash.
CREATE TABLE mail_sendings (
  id INTEGER PRIMARY KEY,
  at INTEGER NOT NULL,
  mailbox BLOB NOT NULL,
  kind TEXT NOT NULL
) STRICT;
CREATE INDEX mail_sendings_at ON mail_sendings(at);
CREATE INDEX mail_sendings_mailbox ON mail_sendings(mailbox, at);

-- Links sent by e-mail, each good once. Only the hash of their secret.
CREATE TABLE mail_links (
  hash BLOB PRIMARY KEY,
  user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  purpose TEXT NOT NULL CHECK (purpose IN ('password', 'address')),
  expires_at INTEGER NOT NULL
) STRICT;
CREATE INDEX mail_links_user ON mail_links(user_id, purpose);
