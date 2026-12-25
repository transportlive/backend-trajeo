-- The name that an admin had when he acted: he may change it, or leave.
ALTER TABLE admin_log ADD COLUMN admin_name TEXT NOT NULL DEFAULT '';

-- How many accounts an admin opened on a day. One line of the log says it afterwards.
CREATE TABLE admin_reads (
  day INTEGER NOT NULL,
  admin TEXT NOT NULL,
  opened INTEGER NOT NULL,
  PRIMARY KEY (day, admin)
) STRICT, WITHOUT ROWID;

-- An answer is for the request that was read, not for another one sent since.
ALTER TABLE administration_requests ADD COLUMN request_id TEXT NOT NULL DEFAULT '';
UPDATE administration_requests SET request_id = lower(hex(randomblob(16)));
CREATE UNIQUE INDEX administration_requests_id ON administration_requests(request_id);
