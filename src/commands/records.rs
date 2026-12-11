//! Records maintenance operations use an explicit deployment configuration.

use crate::cli::RecordsAction;
use crate::error::Result;
use crate::output::Output;
use std::path::Path;

pub(super) fn run(dir: Option<&Path>, action: &RecordsAction) -> Result<Output> {
    let dir = dir.unwrap_or_else(|| Path::new("."));
    match action {
        RecordsAction::Route {
            config,
            operation,
            destination,
        } => Ok(Output::RecordsRoute(crate::records_sync::route::probe(
            &dir.join(config),
            dir,
            *operation,
            destination.as_ref().map(|path| dir.join(path)).as_deref(),
        )?)),
        RecordsAction::Push { config } => Ok(Output::RecordsPush(crate::records_sync::push(
            &dir.join(config),
        )?)),
        RecordsAction::Backup { config } => Ok(Output::RecordsBackup(crate::records_sync::backup(
            &dir.join(config),
        )?)),
        RecordsAction::Restore {
            config,
            capture,
            destination,
        } => Ok(Output::RecordsBackup(crate::records_sync::restore(
            &dir.join(config),
            capture,
            &dir.join(destination),
        )?)),
    }
}
