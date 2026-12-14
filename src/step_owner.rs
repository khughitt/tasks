//! Step owner notes: a task in the project holding a plan declares which task delivered
//! one of the plan's `Task N:` headings when that task cannot link the step itself (it
//! lives in another project, or already holds another step). `check` counts an effective
//! declaration whose owner resolves as coverage for the heading.
//!
//! Notes are append-only, so the effective declaration for a heading on one task is that
//! task's latest; `step owner: none <heading>` retracts the earlier ones on the same task.

use std::collections::BTreeMap;

use crate::model::{Task, TaskId};

/// Storage trims trailing spaces, so a note is a declaration whenever it starts here.
pub const PREFIX: &str = "step owner:";

/// What a well-formed declaration says about its heading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Owner {
    Task(TaskId),
    Retracted,
}

/// A well-formed declaration: the owner and the exact heading it covers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Declaration {
    pub owner: Owner,
    pub heading: String,
}

/// `None` when `text` is not a declaration; otherwise the declaration or why it is malformed.
pub fn parse(text: &str) -> Option<Result<Declaration, String>> {
    let rest = text.strip_prefix(PREFIX)?;
    Some(parse_rest(rest))
}

fn parse_rest(rest: &str) -> Result<Declaration, String> {
    let rest = rest
        .strip_prefix(' ')
        .ok_or("expected one space after 'step owner:'")?;
    let (owner, heading) = rest
        .split_once(' ')
        .ok_or("expected '<task-id|none> <heading>' after 'step owner: '")?;
    let owner = if owner == "none" {
        Owner::Retracted
    } else {
        Owner::Task(
            TaskId::parse(owner)
                .map_err(|_| format!("{owner:?} is neither a task id nor 'none'"))?,
        )
    };
    if heading.trim().is_empty() {
        return Err("the heading is empty".into());
    }
    Ok(Declaration {
        owner,
        heading: heading.to_string(),
    })
}

/// Why `text` is a malformed declaration, if it is one.
pub fn malformed(text: &str) -> Option<String> {
    match parse(text) {
        Some(Err(detail)) => Some(format!(
            "malformed step owner note ({detail}); write 'step owner: <task-id> <exact plan heading>' or 'step owner: none <heading>'"
        )),
        _ => None,
    }
}

/// Refuses a malformed declaration before it is written.
pub fn validate(text: &str) -> crate::error::Result<()> {
    match malformed(text) {
        Some(detail) => Err(crate::error::Error::Validation(detail)),
        None => Ok(()),
    }
}

/// One task's declarations: the effective owner per heading, in the order each heading's
/// latest declaration appears, and the malformed notes.
#[derive(Debug, Default)]
pub struct TaskDeclarations {
    pub effective: Vec<(String, TaskId)>,
    pub malformed: Vec<(String, String)>,
}

pub fn declarations(task: &Task) -> TaskDeclarations {
    let mut latest: BTreeMap<String, (usize, Owner)> = BTreeMap::new();
    let mut malformed = Vec::new();
    for (index, note) in task.notes.iter().enumerate() {
        match parse(&note.text) {
            None => {}
            Some(Err(detail)) => malformed.push((note.text.clone(), detail)),
            Some(Ok(declaration)) => {
                latest.insert(declaration.heading, (index, declaration.owner));
            }
        }
    }
    let mut effective: Vec<_> = latest
        .into_iter()
        .filter_map(|(heading, (index, owner))| match owner {
            Owner::Task(id) => Some((index, heading, id)),
            Owner::Retracted => None,
        })
        .collect();
    effective.sort_by_key(|(index, _, _)| *index);
    TaskDeclarations {
        effective: effective
            .into_iter()
            .map(|(_, heading, id)| (heading, id))
            .collect(),
        malformed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn owner(text: &str) -> Owner {
        parse(text).unwrap().unwrap().owner
    }

    #[test]
    fn parses_owner_and_retraction_with_the_heading_verbatim() {
        let d = parse("step owner: hq-1238c5 Task 1: Decoder package, homes and launcher (hq)")
            .unwrap()
            .unwrap();
        assert_eq!(d.owner, Owner::Task(TaskId::parse("hq-1238c5").unwrap()));
        assert_eq!(
            d.heading,
            "Task 1: Decoder package, homes and launcher (hq)"
        );
        assert_eq!(owner("step owner: none Task 1: x"), Owner::Retracted);
    }

    #[test]
    fn ignores_other_notes_and_rejects_malformed_declarations() {
        assert!(parse("steps owner: x").is_none());
        assert!(parse("Step owner: hq-1238c5 Task 1: x").is_none());
        for bad in [
            "step owner:",
            "step owner:hq-1238c5 Task 1: x",
            "step owner: hq-1238c Task 1: x",
            "step owner: hq-1238c5",
            "step owner: hq-1238c5  ",
            "step owner: Task 1: x",
        ] {
            assert!(parse(bad).unwrap().is_err(), "{bad}");
            assert!(validate(bad).is_err(), "{bad}");
        }
        assert!(validate("step owner: hq-1238c5 Task 1: x").is_ok());
        assert!(validate("an ordinary note").is_ok());
    }
}
