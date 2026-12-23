//! The `quiet-job.v1` file: what each phase of a queued job needs, what may be adjusted and
//! what must stay fixed. Parsing is strict (an unknown or missing field is refused) and
//! reads nothing but the text; whether a declared fact holds is `super::checks`'s to say.
//! See docs/quiet-jobs.md.

use crate::entries::{CommitPinSubject, DigestPinSubject, Subject};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const SCHEMA: &str = "quiet-job.v1";
/// A phase name goes into the launcher's 64-byte dispatch id beside a window, a task and
/// an ordinal.
const PHASE_NAME_MAX: usize = 20;
const NAME_MAX: usize = 40;
/// Thirty days: far past any real phase, and small enough that totals cannot overflow.
const MINUTES_MAX: u32 = 43_200;
/// A window ends at the next occurrence of a wall-clock time, so it is under a day long.
const WINDOW_MINUTES_MAX: u32 = 1_440;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Declaration {
    pub schema: String,
    pub task: String,
    /// Absolute; relative paths elsewhere in the file resolve against it.
    pub cwd: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    #[serde(default)]
    pub approval: Vec<Approval>,
    #[serde(default)]
    pub input: Vec<Input>,
    #[serde(default)]
    pub alternative: Vec<Alternative>,
    pub phase: Vec<Phase>,
    #[serde(default)]
    pub needs: Vec<Need>,
    #[serde(default)]
    pub ask: Vec<Ask>,
}

/// An accepted approval of another document that this declaration implements.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Approval {
    pub decision: String,
    pub subject: PinSubject,
    /// The limits carried from the approved document.
    #[serde(default)]
    pub fixed: Vec<Fixed>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempts: Option<Attempts>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PinSubject {
    Commit(CommitPinSubject),
    Digest(DigestPinSubject),
}

impl PinSubject {
    pub fn matches(&self, subject: &Subject) -> bool {
        match (self, subject) {
            (PinSubject::Commit(mine), Subject::CommitPin(pinned)) => mine == pinned,
            (PinSubject::Digest(mine), Subject::DigestPin(pinned)) => mine == pinned,
            _ => false,
        }
    }

    /// Whether both name the same bytes, however the repository or path is spelled.
    pub fn same_content(&self, subject: &Subject) -> bool {
        match (self, subject) {
            (PinSubject::Commit(mine), Subject::CommitPin(pinned)) => {
                mine.commit == pinned.commit && mine.path == pinned.path
            }
            (PinSubject::Digest(mine), Subject::DigestPin(pinned)) => mine.sha256 == pinned.sha256,
            _ => false,
        }
    }
}

/// A count an approval allows across windows, and what was used before the first one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Attempts {
    pub allowed: u32,
    pub used: u32,
    pub evidence: String,
}

/// What must hold before a launch or a resume. Exactly one of `pin`, `file` (with
/// `sha256`) or `command`; tasks answers the first two and never runs the third.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Input {
    pub name: String,
    pub when: When,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<Vec<String>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum When {
    Launch,
    Resume,
    Both,
}

