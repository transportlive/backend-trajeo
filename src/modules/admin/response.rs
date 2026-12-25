//! Accounts, the log and the totals, for the admins.

use std::collections::BTreeMap;

use serde::Serialize;

use super::model::*;
use crate::core::text::{masked_email, shown_line};
use crate::core::time::{Day, format_day};
use crate::modules::accounts::model::Kind;
use crate::modules::mail::model::ShareUse;
use crate::modules::mail::service::shown_address;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountView {
    id: String,
    email: String,
    display_name: String,
    kind: Kind,
    moderator: bool,
    created_at: i64,
    suspended_at: Option<i64>,
    boards: u32,
}

impl AccountView {
    /// For the page of this account.
    pub fn whole(account: Account) -> Self {
        let email = shown_line(shown_address(&account.email)).into_owned();
        Self::new(account, email)
    }

    /// Among others: a list must not give every address at once.
    pub fn listed(account: Account) -> Self {
        let email = masked_email(&account.email);
        Self::new(account, email)
    }

    fn new(account: Account, email: String) -> Self {
        Self {
            id: account.id,
            email,
            display_name: shown_line(&account.display_name).into_owned(),
            kind: account.kind,
            moderator: account.moderator,
            created_at: account.created_at,
            suspended_at: account.suspended_at,
            boards: account.boards,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EntryView {
    at: i64,
    admin: String,
    admin_name: Option<String>,
    account: String,
    account_name: Option<String>,
    action: String,
    reason: String,
}

impl From<Entry> for EntryView {
    fn from(entry: Entry) -> Self {
        Self {
            at: entry.at,
            admin: entry.admin,
            admin_name: entry.admin_name.map(|name| shown_line(&name).into_owned()),
            account: entry.account,
            account_name: entry.account_name.map(|name| shown_line(&name).into_owned()),
            action: entry.action,
            reason: entry.reason,
        }
    }
}

/// For the person: what was done to the account, not by whom; or what they did as an
/// admin, not to whom.
#[derive(Serialize)]
pub struct ActCopy {
    at: i64,
    action: String,
    reason: String,
}

impl From<Entry> for ActCopy {
    fn from(entry: Entry) -> Self {
        Self { at: entry.at, action: entry.action, reason: entry.reason }
    }
}

#[derive(Serialize)]
pub struct AccountDetail {
    pub account: AccountView,
    /// What was done to it, the newest first.
    pub log: Vec<EntryView>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Accounts {
    total: u32,
    by_kind: BTreeMap<&'static str, u32>,
    suspended: u32,
    moderators: u32,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct DayView {
    date: String,
    new_accounts: i64,
    /// `None` today: watched as it moves, it would tell when somebody comes.
    active_accounts: Option<i64>,
    requests: i64,
    errors: i64,
    most_live_connections: i64,
    most_displays: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Statistics {
    accounts: Accounts,
    waiting_requests: u32,
    boards: u32,
    display_links: u32,
    /// Connected with a code.
    televisions: u32,
    api_tokens: u32,
    live_connections: usize,
    displays: usize,
    /// Of the last 24 hours, for each share of the limit. `None` when e-mails are off.
    emails: Option<Vec<ShareUse>>,
    /// From the first day that was counted, without a hole.
    days: Vec<DayView>,
}

impl Statistics {
    pub fn new(
        totals: Totals,
        found: &[Total],
        today: Day,
        live: usize,
        displays: usize,
        emails: Option<Vec<ShareUse>>,
    ) -> Self {
        let first = found.first().map_or(today, |total| total.day);
        let days = (first..=today).map(|day| {
            let mut view = DayView {
                date: format_day(day),
                active_accounts: (day < today).then_some(0),
                ..DayView::default()
            };
            for total in found.iter().filter(|total| total.day == day) {
                if total.name == ACTIVE_ACCOUNTS {
                    view.active_accounts = view.active_accounts.map(|_| total.value);
                    continue;
                }
                let field = match total.name.as_str() {
                    NEW_ACCOUNTS => &mut view.new_accounts,
                    REQUESTS => &mut view.requests,
                    ERRORS => &mut view.errors,
                    MOST_LIVE => &mut view.most_live_connections,
                    MOST_DISPLAYS => &mut view.most_displays,
                    _ => continue,
                };
                *field = total.value;
            }
            view
        });
        let count = |kind: Kind| {
            totals.kinds.iter().find(|(known, _)| *known == kind).map_or(0, |(_, count)| *count)
        };
        Self {
            days: days.collect(),
            accounts: Accounts {
                total: totals.kinds.iter().map(|(_, count)| count).sum(),
                by_kind: Kind::ALL.into_iter().map(|kind| (kind.as_str(), count(kind))).collect(),
                suspended: totals.suspended,
                moderators: totals.moderators,
            },
            waiting_requests: totals.waiting_requests,
            boards: totals.boards,
            display_links: totals.links,
            televisions: totals.televisions,
            api_tokens: totals.api_tokens,
            live_connections: live,
            displays,
            emails,
        }
    }
}
