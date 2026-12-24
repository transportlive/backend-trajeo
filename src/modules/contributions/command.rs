//! `bus-backend contributions`: the requests, for an owner without the app.

use std::io::Write;

use anyhow::{Context, Result, bail};

use super::model::{Contribution, State};
use super::response::Full;
use crate::core::clock::real_now;
use crate::core::database::Database;
use crate::core::time::{format_day, local_day};

const PAGE: u32 = 100;

/// The log keeps who decided; here it is whoever holds the server.
const OPERATOR: &str = "operator";

pub fn run(store: &Database, arguments: &[&str], out: &mut impl Write) -> Result<()> {
    match arguments {
        ["list"] => each(store, None, |c| line(out, &c)),
        ["list", state] => each(store, Some(parse(state)?), |c| line(out, &c)),
        ["export"] => each(store, None, |c| json(out, c)),
        ["export", state] => each(store, Some(parse(state)?), |c| json(out, c)),
        ["delete", id] => {
            if !store.delete_contribution(id, OPERATOR, real_now())? {
                bail!("no such request");
            }
            Ok(writeln!(out, "deleted")?)
        }
        _ => {
            bail!("usage: contributions list|export [new|answered|accepted|refused] | delete <id>")
        }
    }
}

fn parse(state: &str) -> Result<State> {
    State::parse(state).context("the state is new, answered, accepted or refused")
}

fn each(
    store: &Database,
    state: Option<State>,
    mut write: impl FnMut(Contribution) -> Result<()>,
) -> Result<()> {
    for page in 0.. {
        let found = store.contributions(state, page * PAGE, PAGE)?;
        let is_last = found.len() < PAGE as usize;
        found.into_iter().try_for_each(&mut write)?;
        if is_last {
            break;
        }
    }
    Ok(())
}

/// The texts hold no control character: a terminal shows them as they are.
fn line(out: &mut impl Write, contribution: &Contribution) -> Result<()> {
    let day = format_day(local_day(contribution.created_at));
    let (state, draft) = (contribution.state.as_str(), &contribution.draft);
    let (kind, name) = (draft.sender.kind().as_str(), draft.sender.name());
    Ok(writeln!(out, "{} | {day} | {state} | {kind} | {name}", contribution.id)?)
}

/// One object a line: read by every tool, and never run as a formula by a
/// spreadsheet.
fn json(out: &mut impl Write, contribution: Contribution) -> Result<()> {
    serde_json::to_writer(&mut *out, &Full::from(contribution))?;
    Ok(writeln!(out)?)
}
