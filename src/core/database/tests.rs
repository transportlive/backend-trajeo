use super::*;
use crate::modules::accounts::model::{Kind, Rotation, User};
use crate::modules::mail::model::Language;
use crate::modules::notifications::model::{Device, Sending};
use crate::modules::open_data::model::{Punctuality, PunctualityKey};
use crate::modules::reports::model::Report;
use crate::modules::zones::model::Zone;

fn store() -> (tempfile::TempDir, Database) {
    let dir = tempfile::tempdir().unwrap();
    let store = Database::open(&dir.path().join("t.db")).unwrap();
    (dir, store)
}

fn user(id: &str) -> User {
    User {
        id: id.into(),
        email: format!("{id}@example.org"),
        password: String::new(),
        display_name: id.into(),
        moderator: false,
        kind: Kind::User,
        suspended_at: None,
        created_at: 0,
        terms_version: "1".into(),
        terms_accepted_at: 0,
        gamification: true,
        trust: 1.0,
        session: None,
        language: Language::Fr,
        verified_at: None,
    }
}

#[test]
fn reused_refresh_token_revokes_the_family() {
    let (_dir, store) = store();
    store.create_user(&user("u"), 0, true).unwrap();
    store.add_refresh_token(b"a", "u", "f", 100, 0).unwrap();
    store.add_refresh_token(b"other", "u", "g", 100, 0).unwrap();
    let done = |session: &str| Rotation::Done { user_id: "u".into(), session: session.into() };
    assert_eq!(store.rotate_refresh_token(b"a", b"b", 100, 1).unwrap(), done("f"));
    assert_eq!(store.rotate_refresh_token(b"a", b"c", 100, 1).unwrap(), Rotation::Reused);
    // The thief's or the owner's newer token is dead too; other sessions live on.
    assert_eq!(store.rotate_refresh_token(b"b", b"d", 100, 1).unwrap(), Rotation::Unknown);
    assert_eq!(store.rotate_refresh_token(b"other", b"e", 100, 1).unwrap(), done("g"));
    assert_eq!(store.rotate_refresh_token(b"e", b"f", 100, 100).unwrap(), Rotation::Unknown);
}

#[test]
fn deleting_a_user_deletes_everything() {
    let (_dir, store) = store();
    store.create_user(&user("u"), 0, true).unwrap();
    assert!(matches!(store.create_user(&user("u"), 0, true), Err(StoreError::Conflict)));
    store.add_refresh_token(b"a", "u", "f", 100, 0).unwrap();
    let phone = Device { push_token: "t".into(), platform: "ios".into() };
    assert!(store.put_device("u", "f", &phone).unwrap());
    store
        .put_report(&Report { user_id: "u".into(), trip_id: "1-A".into(), day: 1, level: 1, at: 5 })
        .unwrap();
    let zone = Zone { id: "z".into(), name: "home".into(), lat: 50.0, lon: 4.0, radius: 100 };
    assert!(store.add_zone("u", &zone, 0).unwrap());
    store.put_dashboard("u", "[]").unwrap();
    store.delete_user("u").unwrap();
    assert!(store.zones("u").unwrap().is_empty() && store.dashboard("u").unwrap().is_none());
    assert!(store.user("u").unwrap().is_none());
    assert!(store.devices("u").unwrap().is_empty() && store.reports_of("u").unwrap().is_empty());
    assert_eq!(store.rotate_refresh_token(b"a", b"b", 100, 1).unwrap(), Rotation::Unknown);
}

/// Tables and indexes with their columns, whatever the layout of the SQL.
fn structure(db: &Connection) -> Vec<String> {
    let list = |sql: &str| -> Vec<String> {
        let mut query = db.prepare(sql).unwrap();
        query.query_map([], |r| r.get(0)).unwrap().collect::<rusqlite::Result<_>>().unwrap()
    };
    list(
        "SELECT m.type || ' ' || m.name || ' ' || c.name || ' ' || c.type || ' '
           || c.\"notnull\" || ' ' || ifnull(c.dflt_value, '')
         FROM sqlite_master m JOIN pragma_table_info(m.name) c ORDER BY 1",
    )
    .into_iter()
    .chain(list("SELECT name FROM sqlite_master WHERE type IN ('index', 'trigger') ORDER BY 1"))
    .collect()
}

