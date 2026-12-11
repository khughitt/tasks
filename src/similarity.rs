use crate::model::{Task, TaskId};

pub const SIMILAR_THRESHOLD: f64 = 0.6;

/// Lowercase ASCII-alphanumeric tokens of three or more characters, in order.
pub fn tokens(title: &str) -> Vec<String> {
    title
        .to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| word.len() >= 3)
        .map(str::to_string)
        .collect()
}

pub(crate) fn title_tokens(title: &str, long_title: Option<&str>) -> Vec<Vec<String>> {
    std::iter::once(title)
        .chain(long_title)
        .map(tokens)
        .filter(|words| !words.is_empty())
        .collect()
}

pub(crate) fn matches_title(wanted: &[Vec<String>], task: &Task) -> bool {
    title_tokens(&task.title, task.long_title.as_deref())
        .iter()
        .any(|words| wanted.contains(words))
}

pub fn jaccard(a: &[String], b: &[String]) -> f64 {
    let a: std::collections::BTreeSet<&String> = a.iter().collect();
    let b: std::collections::BTreeSet<&String> = b.iter().collect();
    let union = a.union(&b).count();
    if union == 0 {
        return 0.0;
    }
    a.intersection(&b).count() as f64 / union as f64
}

#[derive(Debug, PartialEq)]
pub enum Match {
    Exact(TaskId),
    /// Candidates requiring a reporter choice, best first, ties to the older task.
    Ambiguous(Vec<(TaskId, String)>),
    None,
}

/// `candidates` are open feedback tasks. Compare both title variants so a
/// report can match before or after its original wording moves to `long_title`.
pub fn find(wanted: &[Vec<String>], candidates: &[Task]) -> Match {
    let mut exact: Vec<&Task> = Vec::new();
    let mut ambiguous: Vec<(f64, &Task)> = Vec::new();
    for task in candidates {
        let have = title_tokens(&task.title, task.long_title.as_deref());
        if have.iter().any(|words| wanted.contains(words)) {
            exact.push(task);
        }
        let score = wanted
            .iter()
            .flat_map(|query| have.iter().map(move |words| jaccard(query, words)))
            .fold(0.0_f64, f64::max);
        if score >= SIMILAR_THRESHOLD {
            ambiguous.push((score, task));
        }
    }
    // Exactly one exact match recurs. Two or more, which `--new` makes possible, are a
    // choice the reporter has to make: they fall through to the ambiguous list, where
    // their score of 1.0 sorts them first.
    if exact.len() == 1 {
        return Match::Exact(exact[0].id.clone());
    }
    if ambiguous.is_empty() {
        return Match::None;
    }
    ambiguous.sort_by(|(x, a), (y, b)| {
        y.partial_cmp(x)
            .unwrap()
            .then_with(|| a.created.cmp(&b.created))
            .then_with(|| a.id.cmp(&b.id))
    });
    Match::Ambiguous(
        ambiguous
            .into_iter()
            .map(|(_, task)| (task.id.clone(), task.title.clone()))
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_drop_case_punctuation_and_short_words() {
        assert_eq!(
            tokens("Check rejects a MISSING spec!"),
            ["check", "rejects", "missing", "spec"]
        );
        assert_eq!(tokens("a b cd"), Vec::<String>::new());
    }

    fn feedback_task(id: &str, title: &str) -> Task {
        Task {
            format: 1,
            open_decisions: Vec::new(),
            entries: Vec::new(),
            note_archives: Vec::new(),
            wake_on: Vec::new(),
            id: TaskId::parse(id).unwrap(),
            title: title.into(),
            long_title: None,
            tldr: None,
            status: crate::model::Status::Idea,
            priority: 2,
            size: None,
            complexity: None,
            process: None,
            parallel: false,
            lane: false,
            reviewed: false,
            awaiting_user: false,
            reviewed_at: None,
            closed: None,
            needs: vec![],
            every: None,
            defer: None,
            owner: None,
            created: "2026-09-03T00:00:00Z".into(),
            updated: "2026-09-03T00:00:00Z".into(),
            started: None,
            completed: None,
            last_done: None,
            depends: vec![],
            related: vec![],
            follows: vec![],
            pieces: vec![],
            parent: None,
            tags: vec!["feedback".into()],
            source: None,
            model: None,
            agent: None,
            origin: None,
            spec: None,
            plan: None,
            step: None,
            moved_to: None,
            moved_from: None,
            body: String::new(),
            refs: vec![],
            notes: vec![],
        }
    }

    #[test]
    fn exact_versus_similar_versus_none() {
        let spec = feedback_task("tasks-000001", "check rejects missing spec");
        assert_eq!(
            find(
                &title_tokens("Check rejects MISSING spec!", None),
                std::slice::from_ref(&spec)
            ),
            Match::Exact(spec.id.clone())
        );
        match find(
            &title_tokens("check rejects missing plan", None),
            std::slice::from_ref(&spec),
        ) {
            Match::Ambiguous(candidates) => assert_eq!(candidates[0].0, spec.id),
            other => panic!("{other:?}"),
        }
        let twin = feedback_task("tasks-000002", "Check rejects missing spec");
        match find(
            &title_tokens("check rejects missing spec", None),
            &[spec.clone(), twin],
        ) {
            Match::Ambiguous(candidates) => assert_eq!(candidates.len(), 2),
            other => panic!("two exact matches must not recur on their own: {other:?}"),
        }
        assert_eq!(
            find(
                &title_tokens("prime output is delightful", None),
                std::slice::from_ref(&spec)
            ),
            Match::None
        );
        let a: Vec<String> = tokens("check rejects missing spec");
        let b: Vec<String> = tokens("check rejects missing plan");
        assert!(
            (jaccard(&a, &b) - 3.0 / 5.0).abs() < 1e-9,
            "three shared tokens of five: exactly the inclusive threshold"
        );
        let c: Vec<String> = tokens("check rejects a missing plan file");
        assert!(jaccard(&a, &c) < SIMILAR_THRESHOLD, "three of six is below");
    }
}
