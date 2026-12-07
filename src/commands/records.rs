//! Records maintenance operations use an explicit deployment configuration.

use crate::cli::RecordsAction;
use crate::error::Result;
use crate::output::Output;
use std::path::Path;

pub(super) fn run(dir: Option<&Path>, action: &RecordsAction) -> Result<Output> {
    match action {
        RecordsAction::Push { config } => {
            let path = dir.unwrap_or_else(|| Path::new(".")).join(config);
            Ok(Output::RecordsPush(crate::records_sync::push(&path)?))
        }
    }
}
