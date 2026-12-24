//! The copy of a user's data.

use serde_json::{Value, json};

use super::model::User;
use super::response::UserView;
use crate::app::App;
use crate::core::clock::real_now;
use crate::core::http::ApiResult;
use crate::core::time::format_day;
use crate::modules::commutes::response::commute_view;
use crate::modules::favorites::response::favorite_view;
use crate::modules::photos::service as photos;
use crate::modules::zones::response::zone_view;

/// Everything held about the user (GDPR articles 15 and 20).
pub async fn export(app: &App, user: User) -> ApiResult<Value> {
    let id = user.id.clone();
    let (favorites, devices, progress, reports, photos, activity, saved) = app
        .store(move |s| {
            Ok((
                s.favorites(&id)?,
                s.devices(&id)?,
                s.progress(&id)?,
                s.reports_of(&id)?,
                photos::all_of(s, &id)?,
                s.activity(&id)?,
                (s.zones(&id)?, s.commutes(&id)?, s.dashboard(&id)?),
            ))
        })
        .await?;
    let (zones, commutes, dashboard) = saved;
    let dashboard: Option<Value> = dashboard.and_then(|text| serde_json::from_str(&text).ok());
    let devices: Vec<Value> = devices
        .iter()
        .map(|d| json!({"pushToken": d.push_token, "platform": d.platform}))
        .collect();
    let reports: Vec<Value> = reports
        .iter()
        .map(|r| json!({"tripId": r.trip_id, "serviceDate": format_day(r.day), "level": r.level, "at": r.at}))
        .collect();
    let notifications: Vec<Value> = activity
        .notifications
        .iter()
        .map(|n| json!({"key": n.key, "subject": n.subject, "date": format_day(n.day), "delayMinutes": n.delay}))
        .collect();
    let sessions: Vec<Value> =
        activity.sessions.iter().map(|expires| json!({"expiresAt": expires})).collect();
    let photos: Vec<Value> = photos
        .iter()
        .map(|p| {
            json!({
                "id": p.id, "routeId": p.route_id, "vehicleModel": p.vehicle_model,
                "status": p.status, "reason": p.reason, "createdAt": p.created_at,
                "licenseVersion": p.license_version, "licenseAcceptedAt": p.license_accepted_at,
                "openDataConsent": p.open_data,
            })
        })
        .collect();
    Ok(json!({
        "exportedAt": real_now(),
        "user": UserView::from(&user),
        "termsAcceptedAt": user.terms_accepted_at,
        "reportReliability": user.trust,
        "favorites": favorites.iter().map(favorite_view).collect::<Vec<_>>(),
        "zones": zones.iter().map(zone_view).collect::<Vec<_>>(),
        "commutes": commutes.iter().map(commute_view).collect::<Vec<_>>(),
        "dashboard": dashboard,
        "devices": devices,
        "progress": {
            "points": progress.points, "confirmedReports": progress.confirmed,
            "confirmationsOfOthers": progress.seconded, "confirmedSeatReports": progress.seats,
            "settledReports": progress.reports,
        },
        "pendingReports": reports,
        "photos": photos,
        "lastActiveDate": format_day(activity.last_active),
        "sessions": sessions,
        "notifications": notifications,
        "knownDevices": activity
            .known_devices
            .iter()
            .map(|&d| json!({"lastSignInDate": format_day(d)}))
            .collect::<Vec<_>>(),
        "recentConfirmations":
            activity.confirmations.iter().map(|&d| format_day(d)).collect::<Vec<_>>(),
    }))
}
