-- Version 1 to 2.
CREATE TABLE known_devices (
  user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  hash BLOB NOT NULL,
  last_day INTEGER NOT NULL,
  PRIMARY KEY (user_id, hash)
) STRICT, WITHOUT ROWID;

ALTER TABLE notices ADD COLUMN urgent INTEGER NOT NULL DEFAULT 0;
ALTER TABLE notices ADD COLUMN network BLOB;
UPDATE notices SET urgent = 1 WHERE reason IN ('me', 'person', 'plate');
CREATE INDEX notices_photo ON notices(photo_id, decided_at);

-- Trust lost under the rules of version 1 comes back to the new floor.
UPDATE users SET trust = 0.3 WHERE trust < 0.3;