/// A replacement for named inputs and phase commands that an `ask` choice can select.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Alternative {
    pub name: String,
    /// The label the result carries when this alternative ran.
    pub label: String,
    #[serde(default)]
    pub replaces: Vec<String>,
    #[serde(default)]
    pub input: Vec<Input>,
    #[serde(default)]
    pub run: Vec<AlternativeRun>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AlternativeRun {
    pub phase: String,
    pub run: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Phase {
    pub name: String,
    pub kind: PhaseKind,
    #[serde(default)]
    pub after: Vec<String>,
    pub run: Vec<String>,
    pub pilot: Pilot,
    pub resources: Resources,
    pub expected_minutes: u32,
    /// The most work a stop can lose.
    pub unit_minutes: u32,
    /// The longest single launch before a clean checkpoint.
    pub pass_minutes: u32,
    pub stop: Stop,
    pub resumable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<Vec<String>>,
    /// Absent means the phase's log.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<String>,
    pub stall_minutes: u32,
    pub outcomes: Outcomes,
    #[serde(default = "default_refusal_retries")]
    pub refusal_retries: u32,
    #[serde(default)]
    pub fixed: Vec<Fixed>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disturbance: Option<Disturbance>,
}

fn default_refusal_retries() -> u32 {
    2
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PhaseKind {
    Shareable,
    Exclusive,
}

/// The same command with `HOST_LAUNCH_PILOT=1`, which the launcher matches by the
/// command's digest; only its length is the declaration's to state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pilot {
    pub minutes: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Resources {
    pub kind: ResourceKind,
    pub cpus: Cpus,
    /// One value in host-budget's size grammar, such as `24G`.
    pub memory: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ResourceKind {
    Native,
    Container,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cpus {
    pub min: u32,
    pub want: u32,
    pub max: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stop {
    pub signal: Signal,
    /// How long the phase needs to checkpoint after the signal.
    pub minutes: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Signal {
    #[serde(rename = "SIGTERM")]
    Term,
    #[serde(rename = "SIGINT")]
    Int,
    #[serde(rename = "SIGHUP")]
    Hup,
    #[serde(rename = "SIGUSR1")]
    Usr1,
    #[serde(rename = "SIGUSR2")]
    Usr2,
}

/// Exit statuses by meaning; one listed nowhere is a failure.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Outcomes {
    pub done: Vec<u8>,
    #[serde(default)]
    pub checkpoint: Vec<u8>,
    #[serde(default)]
    pub refused: Vec<u8>,
    #[serde(default)]
    pub disturbed: Vec<u8>,
}

/// Something that must not change, who may relax it, and where it came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fixed {
    pub name: String,
    pub what: String,
    pub kind: FixedKind,
    pub basis: Basis,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FixedKind {
    /// The operator may relax it at opening.
    Human,
    /// Guards the host, data or money; nothing relaxes it inside a window.
    Protective,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Basis {
    Agent(AgentBasis),
    Words(WordsBasis),
    Decision(DecisionBasis),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AgentBasis {
    #[serde(rename = "agent")]
    Agent,
}

/// The user's own words and where they were said.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WordsBasis {
    pub words: String,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecisionBasis {
    pub decision: String,
}

/// What voids an attempt, stated before it runs, and how often a void one reruns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Disturbance {
    pub events: Vec<DisturbanceEvent>,
    #[serde(default = "default_reruns")]
    pub reruns: u32,
}

fn default_reruns() -> u32 {
    1
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DisturbanceEvent {
    /// A timer-activated service started.
    TimerService,
    /// A unit held for the phase started.
    HeldUnit,
    /// A unit restarted.
    UnitRestart,
}

/// Something outside every window's action classes, so no window can supply it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Need {
    pub class: NeedClass,
    pub why: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NeedClass {
    Root,
    Person,
    Desktop,
    Tty,
    Spend,
    ExternalService,
    Push,
    Publish,
    Activate,
    Delete,
}

/// A question for the operator at opening.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ask {
    pub name: String,
    pub question: String,
    pub choice: Vec<Choice>,
    pub recommend: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Choice {
    pub name: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alternative: Option<String>,
}

/// A well-formed declaration and what its preparer should know about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parsed {
    pub declaration: Declaration,
    pub warnings: Vec<String>,
}

impl Declaration {
    /// The expected minutes of every phase together.
    pub fn expected_minutes(&self) -> u32 {
        self.phase.iter().map(|phase| phase.expected_minutes).sum()
    }
}

/// Reads a declaration, or every problem found in it, each naming its field.
pub fn parse(text: &str) -> Result<Parsed, Vec<String>> {
    let declaration: Declaration =
        toml::from_str(text).map_err(|error| vec![located(text, &error)])?;
    let problems = Problems::of(&declaration);
    if problems.found.is_empty() {
        Ok(Parsed {
            warnings: warnings(&declaration),
            declaration,
        })
    } else {
        Err(problems.found)
    }
}

/// The parser's message with the line it points at, since a wrong type's message does not
/// name its field.
fn located(text: &str, error: &toml::de::Error) -> String {
    let message = error.message().trim().replace('\n', " ");
    let Some(span) = error.span() else {
        return message;
    };
    let start = span.start.min(text.len());
    let number = text.as_bytes()[..start]
        .iter()
        .filter(|byte| **byte == b'\n')
        .count();
    let line = text.lines().nth(number).unwrap_or_default().trim();
    format!("line {} ({line}): {message}", number + 1)
}

#[derive(Default)]
struct Problems {
    found: Vec<String>,
}

impl Problems {
    fn of(declaration: &Declaration) -> Problems {
        let mut problems = Problems::default();
        problems.header(declaration);
        problems.approvals(&declaration.approval);
        let inputs = problems.inputs("input", &declaration.input, &mut BTreeSet::new());
        problems.phases(&declaration.phase);
        problems.alternatives(declaration, inputs);
        for (index, need) in declaration.needs.iter().enumerate() {
            problems.text(&format!("needs[{index}].why"), &need.why);
        }
        problems.asks(declaration);
        problems
    }

    fn add(&mut self, field: &str, detail: impl std::fmt::Display) {
        self.found.push(format!("{field}: {detail}"));
    }

    fn text(&mut self, field: &str, value: &str) {
        if value.trim().is_empty() {
            self.add(field, "must not be blank");
        } else if value.contains(['\n', '\r', '\0']) {
            self.add(field, "must be one line");
        }
    }

    fn name(&mut self, field: &str, value: &str, max: usize) {
        let bytes = value.as_bytes();
        let valid = !bytes.is_empty()
            && bytes.len() <= max
            && bytes[0] != b'-'
            && bytes
                .iter()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'-');
        if !valid {
            self.add(
                field,
                format!("{value:?} must be 1 to {max} of a-z, 0-9 and '-', not starting with '-'"),
            );
        }
    }

    fn argv(&mut self, field: &str, argv: &[String]) {
        if argv.first().is_none_or(|program| program.trim().is_empty()) {
            self.add(field, "must start with a program");
        } else if argv.iter().any(|word| word.contains('\0')) {
            self.add(field, "must not hold a NUL");
        }
    }

    fn minutes(&mut self, field: &str, value: u32) {
        if !(1..=MINUTES_MAX).contains(&value) {
            self.add(
                field,
                format!("{value} must be 1 to {MINUTES_MAX} whole minutes"),
            );
        }
    }

    fn uuid(&mut self, field: &str, value: &str) {
        if let Err(error) = crate::entries::parse_uuidv4(value) {
            self.add(field, error);
        }
    }

    fn header(&mut self, declaration: &Declaration) {
        if declaration.schema != SCHEMA {
            self.add(
                "schema",
                format!("{:?} is not {SCHEMA:?}", declaration.schema),
            );
        }
        if let Err(error) = crate::model::TaskId::parse(&declaration.task) {
            self.add("task", error);
        }
        self.text("cwd", &declaration.cwd);
        if !declaration.cwd.starts_with('/') {
            self.add("cwd", format!("{:?} must be absolute", declaration.cwd));
        }
        if let Some(revision) = &declaration.revision
            && !crate::entries::is_git_commit_hex(revision)
        {
            self.add(
                "revision",
                format!("{revision:?} must be a full lowercase commit id"),
            );
        }
    }

    fn approvals(&mut self, approvals: &[Approval]) {
        let mut seen = BTreeSet::new();
        for (index, approval) in approvals.iter().enumerate() {
            let field = format!("approval[{index}]");
            self.uuid(&format!("{field}.decision"), &approval.decision);
            if !seen.insert(&approval.decision) {
                self.add(
                    &format!("{field}.decision"),
                    format!("{} is cited twice", approval.decision),
                );
            }
            let valid = match &approval.subject {
                PinSubject::Commit(pin) => {
                    !pin.repo.trim().is_empty()
                        && !pin.path.trim().is_empty()
                        && crate::entries::is_git_commit_hex(&pin.commit)
                }
                PinSubject::Digest(pin) => {
                    !pin.path.trim().is_empty() && crate::entries::is_sha256_hex(&pin.sha256)
                }
            };
            if !valid {
                self.add(
                    &format!("{field}.subject"),
                    "must repeat the decision's pin: repo, path and a full commit, or path and sha256",
                );
            }
            self.fixed(&field, &approval.fixed);
            if let Some(attempts) = &approval.attempts {
                self.text(&format!("{field}.attempts.evidence"), &attempts.evidence);
                if attempts.used > attempts.allowed {
                    self.add(
                        &format!("{field}.attempts.used"),
                        format!(
                            "{} is more than the {} allowed",
                            attempts.used, attempts.allowed
                        ),
                    );
                }
            }
        }
    }

    fn fixed(&mut self, owner: &str, entries: &[Fixed]) {
        let mut seen = BTreeSet::new();
        for (index, fixed) in entries.iter().enumerate() {
            let field = format!("{owner}.fixed[{index}]");
            self.name(&format!("{field}.name"), &fixed.name, NAME_MAX);
            if !seen.insert(&fixed.name) {
                self.add(
                    &format!("{field}.name"),
                    format!("{:?} is used twice", fixed.name),
                );
            }
            self.text(&format!("{field}.what"), &fixed.what);
            match &fixed.basis {
                Basis::Agent(_) => {}
                Basis::Words(basis) => {
                    self.text(&format!("{field}.basis.words"), &basis.words);
                    self.text(&format!("{field}.basis.source"), &basis.source);
                }
                Basis::Decision(basis) => {
                    self.uuid(&format!("{field}.basis.decision"), &basis.decision);
                }
            }
        }
    }

    /// Checks each input and returns the names of the well-formed ones. `seen` spans the
    /// file, so a row's name always says which input it answers.
    fn inputs<'a>(
        &mut self,
        owner: &str,
        inputs: &'a [Input],
        seen: &mut BTreeSet<&'a str>,
    ) -> BTreeSet<&'a str> {
        let mut names = BTreeSet::new();
        for (index, input) in inputs.iter().enumerate() {
            let field = format!("{owner}[{index}]");
            self.name(&format!("{field}.name"), &input.name, NAME_MAX);
            if !seen.insert(&input.name) {
                self.add(
                    &format!("{field}.name"),
                    format!("{:?} is used twice", input.name),
                );
            }
            names.insert(input.name.as_str());
            match (&input.pin, &input.file, &input.sha256, &input.command) {
                (Some(pin), None, None, None) => {
                    if let Err(error) = crate::pin::parse_declared_pin(pin) {
                        self.add(&format!("{field}.pin"), error);
                    }
                }
                (None, Some(file), Some(sha256), None) => {
                    self.text(&format!("{field}.file"), file);
                    if !crate::entries::is_sha256_hex(sha256) {
                        self.add(
                            &format!("{field}.sha256"),
                            format!("{sha256:?} must be 64 lowercase hex digits"),
                        );
                    }
                }
                (None, None, None, Some(command)) => {
                    self.argv(&format!("{field}.command"), command);
                }
                _ => self.add(
                    &field,
                    "needs exactly one of pin, file with sha256, or command",
                ),
            }
        }
        names
    }

    fn phases(&mut self, phases: &[Phase]) {
        if phases.is_empty() {
            self.add("phase", "at least one is needed");
        }
        let mut after: BTreeMap<&str, &[String]> = BTreeMap::new();
        for (index, phase) in phases.iter().enumerate() {
            let field = format!("phase[{index}]");
            self.name(&format!("{field}.name"), &phase.name, PHASE_NAME_MAX);
            if after.insert(&phase.name, &phase.after).is_some() {
                self.add(
                    &format!("{field}.name"),
                    format!("{:?} is used twice", phase.name),
                );
            }
        }
        for phase in phases {
            let field = format!("phase {:?} after", phase.name);
            for name in &phase.after {
                if !after.contains_key(name.as_str()) {
                    self.add(&field, format!("{name:?} is not a phase"));
                }
            }
            if waits_for_itself(&phase.name, &after) {
                self.add(&field, "the phase waits for itself");
            }
            self.phase(phase);
        }
    }

    fn phase(&mut self, phase: &Phase) {
        let field = |name: &str| format!("phase {:?} {name}", phase.name);
        self.argv(&field("run"), &phase.run);
        self.minutes(&field("pilot.minutes"), phase.pilot.minutes);
        let cpus = &phase.resources.cpus;
        if cpus.min == 0 || cpus.min > cpus.want || cpus.want > cpus.max {
            self.add(
                &field("resources.cpus"),
                format!(
                    "min {}, want {}, max {} must satisfy 1 <= min <= want <= max",
                    cpus.min, cpus.want, cpus.max
                ),
            );
        }
        if !is_size(&phase.resources.memory) {
            self.add(
                &field("resources.memory"),
                format!(
                    "{:?} must be a whole number above 0 and one of K, M, G, T, such as 24G",
                    phase.resources.memory
                ),
            );
        }
        for (name, value) in [
            ("expected_minutes", phase.expected_minutes),
            ("unit_minutes", phase.unit_minutes),
            ("pass_minutes", phase.pass_minutes),
            ("stop.minutes", phase.stop.minutes),
            ("stall_minutes", phase.stall_minutes),
        ] {
            self.minutes(&field(name), value);
        }
        if phase.unit_minutes > phase.pass_minutes {
            self.add(
                &field("unit_minutes"),
                format!(
                    "{} is longer than pass_minutes {}, so no pass could finish a unit",
                    phase.unit_minutes, phase.pass_minutes
                ),
            );
        }
        if let Some(state) = &phase.state {
            self.text(&field("state"), state);
        }
        if let Some(count) = &phase.count {
            self.argv(&field("count"), count);
        }
        if let Some(progress) = &phase.progress {
            self.text(&field("progress"), progress);
        }
        self.outcomes(phase);
        self.resumption(phase);
        self.disturbance(phase);
        self.fixed(&format!("phase {:?}", phase.name), &phase.fixed);
    }

    fn outcomes(&mut self, phase: &Phase) {
        let field = format!("phase {:?} outcomes", phase.name);
        let outcomes = &phase.outcomes;
        if outcomes.done.is_empty() {
            self.add(&format!("{field}.done"), "needs an exit status");
        }
        let mut seen = BTreeSet::new();
        for status in [
            &outcomes.done,
            &outcomes.checkpoint,
            &outcomes.refused,
            &outcomes.disturbed,
        ]
        .into_iter()
        .flatten()
        {
            if !seen.insert(status) {
                self.add(&field, format!("exit status {status} has two meanings"));
            }
        }
    }

    /// A resumable phase says where its work survives, how to count it and how it exits at
    /// a checkpoint; one that is not loses the whole run at a stop.
    fn resumption(&mut self, phase: &Phase) {
        let field = |name: &str| format!("phase {:?} {name}", phase.name);
        if phase.resumable {
            for (name, missing) in [
                ("state", phase.state.is_none()),
                ("count", phase.count.is_none()),
                ("outcomes.checkpoint", phase.outcomes.checkpoint.is_empty()),
            ] {
                if missing {
                    self.add(&field(name), "is needed when resumable = true");
                }
            }
            return;
        }
        if !phase.outcomes.checkpoint.is_empty() {
            self.add(&field("outcomes.checkpoint"), "needs resumable = true");
        }
        if phase.unit_minutes < phase.expected_minutes {
            self.add(
                &field("unit_minutes"),
                format!(
                    "{} is shorter than expected_minutes {}, but a phase that is not \
                     resumable loses its whole run at a stop",
                    phase.unit_minutes, phase.expected_minutes
                ),
            );
        }
    }

    fn disturbance(&mut self, phase: &Phase) {
        let field = format!("phase {:?} disturbance", phase.name);
        match &phase.disturbance {
            None if phase.kind == PhaseKind::Exclusive => self.add(
                &field,
                "is needed on an exclusive phase; events = [] says nothing voids it",
            ),
            None if !phase.outcomes.disturbed.is_empty() => {
                self.add(&field, "is needed when outcomes.disturbed is set");
            }
            Some(disturbance) => {
                let distinct: BTreeSet<_> = disturbance.events.iter().collect();
                if distinct.len() != disturbance.events.len() {
                    self.add(&format!("{field}.events"), "an event is listed twice");
                }
            }
            None => {}
        }
    }

    fn alternatives<'a>(&mut self, declaration: &'a Declaration, inputs: BTreeSet<&'a str>) {
        let mut names = BTreeSet::new();
        let mut seen = inputs.clone();
        for (index, alternative) in declaration.alternative.iter().enumerate() {
            let field = format!("alternative[{index}]");
            self.name(&format!("{field}.name"), &alternative.name, NAME_MAX);
            if !names.insert(&alternative.name) {
                self.add(
                    &format!("{field}.name"),
                    format!("{:?} is used twice", alternative.name),
                );
            }
            self.text(&format!("{field}.label"), &alternative.label);
            if alternative.replaces.is_empty() && alternative.run.is_empty() {
                self.add(&field, "replaces no input and no run");
            }
            for name in &alternative.replaces {
                if !inputs.contains(name.as_str()) {
                    self.add(
                        &format!("{field}.replaces"),
                        format!("{name:?} is not a declared input"),
                    );
                }
            }
            self.inputs(&format!("{field}.input"), &alternative.input, &mut seen);
            let mut phases = BTreeSet::new();
            for (index, run) in alternative.run.iter().enumerate() {
                let field = format!("{field}.run[{index}]");
                if !declaration
                    .phase
                    .iter()
                    .any(|phase| phase.name == run.phase)
                {
                    self.add(
                        &format!("{field}.phase"),
                        format!("{:?} is not a phase", run.phase),
                    );
                }
                if !phases.insert(&run.phase) {
                    self.add(
                        &format!("{field}.phase"),
                        format!("{:?} is replaced twice", run.phase),
                    );
                }
                self.argv(&format!("{field}.run"), &run.run);
            }
        }
    }

    fn asks(&mut self, declaration: &Declaration) {
        let mut names = BTreeSet::new();
        for (index, ask) in declaration.ask.iter().enumerate() {
            let field = format!("ask[{index}]");
            self.name(&format!("{field}.name"), &ask.name, NAME_MAX);
            if !names.insert(&ask.name) {
                self.add(
                    &format!("{field}.name"),
                    format!("{:?} is used twice", ask.name),
                );
            }
            self.text(&format!("{field}.question"), &ask.question);
            if ask.choice.len() < 2 {
                self.add(&format!("{field}.choice"), "needs at least two choices");
            }
            let mut choices = BTreeSet::new();
            for (index, choice) in ask.choice.iter().enumerate() {
                let field = format!("{field}.choice[{index}]");
                self.name(&format!("{field}.name"), &choice.name, NAME_MAX);
                if !choices.insert(&choice.name) {
                    self.add(
                        &format!("{field}.name"),
                        format!("{:?} is used twice", choice.name),
                    );
                }
                self.text(&format!("{field}.text"), &choice.text);
                if let Some(name) = &choice.alternative
                    && !declaration
                        .alternative
                        .iter()
                        .any(|alternative| alternative.name == *name)
                {
                    self.add(
                        &format!("{field}.alternative"),
                        format!("{name:?} is not a declared alternative"),
                    );
                }
            }
            if !choices.contains(&ask.recommend) {
                self.add(
                    &format!("{field}.recommend"),
                    format!("{:?} is not one of the choices", ask.recommend),
                );
            }
        }
    }
}

fn waits_for_itself(start: &str, after: &BTreeMap<&str, &[String]>) -> bool {
    let mut seen = BTreeSet::new();
    let mut open: Vec<&str> = vec![start];
    while let Some(name) = open.pop() {
        for next in after.get(name).copied().unwrap_or_default() {
            if next == start {
                return true;
            }
            if seen.insert(next.as_str()) {
                open.push(next);
            }
        }
    }
    false
}

/// host-budget's size: digits and one binary unit, above zero.
fn is_size(text: &str) -> bool {
    text.strip_suffix(['K', 'M', 'G', 'T'])
        .filter(|digits| digits.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|digits| digits.parse::<u32>().ok())
        .is_some_and(|value| value > 0)
}

fn warnings(declaration: &Declaration) -> Vec<String> {
    let mut found = Vec::new();
    let mut agent = |owner: &str, entries: &[Fixed]| {
        for fixed in entries {
            if matches!(fixed.basis, Basis::Agent(_)) {
                found.push(format!(
                    "{owner} fixed {:?} was written by the preparing agent, not the user; it \
                     binds unless the operator relaxes it at opening",
                    fixed.name
                ));
            }
        }
    };
    for approval in &declaration.approval {
        agent(&format!("approval {}", approval.decision), &approval.fixed);
    }
    for phase in &declaration.phase {
        agent(&format!("phase {:?}", phase.name), &phase.fixed);
    }
    for approval in &declaration.approval {
        if approval.fixed.is_empty() && approval.attempts.is_none() {
            found.push(format!(
                "approval {} carries no limit; confirm the approved document sets none",
                approval.decision
            ));
        }
    }
    let pinned = declaration.input.iter().any(|input| input.pin.is_some());
    if declaration.revision.is_some() && !pinned {
        found.push(
            "revision is declared but no input pins the checkout; add a pin such as \
             HEAD@<commit> to have a changed worktree caught"
                .into(),
        );
    }
    for phase in &declaration.phase {
        if phase.unit_minutes + phase.stop.minutes >= WINDOW_MINUTES_MAX {
            found.push(format!(
                "phase {:?} needs {} minutes for one unit and its stop, longer than any \
                 window; split the unit",
                phase.name,
                phase.unit_minutes + phase.stop.minutes
            ));
        }
    }
    for alternative in &declaration.alternative {
        let selected = declaration
            .ask
            .iter()
            .flat_map(|ask| &ask.choice)
            .any(|choice| choice.alternative.as_ref() == Some(&alternative.name));
        if !selected {
            found.push(format!(
                "alternative {:?} is selected by no ask choice, so it can never run",
                alternative.name
            ));
        }
    }
    found
}
