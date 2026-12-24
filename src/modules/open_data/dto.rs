//! Name of a file to download.

use crate::core::http::{ApiError, ApiResult};

/// The id of a dataset in `<id>.csv`.
pub fn dataset_id(file: &str) -> ApiResult<&str> {
    file.strip_suffix(".csv").ok_or_else(|| ApiError::not_found("no such dataset"))
}
