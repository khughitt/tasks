//! Physical source coordinates and the evidence attached to one selection.
use super::{Failure, Result, canonical, digest, encoding::valid_hash};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeSet;

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(untagged)]
pub(crate) enum Occurrence {
    Turn(String, String, String, u64),
    Thought(String, String, u64),
}
impl Occurrence {
    fn valid(&self, path: &str) -> bool {
        match self {
            Self::Turn(tag, h, id, _) => {
                tag == "turn"
                    && matches!(h.as_str(), "codex" | "claude-code")
                    && !id.is_empty()
                    && !id.chars().any(char::is_control)
                    && path.is_empty()
            }
            Self::Thought(tag, id, n) => {
                tag == "thought"
                    && id.strip_prefix("thought:").is_some_and(|s| {
                        s.len() == 32
                            && s.bytes()
                                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                    })
                    && *n > 0
                    && path == "body"
            }
        }
    }
}
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Address {
    pub of: Occurrence,
    pub exact: String,
    pub path: String,
    pub range: [usize; 2],
}
impl Address {
    pub(super) fn valid(&self) -> bool {
        self.of.valid(&self.path)
            && self.range[0] < self.range[1]
            && (valid_hash(&self.exact, "sha256:") || valid_hash(&self.exact, "hmac-sha256:"))
    }
    pub(super) fn bytes(&self) -> Result<Vec<u8>> {
        canonical(&json!([self.of, self.exact, self.path, self.range]))
    }
    pub(super) fn id(&self) -> Result<String> {
        Ok(digest(&self.bytes()?))
    }
    pub(super) fn overlaps(&self, b: &Self) -> bool {
        self.of == b.of
            && self.exact == b.exact
            && self.path == b.path
            && self.range[0] < b.range[1]
            && self.range[1] > b.range[0]
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Passage {
    #[serde(flatten)]
    pub address: Address,
    pub speaker: String,
    pub marks_pastes: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quote: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub withheld: Option<String>,
}
fn claims(s: &str, m: &str) -> bool {
    matches!(s, "person" | "agent" | "tool" | "harness") && matches!(m, "yes" | "no" | "unknown")
}
impl Passage {
    pub(super) fn valid(&self) -> bool {
        let a = &self.address;
        a.valid()
            && claims(&self.speaker, &self.marks_pastes)
            && match (&self.quote, &self.withheld) {
                (Some(q), None) => {
                    a.exact.starts_with("sha256:") && q.chars().count() == a.range[1] - a.range[0]
                }
                (None, Some(h)) => {
                    a.exact.starts_with("hmac-sha256:") && valid_hash(h, "hmac-sha256:")
                }
                _ => false,
            }
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Source {
    pub of: Occurrence,
    pub path: String,
    pub text: String,
    #[serde(default)]
    pub speaker: String,
    #[serde(default)]
    pub marks_pastes: String,
}
impl Source {
    pub(super) fn project(&self, range: [usize; 2]) -> Result<Passage> {
        let [a, b] = range;
        if a >= b || b > self.text.len() {
            return Err(Failure::Source);
        }
        let quote: String = self.text.chars().skip(a).take(b - a).collect();
        let p = Passage {
            address: Address {
                of: self.of.clone(),
                exact: digest(self.text.as_bytes()),
                path: self.path.clone(),
                range,
            },
            quote: Some(quote),
            withheld: None,
            speaker: self.speaker.clone(),
            marks_pastes: self.marks_pastes.clone(),
        };
        if !p.valid() {
            return Err(Failure::Source);
        }
        Ok(p)
    }
}
pub(super) fn validate_sources(sources: &[Source]) -> Result<()> {
    let mut keys = BTreeSet::new();
    for s in sources {
        if !s.of.valid(&s.path)
            || !claims(&s.speaker, &s.marks_pastes)
            || !keys.insert((&s.of, &s.path))
        {
            return Err(Failure::Source);
        }
    }
    Ok(())
}
