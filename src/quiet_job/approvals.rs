//! The approval rows: whether each approval decision on the task backs the bound
//! declaration. A direct approval pins the declaration's own digest, matched here and
//! never written into the file; a carried one pins another document the declaration cites.

use super::checks::{CheckKind, CheckRow, CheckStatus, Observed, Subject};
use super::declaration::{Approval, Declaration, PinSubject};
use crate::decisions::find_resolution;
use crate::entries::{
    CommitPinSubject, DecisionKind, DigestPinSubject, Entry, ResolutionOutcome, Subject as Pinned,
};
use crate::model::Task;
use crate::pin::file_sha256;
use crate::repo::Project;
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
    /// The later approval of the same document that counts instead.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub superseded_by: Option<String>,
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
    let mut judged = Vec::new();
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
        judged.push(Judged {
            verdict: (status, reason, detail),
            accepted_at: (state == ApprovalState::Accepted)
                .then(|| resolution.and_then(|(entry, _)| ledger_order(subject.task, entry)))
                .flatten(),
            facts: ApprovalFacts {
                decision: entry.id.clone(),
                state: Some(state),
                subject: Some(entry.subject.clone()),
                text: Some(data.text.clone()),
                answer: resolution.map(|(_, resolution)| resolution.text.clone()),
                answered_at: resolution.map(|(entry, _)| entry.at.clone()),
                direct,
                cited: citation.is_some(),
                superseded_by: None,
            },
        });
    }
    supersede(&mut judged);
    let mut rows: Vec<CheckRow> = judged
        .into_iter()
        .map(|judged| {
            let (status, reason, detail) = judged.verdict;
            CheckRow::new(
                CheckKind::Approval,
                status,
                reason,
                format!("{}: {detail}", judged.facts.decision),
                Observed::Approval(judged.facts),
            )
        })
        .collect();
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
                    superseded_by: None,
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

struct Judged<'a> {
    verdict: Verdict,
    /// When it was accepted, in ledger order; `None` unless it was.
    accepted_at: Option<(&'a str, usize)>,
    facts: ApprovalFacts,
}

/// Timestamps have whole seconds, so the entry's place breaks a tie.
fn ledger_order<'a>(task: &Task, entry: &'a Entry) -> Option<(&'a str, usize)> {
    let index = task.entries.iter().position(|other| other.id == entry.id)?;
    Some((entry.at.as_str(), index))
}

/// An accepted approval that no longer holds stops counting once a later accepted approval
/// of the same document does hold: the newer acceptance is the user's newer word.
fn supersede(judged: &mut [Judged<'_>]) {
    let valid: Vec<_> = judged
        .iter()
        .filter(|judged| judged.verdict.0 == CheckStatus::Pass)
        .filter_map(|judged| {
            let document = document(judged.facts.subject.as_ref()?)?;
            Some((judged.accepted_at?, document, judged.facts.decision.clone()))
        })
        .collect();
    for earlier in judged.iter_mut().filter(|judged| judged.verdict.0.blocks()) {
        let Some(accepted_at) = earlier.accepted_at else {
            continue;
        };
        let own = earlier.facts.subject.as_ref().and_then(document);
        let later = valid
            .iter()
            .find(|(at, document, _)| *at > accepted_at && Some(document) == own.as_ref());
        if let Some((_, _, decision)) = later {
            earlier.verdict = (
                CheckStatus::NotApplicable,
                "superseded",
                format!("{decision} approved this document later"),
            );
            earlier.facts.superseded_by = Some(decision.clone());
        }
    }
}

/// What a pin is a revision of: its repository label, if it has one, and its path. Every
/// revision of a bound declaration is one document, though its name carries its digest.
fn document(pinned: &Pinned) -> Option<(Option<String>, String)> {
    let (repo, path) = match pinned {
        Pinned::CommitPin(pin) => (Some(pin.repo.clone()), &pin.path),
        Pinned::DigestPin(pin) => (None, &pin.path),
        _ => return None,
    };
    let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
    let name = if super::binding::is_declaration_name(name) {
        "quiet-job"
    } else {
        name
    };
    Some((repo, format!("{dir}/{name}")))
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
        if cited.iter().any(|cited| cited.subject.same_content(pinned)) {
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

/// One place a subject is kept: directories that can hold its current copy, the first that
/// has the file deciding, so a job's own directory comes ahead of its project's checkout.
type Place = Vec<PathBuf>;

/// What each place that has the document said. All must agree, since a job reads one copy
/// and nothing here says which; a document found nowhere is unknown rather than changed.
fn judge(shown: &str, found: Vec<bool>) -> Verdict {
    if found.is_empty() {
        (
            CheckStatus::Unknown,
            "subject_unreadable",
            format!("{shown} could not be read here to compare"),
        )
    } else if found.contains(&false) {
        (
            CheckStatus::Fail,
            "subject_changed",
            format!("{shown} is not what was approved"),
        )
    } else {
        (
            CheckStatus::Pass,
            "carried",
            format!("cited, and {shown} is unchanged"),
        )
    }
}

fn own_places(project: &Project, cwd: &Path) -> Vec<Place> {
    let mut places = vec![vec![cwd.to_path_buf(), project.checkout.clone()]];
    // Records in the tree are the checkout's own copy, already behind the job's.
    if project.records != project.checkout {
        places.push(vec![project.records.clone()]);
    }
    places
}

/// A digest pin's path is relative to a project directory or to its repository's top.
fn digest_subject(subject: &Subject<'_>, cwd: &Path, pin: &DigestPinSubject) -> Verdict {
    let found = own_places(subject.project, cwd)
        .iter()
        .filter_map(|place| {
            place
                .iter()
                .flat_map(|dir| [Some(dir.clone()), toplevel(dir)])
                .flatten()
                .find_map(|dir| file_sha256(&dir.join(&pin.path)).ok())
        })
        .map(|sha256| sha256 == pin.sha256)
        .collect();
    judge(&pin.path, found)
}

/// A commit pin's path is relative to its repository's top. The commit identifies that
/// repository, so its free-text label only adds places to look.
fn commit_subject(subject: &Subject<'_>, cwd: &Path, pin: &CommitPinSubject) -> Verdict {
    let mut places = own_places(subject.project, cwd);
    places.extend(labelled_places(subject, &pin.repo));
    let object = format!("{}:{}", pin.commit, pin.path);
    let found = places
        .iter()
        .filter_map(|place| {
            place.iter().find_map(|dir| {
                let top = toplevel(dir)?;
                let blob = crate::git::at(&top)
                    .args(["cat-file", "blob", &object])
                    .output()
                    .ok()
                    .filter(|output| output.status.success())?;
                let now = file_sha256(&top.join(&pin.path)).ok()?;
                Some(now == format!("{:x}", Sha256::digest(&blob.stdout)))
            })
        })
        .collect();
    judge(&format!("{}:{}", pin.repo, pin.path), found)
}

/// Another repository a label names: an absolute path, or a registered `<prefix>` with an
/// optional `:code` or `:records`.
fn labelled_places(subject: &Subject<'_>, label: &str) -> Vec<Place> {
    if label.starts_with('/') {
        return vec![vec![label.into()]];
    }
    let prefix = label.split_once(':').map_or(label, |(prefix, _)| prefix);
    let canonical = subject.registry.canonical_prefix(prefix);
    if canonical == subject.project.prefix {
        return Vec::new();
    }
    crate::scope::open_registered(subject.registry, canonical, crate::scope::Origin::Prefix)
        .map(|named| vec![vec![named.checkout], vec![named.records]])
        .unwrap_or_default()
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