#[test]
fn a_database_of_the_first_version_is_migrated() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("old.db");
    let old = Connection::open(&path).unwrap();
    old.execute_batch(include_str!("../../../tests/fixtures/schema_v1.sql")).unwrap();
    old.pragma_update(None, "user_version", 1).unwrap();
    old.execute_batch(
        "INSERT INTO users VALUES ('u', 'u@example.org', '', 'u', 0, 0, '1', 0, 1, 0.0, 0);
         INSERT INTO notices (id, photo_id, reason, explanation, received_at)
         VALUES ('n1', 'p', 'other', '', 1), ('n2', 'p', 'person', '', 2);",
    )
    .unwrap();
    drop(old);
    for _ in 0..2 {
        let store = Database::open(&path).unwrap();
        assert_eq!(
            store.user("u").unwrap().unwrap().trust,
            crate::modules::reports::progress::TRUST_FLOOR
        );
        let open = store.open_notices(0, 9).unwrap();
        let ids: Vec<&str> = open.iter().map(|q| q.notice.id.as_str()).collect();
        assert_eq!(ids, ["n2", "n1"], "someone recognised themselves");
        let (_dir, new) = self::store();
        assert_eq!(structure(&store.write()), structure(&new.write()));
    }
}

/// The accounts of the version 8 stay as they are: plain ones, signed in, and the
/// moderators still moderators.
#[test]
fn accounts_of_the_version_8_become_plain_ones() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("old.db");
    let old = Connection::open(&path).unwrap();
    old.execute_batch(include_str!("../../../tests/fixtures/schema_v8.sql")).unwrap();
    old.pragma_update(None, "user_version", 8).unwrap();
    old.execute_batch(
        "INSERT INTO users (id, email, password, display_name, moderator, created_at,
                            terms_version, terms_accepted_at, last_active_day)
         VALUES ('u', 'u@example.org', 'h', 'u', 0, 5, '1', 5, 20000),
                ('m', 'm@example.org', 'h', 'm', 1, 6, '1', 6, 20001);
         INSERT INTO refresh_tokens (hash, user_id, family, expires_at) VALUES (x'01', 'u', 'f', 100);
         INSERT INTO api_tokens (id, user_id, name, prefix, hash, created_at, expires_at)
         VALUES ('t', 'u', 'script', 'trj_abc', x'02', 0, 100);",
    )
    .unwrap();
    drop(old);
    for _ in 0..2 {
        let store = Database::open(&path).unwrap();
        for (id, moderator, created_at) in [("u", false, 5), ("m", true, 6)] {
            let user = store.user(id).unwrap().unwrap();
            assert_eq!((user.kind, user.suspended_at), (Kind::User, None));
            assert_eq!((user.moderator, user.created_at), (moderator, created_at));
        }
        let count = |table: &str| -> i64 {
            let sql = format!("SELECT COUNT(*) FROM {table}");
            store.write().query_row(&sql, [], |r| r.get(0)).unwrap()
        };
        // Nothing is invented for the days before.
        assert_eq!(["refresh_tokens", "api_tokens"].map(count), [1, 1]);
        assert_eq!(["admin_log", "boards", "usage_days"].map(count), [0, 0, 0]);
        let (_dir, new) = self::store();
        assert_eq!(structure(&store.write()), structure(&new.write()));
    }
    let store = Database::open(&path).unwrap();
    let rotated = store.rotate_refresh_token(&[1], b"b", 100, 1).unwrap();
    assert!(matches!(rotated, Rotation::Done { .. }), "still signed in");
}

