//! SQLite in WAL mode: one writer connection, a few readers.

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};

use rusqlite::types::ToSql;
use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};

use super::*;

const SCHEMA_VERSION: i64 = 3;
const READERS: usize = 3;
const DAY_SECONDS: i64 = 86_400;
const REJECTED_PHOTO_DAYS: i64 = 30;
/// What a person wrote in a notice is kept this long after the decision, the
/// time to contest it; the decision itself a year.
const NOTICE_CONTACT_DAYS: i64 = 180;
const NOTICE_DAYS: i64 = 365;
/// A notice that nobody handled loses the contact details after a year.
const OPEN_NOTICE_CONTACT_DAYS: i64 = 365;
const MODERATION_LOG_DAYS: i64 = 365;
/// Notifications about a trip say which one was followed: kept for the time
/// needed to avoid repeats. Alerts can last for weeks.
const TRIP_NOTIFICATION_DAYS: Day = 2;
const ALERT_NOTIFICATION_DAYS: Day = 60;
const KNOWN_DEVICE_DAYS: Day = 180;

pub struct SqliteStore {
    writer: Mutex<Connection>,
    readers: Vec<Mutex<Connection>>,
    next: AtomicUsize,
}

/// Creates the file for its owner only, or restricts an older one.
fn make_private(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    std::fs::OpenOptions::new().create(true).append(true).mode(0o600).open(path)?;
    for suffix in ["", "-wal", "-shm"] {
        let mut name = path.as_os_str().to_owned();
        name.push(suffix);
        match std::fs::set_permissions(&name, std::fs::Permissions::from_mode(0o600)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    Ok(())
}

fn connect(path: &Path) -> Result<Connection> {
    let db = Connection::open(path)?;
    db.execute_batch(
        "PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA busy_timeout = 5000;
         PRAGMA foreign_keys = ON; PRAGMA secure_delete = ON; PRAGMA cache_size = -2000;",
    )?;
    Ok(db)
}

fn user_row(row: &Row) -> rusqlite::Result<User> {
    Ok(User {
        id: row.get(0)?,
        email: row.get(1)?,
        password: row.get(2)?,
        display_name: row.get(3)?,
        moderator: row.get(4)?,
        created_at: row.get(5)?,
        terms_version: row.get(6)?,
        terms_accepted_at: row.get(7)?,
        gamification: row.get(8)?,
        trust: row.get(9)?,
    })
}

const USER: &str = "SELECT id, email, password, display_name, moderator, created_at, terms_version,
    terms_accepted_at, gamification, trust FROM users";

fn favorite_row(row: &Row) -> rusqlite::Result<Favorite> {
    let kind: String = row.get(1)?;
    Ok(Favorite {
        user_id: row.get(0)?,
        kind: FavoriteKind::parse(&kind).unwrap_or(FavoriteKind::Route),
        id: row.get(2)?,
        alerts: row.get(3)?,
        delay_minutes: row.get(4)?,
        days: row.get(5)?,
        from_minute: row.get(6)?,
        to_minute: row.get(7)?,
        created_at: row.get(8)?,
    })
}

const FAVORITE: &str = "SELECT user_id, kind, id, alerts, delay_minutes, days, from_minute,
    to_minute, created_at FROM favorites";

fn report_row(row: &Row) -> rusqlite::Result<Report> {
    Ok(Report {
        user_id: row.get(0)?,
        trip_id: row.get(1)?,
        day: row.get(2)?,
        level: row.get(3)?,
        at: row.get(4)?,
    })
}

const REPORT: &str = "SELECT user_id, trip_id, day, level, at FROM reports";

fn photo_row(row: &Row) -> rusqlite::Result<Photo> {
    let status: String = row.get(5)?;
    Ok(Photo {
        id: row.get(0)?,
        user_id: row.get(1)?,
        credit: row.get(2)?,
        route_id: row.get(3)?,
        vehicle_model: row.get(4)?,
        status: PhotoStatus::parse(&status),
        reason: row.get(6)?,
        license_version: row.get(7)?,
        license_accepted_at: row.get(8)?,
        open_data: row.get(9)?,
        created_at: row.get(10)?,
    })
}

const PHOTO: &str = "SELECT p.id, p.user_id, u.display_name, p.route_id, p.vehicle_model, p.status,
    p.reason, p.license_version, p.license_accepted_at, p.open_data, p.created_at
    FROM photos p JOIN users u ON u.id = p.user_id";

fn notice_row(row: &Row) -> rusqlite::Result<Notice> {
    Ok(Notice {
        id: row.get(0)?,
        photo_id: row.get(1)?,
        reason: row.get(2)?,
        explanation: row.get(3)?,
        contact_name: row.get(4)?,
        contact_email: row.get(5)?,
        received_at: row.get(6)?,
        decision: row.get(7)?,
        decision_reason: row.get(8)?,
        decided_at: row.get(9)?,
        urgent: row.get(10)?,
        network: row.get(11)?,
    })
}

const NOTICE: &str = "SELECT id, photo_id, reason, explanation, contact_name, contact_email,
    received_at, decision, decision_reason, decided_at, urgent, network FROM notices";

/// Unique constraint violations become `Conflict`.
fn unique(result: rusqlite::Result<usize>) -> Result<()> {
    match result {
        Ok(_) => Ok(()),
        Err(e) if e.sqlite_error_code() == Some(rusqlite::ErrorCode::ConstraintViolation) => {
            Err(StoreError::Conflict)
        }
        Err(e) => Err(e.into()),
    }
}

impl SqliteStore {
    pub fn open(path: &Path) -> Result<Self> {
        make_private(path)?;
        let mut db = connect(path)?;
        let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        const TO_2: &str = include_str!("migrate_2.sql");
        const TO_3: &str = include_str!("migrate_3.sql");
        let scripts: &[&str] = match version {
            0 => &[include_str!("schema.sql")],
            1 => &[TO_2, TO_3],
            2 => &[TO_3],
            SCHEMA_VERSION => &[],
            other => return Err(anyhow::anyhow!("unknown database version {other}").into()),
        };
        if !scripts.is_empty() {
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            scripts.iter().try_for_each(|script| tx.execute_batch(script))?;
            tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
            tx.commit()?;
        }
        let readers = (0..READERS).map(|_| connect(path).map(Mutex::new)).collect::<Result<_>>()?;
        Ok(Self { writer: Mutex::new(db), readers, next: AtomicUsize::new(0) })
    }

    fn write(&self) -> MutexGuard<'_, Connection> {
        self.writer.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn read(&self) -> MutexGuard<'_, Connection> {
        let first = self.next.fetch_add(1, Ordering::Relaxed);
        for i in 0..READERS {
            if let Ok(db) = self.readers[(first + i) % READERS].try_lock() {
                return db;
            }
        }
        self.readers[first % READERS].lock().unwrap_or_else(|e| e.into_inner())
    }

    fn list<T>(
        &self,
        sql: &str,
        values: &[&dyn ToSql],
        map: fn(&Row) -> rusqlite::Result<T>,
    ) -> Result<Vec<T>> {
        let db = self.read();
        let mut statement = db.prepare_cached(sql)?;
        let rows = statement.query_map(values, map)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn one<T>(
        &self,
        sql: &str,
        values: &[&dyn ToSql],
        map: fn(&Row) -> rusqlite::Result<T>,
    ) -> Result<Option<T>> {
        Ok(self.read().prepare_cached(sql)?.query_row(values, map).optional()?)
    }
}

impl Store for SqliteStore {
    fn create_user(&self, user: &User, today: Day) -> Result<()> {
        unique(self.write().execute(
            "INSERT INTO users (id, email, password, display_name, moderator, created_at,
             terms_version, terms_accepted_at, gamification, trust, last_active_day)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                user.id,
                user.email,
                user.password,
                user.display_name,
                user.moderator,
                user.created_at,
                user.terms_version,
                user.terms_accepted_at,
                user.gamification,
                user.trust,
                today
            ],
        ))
    }

    fn user_by_email(&self, email: &str) -> Result<Option<User>> {
        self.one(&format!("{USER} WHERE email = ?1"), &[&email], user_row)
    }

    fn user(&self, id: &str) -> Result<Option<User>> {
        self.one(&format!("{USER} WHERE id = ?1"), &[&id], user_row)
    }

    fn session_user(&self, id: &str, session: &str, now: i64) -> Result<Option<User>> {
        let sql = format!(
            "{USER} WHERE id = ?1 AND EXISTS (SELECT 1 FROM refresh_tokens t
             WHERE t.family = ?2 AND t.user_id = ?1 AND t.expires_at > ?3)"
        );
        self.one(&sql, &[&id, &session, &now], user_row)
    }

    fn set_email(&self, id: &str, email: &str) -> Result<()> {
        unique(
            self.write().execute("UPDATE users SET email = ?2 WHERE id = ?1", params![id, email]),
        )
    }

    fn is_known_device(&self, user_id: &str, hash: &[u8]) -> Result<bool> {
        let sql = "SELECT 1 FROM known_devices WHERE user_id = ?1 AND hash = ?2";
        Ok(self.one(sql, &[&user_id, &hash], |_| Ok(()))?.is_some())
    }

    fn remember_device(&self, user_id: &str, hash: &[u8], today: Day) -> Result<()> {
        let mut db = self.write();
        let tx = db.transaction()?;
        tx.execute(
            "INSERT INTO known_devices (user_id, hash, last_day) VALUES (?1, ?2, ?3)
             ON CONFLICT DO UPDATE SET last_day = ?3",
            params![user_id, hash, today],
        )?;
        tx.execute(
            "DELETE FROM known_devices WHERE user_id = ?1 AND hash <> ?2 AND hash NOT IN
             (SELECT hash FROM known_devices WHERE user_id = ?1 AND hash <> ?2
              ORDER BY last_day DESC LIMIT ?3)",
            params![user_id, hash, MAX_KNOWN_DEVICES - 1],
        )?;
        Ok(tx.commit()?)
    }

    fn update_user(&self, id: &str, display_name: &str, gamification: bool) -> Result<()> {
        self.write().execute(
            "UPDATE users SET display_name = ?2, gamification = ?3 WHERE id = ?1",
            params![id, display_name, gamification],
        )?;
        Ok(())
    }

    fn set_password(&self, id: &str, password: &str) -> Result<()> {
        let mut db = self.write();
        let tx = db.transaction()?;
        tx.execute("UPDATE users SET password = ?2 WHERE id = ?1", params![id, password])?;
        tx.execute("DELETE FROM refresh_tokens WHERE user_id = ?1", [id])?;
        Ok(tx.commit()?)
    }

    fn set_moderator(&self, id: &str, moderator: bool) -> Result<bool> {
        let changed = self
            .write()
            .execute("UPDATE users SET moderator = ?2 WHERE id = ?1", params![id, moderator])?;
        Ok(changed == 1)
    }

    fn delete_user(&self, id: &str) -> Result<Vec<String>> {
        let mut db = self.write();
        let tx = db.transaction()?;
        let photos = tx
            .prepare("SELECT id FROM photos WHERE user_id = ?1")?
            .query_map([id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        // Everything else follows through ON DELETE CASCADE.
        tx.execute("DELETE FROM users WHERE id = ?1", [id])?;
        tx.commit()?;
        Ok(photos)
    }

    fn inactive_users(&self, before: Day) -> Result<Vec<String>> {
        self.list("SELECT id FROM users WHERE last_active_day < ?1", &[&before], |r| r.get(0))
    }

    fn add_refresh_token(
        &self,
        hash: &[u8],
        user_id: &str,
        family: &str,
        expires_at: i64,
        now: i64,
    ) -> Result<()> {
        let mut db = self.write();
        let tx = db.transaction()?;
        tx.execute(
            "INSERT INTO refresh_tokens (hash, user_id, family, expires_at) VALUES (?1, ?2, ?3, ?4)",
            params![hash, user_id, family, expires_at],
        )?;
        tx.execute(
            "UPDATE users SET last_active_day = ?2 WHERE id = ?1",
            params![user_id, now / DAY_SECONDS],
        )?;
        Ok(tx.commit()?)
    }

    fn activity(&self, user_id: &str) -> Result<Activity> {
        Ok(Activity {
            last_active: self
                .one("SELECT last_active_day FROM users WHERE id = ?1", &[&user_id], |r| r.get(0))?
                .unwrap_or_default(),
            sessions: self.list(
                "SELECT expires_at FROM refresh_tokens WHERE user_id = ?1 AND used = 0",
                &[&user_id],
                |r| r.get(0),
            )?,
            notifications: self.list(
                "SELECT key, subject, day, delay FROM sent_notifications WHERE user_id = ?1
                 ORDER BY day",
                &[&user_id],
                |r| {
                    Ok(SentNotification {
                        key: r.get(0)?,
                        subject: r.get(1)?,
                        day: r.get(2)?,
                        delay: r.get(3)?,
                    })
                },
            )?,
            confirmations: self.list(
                "SELECT day FROM confirmations WHERE ?1 IN (first_user, second_user) ORDER BY day",
                &[&user_id],
                |r| r.get(0),
            )?,
            known_devices: self.list(
                "SELECT last_day FROM known_devices WHERE user_id = ?1 ORDER BY last_day",
                &[&user_id],
                |r| r.get(0),
            )?,
        })
    }

    fn rotate_refresh_token(
        &self,
        old: &[u8],
        new: &[u8],
        expires_at: i64,
        now: i64,
    ) -> Result<Rotation> {
        let mut db = self.write();
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let found: Option<(String, String, i64, bool)> = tx
            .query_row(
                "SELECT user_id, family, expires_at, used FROM refresh_tokens WHERE hash = ?1",
                [old],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        let result = match found {
            None => Rotation::Unknown,
            Some((_, family, _, true)) => {
                tx.execute("DELETE FROM refresh_tokens WHERE family = ?1", [family])?;
                Rotation::Reused
            }
            Some((_, _, expiry, _)) if expiry <= now => Rotation::Unknown,
            Some((user_id, family, _, _)) => {
                tx.execute("UPDATE refresh_tokens SET used = 1 WHERE hash = ?1", [old])?;
                tx.execute(
                    "INSERT INTO refresh_tokens (hash, user_id, family, expires_at) VALUES (?1, ?2, ?3, ?4)",
                    params![new, user_id, family, expires_at],
                )?;
                tx.execute(
                    "UPDATE users SET last_active_day = ?2 WHERE id = ?1",
                    params![user_id, now / DAY_SECONDS],
                )?;
                Rotation::Done { user_id, session: family }
            }
        };
        tx.commit()?;
        Ok(result)
    }

    fn revoke_session(&self, hash: &[u8]) -> Result<()> {
        self.write().execute(
            "DELETE FROM refresh_tokens WHERE family IN
             (SELECT family FROM refresh_tokens WHERE hash = ?1)",
            [hash],
        )?;
        Ok(())
    }

    fn favorites(&self, user_id: &str) -> Result<Vec<Favorite>> {
        self.list(
            &format!("{FAVORITE} WHERE user_id = ?1 ORDER BY created_at, id"),
            &[&user_id],
            favorite_row,
        )
    }

    fn put_favorite(&self, f: &Favorite) -> Result<()> {
        self.write().execute(
            "INSERT INTO favorites (user_id, kind, id, alerts, delay_minutes, days, from_minute,
             to_minute, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT DO UPDATE SET alerts = ?4, delay_minutes = ?5, days = ?6,
             from_minute = ?7, to_minute = ?8",
            params![
                f.user_id,
                f.kind.as_str(),
                f.id,
                f.alerts,
                f.delay_minutes,
                f.days,
                f.from_minute,
                f.to_minute,
                f.created_at
            ],
        )?;
        Ok(())
    }

    fn delete_favorite(&self, user_id: &str, kind: FavoriteKind, id: &str) -> Result<bool> {
        let deleted = self.write().execute(
            "DELETE FROM favorites WHERE user_id = ?1 AND kind = ?2 AND id = ?3",
            params![user_id, kind.as_str(), id],
        )?;
        Ok(deleted == 1)
    }

    fn notifying_favorites(&self) -> Result<Vec<Favorite>> {
        let sql = format!(
            "{FAVORITE} WHERE (alerts = 1 OR delay_minutes IS NOT NULL)
             AND user_id IN (SELECT user_id FROM devices)"
        );
        self.list(&sql, &[], favorite_row)
    }

    fn zones(&self, user_id: &str) -> Result<Vec<Zone>> {
        self.list(
            "SELECT id, name, lat, lon, radius FROM zones WHERE user_id = ?1
             ORDER BY created_at, rowid",
            &[&user_id],
            |r| {
                Ok(Zone {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    lat: r.get(2)?,
                    lon: r.get(3)?,
                    radius: r.get(4)?,
                })
            },
        )
    }

    fn add_zone(&self, user_id: &str, z: &Zone, now: i64) -> Result<bool> {
        // One statement: two requests at once cannot both take the last place.
        let added = self.write().execute(
            "INSERT INTO zones (id, user_id, name, lat, lon, radius, created_at)
             SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7
             WHERE (SELECT COUNT(*) FROM zones WHERE user_id = ?2) < ?8",
            params![z.id, user_id, z.name, z.lat, z.lon, z.radius, now, MAX_ZONES],
        )?;
        Ok(added == 1)
    }

    fn update_zone(&self, user_id: &str, z: &Zone) -> Result<bool> {
        let changed = self.write().execute(
            "UPDATE zones SET name = ?3, lat = ?4, lon = ?5, radius = ?6
             WHERE id = ?1 AND user_id = ?2",
            params![z.id, user_id, z.name, z.lat, z.lon, z.radius],
        )?;
        Ok(changed == 1)
    }

    fn delete_zone(&self, user_id: &str, id: &str) -> Result<bool> {
        let sql = "DELETE FROM zones WHERE id = ?1 AND user_id = ?2";
        Ok(self.write().execute(sql, [id, user_id])? == 1)
    }

    fn commutes(&self, user_id: &str) -> Result<Vec<Commute>> {
        self.list(
            "SELECT id, name, from_stop, to_stop, routes, days, from_minute, to_minute
             FROM commutes WHERE user_id = ?1 ORDER BY created_at, rowid",
            &[&user_id],
            |r| {
                let routes: String = r.get(4)?;
                Ok(Commute {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    from_stop: r.get(2)?,
                    to_stop: r.get(3)?,
                    routes: serde_json::from_str(&routes).unwrap_or_default(),
                    days: r.get(5)?,
                    from_minute: r.get(6)?,
                    to_minute: r.get(7)?,
                })
            },
        )
    }

    fn add_commute(&self, user_id: &str, c: &Commute, now: i64) -> Result<bool> {
        let added = self.write().execute(
            "INSERT INTO commutes (id, user_id, name, from_stop, to_stop, routes, days,
             from_minute, to_minute, created_at)
             SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10
             WHERE (SELECT COUNT(*) FROM commutes WHERE user_id = ?2) < ?11",
            params![
                c.id,
                user_id,
                c.name,
                c.from_stop,
                c.to_stop,
                serde_json::to_string(&c.routes)?,
                c.days,
                c.from_minute,
                c.to_minute,
                now,
                MAX_COMMUTES
            ],
        )?;
        Ok(added == 1)
    }

    fn update_commute(&self, user_id: &str, c: &Commute) -> Result<bool> {
        let changed = self.write().execute(
            "UPDATE commutes SET name = ?3, from_stop = ?4, to_stop = ?5, routes = ?6, days = ?7,
             from_minute = ?8, to_minute = ?9 WHERE id = ?1 AND user_id = ?2",
            params![
                c.id,
                user_id,
                c.name,
                c.from_stop,
                c.to_stop,
                serde_json::to_string(&c.routes)?,
                c.days,
                c.from_minute,
                c.to_minute
            ],
        )?;
        Ok(changed == 1)
    }

    fn delete_commute(&self, user_id: &str, id: &str) -> Result<bool> {
        let sql = "DELETE FROM commutes WHERE id = ?1 AND user_id = ?2";
        Ok(self.write().execute(sql, [id, user_id])? == 1)
    }

    fn dashboard(&self, user_id: &str) -> Result<Option<String>> {
        self.one("SELECT widgets FROM dashboards WHERE user_id = ?1", &[&user_id], |r| r.get(0))
    }

    fn put_dashboard(&self, user_id: &str, widgets: &str) -> Result<()> {
        self.write().execute(
            "INSERT INTO dashboards (user_id, widgets) VALUES (?1, ?2)
             ON CONFLICT DO UPDATE SET widgets = ?2",
            [user_id, widgets],
        )?;
        Ok(())
    }

    fn devices(&self, user_id: &str) -> Result<Vec<Device>> {
        self.list("SELECT push_token, platform FROM devices WHERE user_id = ?1", &[&user_id], |r| {
            Ok(Device { push_token: r.get(0)?, platform: r.get(1)? })
        })
    }

    fn put_device(&self, user_id: &str, device: &Device) -> Result<()> {
        // A phone that changes hands takes its token to the new account.
        self.write().execute(
            "INSERT INTO devices (push_token, user_id, platform) VALUES (?1, ?2, ?3)
             ON CONFLICT DO UPDATE SET user_id = ?2, platform = ?3",
            params![device.push_token, user_id, device.platform],
        )?;
        Ok(())
    }

    fn delete_device(&self, user_id: Option<&str>, push_token: &str) -> Result<bool> {
        let deleted = self.write().execute(
            "DELETE FROM devices WHERE push_token = ?1 AND (?2 IS NULL OR user_id = ?2)",
            params![push_token, user_id],
        )?;
        Ok(deleted == 1)
    }

    fn claim_notification(&self, s: &Sending) -> Result<bool> {
        let mut db = self.write();
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let last: Option<i64> = tx
            .query_row(
                "SELECT delay FROM sent_notifications WHERE user_id = ?1 AND key = ?2",
                params![s.user_id, s.key],
                |r| r.get(0),
            )
            .optional()?;
        if last.is_some_and(|delay| s.delay < delay + DELAY_STEP) {
            return Ok(false);
        }
        let today: i64 = tx.query_row(
            "SELECT COUNT(*) FROM sent_notifications WHERE user_id = ?1 AND subject = ?2 AND day = ?3",
            params![s.user_id, s.subject, s.day],
            |r| r.get(0),
        )?;
        if last.is_none() && today >= MAX_PER_SUBJECT_AND_DAY {
            return Ok(false);
        }
        tx.execute(
            "INSERT INTO sent_notifications (user_id, key, subject, day, delay)
             VALUES (?1, ?2, ?3, ?4, ?5) ON CONFLICT DO UPDATE SET delay = ?5",
            params![s.user_id, s.key, s.subject, s.day, s.delay],
        )?;
        tx.commit()?;
        Ok(true)
    }

    fn release_notification(&self, user_id: &str, key: &str) -> Result<()> {
        self.write().execute(
            "DELETE FROM sent_notifications WHERE user_id = ?1 AND key = ?2",
            params![user_id, key],
        )?;
        Ok(())
    }

    fn put_report(&self, r: &Report) -> Result<()> {
        self.write().execute(
            "INSERT INTO reports (user_id, trip_id, day, level, at) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT DO UPDATE SET level = ?4, at = ?5",
            params![r.user_id, r.trip_id, r.day, r.level, r.at],
        )?;
        Ok(())
    }

    fn reports_before(&self, day: Day) -> Result<Vec<Report>> {
        self.list(
            &format!("{REPORT} WHERE day < ?1 ORDER BY day, trip_id, at"),
            &[&day],
            report_row,
        )
    }

    fn reports_of(&self, user_id: &str) -> Result<Vec<Report>> {
        self.list(&format!("{REPORT} WHERE user_id = ?1"), &[&user_id], report_row)
    }

    fn recent_confirmations(&self) -> Result<Vec<(String, String)>> {
        self.list("SELECT first_user, second_user FROM confirmations", &[], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
    }

    fn settle(&self, credits: &[Credit], pairs: &[(String, String)], before: Day) -> Result<()> {
        let mut db = self.write();
        let tx = db.transaction()?;
        for credit in credits {
            let gain = &credit.gain;
            tx.execute(
                "INSERT INTO progress (user_id, points, confirmed, seconded, seats)
                 VALUES (?1, ?2, ?3, ?4, ?5) ON CONFLICT DO UPDATE SET points = points + ?2,
                 confirmed = confirmed + ?3, seconded = seconded + ?4, seats = seats + ?5",
                params![credit.user_id, gain.points, gain.confirmed, gain.seconded, gain.seats],
            )?;
            tx.execute(
                "UPDATE users SET trust = MIN(1.0, MAX(?3, trust + ?2)) WHERE id = ?1",
                params![credit.user_id, credit.trust_change, crate::progress::TRUST_FLOOR],
            )?;
        }
        for (first, second) in pairs {
            tx.execute(
                "INSERT OR REPLACE INTO confirmations (first_user, second_user, day) VALUES (?1, ?2, ?3)",
                params![first, second, before],
            )?;
        }
        tx.execute(
            "INSERT INTO progress (user_id, reports)
             SELECT user_id, COUNT(*) FROM reports WHERE day < ?1 GROUP BY user_id
             ON CONFLICT DO UPDATE SET reports = reports + excluded.reports",
            [before],
        )?;
        tx.execute("DELETE FROM reports WHERE day < ?1", [before])?;
        Ok(tx.commit()?)
    }

    fn progress(&self, user_id: &str) -> Result<Progress> {
        let found = self.one(
            "SELECT points, confirmed, seconded, seats, reports FROM progress WHERE user_id = ?1",
            &[&user_id],
            |r| {
                Ok(Progress {
                    points: r.get(0)?,
                    confirmed: r.get(1)?,
                    seconded: r.get(2)?,
                    seats: r.get(3)?,
                    reports: r.get(4)?,
                })
            },
        )?;
        Ok(found.unwrap_or_default())
    }

    fn add_photo(&self, p: &Photo) -> Result<bool> {
        // One statement: two uploads at once cannot both take the last place.
        let added = self.write().execute(
            "INSERT INTO photos (id, user_id, route_id, vehicle_model, status, license_version,
             license_accepted_at, open_data, created_at) SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9
             WHERE (SELECT COUNT(*) FROM photos WHERE user_id = ?2 AND status = 'pending') < ?10",
            params![
                p.id,
                p.user_id,
                p.route_id,
                p.vehicle_model,
                p.status.as_str(),
                p.license_version,
                p.license_accepted_at,
                p.open_data,
                p.created_at,
                MAX_PENDING_PHOTOS
            ],
        )?;
        Ok(added == 1)
    }

    fn pending_photos(&self, user_id: &str) -> Result<u32> {
        let sql = "SELECT COUNT(*) FROM photos WHERE user_id = ?1 AND status = 'pending'";
        Ok(self.one(sql, &[&user_id], |r| r.get(0))?.unwrap_or_default())
    }

    fn photo_ids(&self) -> Result<Vec<String>> {
        self.list("SELECT id FROM photos", &[], |r| r.get(0))
    }

    fn photo(&self, id: &str) -> Result<Option<Photo>> {
        self.one(&format!("{PHOTO} WHERE p.id = ?1"), &[&id], photo_row)
    }

    fn photos(&self, f: &PhotoFilter, offset: u32, limit: u32) -> Result<Vec<Photo>> {
        let sql = format!(
            "{PHOTO} WHERE (?1 IS NULL OR p.user_id = ?1) AND (?2 IS NULL OR p.status = ?2)
             AND (?3 IS NULL OR p.route_id = ?3) AND (?4 IS NULL OR p.vehicle_model = ?4)
             AND (?5 IS NULL OR p.created_at <= ?5)
             ORDER BY p.created_at DESC, p.id LIMIT ?6 OFFSET ?7"
        );
        let status = f.status.map(PhotoStatus::as_str);
        self.list(
            &sql,
            &[
                &f.user_id,
                &status,
                &f.route_id,
                &f.vehicle_model,
                &f.created_before,
                &limit,
                &offset,
            ],
            photo_row,
        )
    }

    fn delete_photo(&self, id: &str) -> Result<()> {
        self.write().execute("DELETE FROM photos WHERE id = ?1", [id])?;
        Ok(())
    }

    fn decide_photo(
        &self,
        id: &str,
        from: PhotoStatus,
        to: PhotoStatus,
        reason: &str,
        moderator: &str,
        now: i64,
    ) -> Result<bool> {
        let mut db = self.write();
        let tx = db.transaction()?;
        let changed = tx.execute(
            "UPDATE photos SET status = ?3, reason = ?4, decided_at = ?5 WHERE id = ?1 AND status = ?2",
            params![id, from.as_str(), to.as_str(), reason, now],
        )?;
        if changed == 1 {
            tx.execute(
                "INSERT INTO moderation_log (at, moderator, subject, decision, reason) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![now, moderator, format!("photo:{id}"), to.as_str(), reason],
            )?;
        }
        tx.commit()?;
        Ok(changed == 1)
    }

    fn add_notice(&self, n: &Notice) -> Result<bool> {
        let added = self.write().execute(
            "INSERT INTO notices (id, photo_id, reason, explanation, contact_name, contact_email,
             received_at, urgent, network) SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9
             WHERE (SELECT COUNT(*) FROM notices
                    WHERE photo_id = ?2 AND network = ?9 AND decided_at IS NULL) < ?10",
            params![
                n.id,
                n.photo_id,
                n.reason,
                n.explanation,
                n.contact_name,
                n.contact_email,
                n.received_at,
                n.urgent,
                n.network,
                NOTICES_PER_NETWORK
            ],
        )?;
        Ok(added == 1)
    }

    fn notice(&self, id: &str) -> Result<Option<Notice>> {
        self.one(&format!("{NOTICE} WHERE id = ?1"), &[&id], notice_row)
    }

    fn open_notices(&self, offset: u32, limit: u32) -> Result<Vec<QueuedNotice>> {
        self.list(
            "SELECT id, photo_id, reason, explanation, contact_name, contact_email, received_at,
                    decision, decision_reason, decided_at, urgent, network, about FROM (
                SELECT *, COUNT(*) OVER (PARTITION BY photo_id) AS about, ROW_NUMBER() OVER
                    (PARTITION BY photo_id ORDER BY turn, urgent DESC, received_at, id) AS place
                FROM (
                    -- One notice of each network first: a single one cannot take
                    -- all the places. Old notices without a network count as one each.
                    SELECT *, ROW_NUMBER() OVER (PARTITION BY photo_id, COALESCE(network, id)
                        ORDER BY urgent DESC, received_at, id) AS turn
                    FROM notices WHERE decided_at IS NULL
                )
             ) WHERE place <= ?1 ORDER BY urgent DESC, received_at, id LIMIT ?2 OFFSET ?3",
            &[&NOTICES_SHOWN, &limit, &offset],
            |r| Ok(QueuedNotice { notice: notice_row(r)?, about_photo: r.get(12)? }),
        )
    }

    fn decide_notice(
        &self,
        id: &str,
        decision: &str,
        reason: &str,
        moderator: &str,
        now: i64,
        whole_photo: bool,
    ) -> Result<bool> {
        let mut db = self.write();
        let tx = db.transaction()?;
        let photo: Option<String> = tx
            .query_row(
                "SELECT photo_id FROM notices WHERE id = ?1 AND decided_at IS NULL",
                [id],
                |r| r.get(0),
            )
            .optional()?;
        let Some(photo) = photo else { return Ok(false) };
        let decided: Vec<String> = tx
            .prepare(
                "UPDATE notices SET decision = ?2, decision_reason = ?3, decided_at = ?4,
                 network = NULL WHERE decided_at IS NULL AND (id = ?1 OR (?5 AND photo_id = ?6))
                 RETURNING id",
            )?
            .query_map(params![id, decision, reason, now, whole_photo, photo], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        for id in decided {
            tx.execute(
                "INSERT INTO moderation_log (at, moderator, subject, decision, reason) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![now, moderator, format!("notice:{id}"), decision, reason],
            )?;
        }
        tx.commit()?;
        Ok(true)
    }

    fn add_punctuality(&self, rows: &[(PunctualityKey, Punctuality)]) -> Result<()> {
        let mut db = self.write();
        let tx = db.transaction()?;
        {
            let mut statement = tx.prepare_cached(
                "INSERT INTO punctuality (month, route_id, stop_id, hour, passages, delay_sum, on_time)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) ON CONFLICT DO UPDATE SET
                 passages = passages + ?5, delay_sum = delay_sum + ?6, on_time = on_time + ?7",
            )?;
            for (key, value) in rows {
                statement.execute(params![
                    key.month,
                    key.route_id,
                    key.stop_id,
                    key.hour,
                    value.passages,
                    value.delay_sum,
                    value.on_time
                ])?;
            }
        }
        Ok(tx.commit()?)
    }

    fn punctuality_months(&self) -> Result<Vec<String>> {
        self.list("SELECT DISTINCT month FROM punctuality ORDER BY month", &[], |r| r.get(0))
    }

    fn export_punctuality(&self, month: &str, minimum: i64, out: &mut dyn Write) -> Result<u64> {
        let db = self.read();
        let mut statement = db.prepare_cached(
            "SELECT route_id, stop_id, hour, passages, delay_sum, on_time FROM punctuality
             WHERE month = ?1 AND passages >= ?2",
        )?;
        let mut rows = statement.query(params![month, minimum])?;
        let mut count = 0;
        while let Some(row) = rows.next()? {
            let (route, stop): (String, String) = (row.get(0)?, row.get(1)?);
            let (hour, passages): (i64, i64) = (row.get(2)?, row.get(3)?);
            let (delay, on_time): (i64, i64) = (row.get(4)?, row.get(5)?);
            let share = on_time as f64 / passages as f64;
            writeln!(
                out,
                "{month},{route},{stop},{hour},{passages},{},{share:.3}",
                delay / passages
            )?;
            count += 1;
        }
        Ok(count)
    }

    fn purge(&self, now: i64, today: Day) -> Result<Vec<String>> {
        let mut db = self.write();
        let tx = db.transaction()?;
        tx.execute("DELETE FROM refresh_tokens WHERE expires_at <= ?1", [now])?;
        tx.execute(
            "DELETE FROM sent_notifications
             WHERE day < CASE WHEN key LIKE 'alert:%' THEN ?1 ELSE ?2 END",
            [today - ALERT_NOTIFICATION_DAYS, today - TRIP_NOTIFICATION_DAYS],
        )?;
        tx.execute("DELETE FROM known_devices WHERE last_day < ?1", [today - KNOWN_DEVICE_DAYS])?;
        tx.execute("DELETE FROM confirmations WHERE day < ?1", [today - 7])?;
        tx.execute(
            "UPDATE notices SET contact_name = NULL, contact_email = NULL, explanation = ''
             WHERE decided_at < ?1",
            [now - NOTICE_CONTACT_DAYS * DAY_SECONDS],
        )?;
        tx.execute(
            "UPDATE notices SET contact_name = NULL, contact_email = NULL, network = NULL
             WHERE decided_at IS NULL AND received_at < ?1",
            [now - OPEN_NOTICE_CONTACT_DAYS * DAY_SECONDS],
        )?;
        tx.execute("DELETE FROM notices WHERE decided_at < ?1", [now - NOTICE_DAYS * DAY_SECONDS])?;
        tx.execute(
            "DELETE FROM moderation_log WHERE at < ?1",
            [now - MODERATION_LOG_DAYS * DAY_SECONDS],
        )?;
        let old = now - REJECTED_PHOTO_DAYS * DAY_SECONDS;
        let photos = tx
            .prepare("DELETE FROM photos WHERE status IN ('rejected', 'removed') AND decided_at < ?1 RETURNING id")?
            .query_map([old], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        tx.commit()?;
        Ok(photos)
    }

    fn compact(&self) -> Result<()> {
        // Until then, deleted rows can still be read in the write-ahead log.
        self.write().query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> (tempfile::TempDir, SqliteStore) {
        let dir = tempfile::tempdir().unwrap();
        let store = SqliteStore::open(&dir.path().join("t.db")).unwrap();
        (dir, store)
    }

    fn user(id: &str) -> User {
        User {
            id: id.into(),
            email: format!("{id}@example.org"),
            password: String::new(),
            display_name: id.into(),
            moderator: false,
            created_at: 0,
            terms_version: "1".into(),
            terms_accepted_at: 0,
            gamification: true,
            trust: 1.0,
        }
    }

    #[test]
    fn reused_refresh_token_revokes_the_family() {
        let (_dir, store) = store();
        store.create_user(&user("u"), 0).unwrap();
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
        store.create_user(&user("u"), 0).unwrap();
        assert!(matches!(store.create_user(&user("u"), 0), Err(StoreError::Conflict)));
        store.add_refresh_token(b"a", "u", "f", 100, 0).unwrap();
        store.put_device("u", &Device { push_token: "t".into(), platform: "ios".into() }).unwrap();
        store
            .put_report(&Report {
                user_id: "u".into(),
                trip_id: "1-A".into(),
                day: 1,
                level: 1,
                at: 5,
            })
            .unwrap();
        let zone = Zone { id: "z".into(), name: "home".into(), lat: 50.0, lon: 4.0, radius: 100 };
        assert!(store.add_zone("u", &zone, 0).unwrap());
        store.put_dashboard("u", "[]").unwrap();
        store.delete_user("u").unwrap();
        assert!(store.zones("u").unwrap().is_empty() && store.dashboard("u").unwrap().is_none());
        assert!(store.user("u").unwrap().is_none());
        assert!(
            store.devices("u").unwrap().is_empty() && store.reports_of("u").unwrap().is_empty()
        );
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
        .chain(list("SELECT name FROM sqlite_master WHERE type = 'index' ORDER BY 1"))
        .collect()
    }

    #[test]
    fn a_database_of_the_first_version_is_migrated() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("old.db");
        let old = Connection::open(&path).unwrap();
        old.execute_batch(include_str!("../../tests/fixtures/schema_v1.sql")).unwrap();
        old.pragma_update(None, "user_version", 1).unwrap();
        old.execute_batch(
            "INSERT INTO users VALUES ('u', 'u@example.org', '', 'u', 0, 0, '1', 0, 1, 0.0, 0);
             INSERT INTO notices (id, photo_id, reason, explanation, received_at)
             VALUES ('n1', 'p', 'other', '', 1), ('n2', 'p', 'person', '', 2);",
        )
        .unwrap();
        drop(old);
        for _ in 0..2 {
            let store = SqliteStore::open(&path).unwrap();
            assert_eq!(store.user("u").unwrap().unwrap().trust, crate::progress::TRUST_FLOOR);
            let open = store.open_notices(0, 9).unwrap();
            let ids: Vec<&str> = open.iter().map(|q| q.notice.id.as_str()).collect();
            assert_eq!(ids, ["n2", "n1"], "someone recognised themselves");
            let (_dir, new) = super::tests::store();
            assert_eq!(structure(&store.write()), structure(&new.write()));
        }
    }

    #[test]
    fn notifications_are_not_repeated() {
        let (_dir, store) = store();
        store.create_user(&user("u"), 0).unwrap();
        let claim = |key: &str, delay| {
            store
                .claim_notification(&Sending {
                    user_id: "u",
                    key,
                    subject: "route:R1",
                    day: 1,
                    delay,
                })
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
        assert_eq!(String::from_utf8(csv).unwrap(), "2026-12,R1,A,8,6,100,0.667\n");
    }

    #[test]
    fn signing_in_counts_as_activity() {
        let (_dir, store) = store();
        store.create_user(&user("u"), 0).unwrap();
        store.add_refresh_token(b"a", "u", "f", 900 * DAY_SECONDS, 700 * DAY_SECONDS).unwrap();
        assert!(store.inactive_users(690).unwrap().is_empty());
        assert_eq!(store.inactive_users(701).unwrap(), ["u"]);
    }
}
