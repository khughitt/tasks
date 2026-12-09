use crate::error::{Error, Result};
use serde::de::{DeserializeOwned, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;
use std::fmt;

pub fn invalid(detail: impl fmt::Display) -> Error {
    Error::RetainedInput(detail.to_string())
}

// serde_json's ordinary map reader overwrites duplicate keys, including nested ones.
struct Unique(Value);
impl<'de> Deserialize<'de> for Unique {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Unique;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("strict JSON")
            }
            fn visit_bool<E: serde::de::Error>(self, v: bool) -> std::result::Result<Unique, E> {
                Ok(Unique(Value::Bool(v)))
            }
            fn visit_i64<E: serde::de::Error>(self, v: i64) -> std::result::Result<Unique, E> {
                Ok(Unique(v.into()))
            }
            fn visit_u64<E: serde::de::Error>(self, v: u64) -> std::result::Result<Unique, E> {
                Ok(Unique(v.into()))
            }
            fn visit_f64<E: serde::de::Error>(self, v: f64) -> std::result::Result<Unique, E> {
                serde_json::Number::from_f64(v)
                    .map(|n| Unique(n.into()))
                    .ok_or_else(|| E::custom("nonfinite number"))
            }
            fn visit_str<E: serde::de::Error>(self, v: &str) -> std::result::Result<Unique, E> {
                Ok(Unique(v.into()))
            }
            fn visit_string<E: serde::de::Error>(
                self,
                v: String,
            ) -> std::result::Result<Unique, E> {
                Ok(Unique(v.into()))
            }
            fn visit_unit<E: serde::de::Error>(self) -> std::result::Result<Unique, E> {
                Ok(Unique(Value::Null))
            }
            fn visit_seq<A: SeqAccess<'de>>(
                self,
                mut a: A,
            ) -> std::result::Result<Unique, A::Error> {
                let mut v = Vec::new();
                while let Some(Unique(x)) = a.next_element()? {
                    v.push(x)
                }
                Ok(Unique(v.into()))
            }
            fn visit_map<A: MapAccess<'de>>(
                self,
                mut a: A,
            ) -> std::result::Result<Unique, A::Error> {
                let mut v = serde_json::Map::new();
                while let Some(k) = a.next_key::<String>()? {
                    if v.contains_key(&k) {
                        return Err(serde::de::Error::custom(format!("duplicate key {k}")));
                    }
                    let Unique(x) = a.next_value()?;
                    v.insert(k, x);
                }
                Ok(Unique(v.into()))
            }
        }
        d.deserialize_any(V)
    }
}
pub fn strict(bytes: &[u8]) -> Result<Value> {
    serde_json::from_slice::<Unique>(bytes)
        .map(|v| v.0)
        .map_err(invalid)
}
pub fn decode_request<T: DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    serde_json::from_value(strict(bytes)?).map_err(invalid)
}
pub fn digest(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
pub fn text(s: &str) -> bool {
    !s.is_empty()
}
pub fn line(s: &str) -> bool {
    text(s) && !s.contains(['\0', '\r', '\n'])
}
pub fn location(s: &str) -> bool {
    line(s)
        && [("/", 1), ("$WORK_ROOT/", 11)]
            .iter()
            .any(|(p, n)| s.starts_with(p) && s.len() > *n)
}
pub fn member_path(s: &str) -> bool {
    line(s)
        && !s.contains('\\')
        && !s.starts_with('/')
        && !(s.as_bytes().get(1) == Some(&b':') && s.as_bytes()[0].is_ascii_alphabetic())
        && s.split('/').all(|p| !p.is_empty() && p != "." && p != "..")
}
fn task_id(s: &str) -> bool {
    crate::model::TaskId::parse(s).is_ok()
}
fn owner(s: &str) -> bool {
    s.strip_prefix("task:").is_some_and(task_id)
        || s.strip_prefix("session:")
            .is_some_and(|v| !v.is_empty() && !v.chars().any(char::is_whitespace))
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum FieldString {
    #[default]
    Absent,
    Null,
    Text(String),
}
impl FieldString {
    pub fn absent(&self) -> bool {
        matches!(self, Self::Absent)
    }
    pub fn value(&self) -> Option<&str> {
        if let Self::Text(s) = self {
            Some(s)
        } else {
            None
        }
    }
}
impl Serialize for FieldString {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        match self {
            Self::Text(v) => s.serialize_str(v),
            _ => s.serialize_none(),
        }
    }
}
impl<'de> Deserialize<'de> for FieldString {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        Ok(match Option::<String>::deserialize(d)? {
            Some(s) => Self::Text(s),
            None => Self::Null,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Identity {
    pub host: String,
    pub kind: String,
    pub path: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetentionRecord {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<u8>,
    pub host: String,
    pub kind: String,
    pub path: String,
    pub state: String,
    pub verification: String,
    pub purpose: String,
    pub next_owner: String,
    pub cleanup_trigger: String,
    #[serde(default, skip_serializing_if = "FieldString::absent")]
    pub sha256: FieldString,
    #[serde(default, skip_serializing_if = "FieldString::absent")]
    pub manifest: FieldString,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handoff: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verification_action: Option<String>,
}
impl RetentionRecord {
    pub fn identity(&self) -> Identity {
        Identity {
            host: self.host.clone(),
            kind: self.kind.clone(),
            path: self.path.clone(),
        }
    }
    /// Checks the record against the Retention-1 field contract and, on refusal, names
    /// every broken rule at once in the record's own key names, so a writer can fix the
    /// whole record from one message.
    pub fn validate(&self) -> Result<()> {
        if let Some(v) = self.version.filter(|v| *v != 1) {
            return Err(invalid(format!(
                "unsupported_version: version must be 1 (got {v})"
            )));
        }
        let problems = self.problems();
        if problems.is_empty() {
            Ok(())
        } else {
            Err(invalid(problems.join("; ")))
        }
    }
    fn problems(&self) -> Vec<String> {
        let mut p: Vec<String> = Vec::new();
        if !text(&self.host) {
            p.push("host must be non-empty text".into());
        }
        if !text(&self.purpose) {
            p.push("purpose must be non-empty text".into());
        }
        let kind = self.kind.as_str();
        match kind {
            "worktree" => {
                let ok = line(&self.path)
                    && ((self.path.starts_with(".worktrees/") && self.path.len() > 11)
                        || (self.path.starts_with('/') && self.path.len() > 1));
                if !ok {
                    p.push(
                        "path for kind worktree must be one line of the form .worktrees/<name> or \
                         /<path>"
                            .into(),
                    );
                }
            }
            "scratch" | "evidence" => {
                if !location(&self.path) {
                    p.push(format!(
                        "path for kind {kind} must be one line of the form /<path> or \
                         $WORK_ROOT/<path>"
                    ));
                }
            }
            _ => p.push(format!(
                "kind must be worktree, scratch or evidence (got {kind:?})"
            )),
        }
        match self.state.as_str() {
            "released" => self.released_problems(&mut p),
            "kept" => {
                if !line(&self.cleanup_trigger) || self.cleanup_trigger == "none" {
                    p.push(
                        "state kept requires cleanup_trigger: one line naming the event that \
                         ends custody, not none"
                            .into(),
                    );
                }
                if self.next_owner == "user" {
                    if !self.handoff.as_deref().is_some_and(text) {
                        p.push(
                            "next_owner user requires handoff: non-empty text saying what the \
                             user receives"
                                .into(),
                        );
                    }
                } else {
                    if !owner(&self.next_owner) {
                        p.push(format!(
                            "state kept requires next_owner task:<id>, session:<identity> or \
                             user (got {:?})",
                            self.next_owner
                        ));
                    }
                    if self.handoff.is_some() {
                        p.push("handoff is allowed only with next_owner user".into());
                    }
                }
                if kind == "worktree" {
                    let present = self.present(&[
                        ("sha256", !self.sha256.absent()),
                        ("manifest", !self.manifest.absent()),
                    ]);
                    if !present.is_empty() {
                        p.push(format!(
                            "kind worktree forbids sha256 and manifest (found {present})"
                        ));
                    }
                }
                self.verification_problems(&mut p);
            }
            other => p.push(format!("state must be kept or released (got {other:?})")),
        }
        p
    }
    fn released_problems(&self, p: &mut Vec<String>) {
        if self.verification != "verified" {
            p.push(format!(
                "state released requires verification verified (got {:?})",
                self.verification
            ));
        }
        if self.next_owner != "none" {
            p.push(format!(
                "state released requires next_owner none (got {:?})",
                self.next_owner
            ));
        }
        if self.cleanup_trigger != "none" {
            p.push(format!(
                "state released requires cleanup_trigger none (got {:?})",
                self.cleanup_trigger
            ));
        }
        let present = self.present(&[
            ("sha256", !self.sha256.absent()),
            ("manifest", !self.manifest.absent()),
            ("handoff", self.handoff.is_some()),
            ("verification_action", self.verification_action.is_some()),
        ]);
        if !present.is_empty() {
            p.push(format!(
                "state released forbids sha256, manifest, handoff and verification_action \
                 (found {present})"
            ));
        }
    }
    /// The keys among `fields` that the record carries, comma-separated.
    fn present(&self, fields: &[(&str, bool)]) -> String {
        fields
            .iter()
            .filter_map(|(key, found)| found.then_some(*key))
            .collect::<Vec<_>>()
            .join(", ")
    }
    /// Rules on the verification fields. Rules that depend on the kind are skipped when
    /// the kind itself is invalid, since that refusal is already reported.
    fn verification_problems(&self, p: &mut Vec<String>) {
        let kind = self.kind.as_str();
        let data = matches!(kind, "scratch" | "evidence");
        match self.verification.as_str() {
            "verified" => {
                if self.verification_action.is_some() {
                    p.push("verification verified forbids verification_action".into());
                }
                if data && !self.sha256.value().is_some_and(digest) {
                    p.push(format!(
                        "verification verified on kind {kind} requires sha256: 64 lowercase \
                         hex digits"
                    ));
                }
                if kind == "scratch"
                    && (self.manifest.absent() || self.manifest == FieldString::Null)
                {
                    p.push(
                        "missing manifest: verification verified on kind scratch requires \
                         manifest, a locator starting with / or $WORK_ROOT/"
                            .into(),
                    );
                } else if !self.manifest.absent() && !self.manifest.value().is_some_and(location) {
                    p.push("manifest locator must start with / or $WORK_ROOT/".into());
                }
            }
            "unknown" => {
                if !self.verification_action.as_deref().is_some_and(text) {
                    p.push(
                        "verification unknown requires verification_action: non-empty text \
                         saying how verification will be resolved"
                            .into(),
                    );
                }
                if data && self.sha256 != FieldString::Null {
                    let given = if self.sha256.absent() {
                        "absent is not null"
                    } else {
                        "got a value"
                    };
                    p.push(format!(
                        "verification unknown on kind {kind} requires sha256 null ({given})"
                    ));
                }
                if !self.manifest.absent()
                    && self.manifest != FieldString::Null
                    && !self.manifest.value().is_some_and(location)
                {
                    p.push(
                        "unknown manifest locator must be null or start with / or $WORK_ROOT/"
                            .into(),
                    );
                }
            }
            other => p.push(format!(
                "verification must be verified or unknown (got {other:?})"
            )),
        }
    }
}
pub fn decode_record(raw: &str) -> Result<RetentionRecord> {
    let v = strict(raw.as_bytes())?;
    if let Some(version) = v.get("version").filter(|v| v.as_u64() != Some(1)) {
        return Err(invalid(format!(
            "unsupported_version: version must be 1 (got {version})"
        )));
    }
    for key in ["handoff", "verification_action"] {
        if v.get(key).is_some_and(|v| !v.is_string()) {
            return Err(invalid(format!("{key} must be text")));
        }
    }
    let r: RetentionRecord = serde_json::from_value(v).map_err(invalid)?;
    r.validate()?;
    Ok(r)
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub version: u8,
    pub entries: Vec<ManifestEntry>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ManifestEntry {
    File { path: String, sha256: String },
    Directory { path: String },
    Symlink { path: String, target: String },
}
impl ManifestEntry {
    pub fn path(&self) -> &str {
        match self {
            Self::File { path, .. } | Self::Directory { path } | Self::Symlink { path, .. } => path,
        }
    }
}
pub fn decode_manifest(raw: &str) -> Result<Manifest> {
    let m: Manifest = decode_request(raw.as_bytes())?;
    if m.version != 1
        || m.entries.iter().any(|e| {
            !member_path(e.path())
                || match e {
                    ManifestEntry::File { sha256, .. } => !digest(sha256),
                    ManifestEntry::Symlink { target, .. } => !text(target),
                    _ => false,
                }
        })
    {
        return Err(invalid("manifest structure"));
    }
    Ok(m)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Basis {
    pub project: String,
    pub layout: String,
    pub records_subdir: String,
    pub commit: String,
    pub task_path: String,
    pub retained_ref: String,
}
impl Basis {
    pub fn validate(&self) -> Result<()> {
        if !crate::model::is_valid_prefix(&self.project)
            || !["in-tree", "detached", "linked"].contains(&self.layout.as_str())
            || !(self.records_subdir == "." || member_path(&self.records_subdir))
            || !member_path(&self.task_path)
            || self.commit.len() != 40
            || !self
                .commit
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            || !self.retained_ref.starts_with("refs/heads/")
            || !line(&self.retained_ref)
        {
            return Err(invalid("basis"));
        }
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub basis: Basis,
    pub ordinal: u64,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Input {
    pub task: String,
    pub basis: Basis,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OperationKey {
    pub coordinator: String,
    pub operation_id: String,
}
impl OperationKey {
    pub fn validate(&self) -> Result<()> {
        if !task_id(&self.coordinator)
            || self.operation_id.len() != 32
            || !self
                .operation_id
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            Err(invalid("operation key"))
        } else {
            Ok(())
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ArtifactLocator {
    Git {
        basis: Basis,
        path: String,
        sha256: String,
    },
    Attachment {
        task: String,
        name: String,
        #[serde(
            default,
            deserialize_with = "present_option",
            skip_serializing_if = "Option::is_none"
        )]
        basis: Option<Basis>,
        sha256: String,
    },
    Directory {
        host: String,
        path: String,
        manifest: Box<ArtifactLocator>,
    },
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Declaration {
    pub kind: String,
    pub path: String,
    pub purpose: String,
    pub cleanup_trigger: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Preservation {
    pub identity: Identity,
    pub artifact: ArtifactLocator,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Resolution {
    pub bad: Source,
    pub declarations: Vec<Declaration>,
    pub reason: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckpointRequest {
    pub version: u8,
    pub operation_id: String,
    pub host: String,
    pub inputs: Vec<Input>,
    #[serde(default)]
    pub declarations: Vec<Declaration>,
    #[serde(default)]
    pub preserved_previous: Vec<Preservation>,
    #[serde(default)]
    pub resolutions: Vec<Resolution>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TransferRequest {
    pub version: u8,
    pub operation_id: String,
    pub host: String,
    pub inputs: Vec<Input>,
    pub items: Vec<Identity>,
    pub purpose: String,
    pub cleanup_trigger: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReconcileRequest {
    pub version: u8,
    pub operation: OperationKey,
    pub reconciliation_id: String,
    pub inputs: Vec<Input>,
    pub reason: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mapping {
    pub sender: Identity,
    pub receiver: Identity,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Publication {
    pub task: String,
    pub phase: String,
    pub basis: Basis,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResolutionRelation {
    pub bad: Source,
    pub successors: Vec<u64>,
    pub reason: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResolutionNote {
    pub version: u8,
    pub bad: Source,
    pub successors: Vec<u64>,
    pub reason: String,
}
pub fn decode_resolution(raw: &str) -> Result<ResolutionNote> {
    let v = strict(raw.as_bytes())?;
    if v.get("version")
        .and_then(Value::as_u64)
        .is_some_and(|v| v > 1)
    {
        return Err(invalid("unsupported_version"));
    }
    let n: ResolutionNote = serde_json::from_value(v).map_err(invalid)?;
    if n.version != 1 {
        return Err(invalid("unsupported_version"));
    }
    source_valid(&n.bad)?;
    let mut seen = BTreeSet::new();
    if n.successors
        .iter()
        .any(|s| *s <= n.bad.ordinal || !seen.insert(*s))
    {
        return Err(invalid(
            "resolution successors must be distinct ordinals after bad.ordinal",
        ));
    }
    if !line(&n.reason) {
        return Err(invalid("resolution reason must be a non-empty single line"));
    }
    Ok(n)
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Diagnostic {
    pub code: String,
    pub scope: String,
    #[serde(deserialize_with = "required_option")]
    pub host: Option<String>,
    #[serde(deserialize_with = "required_option")]
    pub identity: Option<Identity>,
    #[serde(deserialize_with = "required_option")]
    pub source: Option<Source>,
    pub detail: String,
    pub action: String,
    #[serde(
        default,
        deserialize_with = "present_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub resolved_by: Option<Source>,
}

fn present_option<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> std::result::Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}
fn source_valid(source: &Source) -> Result<()> {
    source.basis.validate()?;
    if source.ordinal == 0 {
        return Err(invalid("source ordinal must be positive"));
    }
    Ok(())
}
fn diagnostic_valid(d: &Diagnostic) -> Result<()> {
    if !text(&d.code)
        || !["task", "host", "identity"].contains(&d.scope.as_str())
        || !text(&d.detail)
        || !text(&d.action)
        || d.host.as_deref().is_some_and(|h| !text(h))
        || d.identity
            .as_ref()
            .is_some_and(|i| !text(&i.host) || !text(&i.kind) || !text(&i.path))
    {
        return Err(invalid("diagnostic fields"));
    }
    for source in [&d.source, &d.resolved_by].into_iter().flatten() {
        source_valid(source)?;
    }
    Ok(())
}
fn required_option<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> std::result::Result<Option<T>, D::Error> {
    Option::<T>::deserialize(d)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Empty {}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ItemsOutput {
    pub items: Vec<u64>,
    pub artifacts: Vec<ArtifactLocator>,
    pub resolutions: Vec<ResolutionRelation>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiverOutput {
    pub items: Vec<u64>,
    pub artifacts: Vec<ArtifactLocator>,
    pub mapping: Vec<Mapping>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SenderOutput {
    pub items: Vec<u64>,
    pub receiver_basis: Basis,
    pub mapping: Vec<Mapping>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompletedOutput {
    pub outcome: String,
    pub publications: Vec<Publication>,
    #[serde(deserialize_with = "required_option")]
    pub checkpoint: Option<u64>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IncompleteOutput {
    pub attempt: u64,
    pub previous_phase: String,
    #[serde(deserialize_with = "required_option")]
    pub checkpoint: Option<u64>,
    pub action: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReconcileIntentOutput {
    pub directive: ArtifactLocator,
    pub reconciliation_id: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReadyOutput {
    pub directive: ArtifactLocator,
    pub reconciliation_id: String,
    pub items: Vec<u64>,
    pub unresolved: Vec<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReconciledOutput {
    pub directive: ArtifactLocator,
    pub reconciliation_id: String,
    pub ready_bases: Vec<Publication>,
    pub unresolved: Vec<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PhaseOutputs {
    Intent(Empty),
    Items(ItemsOutput),
    Receiver(ReceiverOutput),
    Sender(SenderOutput),
    Completed(CompletedOutput),
    Incomplete(IncompleteOutput),
    ReconcileIntent(ReconcileIntentOutput),
    Ready(ReadyOutput),
    Reconciled(ReconciledOutput),
}
impl PhaseOutputs {
    pub fn phase(&self) -> &str {
        match self {
            Self::Intent(_) => "intent",
            Self::Items(_) => "items_published",
            Self::Receiver(_) => "receiver_published",
            Self::Sender(_) => "sender_released",
            Self::Completed(_) => "completed",
            Self::Incomplete(_) => "incomplete",
            Self::ReconcileIntent(_) => "reconcile_intent",
            Self::Ready(_) => "reconcile_ready",
            Self::Reconciled(_) => "reconciled",
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OperationNote {
    pub version: u8,
    pub key: OperationKey,
    pub phase: String,
    pub request: ArtifactLocator,
    pub input_bases: Vec<Input>,
    pub host: String,
    pub at: String,
    #[serde(deserialize_with = "required_option")]
    pub observer: Option<String>,
    pub outputs: PhaseOutputs,
    pub diagnostics: Vec<Diagnostic>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Counts {
    pub kept_verified: u64,
    pub kept_unknown: u64,
    pub released: u64,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckpointScope {
    pub mode: String,
    pub host: String,
    pub other_hosts: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckpointNote {
    pub version: u8,
    pub operation: OperationKey,
    pub observed_at: String,
    pub host: String,
    #[serde(deserialize_with = "required_option")]
    pub observer: Option<String>,
    #[serde(deserialize_with = "required_option")]
    pub basis: Option<Basis>,
    pub scope: CheckpointScope,
    #[serde(deserialize_with = "required_option")]
    pub counts: Option<Counts>,
    pub changed: u64,
    pub actions: Vec<String>,
    pub complete: bool,
}
pub fn decode_operation(raw: &str) -> Result<OperationNote> {
    let n: OperationNote = decode_request(raw.as_bytes())?;
    n.key.validate()?;
    if n.version != 1 || n.outputs.phase() != n.phase || !line(&n.host) || n.input_bases.is_empty()
    {
        return Err(invalid("operation shape/phase"));
    }
    crate::time::parse(&n.at)?;
    n.request.validate()?;
    if n.observer.as_deref().is_some_and(|o| !line(o)) {
        return Err(invalid("operation observer"));
    }
    for diagnostic in &n.diagnostics {
        diagnostic_valid(diagnostic)?;
    }

    for i in &n.input_bases {
        i.basis.validate()?;
        if !task_id(&i.task) {
            return Err(invalid("input task"));
        }
    }
    inputs_valid(&n.input_bases)?;
    fn ordinals(items: &[u64]) -> Result<()> {
        if items.contains(&0) || items.iter().collect::<BTreeSet<_>>().len() != items.len() {
            Err(invalid("phase ordinals must be distinct and positive"))
        } else {
            Ok(())
        }
    }
    fn publications(items: &[Publication]) -> Result<()> {
        for p in items {
            if !task_id(&p.task) || !line(&p.phase) {
                return Err(invalid("publication locator"));
            }
            p.basis.validate()?;
        }
        Ok(())
    }
    fn mappings(items: &[Mapping]) -> Result<()> {
        for m in items {
            for i in [&m.sender, &m.receiver] {
                if !text(&i.host) || !text(&i.kind) || !text(&i.path) {
                    return Err(invalid("mapping identity"));
                }
            }
        }
        Ok(())
    }
    match &n.outputs {
        PhaseOutputs::Intent(_) => {}
        PhaseOutputs::Items(o) => {
            ordinals(&o.items)?;
            for a in &o.artifacts {
                a.validate()?;
            }
            for r in &o.resolutions {
                r.bad.basis.validate()?;
                ordinals(&r.successors)?;
                if r.bad.ordinal == 0 || !line(&r.reason) {
                    return Err(invalid("resolution relation"));
                }
            }
        }
        PhaseOutputs::Receiver(o) => {
            ordinals(&o.items)?;
            mappings(&o.mapping)?;
            for a in &o.artifacts {
                a.validate()?;
            }
        }
        PhaseOutputs::Sender(o) => {
            ordinals(&o.items)?;
            mappings(&o.mapping)?;
            o.receiver_basis.validate()?;
        }
        PhaseOutputs::Completed(o) => {
            if ![
                "verified",
                "accounted_unknown",
                "no_local_items",
                "transferred",
                "reconciled",
            ]
            .contains(&o.outcome.as_str())
                || o.checkpoint == Some(0)
            {
                return Err(invalid("completion outcome"));
            }
            publications(&o.publications)?;
        }
        PhaseOutputs::Incomplete(o) => {
            if o.attempt == 0
                || !line(&o.previous_phase)
                || !line(&o.action)
                || o.checkpoint == Some(0)
            {
                return Err(invalid("incomplete attempt"));
            }
        }
        PhaseOutputs::ReconcileIntent(o) => {
            o.directive.validate()?;
            OperationKey {
                coordinator: n.key.coordinator.clone(),
                operation_id: o.reconciliation_id.clone(),
            }
            .validate()?;
        }
        PhaseOutputs::Ready(o) => {
            if o.unresolved.iter().any(|a| !text(a)) {
                return Err(invalid("empty unresolved action"));
            }
            o.directive.validate()?;
            OperationKey {
                coordinator: n.key.coordinator.clone(),
                operation_id: o.reconciliation_id.clone(),
            }
            .validate()?;
            ordinals(&o.items)?;
        }
        PhaseOutputs::Reconciled(o) => {
            if o.unresolved.iter().any(|a| !text(a)) {
                return Err(invalid("empty unresolved action"));
            }
            o.directive.validate()?;
            OperationKey {
                coordinator: n.key.coordinator.clone(),
                operation_id: o.reconciliation_id.clone(),
            }
            .validate()?;
            publications(&o.ready_bases)?;
        }
    }
    Ok(n)
}
pub fn decode_checkpoint(raw: &str) -> Result<CheckpointNote> {
    let n: CheckpointNote = decode_request(raw.as_bytes())?;
    n.operation.validate()?;
    crate::time::parse(&n.observed_at)?;
    if !line(&n.host)
        || n.observer.as_deref().is_some_and(|o| !line(o))
        || n.actions.iter().any(|a| !text(a))
    {
        return Err(invalid("checkpoint metadata"));
    }

    if n.version != 1 {
        return Err(invalid("unsupported_version"));
    }
    if n.host != n.scope.host
        || n.scope.mode != "all_known_kept_on_host"
        || n.scope.other_hosts != "outside_observation"
        || (n.complete && (n.basis.is_none() || n.counts.is_none()))
    {
        return Err(invalid("checkpoint shape"));
    }
    if let Some(b) = &n.basis {
        b.validate()?
    }
    Ok(n)
}
pub fn unique_identities(items: &[Identity]) -> Result<()> {
    if items.iter().collect::<BTreeSet<_>>().len() != items.len() {
        return Err(invalid("duplicate identities"));
    }
    Ok(())
}
fn inputs_valid(inputs: &[Input]) -> Result<()> {
    let mut seen = BTreeSet::new();
    for i in inputs {
        i.basis.validate()?;
        if !task_id(&i.task) || !seen.insert(&i.task) {
            return Err(invalid("input identity"));
        }
    }
    Ok(())
}
impl Declaration {
    pub fn record(&self, host: &str, owner: &str) -> Result<RetentionRecord> {
        let r = RetentionRecord {
            version: Some(1),
            host: host.into(),
            kind: self.kind.clone(),
            path: self.path.clone(),
            state: "kept".into(),
            verification: "unknown".into(),
            purpose: self.purpose.clone(),
            next_owner: format!("task:{owner}"),
            cleanup_trigger: self.cleanup_trigger.clone(),
            sha256: if self.kind == "worktree" {
                FieldString::Absent
            } else {
                FieldString::Null
            },
            manifest: if self.kind == "scratch" {
                FieldString::Null
            } else {
                FieldString::Absent
            },
            handoff: None,
            verification_action: Some("Inspect the declared retained item".into()),
        };
        r.validate()?;
        Ok(r)
    }
}
impl ArtifactLocator {
    pub fn validate(&self) -> Result<()> {
        match self {
            Self::Git {
                basis,
                path,
                sha256,
            } => {
                basis.validate()?;
                if !member_path(path) || !digest(sha256) {
                    return Err(invalid("artifact locator"));
                }
            }
            Self::Attachment {
                task,
                name,
                basis,
                sha256,
            } => {
                if let Some(basis) = basis {
                    basis.validate()?;
                }
                if !task_id(task) || !digest(sha256) {
                    return Err(invalid("attachment locator"));
                }
                crate::attachments::validate_name(name)?;
            }
            Self::Directory {
                host,
                path,
                manifest,
            } => {
                if !line(host)
                    || !location(path)
                    || matches!(manifest.as_ref(), Self::Directory { .. })
                {
                    return Err(invalid("preserved directory"));
                }
                manifest.validate()?;
            }
        }
        Ok(())
    }
}
impl CheckpointRequest {
    pub fn validate(&self) -> Result<()> {
        if self.version != 1 || self.inputs.len() != 1 || !line(&self.host) {
            return Err(invalid("checkpoint request"));
        }
        inputs_valid(&self.inputs)?;
        OperationKey {
            coordinator: self.inputs[0].task.clone(),
            operation_id: self.operation_id.clone(),
        }
        .validate()?;
        let mut ids = Vec::new();
        for d in &self.declarations {
            ids.push(d.record(&self.host, &self.inputs[0].task)?.identity());
        }
        unique_identities(&ids)?;
        for p in &self.preserved_previous {
            p.artifact.external()?;
        }
        for r in &self.resolutions {
            r.bad.basis.validate()?;
            if r.bad.ordinal == 0 || !line(&r.reason) {
                return Err(invalid("resolution"));
            }
            for d in &r.declarations {
                d.record(&self.host, &self.inputs[0].task)?;
            }
        }
        Ok(())
    }
}
impl TransferRequest {
    pub fn validate(&self) -> Result<()> {
        if self.version != 1
            || self.inputs.len() != 2
            || self.items.is_empty()
            || !line(&self.host)
            || !line(&self.purpose)
            || !line(&self.cleanup_trigger)
            || self.cleanup_trigger == "none"
        {
            return Err(invalid("transfer request"));
        }
        inputs_valid(&self.inputs)?;
        OperationKey {
            coordinator: self.inputs[0].task.clone(),
            operation_id: self.operation_id.clone(),
        }
        .validate()?;
        unique_identities(&self.items)?;
        for i in &self.items {
            if i.host != self.host {
                return Err(invalid("remote transfer unsupported"));
            }
            Declaration {
                kind: i.kind.clone(),
                path: i.path.clone(),
                purpose: self.purpose.clone(),
                cleanup_trigger: self.cleanup_trigger.clone(),
            }
            .record(&self.host, &self.inputs[1].task)?;
        }
        Ok(())
    }
}
impl ReconcileRequest {
    pub fn validate(&self) -> Result<()> {
        self.operation.validate()?;
        OperationKey {
            coordinator: self.operation.coordinator.clone(),
            operation_id: self.reconciliation_id.clone(),
        }
        .validate()?;
        inputs_valid(&self.inputs)?;
        if self.version != 1
            || self.inputs.is_empty()
            || self.inputs.len() > 2
            || self.inputs[0].task != self.operation.coordinator
            || !line(&self.reason)
        {
            return Err(invalid("reconciliation request"));
        }
        Ok(())
    }
}

pub fn validate_transition(previous: Option<&OperationNote>, n: &OperationNote) -> Result<()> {
    let allowed = match n.phase.as_str() {
        "intent" => previous.is_none(),
        "items_published" => previous.is_some_and(|p| {
            matches!(
                p.phase.as_str(),
                "intent" | "items_published" | "incomplete"
            )
        }),
        "receiver_published" | "sender_released" => {
            previous.is_some_and(|p| matches!(p.phase.as_str(), "intent" | "incomplete"))
        }
        "completed" => previous.is_some_and(|p| {
            matches!(
                p.phase.as_str(),
                "intent"
                    | "items_published"
                    | "receiver_published"
                    | "sender_released"
                    | "incomplete"
            )
        }),
        "incomplete" | "reconcile_intent" => previous.is_some_and(|p| {
            !matches!(p.phase.as_str(), "completed" | "reconciled")
                && (n.phase != "reconcile_intent" || p.phase != "sender_released")
        }),
        "reconcile_ready" => {
            previous.is_some_and(|p| matches!(p.phase.as_str(), "reconcile_intent" | "incomplete"))
        }
        "reconciled" => previous.is_some_and(|p| p.phase == "reconcile_ready"),
        _ => false,
    };
    if !allowed
        || previous.is_some_and(|p| {
            p.request != n.request || p.input_bases != n.input_bases || p.host != n.host
        })
    {
        return Err(invalid("conflicting operation history"));
    }
    Ok(())
}

impl ArtifactLocator {
    pub fn pinned(&self, task: &str, context: &Basis) -> Result<Self> {
        match self {
            Self::Attachment {
                task: owner,
                name,
                basis: None,
                sha256,
            } if owner == task => Ok(Self::Attachment {
                task: owner.clone(),
                name: name.clone(),
                basis: Some(context.clone()),
                sha256: sha256.clone(),
            }),
            Self::Attachment { basis: None, .. } => Err(invalid(
                "foreign attachment requires an explicit publication basis",
            )),
            _ => {
                self.validate()?;
                Ok(self.clone())
            }
        }
    }
    pub fn external(&self) -> Result<()> {
        self.validate()?;
        match self {
            Self::Attachment { basis: None, .. } => Err(invalid(
                "request artifacts require an explicit immutable basis",
            )),
            Self::Directory { manifest, .. } => manifest.external(),
            _ => Ok(()),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct MutationResult {
    pub version: u8,
    pub operation: OperationKey,
    pub outcome: String,
    pub publications: Vec<Publication>,
    pub counts: Counts,
    pub actions: Vec<String>,
    pub metrics: super::verify::Metrics,
    pub warnings: Vec<String>,
}
