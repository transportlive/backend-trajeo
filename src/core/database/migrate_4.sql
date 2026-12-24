-- Version 3 to 4: every id starts with its carrier. Until then there was only one.
UPDATE favorites SET id = 'tec:' || id WHERE instr(id, ':') = 0;
UPDATE reports SET trip_id = 'tec:' || trip_id WHERE instr(trip_id, ':') = 0;
UPDATE photos SET route_id = 'tec:' || route_id WHERE instr(route_id, ':') = 0;
UPDATE commutes SET from_stop = 'tec:' || from_stop WHERE instr(from_stop, ':') = 0;
UPDATE commutes SET to_stop = 'tec:' || to_stop WHERE instr(to_stop, ':') = 0;
UPDATE commutes SET routes = (
  SELECT json_group_array(CASE instr(value, ':') WHEN 0 THEN 'tec:' || value ELSE value END)
  FROM json_each(commutes.routes)
) WHERE json_valid(routes);
UPDATE dashboards SET widgets = (
  SELECT json_group_array(json(CASE
    WHEN instr(json_extract(value, '$.params.routeId'), ':') = 0
      THEN json_set(value, '$.params.routeId', 'tec:' || json_extract(value, '$.params.routeId'))
    WHEN instr(json_extract(value, '$.params.stopId'), ':') = 0
      THEN json_set(value, '$.params.stopId', 'tec:' || json_extract(value, '$.params.stopId'))
    ELSE value END))
  FROM json_each(dashboards.widgets)
) WHERE json_valid(widgets);
UPDATE punctuality SET
  route_id = CASE instr(route_id, ':') WHEN 0 THEN 'tec:' || route_id ELSE route_id END,
  stop_id = CASE instr(stop_id, ':') WHEN 0 THEN 'tec:' || stop_id ELSE stop_id END;
-- `delay:<trip>:<day>`, `alert:<id>` and `route:<id>`: the id comes second.
UPDATE sent_notifications SET
  key = substr(key, 1, instr(key, ':')) || 'tec:' || substr(key, instr(key, ':') + 1),
  subject = substr(subject, 1, instr(subject, ':')) || 'tec:'
    || substr(subject, instr(subject, ':') + 1);
