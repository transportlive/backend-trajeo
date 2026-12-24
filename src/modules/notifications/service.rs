//! Phones of a user.

use super::model::Device;
use crate::app::App;
use crate::core::http::{ApiError, ApiResult};

const MAX_DEVICES: usize = 10;

pub async fn add_device(app: &App, user_id: String, device: Device) -> ApiResult<()> {
    let added = app
        .store(move |s| {
            let devices = s.devices(&user_id)?;
            let known = devices.iter().any(|d| d.push_token == device.push_token);
            if !known && devices.len() >= MAX_DEVICES {
                return Ok(false);
            }
            s.put_device(&user_id, &device)?;
            Ok(true)
        })
        .await?;
    if added { Ok(()) } else { Err(ApiError::bad_request("too many devices")) }
}

pub async fn delete_device(app: &App, user_id: String, push_token: String) -> ApiResult<()> {
    app.store(move |s| s.delete_device(Some(&user_id), &push_token)).await?;
    Ok(())
}
