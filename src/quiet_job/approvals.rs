//! The approval rows: whether each approval decision on the task backs the bound
//! declaration. A direct approval pins the declaration's own digest, matched here and
//! never written into the file; a carried one pins another document the declaration cites.

use super::checks::{CheckKind, CheckRow, CheckStatus, Observed, Subject};
use super::declaration::{Approval, Declaration, PinSubject};
use super::documents::{Digests, Documents};
use crate::decisions::find_resolution;
use crate::entries::{CommitPinSubject, DecisionKind, Entry, ResolutionOutcome, Subject as Pinned};
use crate::model::Task;
use serde::Serialize;
use std::path::Path;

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

/// An uncited decline, until it is known which citations still count.
const UNJUDGED: Verdict = (CheckStatus::Unknown, "subject_unreadable", String::new());

/// One row per approval decision on the task, then one per citation that names none.
pub(super) fn rows(
    subject: &Subject<'_>,
    job: Option<&Declaration>,
    sha256: &str,
) -> Vec<CheckRow> {
    let cited: &[Approval] = job.map_or(&[], |job| &job.approval);
    let documents = job.map(|job| Documents {
        project: subject.project,
        registry: subject.registry,
        cwd: Path::new(&job.cwd),
    });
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
            ApprovalState::Accepted => {
                accepted(documents.as_ref(), &entry.subject, direct, citation)
            }
            ApprovalState::Declined | ApprovalState::Withdrawn if citation.is_some() => (
                CheckStatus::Fail,
                "cited_not_accepted",
                "the declaration cites it, but it was not accepted".into(),
            ),
            ApprovalState::Declined => UNJUDGED,
            ApprovalState::Withdrawn => (
                CheckStatus::NotApplicable,
                "withdrawn",
                "it was withdrawn, so it gives no authority".into(),
            ),
        };
        judged.push(Judged {
            verdict: (status, reason, detail),
            answered: resolution.and_then(|(entry, _)| ledger_order(subject.task, entry)),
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
    let superseded: Vec<String> = judged
        .iter()
        .filter(|judged| judged.facts.superseded_by.is_some())
        .map(|judged| judged.facts.decision.clone())
        .collect();
    for judged in &mut judged {
        if let (Some(ApprovalState::Declined), false, Some(pinned)) = (
            judged.facts.state,
            judged.facts.cited,
            &judged.facts.subject,
        ) {
            judged.verdict = declined(documents.as_ref(), pinned, sha256, cited, &superseded);
        }
    }
    settle_unread_declines(&mut judged);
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
    /// When it was answered, in ledger order.
    answered: Option<(&'a str, usize)>,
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
            Some((judged.answered?, document, judged.facts.decision.clone()))
        })
        .collect();
    let blocking = |judged: &&mut Judged<'_>| {
        judged.facts.state == Some(ApprovalState::Accepted) && judged.verdict.0.blocks()
    };
    for earlier in judged.iter_mut().filter(blocking) {
        let own = earlier.facts.subject.as_ref().and_then(document);
        let later = valid.iter().find(|(at, document, _)| {
            Some(*at) > earlier.answered && Some(document) == own.as_ref()
        });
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

/// A decline whose bytes cannot be read may be of what the job rests on. It stops counting
/// once an approval that does hold, of the same document or of the whole declaration, is
/// accepted after it: that is the user's newer word on it.
fn settle_unread_declines(judged: &mut [Judged<'_>]) {
    let valid: Vec<_> = judged
        .iter()
        .filter(|judged| judged.verdict.0 == CheckStatus::Pass)
        .filter_map(|judged| {
            let document = document(judged.facts.subject.as_ref()?)?;
            let facts = &judged.facts;
            Some((
                judged.answered?,
                facts.direct,
                document,
                facts.decision.clone(),
            ))
        })
        .collect();
    let unread = |judged: &&mut Judged<'_>| {
        judged.facts.state == Some(ApprovalState::Declined)
            && judged.verdict.0 == CheckStatus::Unknown
    };
    for decline in judged.iter_mut().filter(unread) {
        let own = decline.facts.subject.as_ref().and_then(document);
        let later = valid.iter().find(|(at, direct, document, _)| {
            Some(*at) > decline.answered && (*direct || Some(document) == own.as_ref())
        });
        if let Some((_, _, _, decision)) = later {
            decline.verdict = (
                CheckStatus::NotApplicable,
                "declined_other",
                format!(
                    "whether it declined what the job rests on cannot be told here; {decision} was accepted later"
                ),
            );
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
    documents: Option<&Documents<'_>>,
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
    let Some(documents) = documents else {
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
    let shown = match &citation.subject {
        PinSubject::Commit(pin) => format!("{}:{}", pin.repo, pin.path),
        PinSubject::Digest(pin) => pin.path.clone(),
    };
    let copy = match documents.copy(&citation.subject) {
        Ok(copy) => copy,
        Err(why) => {
            return (
                CheckStatus::Unknown,
                "subject_unreadable",
                format!("{shown} could not be read here to compare: {why}"),
            );
        }
    };
    let from = documents
        .elsewhere(&copy)
        .map(|base| format!(", read from {}", base.display()))
        .unwrap_or_default();
    if copy.unchanged {
        (
            CheckStatus::Pass,
            "carried",
            format!("cited, and {shown} is unchanged{from}"),
        )
    } else {
        (
            CheckStatus::Fail,
            "subject_changed",
            format!("{shown} is not what was approved{from}"),
        )
    }
}

/// A decline keeps the job out only when the job rests on what it declined: the bound
/// declaration or a cited document, known by its bytes whichever form pins it. It is
/// unknown when those bytes may be the same. A citation that no longer counts, because a
/// later approval superseded it, leaves nothing unknown.
fn declined(
    documents: Option<&Documents<'_>>,
    pinned: &Pinned,
    sha256: &str,
    cited: &[Approval],
    superseded: &[String],
) -> Verdict {
    let digests =
        |pin: &CommitPinSubject| documents.map_or_else(Digests::default, |here| here.digests(pin));
    let content = match pinned {
        Pinned::DigestPin(pin) => Digests::of(&pin.sha256),
        Pinned::CommitPin(pin) => digests(pin),
        _ if documents.is_some() => Digests::unread("it names no file"),
        _ => Digests::default(),
    };
    let declaration = Digests::of(sha256);
    if content.is(&declaration) {
        return (
            CheckStatus::Fail,
            "declined",
            "the bound declaration was declined".into(),
        );
    }
    let mut unsure = content.may_be(&declaration);
    for citation in cited {
        let (same, may_be) = match (&citation.subject, pinned) {
            (PinSubject::Commit(mine), Pinned::CommitPin(theirs))
                if mine.commit == theirs.commit && mine.path == theirs.path =>
            {
                (true, None)
            }
            (PinSubject::Commit(mine), _) => {
                let mine = digests(mine);
                (content.is(&mine), content.may_be(&mine))
            }
            (PinSubject::Digest(mine), _) => {
                let moved = match (documents, pinned) {
                    (Some(here), Pinned::CommitPin(theirs)) => {
                        here.is_moved(mine, theirs, &content)
                    }
                    _ => Ok(false),
                };
                let mine = Digests::of(&mine.sha256);
                (
                    content.is(&mine) || moved == Ok(true),
                    content.may_be(&mine).or(moved.err()),
                )
            }
        };
        if same {
            return (
                CheckStatus::Fail,
                "declined",
                "it declined a document the declaration cites".into(),
            );
        }
        if !superseded.contains(&citation.decision) {
            unsure = unsure.or(may_be);
        }
    }
    match unsure {
        Some(why) => (
            CheckStatus::Unknown,
            "subject_unreadable",
            format!("whether it declined what the job rests on cannot be told here: {why}"),
        ),
        None => (
            CheckStatus::NotApplicable,
            "declined_other",
            "it declined a document this declaration does not rest on".into(),
        ),
    }
}
