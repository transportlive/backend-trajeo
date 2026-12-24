//! Phones of a user.

use super::model::Device;
use crate::app::App;
use crate::core::http::{ApiError, ApiResult};

pub async fn add_device(app: &App, user_id: String, device: Device) -> ApiResult<()> {
    let added = app.store(move |s| s.put_device(&user_id, &device)).await?;
    if added { Ok(()) } else { Err(ApiError::quota("at most 10 devices")) }
}

pub async fn delete_device(app: &App, user_id: String, push_token: String) -> ApiResult<()> {
    app.store(move |s| s.delete_device(Some(&user_id), &push_token)).await?;
    Ok(())
}
