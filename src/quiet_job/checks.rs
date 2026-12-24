//! The readiness rows tasks answers for one task, parked or claimed. A row is `pass`,
//! `fail`, `unknown` or `not_applicable` with a reason code and what was observed; only
//! `pass` and `not_applicable` let a job through. A fact that could not be read is always
//! `unknown`, never `pass`.

use super::approvals;
use super::binding::{self, Stored};
use super::declaration::{self, Declaration, Input, When};
use crate::claims::{Claim, Liveness, Park};
use crate::entries::{DecisionKind, Entry};
use crate::model::Task;
use crate::output::ClaimInfo;
use crate::pin::{ParkValidity, PinCache, ValidityCheck, ValidityStatus};
use crate::registry::Registry;
use crate::repo::Project;
use serde::Serialize;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckStatus {
    Pass,
    Fail,
    Unknown,
    NotApplicable,
}

impl CheckStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            CheckStatus::Pass => "pass",
            CheckStatus::Fail => "fail",
            CheckStatus::Unknown => "unknown",
            CheckStatus::NotApplicable => "not_applicable",
        }
    }

    pub fn blocks(self) -> bool {
        matches!(self, CheckStatus::Fail | CheckStatus::Unknown)
    }
}

impl From<ValidityStatus> for CheckStatus {
    fn from(status: ValidityStatus) -> CheckStatus {
        match status {
            ValidityStatus::Valid => CheckStatus::Pass,
            ValidityStatus::Invalidated => CheckStatus::Fail,
            ValidityStatus::Unknown => CheckStatus::Unknown,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckKind {
    Declaration,
    Approval,
    Input,
    ParkPin,
    Claim,
    Decision,
}

impl CheckKind {
    pub fn as_str(self) -> &'static str {
        match self {
            CheckKind::Declaration => "declaration",
            CheckKind::Approval => "approval",
            CheckKind::Input => "input",
            CheckKind::ParkPin => "park_pin",
            CheckKind::Claim => "claim",
            CheckKind::Decision => "decision",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct CheckRow {
    pub check: CheckKind,
    pub status: CheckStatus,
    /// A stable code; `detail` is the same fact for a person.
    pub reason: &'static str,
    pub detail: String,
    #[serde(flatten)]
    pub observed: Observed,
}

impl CheckRow {
    pub(super) fn new(
        check: CheckKind,
        status: CheckStatus,
        reason: &'static str,
        detail: impl Into<String>,
        observed: Observed,
    ) -> CheckRow {
        CheckRow {
            check,
            status,
            reason,
            detail: detail.into(),
            observed,
        }
    }

    /// The alternative whose choice makes this row count; `None` when it always does.
    pub fn alternative(&self) -> Option<&str> {
        match &self.observed {
            Observed::Input { alternative, .. } => alternative.as_deref(),
            _ => None,
        }
    }

    /// `input: paths_changed (tables: main @ 5b5be749 -> 9aa1c2d3 ...)`.
    pub fn describe(&self) -> String {
        format!("{}: {} ({})", self.check.as_str(), self.reason, self.detail)
    }
}

/// What a row looked at, beside its verdict.
#[derive(Debug, Clone, Serialize)]
#[serde(untagged)]
pub enum Observed {
    Nothing {},
    Declaration {
        name: String,
        sha256: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        observed_sha256: Option<String>,
    },
    Input {
        name: String,
        when: When,
        /// Set when the input belongs to an alternative, so it counts only once chosen.
        #[serde(skip_serializing_if = "Option::is_none")]
        alternative: Option<String>,
        observed: ValidityCheck,
    },
    Pin {
        observed: ValidityCheck,
    },
    Approval(approvals::ApprovalFacts),
    Claim {
        holder: ClaimInfo,
    },
    Decision {
        decision: String,
        kind: DecisionKind,
        text: String,
    },
}

/// The bound declaration, by the attachment that holds it.
#[derive(Debug, Clone, Serialize)]
pub struct Bound {
    pub name: String,
    pub sha256: String,
    pub path: String,
    pub bound_at: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// A declared check that tasks does not judge.
#[derive(Debug, Clone, Serialize)]
pub struct NotAnswered {
    pub check: CheckKind,
    pub name: String,
    pub when: When,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alternative: Option<String>,
    /// Always `command`: tasks never runs a job's commands.
    pub reason: &'static str,
}

/// Everything tasks says about one task's readiness.
#[derive(Debug, Clone, Serialize)]
pub struct Readiness {
    /// Absent on an undeclared task.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub declaration: Option<Bound>,
    /// The parsed declaration with its defaults filled in; absent unless its row passes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub job: Option<Declaration>,
    pub rows: Vec<CheckRow>,
    pub not_answered: Vec<NotAnswered>,
}

/// One task and what this host knows about it.
pub struct Subject<'a> {
    pub project: &'a Project,
    pub registry: &'a Registry,
    pub host: &'a str,
    pub task: &'a Task,
    pub park: Option<&'a Park>,
    pub validity: Option<&'a ParkValidity>,
    pub claim: Option<&'a (Claim, Liveness)>,
}

/// Every row for `subject`, in the order the checks are declared.
pub fn readiness(subject: &Subject<'_>, cache: &mut PinCache) -> Readiness {
    let (bound, sha256, job, row) = declaration_row(subject);
    let mut rows = vec![row];
    rows.extend(match &job {
        Some(job) => declared_rows(subject, job, &sha256, cache),
        None => undeclared_rows(subject, &sha256),
    });
    rows.extend(park_pin_rows(subject));
    rows.push(claim_row(subject.claim));
    rows.extend(decision_rows(subject.task));
    Readiness {
        declaration: bound,
        not_answered: job.as_ref().map(not_answered).unwrap_or_default(),
        job,
        rows,
    }
}

type DeclarationRead = (Option<Bound>, String, Option<Declaration>, CheckRow);

fn declaration_row(subject: &Subject<'_>) -> DeclarationRead {
    let Some(binding) = binding::of(subject.task) else {
        let row = CheckRow::new(
            CheckKind::Declaration,
            CheckStatus::Fail,
            "undeclared",
            format!(
                "no declaration is bound; park {} with --reason quiet --declaration <file>",
                subject.task.id
            ),
            Observed::Nothing {},
        );
        return (None, String::new(), None, row);
    };
    let mut bound = Bound {
        name: binding.name.clone(),
        sha256: binding.sha256.clone(),
        path: binding::path(subject.project, subject.task, &binding)
            .display()
            .to_string(),
        bound_at: binding.at.clone(),
        warnings: Vec::new(),
    };
    let row = |status, reason, detail: String, observed: Option<String>| {
        CheckRow::new(
            CheckKind::Declaration,
            status,
            reason,
            detail,
            Observed::Declaration {
                name: binding.name.clone(),
                sha256: binding.sha256.clone(),
                observed_sha256: observed,
            },
        )
    };
    let (job, row) = match binding::stored(subject.project, subject.task, &binding) {
        Stored::Missing(detail) => (
            None,
            row(CheckStatus::Fail, "attachment_missing", detail, None),
        ),
        Stored::Unreadable(detail) => (
            None,
            row(CheckStatus::Unknown, "attachment_unreadable", detail, None),
        ),
        Stored::Read(bytes) => {
            let observed = binding::digest(&bytes);
            if observed != binding.sha256 {
                let detail = format!("{} no longer has the bound digest", binding.name);
                (
                    None,
                    row(CheckStatus::Fail, "hash_changed", detail, Some(observed)),
                )
            } else {
                match read_job(subject, &bytes) {
                    Ok(parsed) => {
                        bound.warnings = parsed.warnings;
                        let detail = format!("{} is bound and valid", binding.name);
                        (
                            Some(parsed.declaration),
                            row(CheckStatus::Pass, "bound", detail, None),
                        )
                    }
                    Err((reason, detail)) => (None, row(CheckStatus::Fail, reason, detail, None)),
                }
            }
        }
    };
    (Some(bound), binding.sha256.clone(), job, row)
}

fn read_job(
    subject: &Subject<'_>,
    bytes: &[u8],
) -> Result<declaration::Parsed, (&'static str, String)> {
    let text = std::str::from_utf8(bytes).map_err(|error| ("invalid", error.to_string()))?;
    let parsed = declaration::parse(text).map_err(|problems| ("invalid", problems.join("; ")))?;
    if binding::names_task(&parsed.declaration, subject.registry, subject.task) {
        Ok(parsed)
    } else {
        Err((
            "other_task",
            format!("the declaration is for {}", parsed.declaration.task),
        ))
    }
}

/// The rows a readable declaration adds: its inputs, and the task's approvals judged
/// against its digest and citations.
pub fn declared_rows(
    subject: &Subject<'_>,
    job: &Declaration,
    sha256: &str,
    cache: &mut PinCache,
) -> Vec<CheckRow> {
    let mut rows = approvals::rows(subject, Some(job), sha256);
    let base = Path::new(&job.cwd);
    let mut inputs: Vec<CheckRow> = Vec::new();
    let owned = job.input.iter().map(|input| (None, input));
    let alternative = job.alternative.iter().flat_map(|alternative| {
        alternative
            .input
            .iter()
            .map(move |input| (Some(alternative.name.clone()), input))
    });
    for (alternative, input) in owned.chain(alternative) {
        inputs.extend(input_row(subject, input, alternative, base, cache));
    }
    if inputs.is_empty() {
        inputs.push(CheckRow::new(
            CheckKind::Input,
            CheckStatus::NotApplicable,
            "none_declared",
            "the declaration has no pin or file input",
            Observed::Nothing {},
        ));
    }
    rows.extend(inputs);
    rows
}

/// Without a readable declaration its inputs are unknown, not absent.
fn undeclared_rows(subject: &Subject<'_>, sha256: &str) -> Vec<CheckRow> {
    let mut rows = approvals::rows(subject, None, sha256);
    rows.push(CheckRow::new(
        CheckKind::Input,
        CheckStatus::Unknown,
        "no_declaration",
        "inputs are unknown until a valid declaration is bound",
        Observed::Nothing {},
    ));
    rows
}

fn input_row(
    subject: &Subject<'_>,
    input: &Input,
    alternative: Option<String>,
    base: &Path,
    cache: &mut PinCache,
) -> Option<CheckRow> {
    let observed = match (&input.pin, &input.file, &input.sha256) {
        (Some(pin), _, _) => {
            cache.check_declared_pin(&subject.task.id, pin, base, subject.registry, subject.host)
        }
        (None, Some(file), Some(sha256)) => crate::pin::check_file(base, file, sha256),
        _ => return None,
    };
    Some(CheckRow::new(
        CheckKind::Input,
        observed.status().into(),
        observed.reason().unwrap_or("valid"),
        format!("{}: {}", input.name, observed.describe()),
        Observed::Input {
            name: input.name.clone(),
            when: input.when,
            alternative,
            observed,
        },
    ))
}

fn not_answered(job: &Declaration) -> Vec<NotAnswered> {
    let own = job.input.iter().map(|input| (None, input));
    let alternative = job.alternative.iter().flat_map(|alternative| {
        alternative
            .input
            .iter()
            .map(move |input| (Some(alternative.name.clone()), input))
    });
    own.chain(alternative)
        .filter(|(_, input)| input.command.is_some())
        .map(|(alternative, input)| NotAnswered {
            check: CheckKind::Input,
            name: input.name.clone(),
            when: input.when,
            alternative,
            reason: "command",
        })
        .collect()
}

/// The park's own `--pin`s, which `tasks start` also refuses on.
fn park_pin_rows(subject: &Subject<'_>) -> Vec<CheckRow> {
    let absent = |reason, detail: &str| {
        vec![CheckRow::new(
            CheckKind::ParkPin,
            CheckStatus::NotApplicable,
            reason,
            detail,
            Observed::Nothing {},
        )]
    };
    if subject.park.is_none() {
        return absent("not_parked", "the task has no park on this host");
    }
    let Some(validity) = subject.validity else {
        return absent("none_declared", "the park has no --pin");
    };
    validity
        .checks
        .iter()
        .map(|check| {
            CheckRow::new(
                CheckKind::ParkPin,
                check.status().into(),
                check.reason().unwrap_or("valid"),
                check.describe(),
                Observed::Pin {
                    observed: check.clone(),
                },
            )
        })
        .collect()
}

/// Who holds the task, as this host's claim store sees it. The caller compares the holder:
/// tasks does not know which window is asking.
fn claim_row(claim: Option<&(Claim, Liveness)>) -> CheckRow {
    let Some((claim, live)) = claim else {
        return CheckRow::new(
            CheckKind::Claim,
            CheckStatus::Pass,
            "free",
            "no session holds the task",
            Observed::Nothing {},
        );
    };
    let (status, reason, detail) = match live {
        Liveness::Live => (
            CheckStatus::Fail,
            "held",
            format!("held by session {}", claim.session),
        ),
        Liveness::Unverifiable(why) => (
            CheckStatus::Unknown,
            "unverifiable",
            format!("held by session {}, unverified: {why}", claim.session),
        ),
        Liveness::Stale(why) => (
            CheckStatus::Pass,
            "stale",
            format!("session {} is gone: {why}", claim.session),
        ),
    };
    CheckRow::new(
        CheckKind::Claim,
        status,
        reason,
        detail,
        Observed::Claim {
            holder: ClaimInfo::of(claim, live),
        },
    )
}

/// Text from elsewhere, as a row's `detail` takes it: a list prints each on one line.
pub(super) fn on_one_line(said: &str) -> String {
    let lines = said.lines().map(str::trim).filter(|line| !line.is_empty());
    lines.collect::<Vec<_>>().join("; ")
}

/// Open named decisions. A suggestion waits on no one, so it does not block.
fn decision_rows(task: &Task) -> Vec<CheckRow> {
    let open = crate::decisions::actionable_open_decisions(task);
    if open.is_empty() {
        return vec![CheckRow::new(
            CheckKind::Decision,
            CheckStatus::Pass,
            "none_open",
            "no named decision is open",
            Observed::Nothing {},
        )];
    }
    open.into_iter()
        .map(|(entry, data): (&Entry, _)| {
            let (status, reason) = match data.kind {
                DecisionKind::Suggestion => (CheckStatus::Pass, "open_suggestion"),
                DecisionKind::Drop | DecisionKind::Question | DecisionKind::Approval => {
                    (CheckStatus::Fail, "open")
                }
            };
            CheckRow::new(
                CheckKind::Decision,
                status,
                reason,
                format!(
                    "{} {}: {}",
                    data.kind.as_str(),
                    entry.id,
                    on_one_line(&data.text)
                ),
                Observed::Decision {
                    decision: entry.id.clone(),
                    kind: data.kind,
                    text: data.text.clone(),
                },
            )
        })
        .collect()
}