/// The log of the version 9 stays, and each request has a number of its own.
#[test]
fn the_log_and_the_requests_of_the_version_9_stay() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("old.db");
    let old = Connection::open(&path).unwrap();
    old.execute_batch(include_str!("../../../tests/fixtures/schema_v8.sql")).unwrap();
    old.execute_batch(include_str!("migrate_9.sql")).unwrap();
    old.pragma_update(None, "user_version", 9).unwrap();
    old.execute_batch(
        "INSERT INTO users (id, email, password, display_name, moderator, created_at,
                            terms_version, terms_accepted_at, last_active_day)
         VALUES ('a', 'a@b.org', '', 'a', 0, 0, '1', 0, 1), ('b', 'b@b.org', '', 'b', 0, 0, '1', 0, 1);
         INSERT INTO administration_requests SELECT id, 'o', 'p', 'e', 'r', 1, 'new', NULL, '' FROM users;
         INSERT INTO admin_log (at, admin, account, action, reason) VALUES (1, 'a', 'b', 'suspended', 'x');",
    )
    .unwrap();
    drop(old);
    let store = Database::open(&path).unwrap();
    let id = |user| store.administration_request(user).unwrap().unwrap().id;
    assert!(id("a").len() == 32 && id("a") != id("b"));
    let line = &store.admin_log(None, (0, 9)).unwrap()[0];
    assert_eq!((line.admin.as_str(), line.admin_name.as_deref()), ("a", Some("a")));
    let (_dir, new) = self::store();
    assert_eq!(structure(&store.write()), structure(&new.write()));
}

/// The boards and their links of the version 10 stay, without any television.
#[test]
fn the_boards_of_the_version_10_stay() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("old.db");
    let old = Connection::open(&path).unwrap();
    old.execute_batch(include_str!("../../../tests/fixtures/schema_v8.sql")).unwrap();
    old.execute_batch(include_str!("migrate_9.sql")).unwrap();
    old.execute_batch(include_str!("migrate_10.sql")).unwrap();
    old.pragma_update(None, "user_version", 10).unwrap();
    old.execute_batch(
        "INSERT INTO users (id, email, password, display_name, moderator, created_at,
                            terms_version, terms_accepted_at, last_active_day)
         VALUES ('a', 'a@b.org', '', 'a', 0, 0, '1', 0, 1);
         INSERT INTO boards (id, user_id, name, content, created_at, updated_at, link_hash)
         VALUES ('x', 'a', 'Vitrine', '{}', 1, 1, x'01');",
    )
    .unwrap();
    drop(old);
    let store = Database::open(&path).unwrap();
    let kept = "SELECT COUNT(*) FROM boards WHERE link_hash = x'01'
        AND NOT EXISTS (SELECT 1 FROM televisions)";
    assert_eq!(store.one(kept, &[], |r| r.get::<_, i64>(0)).unwrap(), Some(1));
    let (_dir, new) = self::store();
    assert_eq!(structure(&store.write()), structure(&new.write()));
}

/// The accounts of the version 10 keep working: nobody proved their address yet, and
/// nothing is sent to them.
#[test]
fn the_accounts_of_the_version_10_have_an_address_to_confirm() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("old.db");
    let old = Connection::open(&path).unwrap();
    for script in [
        include_str!("../../../tests/fixtures/schema_v8.sql"),
        include_str!("migrate_9.sql"),
        include_str!("migrate_10.sql"),
        "INSERT INTO users (id, email, password, display_name, moderator, created_at,
                            terms_version, terms_accepted_at, last_active_day, kind)
         VALUES ('a', 'a@b.org', 'h', 'a', 0, 0, '1', 0, 1, 'admin');
         INSERT INTO refresh_tokens (hash, user_id, family, expires_at) VALUES (x'01', 'a', 'f', 100);",
    ] {
        old.execute_batch(script).unwrap();
    }
    old.pragma_update(None, "user_version", 10).unwrap();
    drop(old);
    for _ in 0..2 {
        let store = Database::open(&path).unwrap();
        let user = store.user("a").unwrap().unwrap();
        assert_eq!((user.kind, user.password.as_str()), (Kind::Admin, "h"));
        assert_eq!((user.language, user.verified_at), (Language::Fr, None));
        assert!(store.session_user("a", "f", 1).unwrap().is_some(), "still signed in");
        let waiting: i64 =
            store.write().query_row("SELECT COUNT(*) FROM mails", [], |r| r.get(0)).unwrap();
        assert_eq!(waiting, 0);
        let (_dir, new) = self::store();
        assert_eq!(structure(&store.write()), structure(&new.write()));
    }
}

