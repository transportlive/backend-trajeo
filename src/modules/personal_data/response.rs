//! The copy of a user's data.

use serde::Serialize;
use serde_json::Value;

use super::model::Holdings;
use crate::core::time::format_day;
use crate::modules::accounts::model::Kind;
use crate::modules::mail::model::{Language, Pending};
use crate::modules::mail::service::shown_address;
use crate::modules::photos::model::PhotoStatus;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Account {
    id: String,
    email: String,
    email_verified_at: Option<i64>,
    language: Language,
    display_name: String,
    role: &'static str,
    kind: Kind,
    created_at: i64,
    terms_version: String,
    gamification: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DeviceCopy {
    push_token: String,
    platform: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ProgressCopy {
    points: i64,
    confirmed_reports: i64,
    confirmations_of_others: i64,
    confirmed_seat_reports: i64,
    settled_reports: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ReportCopy {
    trip_id: String,
    service_date: String,
    level: u8,
    at: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PhotoCopy {
    id: String,
    route_id: String,
    vehicle_model: Option<String>,
    status: PhotoStatus,
    reason: Option<String>,
    created_at: i64,
    license_version: String,
    license_accepted_at: i64,
    open_data_consent: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SessionCopy {
    expires_at: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct NotificationCopy {
    key: String,
    subject: String,
    date: String,
    delay_minutes: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct KnownDevice {
    last_sign_in_date: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DecisionCopy {
    at: i64,
    subject: String,
    decision: String,
    reason: String,
}

/// Described by their own modules: a favourite, a zone, a commute with its
/// switch and its alerts, the access with tokens, a board, the request of an administration and what an admin did.
pub struct Parts<F, Z, C, A, B, R, D, S, N> {
    pub favorites: Vec<F>,
    pub zones: Vec<Z>,
    pub commutes: Vec<C>,
    pub api_access: A,
    pub boards: Vec<B>,
    pub administration_request: Option<R>,
    pub account_decisions: Vec<D>,
    pub admin_actions: Vec<D>,
    pub commute_rules: Vec<S>,
    pub commute_alerts: Vec<N>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Export<F, Z, C, A, B, R, D, S, N> {
    exported_at: i64,
    user: Account,
    terms_accepted_at: i64,
    report_reliability: f64,
    favorites: Vec<F>,
    zones: Vec<Z>,
    commutes: Vec<C>,
    commute_rules: Vec<S>,
    /// Of the last 48 hours.
    commute_alerts: Vec<N>,
    api_access: A,
    boards: Vec<B>,
    administration_request: Option<R>,
    /// By an admin, kept for a year.
    account_decisions: Vec<D>,
    admin_actions: Vec<D>,
    dashboard: Option<Value>,
    devices: Vec<DeviceCopy>,
    progress: ProgressCopy,
    pending_reports: Vec<ReportCopy>,
    photos: Vec<PhotoCopy>,
    last_active_date: String,
    sessions: Vec<SessionCopy>,
    notifications: Vec<NotificationCopy>,
    known_devices: Vec<KnownDevice>,
    recent_confirmations: Vec<String>,
    waiting_emails: Vec<Pending>,
    /// Kept for a year, with the id of the moderator.
    moderation_decisions: Vec<DecisionCopy>,
}

impl<F, Z, C, A, B, R, D, S, N> Export<F, Z, C, A, B, R, D, S, N> {
    pub fn new(now: i64, held: Holdings, parts: Parts<F, Z, C, A, B, R, D, S, N>) -> Self {
        let Holdings { user, activity, progress, .. } = held;
        let devices = held.devices.into_iter();
        let reports = held.reports.into_iter();
        let photos = held.photos.into_iter();
        let decisions = held.decisions.into_iter();
        let notifications = held.notifications.into_iter();
        let days = |list: Vec<i32>| list.into_iter().map(format_day);
        Self {
            exported_at: now,
            terms_accepted_at: user.terms_accepted_at,
            report_reliability: user.trust,
            user: Account {
                id: user.id,
                email: shown_address(&user.email).to_owned(),
                email_verified_at: user.verified_at,
                language: user.language,
                display_name: user.display_name,
                role: if user.moderator { "moderator" } else { "user" },
                kind: user.kind,
                created_at: user.created_at,
                terms_version: user.terms_version,
                gamification: user.gamification,
            },
            favorites: parts.favorites,
            zones: parts.zones,
            commutes: parts.commutes,
            commute_rules: parts.commute_rules,
            commute_alerts: parts.commute_alerts,
            api_access: parts.api_access,
            boards: parts.boards,
            administration_request: parts.administration_request,
            account_decisions: parts.account_decisions,
            admin_actions: parts.admin_actions,
            waiting_emails: held.mails,
            dashboard: held.dashboard.and_then(|text| serde_json::from_str(&text).ok()),
            devices: devices
                .map(|d| DeviceCopy { push_token: d.push_token, platform: d.platform })
                .collect(),
            progress: ProgressCopy {
                points: progress.points,
                confirmed_reports: progress.confirmed,
                confirmations_of_others: progress.seconded,
                confirmed_seat_reports: progress.seats,
                settled_reports: progress.reports,
            },
            pending_reports: reports
                .map(|r| ReportCopy {
                    trip_id: r.trip_id,
                    service_date: format_day(r.day),
                    level: r.level,
                    at: r.at,
                })
                .collect(),
            photos: photos
                .map(|p| PhotoCopy {
                    id: p.id,
                    route_id: p.route_id,
                    vehicle_model: p.vehicle_model,
                    status: p.status,
                    reason: p.reason,
                    created_at: p.created_at,
                    license_version: p.license_version,
                    license_accepted_at: p.license_accepted_at,
                    open_data_consent: p.open_data,
                })
                .collect(),
            last_active_date: format_day(activity.last_active),
            sessions: activity
                .sessions
                .into_iter()
                .map(|expires_at| SessionCopy { expires_at })
                .collect(),
            notifications: notifications
                .map(|n| NotificationCopy {
                    key: n.key,
                    subject: n.subject,
                    date: format_day(n.day),
                    delay_minutes: n.delay,
                })
                .collect(),
            known_devices: days(activity.known_devices)
                .map(|last_sign_in_date| KnownDevice { last_sign_in_date })
                .collect(),
            recent_confirmations: days(held.confirmations).collect(),
            moderation_decisions: decisions
                .map(|d| DecisionCopy {
                    at: d.at,
                    subject: d.subject,
                    decision: d.decision,
                    reason: d.reason,
                })
                .collect(),
        }
    }
}
