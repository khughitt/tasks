//! Fielded BM25 over one filtered pool. No state survives the query.
mod notes;
mod tokens;

use crate::model::Task;

#[cfg_attr(test, derive(Clone, serde::Deserialize))]
pub(crate) struct Document {
    id: String,
    title: String,
    long_title: String,
    tldr: String,
    body: String,
    notes: String,
    tags: String,
}

pub(crate) struct Hit {
    pub index: usize,
    pub score: f64,
    pub matched_fields: Vec<&'static str>,
}

impl From<&Task> for Document {
    fn from(task: &Task) -> Self {
        Self {
            id: task.id.to_string(),
            title: task.title.clone(),
            long_title: task.long_title.clone().unwrap_or_default(),
            tldr: task.tldr.clone().unwrap_or_default(),
            body: task.body.clone(),
            notes: task
                .notes
                .iter()
                .filter_map(|note| notes::prose(&note.text))
                .collect::<Vec<_>>()
                .join("\n"),
            tags: task.tags.join(" "),
        }
    }
}

const FIELDS: [&str; 5] = ["title", "tldr", "body", "notes", "tags"];
const WEIGHTS: [f64; 5] = [1., 1., 1., 0.65, 1.];
const B: [f64; 5] = [0.5, 0.5, 0.75, 0.75, 0.3];
const K1: f64 = 1.5;

struct Term {
    count: usize,
    frequency: usize,
}

struct Candidate {
    index: usize,
    id: String,
    lengths: [usize; 5],
    counts: std::collections::BTreeMap<usize, [usize; 5]>,
    boost: f64,
}

impl Document {
    fn boost(&self, phrase: &str) -> f64 {
        if !(2..=64).contains(&phrase.chars().count()) {
            return 1.0;
        }
        if self.title.to_lowercase().contains(phrase) || self.tldr.to_lowercase().contains(phrase) {
            1.4
        } else if self.body.to_lowercase().contains(phrase) {
            1.2
        } else {
            1.0
        }
    }
}

