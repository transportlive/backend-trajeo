//! Photos of vehicles, and the notices about them.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PhotoStatus {
    Pending,
    Approved,
    Rejected,
    Removed,
}

impl PhotoStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Approved => "approved",
            Self::Rejected => "rejected",
            Self::Removed => "removed",
        }
    }

    pub fn parse(text: &str) -> Self {
        match text {
            "approved" => Self::Approved,
            "rejected" => Self::Rejected,
            "removed" => Self::Removed,
            _ => Self::Pending,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Photo {
    pub id: String,
    pub user_id: String,
    pub credit: String,
    pub route_id: String,
    pub vehicle_model: Option<String>,
    pub status: PhotoStatus,
    pub reason: Option<String>,
    pub license_version: String,
    pub license_accepted_at: i64,
    pub open_data: bool,
    pub created_at: i64,
}

#[derive(Default)]
pub struct PhotoFilter<'a> {
    pub user_id: Option<&'a str>,
    pub status: Option<PhotoStatus>,
    pub route_id: Option<&'a str>,
    pub vehicle_model: Option<&'a str>,
    pub created_before: Option<i64>,
}

#[derive(Clone, Debug)]
pub struct Notice {
    pub id: String,
    pub photo_id: String,
    pub reason: String,
    pub explanation: String,
    pub contact_name: Option<String>,
    pub contact_email: Option<String>,
    pub received_at: i64,
    pub decision: Option<String>,
    pub decision_reason: Option<String>,
    pub decided_at: Option<i64>,
    pub urgent: bool,
    pub network: Option<Vec<u8>>,
}

/// An open notice in the moderation queue.
pub struct QueuedNotice {
    pub notice: Notice,
    /// Open notices about the same photo, this one included.
    pub about_photo: u32,
}

/// Open notices about one photo that one network can send.
pub const NOTICES_PER_NETWORK: u32 = 3;

/// Open notices about one photo shown in the queue, so that a flood about one
/// photo does not hide the others.
pub const NOTICES_SHOWN: u32 = 3;

/// Photos of one account waiting for a decision.
pub const MAX_PENDING_PHOTOS: u32 = 20;

/// Sides of the stored images, in pixels.
pub const SIZES: [u32; 2] = [1_280, 320];

/// `1280.webp` or `320.webp`.
pub fn parse_size(file: &str) -> Option<u32> {
    let size = file.strip_suffix(".webp").and_then(|s| s.parse().ok());
    size.filter(|s| SIZES.contains(s))
}

/// Rectangle to hide, as fractions of the image.
#[derive(Clone, Copy, Debug, Deserialize)]
pub struct Area {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Area {
    pub fn is_valid(&self) -> bool {
        let values = [self.x, self.y, self.width, self.height];
        values.iter().all(|v| (0.0..=1.0).contains(v)) && self.width > 0.0 && self.height > 0.0
    }
}
