//! Reading, saving and filling the dashboard of a user.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use super::figures::{compute, unread_zones};
use super::model::{Owned, Widget, widgets};
use super::response::DashboardData;
use crate::app::App;
use crate::core::http::extract::Client;
use crate::core::http::{ApiError, ApiResult, PATIENCE};
use crate::core::limits::rate::Rule;
use crate::modules::favorites::model::FavoriteKind;

pub async fn get(app: &App, user_id: String) -> ApiResult<Vec<Widget>> {
    let (saved, favorites) =
        app.store(move |s| Ok((s.dashboard(&user_id)?, s.favorites(&user_id)?))).await?;
    Ok(widgets(saved.as_deref(), &favorites))
}

pub async fn put(app: &App, user_id: String, list: &[Widget]) -> ApiResult<()> {
    let text = serde_json::to_string(list).map_err(ApiError::internal)?;
    Ok(app.store(move |s| s.put_dashboard(&user_id, &text)).await?)
}

pub async fn data(
    app: &Arc<App>,
    client: &Client,
    id: String,
    days: i32,
) -> ApiResult<DashboardData> {
    app.limiter.check(Rule::Dashboard, &id).map_err(ApiError::rate_limited)?;
    // Accounts are free: they do not multiply what one address can ask.
    client.check(app, Rule::DashboardNetwork)?;
    let owned = app
        .store(move |s| {
            let favorites = s.favorites(&id)?;
            let routes = favorites.iter().filter(|f| f.kind == FavoriteKind::Route);
            Ok(Owned {
                widgets: widgets(s.dashboard(&id)?.as_deref(), &favorites),
                routes: routes.map(|f| f.id.clone()).collect(),
                zones: s.zones(&id)?,
                commutes: s.commutes(&id)?,
                progress: s.progress(&id)?,
                pending: s.reports_of(&id)?.len() as i64,
            })
        })
        .await?;
    // A zone costs the same here as in a question of its own.
    let unread = unread_zones(app, &owned, days);
    if unread > 0 {
        client.ready(app, Rule::Zone)?;
        client.charge(app, Rule::Zone, unread as f64);
    }
    let shared = app.clone();
    let work = move |stop: &AtomicBool| compute(&shared, &owned, days, stop);
    let widgets = app.reading_slots.try_run(PATIENCE, work).await?.ok_or_else(ApiError::busy)??;
    Ok(DashboardData { feed_time: app.state().feed_time, demo: app.config.is_demo(), widgets })
}
