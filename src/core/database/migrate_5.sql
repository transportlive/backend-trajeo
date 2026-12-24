-- The hour comes before the line and the stop: every ten minutes the counters of
-- the current hour change, which were spread over the whole table. Same rows.
CREATE TABLE punctuality_by_hour (
  month TEXT NOT NULL,
  route_id TEXT NOT NULL,
  stop_id TEXT NOT NULL,
  hour INTEGER NOT NULL,
  passages INTEGER NOT NULL,
  delay_sum INTEGER NOT NULL,
  on_time INTEGER NOT NULL,
  PRIMARY KEY (month, hour, route_id, stop_id)
) STRICT, WITHOUT ROWID;
-- One pass for each hour. Sorting would need a temporary file larger than /tmp,
-- and so would the index that `+ 0` avoids.
INSERT INTO punctuality_by_hour (month, route_id, stop_id, hour, passages, delay_sum, on_time)
  WITH RECURSIVE hours (hour) AS (SELECT 0 UNION ALL SELECT hour + 1 FROM hours WHERE hour < 23)
  SELECT month, route_id, stop_id, p.hour, passages, delay_sum, on_time
  FROM hours CROSS JOIN punctuality p WHERE p.hour + 0 = hours.hour;
DROP TABLE punctuality;
ALTER TABLE punctuality_by_hour RENAME TO punctuality;