pub(crate) fn rank(query: &str, phrase: &str, pool: impl Iterator<Item = Document>) -> Vec<Hit> {
    let query = query.to_lowercase();
    // Python str.strip also treats the four ASCII information separators as whitespace.
    let phrase = phrase
        .trim_matches(|c: char| c.is_whitespace() || ('\x1c'..='\x1f').contains(&c))
        .to_lowercase();
    let mut terms = Vec::new();
    let mut lookup = std::collections::HashMap::new();
    for word in tokens::tokens(&query) {
        let index = *lookup.entry(word).or_insert_with(|| {
            terms.push(Term {
                count: 0,
                frequency: 0,
            });
            terms.len() - 1
        });
        terms[index].count += 1;
    }
    if terms.is_empty() {
        return vec![];
    }

    let mut totals = [0_usize; 5];
    let mut nonempty = [0_usize; 5];
    let mut size = 0;
    let mut candidates = Vec::new();
    for (index, doc) in pool.enumerate() {
        size += 1;
        let mut lengths = [0; 5];
        // Sparse term indices preserve first query occurrence order for f64 addition.
        let mut counts = std::collections::BTreeMap::new();
        let mut title = doc.title.to_lowercase();
        if !doc.long_title.is_empty() && doc.long_title != doc.title {
            title.push(' ');
            title.push_str(&doc.long_title.to_lowercase());
        }
        for (field, text) in [
            title,
            doc.tldr.to_lowercase(),
            doc.body.to_lowercase(),
            doc.notes.to_lowercase(),
            doc.tags.to_lowercase(),
        ]
        .iter()
        .enumerate()
        {
            for token in tokens::tokens(text) {
                lengths[field] += 1;
                if let Some(&i) = lookup.get(token) {
                    counts.entry(i).or_insert([0; 5])[field] += 1;
                }
            }
            totals[field] += lengths[field];
            nonempty[field] += usize::from(lengths[field] > 0);
        }
        if counts.is_empty() {
            continue;
        }
        for &i in counts.keys() {
            terms[i].frequency += 1;
        }
        candidates.push(Candidate {
            index,
            boost: doc.boost(&phrase),
            id: doc.id,
            lengths,
            counts,
        });
    }
    let average: [f64; 5] =
        std::array::from_fn(|i| totals[i].max(1) as f64 / nonempty[i].max(1) as f64);
    let weights: Vec<_> = terms
        .iter()
        .map(|term| {
            let df = term.frequency;
            (((size - df) as f64 + 0.5) / (df as f64 + 0.5)).ln_1p()
                * (1. + (term.count as f64).ln())
        })
        .collect();

    let mut scored: Vec<_> = candidates
        .into_iter()
        .map(|doc| {
            let mut score = 0.;
            let mut matched = [false; 5];
            for (index, counts) in doc.counts {
                let mut tf = 0.;
                for (i, count) in counts.into_iter().enumerate() {
                    if count > 0 {
                        matched[i] = true;
                        let denom = 1. - B[i] + B[i] * (doc.lengths[i] as f64 / average[i]);
                        tf += WEIGHTS[i] * (count as f64 / denom);
                    }
                }
                score += weights[index] * (tf * (K1 + 1.)) / (K1 + tf);
            }
            let matched_fields = FIELDS
                .into_iter()
                .zip(matched)
                .filter_map(|(field, hit)| hit.then_some(field))
                .collect();
            (
                doc.id,
                Hit {
                    index: doc.index,
                    score: score * doc.boost,
                    matched_fields,
                },
            )
        })
        .collect();
    scored.sort_unstable_by(|(a_id, a), (b_id, b)| {
        b.score.total_cmp(&a.score).then_with(|| a_id.cmp(b_id))
    });
    scored.into_iter().map(|(_, hit)| hit).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(serde::Deserialize)]
    struct Case {
        query: String,
        phrase: String,
        docs: Vec<Document>,
        hits: Vec<(String, f64, Vec<String>)>,
    }

    fn compare(bytes: &[u8], expected: Option<&[(usize, usize)]>) {
        let cases: Vec<Case> = serde_json::from_slice(bytes).unwrap();
        if let Some(counts) = expected {
            assert_eq!(
                cases
                    .iter()
                    .map(|c| (c.docs.len(), c.hits.len()))
                    .collect::<Vec<_>>(),
                counts
            );
        }
        for (case, mut c) in cases.into_iter().enumerate() {
            for _ in 0..2 {
                let hits = rank(&c.query, &c.phrase, c.docs.clone().into_iter());
                assert_eq!(hits.len(), c.hits.len(), "case {case}");
                for (pos, (hit, (id, score, fields))) in hits.iter().zip(&c.hits).enumerate() {
                    assert_eq!(&c.docs[hit.index].id, id, "case {case} hit {pos}");
                    assert_eq!(&hit.matched_fields, fields);
                    assert!(
                        (hit.score - score).abs() <= 1e-12 * score.abs().max(1.0),
                        "case {case} hit {pos}: {} != {score}",
                        hit.score
                    );
                }
                c.docs.reverse();
            }
        }
    }

    #[test]
    fn phrase_trims_record_separators_like_the_evaluator() {
        let cases: Vec<Case> = serde_json::from_slice(include_bytes!(
            "../../tests/fixtures/ranking/synthetic.json"
        ))
        .unwrap();
        let collision = cases.iter().find(|c| c.query == "delta").unwrap();
        for separator in '\x1c'..='\x1f' {
            for query in [format!("{separator}delta"), format!("delta{separator}")] {
                let hits = rank(&query, &query, collision.docs.clone().into_iter());
                assert_eq!(
                    collision.docs[hits[0].index].id, collision.hits[0].0,
                    "{query:?}"
                );
                assert!((hits[0].score - collision.hits[0].1).abs() < 1e-12);
            }
        }
    }

    #[test]
    fn frozen_scores() {
        compare(
            include_bytes!("../../tests/fixtures/ranking/synthetic.json"),
            None,
        );
        if let Some(path) = std::env::var_os("TASKS_RANK_ORACLE") {
            compare(
                &std::fs::read(path).unwrap(),
                Some(&[(60, 7), (2616, 2510), (2877, 152)]),
            );
        }
    }

    #[test]
    fn project_logical_notes() {
        let stamp = "2026-12-01T00:00:00Z";
        let text = format!(
            "---\nformat: 2\nid: ab-123456\ntitle: Run\nstatus: todo\npriority: 2\ncreated: {stamp}\nupdated: {stamp}\ndepends: []\ntags: []\n---\n\n## Notes\n\n- {stamp} (add): created\n- {stamp} (test): parked (waiting on user; tty): check\n- {stamp} (test): parked (waiting on user): act\n"
        );
        let task = crate::history::fixture(&text, "tasks/ab-123456.md").unwrap();
        let doc = Document::from(&task);
        assert_eq!(doc.notes, "parked (waiting on user; tty): check\nact");
        assert_eq!(
            rank("tty", "tty", std::iter::once(doc))[0].matched_fields,
            ["notes"]
        );
    }
}
