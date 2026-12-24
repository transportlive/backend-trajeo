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
