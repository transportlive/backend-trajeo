//! The area of the admins.

use super::Access::Admin;
use super::{Operation, op};

pub const ADMIN: [Operation; 11] = [
    op(
        "post",
        "/v1/admin/accounts/search",
        Admin,
        "Accounts, the newest first",
        "",
        "query kind suspended cursor limit",
    ),
    op("get", "/v1/admin/accounts/{id}", Admin, "One account, and what was done to it", "", ""),
    op(
        "delete",
        "/v1/admin/accounts/{id}",
        Admin,
        "Delete an account and its data",
        "",
        "!reason !currentPassword",
    ),
    op(
        "put",
        "/v1/admin/accounts/{id}/kind",
        Admin,
        "Change the kind of an account",
        "",
        "!kind !reason !currentPassword",
    ),
    op(
        "put",
        "/v1/admin/accounts/{id}/suspension",
        Admin,
        "Suspend: sessions, API tokens and screens stop at once",
        "",
        "!reason !currentPassword",
    ),
    op("delete", "/v1/admin/accounts/{id}/suspension", Admin, "Reactivate", "", "!currentPassword"),
    op("get", "/v1/admin/requests", Admin, "Requests of administrations", "state cursor limit", ""),
    op(
        "post",
        "/v1/admin/requests/{id}",
        Admin,
        "Accept, with the password, or refuse",
        "",
        "!decision !requestId answer currentPassword",
    ),
    op("post", "/v1/admin/refusals", Admin, "Refuse several requests", "", "!requestIds !answer"),
    op("get", "/v1/admin/statistics", Admin, "Use of the service, totals only", "days", ""),
    op("get", "/v1/admin/log", Admin, "What the admins did", "cursor limit", ""),
];
