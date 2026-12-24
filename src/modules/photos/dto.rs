//! Uploads, lists and notices.

use bytes::Bytes;
use serde::Deserialize;

use super::images::SIZES;
use crate::core::http::extract::parse_cursor;
use crate::core::http::{ApiError, ApiResult};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListFilter {
    pub route_id: Option<String>,
    pub vehicle_model: Option<String>,
    cursor: Option<String>,
    limit: Option<u32>,
}

impl ListFilter {
    pub fn page(&self) -> ApiResult<(u32, u32)> {
        bounds(self.cursor.as_deref(), self.limit)
    }
}

#[derive(Deserialize)]
pub struct Page {
    cursor: Option<String>,
    limit: Option<u32>,
}

impl Page {
    pub fn check(&self) -> ApiResult<(u32, u32)> {
        bounds(self.cursor.as_deref(), self.limit)
    }
}

/// Offset and limit.
fn bounds(cursor: Option<&str>, limit: Option<u32>) -> ApiResult<(u32, u32)> {
    Ok((parse_cursor(cursor)?, limit.unwrap_or(30).clamp(1, 100)))
}

/// Fields of the upload form.
#[derive(Default)]
pub struct Upload {
    pub image: Option<Bytes>,
    pub route_id: Option<String>,
    pub model: Option<String>,
    pub license: Option<String>,
    pub open_data: bool,
}

impl Upload {
    pub fn set(&mut self, name: &str, value: String) -> ApiResult<()> {
        match name {
            "routeId" => self.route_id = Some(value),
            "vehicleModel" => self.model = clean_model(&value)?,
            "licenseVersion" => self.license = Some(value),
            "openDataConsent" => self.open_data = value == "true",
            _ => {}
        }
        Ok(())
    }
}

fn clean_model(text: &str) -> ApiResult<Option<String>> {
    let model = text.trim();
    let valid = model.chars().count() <= 60
        && model.chars().all(|c| c.is_alphanumeric() || " .-/+'()".contains(c));
    match (model.is_empty(), valid) {
        (true, _) => Ok(None),
        (false, true) => Ok(Some(model.to_owned())),
        _ => Err(ApiError::bad_request("vehicleModel has unexpected characters")),
    }
}

/// `1280.webp` or `320.webp`.
pub fn parse_size(file: &str) -> ApiResult<u32> {
    let size = file.strip_suffix(".webp").and_then(|s| s.parse().ok());
    size.filter(|s| SIZES.contains(s)).ok_or_else(|| ApiError::not_found("no such image"))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FlagBody {
    pub reason: String,
    pub explanation: String,
    pub contact_name: Option<String>,
    pub contact_email: Option<String>,
    good_faith: bool,
}

/// Reasons of the app that mean "a person can be recognised".
const URGENT: [&str; 3] = ["me", "person", "plate"];

impl FlagBody {
    pub fn check(&self) -> ApiResult<()> {
        let short = |text: &Option<String>| text.as_ref().is_none_or(|t| t.chars().count() <= 254);
        if self.reason.trim().is_empty() || self.reason.chars().count() > 100 {
            return Err(ApiError::bad_request("reason must have 1 to 100 characters"));
        }
        if self.explanation.trim().is_empty() || self.explanation.chars().count() > 2_000 {
            return Err(ApiError::bad_request("explanation must have 1 to 2000 characters"));
        }
        if !short(&self.contact_name) || !short(&self.contact_email) {
            return Err(ApiError::bad_request("contact details are too long"));
        }
        if !self.good_faith {
            return Err(ApiError::bad_request("goodFaith must be confirmed"));
        }
        Ok(())
    }

    pub fn is_urgent(&self) -> bool {
        URGENT.contains(&self.reason.trim())
    }
}