/// What the versions after 5 added: gone from a database made older again.
const LATER_TABLES: &str = "DROP TABLE commute_news; DROP TABLE commute_rules; DROP TABLE mails; DROP TABLE mail_state; DROP TABLE mail_sendings;
     DROP TABLE mail_links; ALTER TABLE users DROP COLUMN language;
     ALTER TABLE users DROP COLUMN email_verified_at; DROP TRIGGER accounts_are_counted;
     DROP TRIGGER active_accounts_are_counted; DROP INDEX users_kind;
     DROP TABLE usage_days; DROP TABLE televisions; DROP TABLE boards; DROP TABLE administration_requests;
     DROP TABLE admin_log; DROP TABLE admin_reads; ALTER TABLE users DROP COLUMN kind;
     ALTER TABLE users DROP COLUMN suspended_at;
     DROP TABLE contributions; DROP TABLE api_tokens; DROP TABLE api_usage;
     DROP TRIGGER devices_leave_with_session; ALTER TABLE devices DROP COLUMN session;";

/// Before the version 4 there was one carrier, and its ids had no prefix.
#[test]
fn old_ids_get_the_prefix_of_their_carrier() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.db");
    let rows = |sql: &str| -> Vec<String> {
        let store = Database::open(&path).unwrap();
        store.list(sql, &[], |r| r.get(0)).unwrap()
    };
    rows("SELECT id FROM users");
    let old = Connection::open(&path).unwrap();
    old.execute_batch(
        r#"INSERT INTO users (id, email, password, display_name, created_at, terms_version,
             terms_accepted_at, last_active_day) VALUES ('u', 'e', '', 'u', 0, '1', 0, 0);
         INSERT INTO favorites (user_id, kind, id, alerts, days, created_at)
           VALUES ('u', 'route', 'H2-1', 1, 1, 0), ('u', 'stop', 'stib:12', 1, 1, 0);
         INSERT INTO reports VALUES ('u', '1-A', 1, 1, 1);
         INSERT INTO commutes VALUES
           ('c', 'u', 'n', 'A', 's-b', '["R1","sncb:2"]', 1, 1, 2, 0),
           ('d', 'u', 'n', 'A', 'B', '[]', 1, 1, 2, 0);
         INSERT INTO dashboards VALUES ('u', '[
           {"id":"a","type":"routeByHour","params":{"routeId":"R1"}},
           {"id":"b","type":"stopReliability","params":{"stopId":"s-b"}},
           {"id":"c","type":"commute","params":{"commuteId":"c"}},
           {"id":"d","type":"disruptions"}]');
         INSERT INTO photos (id, user_id, route_id, status, license_version, license_accepted_at,
             open_data, created_at) VALUES ('p', 'u', 'R1', 'approved', '1', 0, 0, 0);
         INSERT INTO punctuality VALUES ('2026-12', 'R1', 'B', 8, 1, 1, 1);
         INSERT INTO sent_notifications VALUES
           ('u', 'delay:1-A:20810', 'route:R1', 1, 1), ('u', 'alert:a1', 'stop:s-b', 1, 1);"#,
    )
    .unwrap();
    old.execute_batch(LATER_TABLES).unwrap();
    old.pragma_update(None, "user_version", 3).unwrap();
    drop(old);
    // Twice: a second start changes nothing.
    for _ in 0..2 {
        assert_eq!(rows("SELECT id FROM favorites ORDER BY id"), ["stib:12", "tec:H2-1"]);
        assert_eq!(rows("SELECT trip_id FROM reports"), ["tec:1-A"]);
        let ways = "SELECT from_stop || ' ' || to_stop || ' ' || routes FROM commutes ORDER BY id";
        assert_eq!(rows(ways), [r#"tec:A tec:s-b ["tec:R1","sncb:2"]"#, "tec:A tec:B []"]);
        let board: serde_json::Value =
            serde_json::from_str(&rows("SELECT widgets FROM dashboards")[0]).unwrap();
        assert_eq!(
            board,
            serde_json::json!([
                {"id": "a", "type": "routeByHour", "params": {"routeId": "tec:R1"}},
                {"id": "b", "type": "stopReliability", "params": {"stopId": "tec:s-b"}},
                {"id": "c", "type": "commute", "params": {"commuteId": "c"}},
                {"id": "d", "type": "disruptions"},
            ])
        );
        assert_eq!(rows("SELECT route_id FROM photos"), ["tec:R1"]);
        assert_eq!(rows("SELECT route_id || stop_id FROM punctuality"), ["tec:R1tec:B"]);
        assert_eq!(
            rows("SELECT key || ' ' || subject FROM sent_notifications ORDER BY key"),
            ["alert:tec:a1 stop:tec:s-b", "delay:tec:1-A:20810 route:tec:R1"]
        );
    }
}

/// The counters keep their values, and the export its order.
#[test]
fn counters_of_the_version_4_are_kept_by_hour() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.db");
    drop(Database::open(&path).unwrap());
    let old = Connection::open(&path).unwrap();
    old.execute_batch(
        "DROP TABLE punctuality;
         CREATE TABLE punctuality (month TEXT NOT NULL, route_id TEXT NOT NULL,
           stop_id TEXT NOT NULL, hour INTEGER NOT NULL, passages INTEGER NOT NULL,
           delay_sum INTEGER NOT NULL, on_time INTEGER NOT NULL,
           PRIMARY KEY (month, route_id, stop_id, hour)) STRICT, WITHOUT ROWID;
         WITH RECURSIVE n (i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 999)
         INSERT INTO punctuality SELECT '2026-1' || (i % 2), 'tec:R' || (i % 7),
           'tec:S' || (i % 11), i % 24, sum(1 + i % 9), sum(i * 10), sum(1) FROM n
           GROUP BY 1, 2, 3, 4;",
    )
    .unwrap();
    old.execute_batch(LATER_TABLES).unwrap();
    old.pragma_update(None, "user_version", 4).unwrap();
    let lines = |db: &Connection, month: &str| -> Vec<String> {
        let sql = "SELECT printf('%s,%s,%s,%d,%d,%d,%.3f', month, route_id, stop_id, hour,
             (passages + 2) / 5 * 5, delay_sum / passages,
             round(steps * on_time / passages) / steps) FROM
             (SELECT *, CASE WHEN passages < 100 THEN 20.0 WHEN passages < 1000 THEN 100.0
             ELSE 1000.0 END AS steps FROM punctuality)
             WHERE month = ? AND passages >= 5 ORDER BY month, route_id, stop_id, hour";
        let mut statement = db.prepare(sql).unwrap();
        statement.query_map([month], |r| r.get(0)).unwrap().map(|line| line.unwrap()).collect()
    };
    let before = ["2026-10", "2026-11"].map(|month| lines(&old, month));
    assert!(before.iter().all(|list| list.len() > 100));
    drop(old);
    let store = Database::open(&path).unwrap();
    for (month, before) in ["2026-10", "2026-11"].into_iter().zip(before) {
        let mut csv = Vec::new();
        assert_eq!(store.export_punctuality(month, 5, &mut csv).unwrap(), before.len() as u64);
        assert_eq!(String::from_utf8(csv).unwrap().lines().collect::<Vec<_>>(), before);
    }
    let (_dir, new) = self::store();
    assert_eq!(structure(&store.write()), structure(&new.write()));
}

