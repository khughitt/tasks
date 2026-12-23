//! `tasks quiet-check`: the readiness rows for one task, whatever its park state. It
//! writes nothing and runs no declared command (docs/quiet-jobs.md).

use super::Ctx;
use crate::claims::ClaimSnapshot;
use crate::error::Result;
use crate::output::{Output, ParkInfo, QuietCheckOut};
use crate::pin::PinCache;
use crate::quiet_job::Subject;

pub fn run(mut ctx: Ctx, id: &str) -> Result<Output> {
    let id = super::parse_id(&ctx.registry, &ctx.shorthand, id)?;
    let mut claims = ClaimSnapshot::load(std::iter::once(ctx.project.prefix.as_str()))?;
    let (recorded, task, all) = super::show::read_record(&mut ctx, &id, &claims)?;
    claims.repair_resolved_parks(&all, &mut ctx.warnings);
    let host = crate::claims::hostname();
    claims.evaluate_park_validities(&ctx.registry, &host);
    let project = recorded.as_ref().unwrap_or(&ctx.project);
    let park = claims.park(&task.id);
    let validity = claims.park_validity(&task.id);
    let subject = Subject {
        project,
        registry: &ctx.registry,
        host: &host,
        task: &task,
        park,
        validity,
        claim: claims.get(&task.id),
    };
    let readiness = crate::quiet_job::readiness(&subject, &mut PinCache::new());
    Ok(Output::QuietCheck(Box::new(QuietCheckOut {
        id: task.id.to_string(),
        title: task.title.clone(),
        status: task.status,
        host: host.clone(),
        park: park.map(|park| ParkInfo::of(park, validity)),
        readiness,
        warnings: ctx.warnings,
    })))
}
