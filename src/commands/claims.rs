//! `tasks claims`: every claim in every registered prefix's claim store, with its
//! liveness. It opens no task files, so claims on tasks that exist only in worktrees are
//! listed. Pretty output reads project colours when available. A store that cannot be read fails
//! the command: there is no partial answer (docs/ownership.md).

use crate::claims::ClaimSnapshot;
use crate::error::Result;
use crate::output::{ClaimInfo, ClaimRow, ClaimsOut, Output};
use crate::registry::Registry;

pub fn run(pretty: bool) -> Result<Output> {
    let registry = Registry::load()?;
    let mut claims = Vec::new();
    // One prefix at a time so each row carries the prefix of the store that holds it.
    for prefix in registry.projects.keys() {
        let snapshot = ClaimSnapshot::load(std::iter::once(prefix.as_str()))?;
        let project_color = if pretty && snapshot.iter().next().is_some() {
            crate::resolve::registered_color(&registry, prefix).unwrap_or(None)
        } else {
            None
        };
        for (id, (claim, live)) in snapshot.iter() {
            claims.push(ClaimRow {
                id: id.clone(),
                prefix: prefix.clone(),
                project_color,
                claim: ClaimInfo::of(claim, live),
            });
        }
    }
    Ok(Output::Claims(ClaimsOut { claims }))
}