#[test]
fn notifications_are_not_repeated() {
    let (_dir, store) = store();
    store.create_user(&user("u"), 0, true).unwrap();
    let claim = |key: &str, delay| {
        store
            .claim_notification(&Sending { user_id: "u", key, subject: "route:R1", day: 1, delay })
            .unwrap()
    };
    assert!(claim("trip1", 6));
    assert!(!claim("trip1", 10));
    assert!(claim("trip1", 11), "five more minutes");
    assert!(claim("trip2", 6) && claim("trip3", 6) && claim("trip4", 6));
    assert!(!claim("trip5", 6), "four per line and day");
}

#[test]
fn punctuality_adds_up_and_hides_small_cells() {
    let (_dir, store) = store();
    let key = |stop: &str| PunctualityKey {
        month: "2026-12".into(),
        route_id: "R1".into(),
        stop_id: stop.into(),
        hour: 8,
    };
    let value = Punctuality { passages: 3, delay_sum: 300, on_time: 2 };
    store.add_punctuality(&[(key("A"), value), (key("B"), value)]).unwrap();
    store.add_punctuality(&[(key("A"), value)]).unwrap();
    let mut csv = Vec::new();
    assert_eq!(store.export_punctuality("2026-12", 5, &mut csv).unwrap(), 1);
    assert_eq!(String::from_utf8(csv).unwrap(), "2026-12,R1,A,8,5,100,0.650\n");
}

