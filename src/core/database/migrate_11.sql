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
