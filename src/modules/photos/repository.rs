//! Photos and the notices about them.

use rusqlite::{Row, params};

use super::model::{
    MAX_PENDING_PHOTOS, NOTICES_PER_NETWORK, NOTICES_SHOWN, Notice, Photo, PhotoFilter,
    PhotoStatus, QueuedNotice,
};
use crate::core::database::{DAY_SECONDS, Database, Result};

const REJECTED_PHOTO_DAYS: i64 = 30;

/// What a person wrote in a notice is kept this long after the decision, the
/// time to contest it; the decision itself a year.
const NOTICE_CONTACT_DAYS: i64 = 180;

const NOTICE_DAYS: i64 = 365;

/// A notice that nobody handled loses the contact details after a year.
const OPEN_NOTICE_CONTACT_DAYS: i64 = 365;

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

impl Database {
    /// `false` when the author already has too many photos waiting.
    pub fn add_photo(&self, p: &Photo) -> Result<bool> {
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

    pub fn pending_photos(&self, user_id: &str) -> Result<u32> {
        let sql = "SELECT COUNT(*) FROM photos WHERE user_id = ?1 AND status = 'pending'";
        Ok(self.one(sql, &[&user_id], |r| r.get(0))?.unwrap_or_default())
    }

    /// Approved photos of a user, and different models of vehicles on them.
    pub fn approved_photos(&self, user_id: &str) -> Result<(usize, usize)> {
        let sql = "SELECT COUNT(*), COUNT(DISTINCT vehicle_model) FROM photos
                   WHERE user_id = ?1 AND status = 'approved'";
        let counts: Option<(i64, i64)> =
            self.one(sql, &[&user_id], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(counts.map_or((0, 0), |(photos, models)| (photos as usize, models as usize)))
    }

    pub fn photo_ids(&self) -> Result<Vec<String>> {
        self.list("SELECT id FROM photos", &[], |r| r.get(0))
    }

    pub fn photo(&self, id: &str) -> Result<Option<Photo>> {
        self.one(&format!("{PHOTO} WHERE p.id = ?1"), &[&id], photo_row)
    }

    pub fn photos(&self, f: &PhotoFilter, offset: u32, limit: i64) -> Result<Vec<Photo>> {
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

    pub fn delete_photo(&self, id: &str) -> Result<()> {
        self.write().execute("DELETE FROM photos WHERE id = ?1", [id])?;
        Ok(())
    }

    /// `false` when this network already has enough open notices on this photo.
    pub fn add_notice(&self, n: &Notice) -> Result<bool> {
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

    pub fn notice(&self, id: &str) -> Result<Option<Notice>> {
        self.one(&format!("{NOTICE} WHERE id = ?1"), &[&id], notice_row)
    }

    /// Urgent ones first, then the oldest.
    pub fn open_notices(&self, offset: u32, limit: u32) -> Result<Vec<QueuedNotice>> {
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

    /// Returns the ids of the deleted photos, whose files must go too.
    pub fn purge_photos(&self, now: i64) -> Result<Vec<String>> {
        let mut db = self.write();
        let tx = db.transaction()?;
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
        let old = now - REJECTED_PHOTO_DAYS * DAY_SECONDS;
        let photos = tx
            .prepare(
                "DELETE FROM photos WHERE status IN ('rejected', 'removed') AND decided_at < ?1
                 RETURNING id",
            )?
            .query_map([old], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        tx.commit()?;
        Ok(photos)
    }
}
