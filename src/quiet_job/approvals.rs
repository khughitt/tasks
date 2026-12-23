//! The approval rows: whether each approval decision on the task backs the bound
//! declaration. A direct approval pins the declaration's own digest, matched here and
//! never written into the file; a carried one pins another document the declaration cites.

use super::checks::{CheckKind, CheckRow, CheckStatus, Observed, Subject};
use super::declaration::{Approval, Declaration, PinSubject};
use crate::decisions::find_resolution;
use crate::entries::{
    CommitPinSubject, DecisionKind, DigestPinSubject, ResolutionOutcome, Subject as Pinned,
};
use crate::pin::file_sha256;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalState {
    Open,
    Accepted,
    Declined,
    Withdrawn,
}

#[derive(Debug, Clone, Serialize)]
pub struct ApprovalFacts {
    pub decision: String,
    /// Absent when the declaration cites a decision this task does not have.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<ApprovalState>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subject: Option<Pinned>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub answered_at: Option<String>,
    /// It pins the bound declaration's digest.
    pub direct: bool,
    /// The declaration names it in `approval[]`.
    pub cited: bool,
}

type Verdict = (CheckStatus, &'static str, String);

/// One row per approval decision on the task, then one per citation that names none.
pub(super) fn rows(
    subject: &Subject<'_>,
    job: Option<&Declaration>,
    sha256: &str,
) -> Vec<CheckRow> {
    let cited: &[Approval] = job.map_or(&[], |job| &job.approval);
    let approvals: Vec<_> = subject
        .task
        .entries
        .iter()
        .filter_map(|entry| {
            entry
                .as_decision()
                .filter(|data| data.kind == DecisionKind::Approval)
                .map(|data| (entry, data))
        })
        .collect();
    let mut rows = Vec::new();
    for (entry, data) in &approvals {
        let resolution = find_resolution(subject.task, &entry.id);
        let state = match resolution.map(|(_, resolution)| resolution.outcome) {
            None => ApprovalState::Open,
            Some(ResolutionOutcome::Accept) => ApprovalState::Accepted,
            Some(ResolutionOutcome::Decline) => ApprovalState::Declined,
            Some(ResolutionOutcome::Withdraw | ResolutionOutcome::Reply) => {
                ApprovalState::Withdrawn
            }
        };
        let direct = matches!(&entry.subject, Pinned::DigestPin(pin) if pin.sha256 == sha256);
        let citation = cited.iter().find(|cited| cited.decision == entry.id);
        let (status, reason, detail) = match state {
            ApprovalState::Open => (
                CheckStatus::Unknown,
                "unanswered",
                "the approval is still open".to_string(),
            ),
            ApprovalState::Accepted => accepted(subject, job, &entry.subject, direct, citation),
            ApprovalState::Declined | ApprovalState::Withdrawn => {
                refused(state, &entry.subject, direct, citation, cited)
            }
        };
        rows.push(CheckRow::new(
            CheckKind::Approval,
            status,
            reason,
            format!("{}: {detail}", entry.id),
            Observed::Approval(ApprovalFacts {
                decision: entry.id.clone(),
                state: Some(state),
                subject: Some(entry.subject.clone()),
                text: Some(data.text.clone()),
                answer: resolution.map(|(_, resolution)| resolution.text.clone()),
                answered_at: resolution.map(|(entry, _)| entry.at.clone()),
                direct,
                cited: citation.is_some(),
            }),
        ));
    }
    for citation in cited {
        if !approvals
            .iter()
            .any(|(entry, _)| entry.id == citation.decision)
        {
            rows.push(CheckRow::new(
                CheckKind::Approval,
                CheckStatus::Fail,
                "not_found",
                format!(
                    "{}: the declaration cites it, but {} has no such approval",
                    citation.decision, subject.task.id
                ),
                Observed::Approval(ApprovalFacts {
                    decision: citation.decision.clone(),
                    state: None,
                    subject: None,
                    text: None,
                    answer: None,
                    answered_at: None,
                    direct: false,
                    cited: true,
                }),
            ));
        }
    }
    if rows.is_empty() {
        rows.push(CheckRow::new(
            CheckKind::Approval,
            CheckStatus::NotApplicable,
            "none",
            "the task has no approval decision",
            Observed::Nothing {},
        ));
    }
    rows
}

fn accepted(
    subject: &Subject<'_>,
    job: Option<&Declaration>,
    pinned: &Pinned,
    direct: bool,
    citation: Option<&Approval>,
) -> Verdict {
    if direct {
        return (
            CheckStatus::Pass,
            "direct",
            "it approves the bound declaration".into(),
        );
    }
    let Some(job) = job else {
        return (
            CheckStatus::Unknown,
            "no_declaration",
            "whether it backs the job is unknown until a valid declaration is bound".into(),
        );
    };
    let Some(citation) = citation else {
        return (
            CheckStatus::Fail,
            "uncited",
            "it approves another document and the declaration does not cite it".into(),
        );
    };
    if !citation.subject.matches(pinned) {
        return (
            CheckStatus::Fail,
            "subject_mismatch",
            "the declaration cites another subject than the decision pinned".into(),
        );
    }
    let cwd = Path::new(&job.cwd);
    match &citation.subject {
        PinSubject::Commit(pin) => commit_subject(subject, cwd, pin),
        PinSubject::Digest(pin) => digest_subject(subject, cwd, pin),
    }
}

/// A declined or withdrawn approval gives no authority. It keeps the job out only when the
/// declaration rests on it: it is cited, or it declined the declaration or a cited document.
fn refused(
    state: ApprovalState,
    pinned: &Pinned,
    direct: bool,
    citation: Option<&Approval>,
    cited: &[Approval],
) -> Verdict {
    if citation.is_some() {
        return (
            CheckStatus::Fail,
            "cited_not_accepted",
            "the declaration cites it, but it was not accepted".into(),
        );
    }
    if state == ApprovalState::Declined {
        if direct {
            return (
                CheckStatus::Fail,
                "declined",
                "the bound declaration was declined".into(),
            );
        }
        if cited.iter().any(|cited| cited.subject.matches(pinned)) {
            return (
                CheckStatus::Fail,
                "declined",
                "it declined a document the declaration cites".into(),
            );
        }
        return (
            CheckStatus::NotApplicable,
            "declined_other",
            "it declined a document this declaration does not rest on".into(),
        );
    }
    (
        CheckStatus::NotApplicable,
        "withdrawn",
        "it was withdrawn, so it gives no authority".into(),
    )
}

/// What the places a subject could live said, best first: one unchanged copy is enough,
/// and a subject found nowhere is unknown rather than changed.
fn judge(shown: &str, found: Vec<bool>) -> Verdict {
    if found.contains(&true) {
        (
            CheckStatus::Pass,
            "carried",
            format!("cited, and {shown} is unchanged"),
        )
    } else if found.is_empty() {
        (
            CheckStatus::Unknown,
            "subject_unreadable",
            format!("{shown} could not be read here to compare"),
        )
    } else {
        (
            CheckStatus::Fail,
            "subject_changed",
            format!("{shown} is not what was approved"),
        )
    }
}

fn digest_subject(subject: &Subject<'_>, cwd: &Path, pin: &DigestPinSubject) -> Verdict {
    let roots = [
        subject.project.records.clone(),
        subject.project.checkout.clone(),
        cwd.to_path_buf(),
    ];
    let found = roots
        .iter()
        .filter_map(|root| file_sha256(&root.join(&pin.path)).ok())
        .map(|sha256| sha256 == pin.sha256)
        .collect();
    judge(&pin.path, found)
}

fn commit_subject(subject: &Subject<'_>, cwd: &Path, pin: &CommitPinSubject) -> Verdict {
    let found = repositories(subject, cwd, &pin.repo)
        .iter()
        .filter_map(|root| {
            let top = toplevel(root)?;
            let object = format!("{}:{}", pin.commit, pin.path);
            let blob = crate::git::at(&top)
                .args(["cat-file", "blob", &object])
                .output()
                .ok()
                .filter(|output| output.status.success())?;
            let approved = format!("{:x}", Sha256::digest(&blob.stdout));
            Some(file_sha256(&top.join(&pin.path)).is_ok_and(|now| now == approved))
        })
        .collect();
    judge(&format!("{}:{}", pin.repo, pin.path), found)
}

/// The checkouts a pin's free-text repository label can mean here: `records`, `code`, an
/// absolute path, or a registered `<prefix>`, `<prefix>:records` or `<prefix>:code`. Any
/// other label names none, which reads as unknown.
fn repositories(subject: &Subject<'_>, cwd: &Path, label: &str) -> Vec<PathBuf> {
    let project = subject.project;
    match label {
        "records" => return vec![project.records.clone()],
        "code" => return vec![project.checkout.clone(), cwd.to_path_buf()],
        _ if label.starts_with('/') => return vec![label.into()],
        _ => {}
    }
    let (prefix, side) = match label.split_once(':') {
        Some((prefix, side)) => (prefix, Some(side)),
        None => (label, None),
    };
    let canonical = subject.registry.canonical_prefix(prefix);
    let named = if canonical == project.prefix {
        Some(project.clone())
    } else {
        crate::scope::open_registered(subject.registry, canonical, crate::scope::Origin::Prefix)
            .ok()
    };
    let Some(named) = named else {
        return Vec::new();
    };
    // The job's own directory can be a worktree of its project, ahead of the checkout.
    let mut code = vec![named.checkout.clone()];
    if canonical == project.prefix {
        code.push(cwd.to_path_buf());
    }
    match side {
        Some("records") => vec![named.records],
        Some("code") => code,
        Some(_) => Vec::new(),
        None => {
            code.push(named.records);
            code
        }
    }
}

fn toplevel(dir: &Path) -> Option<PathBuf> {
    let output = crate::git::at(dir)
        .args(["rev-parse", "--show-toplevel"])
        .output()
        .ok()
        .filter(|output| output.status.success())?;
    let text = String::from_utf8(output.stdout).ok()?;
    Some(PathBuf::from(text.trim_end_matches('\n')))
}