#[test]
fn signing_in_counts_as_activity() {
    let (_dir, store) = store();
    store.create_user(&user("u"), 0, true).unwrap();
    store.add_refresh_token(b"a", "u", "f", 900 * DAY_SECONDS, 700 * DAY_SECONDS).unwrap();
    assert!(store.inactive_users(690).unwrap().is_empty());
    assert_eq!(store.inactive_users(701).unwrap(), ["u"]);
}

/// SQLite tells in a column that a reader is in the way: the deleted rows stay
/// readable in the journal until the next attempt.
#[test]
fn a_compaction_that_could_not_be_done_is_told() {
    let (_dir, store) = store();
    store.create_user(&user("u"), 0, true).unwrap();
    {
        store.write().pragma_update(None, "busy_timeout", 10).unwrap();
        let reader = store.read();
        reader.execute_batch("BEGIN").unwrap();
        reader.query_row("SELECT COUNT(*) FROM users", [], |_| Ok(())).unwrap();
        store.delete_user("u").unwrap();
        assert!(!store.compact().unwrap());
        reader.execute_batch("COMMIT").unwrap();
    }
    assert!(store.compact().unwrap());
}

/// A phone registered before the version 7 leaves with any session of its owner.
#[test]
fn phones_of_unknown_sessions_leave_first() {
    let (_dir, store) = store();
    store.create_user(&user("u"), 0, true).unwrap();
    for (hash, family) in [(b"a", "f"), (b"b", "g")] {
        store.add_refresh_token(hash, "u", family, 100, 0).unwrap();
    }
    let phone = |token: &str| Device { push_token: token.into(), platform: "ios".into() };
    store.put_device("u", "g", &phone("new")).unwrap();
    store.put_device("u", "g", &phone("old")).unwrap();
    store
        .write()
        .execute("UPDATE devices SET session = NULL WHERE push_token = 'old'", [])
        .unwrap();
    store.revoke_session(b"a").unwrap();
    let left = store.devices("u").unwrap();
    assert_eq!(left.iter().map(|d| d.push_token.as_str()).collect::<Vec<_>>(), ["new"]);
}
