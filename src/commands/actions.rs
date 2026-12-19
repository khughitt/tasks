//! Project existing read-side predicates into action explanations for a captured scan.

use crate::claims::{ClaimSnapshot, Liveness, Park, Reason, WaitingOn};
use crate::dependency::{self, Verdict};
use crate::hierarchy::HierarchyView;
use crate::model::{Status, Task, TaskId};
use crate::output::{
    ActionActor, ActionEvidence, ActionExplanation, ActionKind, AnswerSubject, CurateWindow,
};
use crate::pin::ValidityStatus;
use crate::registry::Registry;
use crate::repo::Project;
use crate::review::{DepState, ReviewReason};
use serde_json::{Value, json};
use std::collections::HashMap;
use time::OffsetDateTime;

pub(super) struct Observation<'a> {
    pub registry: &'a Registry,
    pub host: &'a crate::config::HostConfig,
    pub projects: &'a [Project],
    pub scan: &'a [Task],
    pub claims: &'a ClaimSnapshot,
    pub now: OffsetDateTime,
}

/// Caches only the dependency, goal and host evidence requested by projected rows.
pub(super) struct Actions<'a> {
    observation: Observation<'a>,
    hierarchy: &'a HierarchyView<'a>,
    dependencies: HashMap<TaskId, Edge>,
    halts: HashMap<String, Result<crate::halt::HaltSnapshot, String>>,
    holds: Option<HostHolds>,
    membership: Option<crate::membership::Membership<'a>>,
    wait: crate::park_wait::WaitEvaluator,
    observed_at: String,
    hostname: String,
}

struct HostHolds {
    snapshot: crate::holds::HoldSnapshot,
    mine: crate::holds::Mine,
    warnings: Vec<String>,
}

#[derive(Clone)]
struct Edge {
    id: TaskId,
    state: DepState,
    /// An open verdict on a decayed record, which no later work releases.
    decayed: bool,
}

impl<'a> Actions<'a> {
    pub(super) fn new(observation: Observation<'a>, hierarchy: &'a HierarchyView<'a>) -> Self {
        let mut wait = crate::park_wait::WaitEvaluator::new();
        wait.seed_scan(observation.registry, observation.projects, observation.scan);
        Self {
            observed_at: crate::time::format(observation.now),
            hostname: crate::claims::hostname(),
            observation,
            hierarchy,
            dependencies: HashMap::new(),
            halts: HashMap::new(),
            holds: None,
            membership: None,
            wait,
        }
    }

    pub(super) fn hostname(&self) -> &str {
        &self.hostname
    }

    pub(super) fn explain(
        &mut self,
        task: &Task,
        review: Option<ReviewReason>,
    ) -> Vec<ActionExplanation> {
        if task.status == Status::Moved {
            return vec![];
        }
        let id = self.observation.registry.canonical_id(&task.id);
        let goal = crate::hierarchy::is_goal(task, self.hierarchy.child_count(&id) != 0);
        let park = self.observation.claims.park(&task.id);
        let claim = self.claim_reason(task);
        let proposal = crate::proposal::pending(task).map(|text| {
            json!({
                "source":"latest_note", "task":id, "note_index":task.notes.len() - 1,
                "text":text
            })
        });
        let mut actions = self.execution_actions(task, &id, goal, park, claim.as_ref());

        match task.status {
            Status::Idea | Status::Todo | Status::Blocked => {
                if !goal || review.is_some() {
                    actions.push(self.assess(task, &id, review, proposal.as_ref()));
                }
                actions.push(self.curate(task, claim, proposal.as_ref()));
            }
            Status::Shelved => actions.push(self.reconsider(task, review)),
            _ => {}
        }
        if task.status.is_open() {
            for (entry, data) in crate::decisions::actionable_open_decisions(task) {
                let mut signals = Vec::new();
                if let crate::entries::Subject::Scope(scope) = &entry.subject
                    && let Some(open_hash) = scope.scope.as_deref()
                    && open_hash != crate::decisions::task_scope_fingerprint(task)
                {
                    signals.push(evidence(
                        "scope_changed_since_open",
                        json!({"entry": entry.id, "task": id}),
                    ));
                }
                let mut act = explanation(ActionKind::Answer, vec![], signals);
                act.subject = Some(AnswerSubject::Decision {
                    task: id.clone(),
                    entry: entry.id.clone(),
                    kind: data.kind,
                });
                actions.push(act);
            }
            if proposal.is_some() {
                actions.push(answer(AnswerSubject::LatestNote {
                    task: id.clone(),
                    note_index: task.notes.len() - 1,
                }));
            }
            if task.format == 1 && task.awaiting_user {
                actions.push(answer(AnswerSubject::AwaitingUser { task: id.clone() }));
            }
            if let Some(park) = park.filter(|park| {
                park.waiting_on == WaitingOn::User
                    && park.decision_id.is_none()
                    && matches!(
                        park.reason,
                        Some(Reason::Decision | Reason::Review | Reason::Approval)
                    )
            }) {
                actions.push(answer(AnswerSubject::Park {
                    task: id.clone(),
                    host: park.host.clone(),
                    at: park.at.clone(),
                    next_step: park.next_step.clone(),
                }));
            }
        }
        if goal && task.status.is_open() {
            actions.push(self.close_goal(task, &id));
        }
        actions
    }

    pub(super) fn explain_execution(&mut self, task: &Task) -> Vec<ActionExplanation> {
        let id = self.observation.registry.canonical_id(&task.id);
        let goal = crate::hierarchy::is_goal(task, self.hierarchy.child_count(&id) != 0);
        let park = self.observation.claims.park(&task.id);
        let claim = self.claim_reason(task);
        self.execution_actions(task, &id, goal, park, claim.as_ref())
    }

    fn execution_actions(
        &mut self,
        task: &Task,
        id: &TaskId,
        goal: bool,
        park: Option<&Park>,
        claim: Option<&ActionEvidence>,
    ) -> Vec<ActionExplanation> {
        if task.status == Status::Moved || (!task.status.is_open() && task.every.is_none()) {
            return Vec::new();
        }
        let mut reasons = self.execution_reasons(task, id, goal, park, claim);
        let mut signals = Vec::new();
        if let Some(park) = park {
            let authority = crate::park_wait::WaitEvaluator::authority_for(
                self.observation.registry,
                self.observation.projects,
                &task.id.prefix,
            );
            if let Some(wait) =
                self.wait
                    .evaluate_park(self.observation.registry, &authority, task, park)
            {
                let holds_action = park.waiting_on == WaitingOn::Agent
                    && wait
                        .decision
                        .as_ref()
                        .is_some_and(|d| d.state != crate::park_wait::ItemWaitState::Met);
                let item = evidence("park_wait", json!({"host": park.host, "wait": wait}));
                if holds_action {
                    reasons.push(item);
                } else {
                    signals.push(item);
                }
            }
        }
        let mut pickup = reasons.clone();
        if !crate::query::is_candidate(task, self.observation.now)
            && !claim.is_some_and(|reason| reason.code == "already_active")
        {
            pickup.push(self.pickup_lifecycle(task));
        }
        let mut actions = vec![explanation(ActionKind::PickUp, pickup, signals.clone())];
        if park.is_some() || claim.is_some() || task.status == Status::Doing {
            let mut resume = reasons;
            if !super::select::resumable_lifecycle(task) {
                resume.push(self.pickup_lifecycle(task));
            } else if park.is_none() && claim.is_none() {
                resume.push(evidence("evidence_unknown", json!({
                    "task":id, "source":"park", "host":self.hostname, "observed_at":self.observed_at
                })));
            }
            actions.push(explanation(ActionKind::Resume, resume, signals));
        }
        actions
    }

    fn project(&self, prefix: &str) -> Option<&'a Project> {
        self.observation
            .projects
            .iter()
            .find(|project| project.prefix == prefix)
    }

    fn edge(&mut self, stored: &TaskId) -> &Edge {
        let registry = self.observation.registry;
        let canonical = registry.canonical_id(stored);
        self.dependencies
            .entry(canonical.clone())
            .or_insert_with(|| {
                let found = dependency::resolve_canonical(registry, &canonical, |id| {
                    match self.hierarchy.get(id) {
                        Some(task) => Ok(Some(task.clone())),
                        None if self
                            .observation
                            .projects
                            .iter()
                            .any(|p| p.prefix == id.prefix) =>
                        {
                            Ok(None)
                        }
                        None => crate::resolve::resolve_registered_canonical(registry, id),
                    }
                });
                match found {
                    Ok(Some(task)) if dependency::verdict(Some(&task)) == Verdict::Satisfied => {
                        Edge {
                            id: registry.canonical_id(&task.id),
                            state: DepState::Closed {
                                closed: dependency::satisfied_at(&task),
                            },
                            decayed: false,
                        }
                    }
                    Ok(Some(task)) => Edge {
                        id: registry.canonical_id(&task.id),
                        state: DepState::Open,
                        decayed: crate::decayed::is_decayed(&task),
                    },
                    // An optional evidence read cannot change the enclosing command's errors.
                    Ok(None) | Err(_) => Edge {
                        id: canonical,
                        state: DepState::Unresolved,
                        decayed: false,
                    },
                }
            })
    }

    fn dependency_reasons(&mut self, dependencies: &[TaskId]) -> Vec<ActionEvidence> {
        dependencies
            .iter()
            .filter_map(|dependency| {
                let edge = self.edge(dependency);
                let code = match edge.state {
                    DepState::Open if edge.decayed => "dependency_decayed",
                    DepState::Open => "dependency_open",
                    DepState::Unresolved => "dependency_unknown",
                    DepState::Closed { .. } => return None,
                };
                Some(evidence(code, json!({"task":edge.id})))
            })
            .collect()
    }

    fn claim_reason(&self, task: &Task) -> Option<ActionEvidence> {
        let (claim, liveness) = self.observation.claims.get(&task.id)?;
        let mut fact = json!({
            "task":task.id, "host":claim.host, "observed_at":self.observed_at,
            "owner":claim.owner, "seen":claim.seen
        });
        let code = match liveness {
            Liveness::Stale(_) => return None,
            Liveness::Live if task.status == Status::Doing => "already_active",
            Liveness::Live => "claim_held",
            Liveness::Unverifiable(detail) => {
                fact["detail"] = json!(detail);
                "claim_unknown"
            }
        };
        Some(evidence(code, fact))
    }

    fn pickup_lifecycle(&self, task: &Task) -> ActionEvidence {
        let code = match task.status {
            Status::Blocked => "blocked",
            Status::Shelved => "shelved",
            Status::Done if task.every.is_some() => {
                return evidence(
                    "recurrence_not_due",
                    json!({
                        "date":crate::periodic::due(task).map(crate::time::format)
                    }),
                );
            }
            _ => "lifecycle_ineligible",
        };
        evidence(code, json!({"status":task.status}))
    }

    fn execution_reasons(
        &mut self,
        task: &Task,
        id: &TaskId,
        goal: bool,
        park: Option<&Park>,
        claim: Option<&ActionEvidence>,
    ) -> Vec<ActionEvidence> {
        let mut reasons = self.dependency_reasons(&task.depends);
        let validity = self.observation.claims.park_validity(&task.id);
        for (entry, _) in crate::decisions::actionable_open_decisions(task)
            .into_iter()
            .filter(|(_, data)| data.kind == crate::entries::DecisionKind::Drop)
        {
            reasons.push(evidence(
                "decision_open",
                json!({"entry": entry.id, "kind": "drop", "task": id}),
            ));
        }
        if goal {
            reasons.push(evidence("goal", json!({"task":id})));
        }
        if let Some(defer) = self.deferred(task) {
            reasons.push(defer);
        }
        if let Some(lane) = self.hierarchy.paused_lane(id) {
            reasons.push(evidence("lane_paused", json!({"task":lane.id})));
        }
        if let Some(claim) = claim {
            reasons.push(claim.clone());
        }
        if let Some(park) = park.filter(|park| park.waiting_on == WaitingOn::User) {
            let code = if matches!(park.reason, Some(Reason::Quiet | Reason::Environment)) {
                "host_condition"
            } else {
                "user_handoff"
            };
            let mut fact = json!({
                "task":id, "host":park.host, "observed_at":self.observed_at, "at":park.at,
                "next_step":park.next_step
            });
            if code == "host_condition" {
                if let Some(conditions) = &park.conditions {
                    fact["conditions"] = json!(conditions);
                }
                if let Some(validity) = validity {
                    fact["validity_status"] = json!(validity.status);
                }
            }
            reasons.push(evidence(code, fact));
        }
        if let Some(park) = park
            && let Some(validity) = validity.filter(|v| v.status == ValidityStatus::Invalidated)
        {
            reasons.push(evidence(
                "park_invalidated",
                json!({
                    "task":id, "host":park.host, "observed_at":self.observed_at, "at":park.at,
                    "checks":validity.checks_with(ValidityStatus::Invalidated).collect::<Vec<_>>()
                }),
            ));
        }
        if let Some(project) = self.project(&id.prefix) {
            self.add_halt_reasons(task, project, &mut reasons);
            self.add_hold_reasons(task, project, &mut reasons);
        } else {
            reasons.push(evidence("evidence_unknown", json!({"project":id.prefix})));
        }
        reasons
    }

    fn add_halt_reasons(
        &mut self,
        task: &Task,
        project: &Project,
        reasons: &mut Vec<ActionEvidence>,
    ) {
        let snapshot = self.halts.entry(project.prefix.clone()).or_insert_with(|| {
            crate::halt::observed(project, self.observation.registry, self.observation.scan)
                .map_err(|error| error.to_string())
        });
        match snapshot {
            Ok(snapshot) => reasons.extend(
                snapshot
                    .blocking(task)
                    .into_iter()
                    .map(|halt| evidence("halt", json!({"task":halt.id}))),
            ),
            Err(detail) => reasons.push(evidence(
                "evidence_unknown",
                json!({
                    "project":project.prefix, "source":"halt", "detail":detail
                }),
            )),
        }
    }

    fn add_hold_reasons(
        &mut self,
        task: &Task,
        project: &Project,
        reasons: &mut Vec<ActionEvidence>,
    ) {
        let needs = crate::needs::exclusive_of(&project.needs, &task.needs);
        if needs.is_empty() {
            return;
        }
        let holds = self.holds.get_or_insert_with(|| {
            let (snapshot, mut warnings) =
                crate::holds::HoldSnapshot::load(self.observation.registry, self.observation.now);
            let mine = if snapshot.is_empty() {
                Ok(crate::holds::Mine::default())
            } else {
                // The picker treats known holders as foreign when identity is unavailable.
                // Identity diagnostics do not make an unrelated free need uncertain.
                super::select::view_holds(&snapshot, &mut Vec::new(), self.observation.host)
            };
            let mine = mine.unwrap_or_else(|error| {
                warnings.push(error.to_string());
                crate::holds::Mine::default()
            });
            HostHolds {
                snapshot,
                mine,
                warnings,
            }
        });
        for need in needs {
            for holder in holds
                .snapshot
                .matching_holders(&need, &task.id, &holds.mine)
            {
                reasons.push(evidence(
                    "resource_held",
                    json!({
                        "resource":need, "task":holder.task,
                        "host":self.hostname, "observed_at":self.observed_at
                    }),
                ));
            }
        }
        reasons.extend(holds.warnings.iter().map(|detail| evidence("evidence_unknown", json!({
            "source":"holds", "host":self.hostname, "observed_at":self.observed_at, "detail":detail
        }))));
    }

    fn deferred(&self, task: &Task) -> Option<ActionEvidence> {
        task.defer
            .filter(|_| crate::defer::is_deferred(task, self.observation.now))
            .map(|date| evidence("deferred", json!({"date":date.to_string()})))
    }

    fn assess(
        &mut self,
        task: &Task,
        id: &TaskId,
        review: Option<ReviewReason>,
        proposal: Option<&Value>,
    ) -> ActionExplanation {
        let mut reasons = Vec::new();
        if review.is_none() {
            for (entry, data) in crate::decisions::holds_assess(task) {
                reasons.push(evidence(
                    "decision_open",
                    json!({"entry": entry.id, "kind": data.kind.as_str(), "task": id}),
                ));
            }
            if task.status == Status::Idea {
                reasons.extend(self.dependency_reasons(&task.depends));
                reasons.extend(self.deferred(task));
                if task.format == 1 && task.awaiting_user {
                    reasons.push(evidence(
                        "decision_open",
                        json!({"source":"awaiting_user", "task":id}),
                    ));
                }
                if let Some(proposal) = proposal {
                    reasons.push(evidence("decision_open", proposal.clone()));
                }
            }
            if reasons.is_empty() {
                reasons.push(evidence(
                    "assessment_current",
                    json!({
                        "source":if task.status == Status::Idea { "reviewed" } else { "process" },
                        "task":id, "process":task.process,
                    }),
                ));
            }
        }
        let signals = if matches!(
            review,
            Some(ReviewReason::Unreviewed | ReviewReason::Unassessed)
        ) {
            vec![evidence(
                "scope_unverified",
                json!({
                    "source":if task.status == Status::Idea { "reviewed" } else { "process" },
                    "task":id
                }),
            )]
        } else {
            vec![]
        };
        explanation(ActionKind::Assess, reasons, signals)
    }

    fn reconsider(&mut self, task: &Task, review: Option<ReviewReason>) -> ActionExplanation {
        let mut signals = Vec::new();
        if crate::defer::is_due(task, self.observation.now) {
            signals.push(evidence(
                "shelf_due",
                json!({"date":task.defer.map(|date| date.to_string())}),
            ));
        }
        for target in &task.wake_on {
            let edge = self.edge(target);
            let code = match edge.state {
                DepState::Closed { .. } => "wake_target_closed",
                DepState::Unresolved => "wake_target_unknown",
                DepState::Open => continue,
            };
            signals.push(evidence(code, json!({"task":edge.id})));
        }
        let reasons = if review.is_some() {
            vec![]
        } else {
            vec![evidence(
                "shelf_sleeping",
                json!({
                    "date":task.defer.map(|date| date.to_string()),
                    "wake_on":task.wake_on
                }),
            )]
        };
        explanation(ActionKind::Reconsider, reasons, signals)
    }

    fn curate(
        &self,
        task: &Task,
        claim: Option<ActionEvidence>,
        proposal: Option<&Value>,
    ) -> ActionExplanation {
        let window =
            super::sample::Window::new(super::sample::DEFAULT_AGE_DAYS, self.observation.now);
        let mut reasons = Vec::new();
        reasons.extend(self.deferred(task));
        reasons.extend(claim);
        match window.excludes_for_age(task) {
            Ok(true) => reasons.push(evidence("sample_recent", json!({"updated":task.updated}))),
            Ok(false) => {}
            Err(error) => reasons.push(evidence(
                "evidence_unknown",
                json!({"detail":error.to_string()}),
            )),
        }
        for (entry, data) in crate::decisions::holds_curate(task) {
            reasons.push(evidence(
                "decision_open",
                json!({"entry": entry.id, "kind": data.kind.as_str(), "task": task.id}),
            ));
        }
        if let Some(proposal) = proposal {
            reasons.push(evidence("decision_open", proposal.clone()));
        }
        let mut action = explanation(ActionKind::Curate, reasons, vec![]);
        action.window = Some(CurateWindow {
            older_than_days: window.days,
        });
        action
    }

    fn close_goal(&mut self, task: &Task, id: &TaskId) -> ActionExplanation {
        let mut reasons = self.dependency_reasons(&task.depends);
        let membership = self.membership.get_or_insert_with(|| {
            let prefixes = self
                .observation
                .projects
                .iter()
                .map(|p| p.prefix.clone())
                .collect::<Vec<_>>();
            crate::membership::Membership::new(
                self.observation.registry,
                &prefixes,
                self.observation.scan,
            )
        });
        match membership.closeout_members(task) {
            Ok(closeout) => {
                reasons.extend(
                    closeout
                        .open
                        .iter()
                        .map(|id| evidence("member_open", json!({"task":id}))),
                );
                reasons.extend(
                    closeout
                        .missing
                        .iter()
                        .map(|(_, id)| evidence("member_unknown", json!({"task":id}))),
                );
                reasons.extend(
                    closeout
                        .decayed
                        .iter()
                        .map(|id| evidence("decayed_member", json!({"task":id}))),
                );
            }
            Err(error) => reasons.push(evidence(
                "evidence_unknown",
                json!({
                    "task":id, "source":"membership", "detail":error.to_string()
                }),
            )),
        }
        if !matches!(task.status, Status::Todo | Status::Doing | Status::Blocked)
            || (task.pieces.is_empty() && self.hierarchy.child_count(id) == 0)
        {
            reasons.push(evidence(
                "lifecycle_ineligible",
                json!({"status":task.status}),
            ));
        }
        explanation(ActionKind::CloseGoal, reasons, vec![])
    }
}

fn evidence(code: &'static str, evidence: Value) -> ActionEvidence {
    ActionEvidence { code, evidence }
}

fn explanation(
    action: ActionKind,
    mut reasons: Vec<ActionEvidence>,
    mut signals: Vec<ActionEvidence>,
) -> ActionExplanation {
    for facts in [&mut reasons, &mut signals] {
        facts.sort_by(|a, b| {
            a.code
                .cmp(b.code)
                .then_with(|| {
                    a.evidence["entry"]
                        .as_str()
                        .cmp(&b.evidence["entry"].as_str())
                })
                .then_with(|| {
                    a.evidence["task"]
                        .as_str()
                        .cmp(&b.evidence["task"].as_str())
                })
        });
        facts.dedup_by(|a, b| a.code == b.code && a.evidence == b.evidence);
    }
    ActionExplanation {
        action,
        actor: if matches!(action, ActionKind::Answer) {
            ActionActor::Human
        } else {
            ActionActor::Agent
        },
        available: reasons.is_empty(),
        reasons,
        signals,
        subject: None,
        window: None,
    }
}

fn answer(subject: AnswerSubject) -> ActionExplanation {
    let mut action = explanation(ActionKind::Answer, vec![], vec![]);
    action.subject = Some(subject);
    action
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::conditions::{DisplayMode, RunConditions};
    use crate::output::ActionExplanation;
    use crate::pin::{ParkValidity, ValidityStatus};
    use std::collections::BTreeMap;

    const ID: &str = "xx-000001";

    fn park(waiting_on: WaitingOn) -> Park {
        Park {
            owner: "o".into(),
            session: "s:a".into(),
            host: "h".into(),
            worktree: "/w".into(),
            at: "2026-12-06T00:00:00Z".into(),
            next_step: "rerun".into(),
            waiting_on,
            reason: Some(Reason::Quiet),
            needs: None,
            conditions: Some(RunConditions {
                display: DisplayMode::Tty,
                ..RunConditions::default()
            }),
            pins: Vec::new(),
            minutes: None,
            decision_id: None,
            awaited_decision: None,
            title: "T".into(),
        }
    }

    /// The execution actions of `xx-000001` parked with `park` and checked as `validity`.
    fn explain(park: Park, validity: Option<ParkValidity>) -> Vec<ActionExplanation> {
        let all = vec![crate::hierarchy::tests::task(ID, None, Status::Todo)];
        let registry = Registry::default();
        let host = crate::config::HostConfig::default();
        let claims = ClaimSnapshot::from_parts(
            BTreeMap::new(),
            BTreeMap::from([(ID.to_string(), park)]),
            BTreeMap::new(),
        )
        .with_validities(
            validity
                .map(|validity| BTreeMap::from([(ID.to_string(), validity)]))
                .unwrap_or_default(),
        );
        let hierarchy = crate::hierarchy::view_of(&all, &["xx".to_string()], &registry);
        let mut engine = Actions::new(
            Observation {
                registry: &registry,
                host: &host,
                projects: &[],
                scan: &all,
                claims: &claims,
                now: crate::time::parse("2026-12-06T12:00:00Z").unwrap(),
            },
            &hierarchy,
        );
        engine.explain_execution(&all[0])
    }

    fn codes(action: &ActionExplanation) -> Vec<&'static str> {
        action.reasons.iter().map(|reason| reason.code).collect()
    }

    fn reason<'a>(action: &'a ActionExplanation, code: &str) -> Option<&'a ActionEvidence> {
        action.reasons.iter().find(|reason| reason.code == code)
    }

    #[test]
    fn invalidated_park_blocks_pickup_and_resume_and_enriches_host_condition() {
        let mixed = ParkValidity::of(vec![
            ParkValidity::fixture(ValidityStatus::Valid).checks[0].clone(),
            ParkValidity::fixture(ValidityStatus::Invalidated).checks[0].clone(),
        ]);
        let actions = explain(park(WaitingOn::User), mixed);
        assert_eq!(
            actions
                .iter()
                .map(|action| action.action.as_str())
                .collect::<Vec<_>>(),
            ["pick_up", "resume"]
        );
        for action in &actions {
            assert!(!action.available, "{}", action.action.as_str());
            let stale = reason(action, "park_invalidated")
                .unwrap_or_else(|| panic!("{}: {:?}", action.action.as_str(), codes(action)));
            assert_eq!(stale.evidence["task"], ID);
            assert_eq!(stale.evidence["host"], "h");
            assert_eq!(stale.evidence["at"], "2026-12-06T00:00:00Z");
            assert!(stale.evidence["observed_at"].is_string());
            let checks = stale.evidence["checks"].as_array().unwrap();
            assert_eq!(checks.len(), 1, "only the invalidated check: {checks:?}");
            assert_eq!(checks[0]["status"], "invalidated");
            assert_eq!(checks[0]["reason"], "ref_moved");
            let host = reason(action, "host_condition").expect("a quiet user park");
            assert_eq!(host.evidence["validity_status"], "invalidated");
            assert_eq!(host.evidence["conditions"]["display"], "tty");
        }
    }

    #[test]
    fn unknown_and_unpinned_parks_do_not_report_park_invalidated() {
        let unknown = explain(
            park(WaitingOn::User),
            Some(ParkValidity::fixture(ValidityStatus::Unknown)),
        );
        let unpinned = explain(park(WaitingOn::User), None);
        for action in unknown.iter().chain(&unpinned) {
            assert!(reason(action, "park_invalidated").is_none());
        }
        let host = reason(&unknown[0], "host_condition").unwrap();
        assert_eq!(host.evidence["validity_status"], "unknown");
        let host = reason(&unpinned[0], "host_condition").unwrap();
        assert!(host.evidence.get("validity_status").is_none());
        assert_eq!(host.evidence["conditions"]["display"], "tty");
    }

    #[test]
    fn invalidated_agent_park_blocks_resume_too() {
        let actions = explain(
            park(WaitingOn::Agent),
            Some(ParkValidity::fixture(ValidityStatus::Invalidated)),
        );
        for action in &actions {
            assert!(!action.available);
            assert!(reason(action, "park_invalidated").is_some());
            assert!(reason(action, "host_condition").is_none());
        }
    }

    #[test]
    fn park_wait_emits_reason_for_holding_decision_watch_and_signal_otherwise() {
        let dec = "11111111-1111-4111-8111-111111111111";
        let res = "22222222-2222-4222-8222-222222222222";
        let open_dep = crate::history::fixture(
            "---\nid: xx-000002\ntitle: B\nstatus: todo\npriority: 2\ncreated: 2026-11-20T00:00:00Z\nupdated: 2026-11-20T00:00:00Z\ndepends: []\ntags: []\n---\n",
            "tasks/xx-000002.md",
        )
        .unwrap();
        let done_dep = crate::history::fixture(
            "---\nid: xx-000003\ntitle: C\nstatus: done\npriority: 2\ncreated: 2026-11-20T00:00:00Z\nupdated: 2026-11-20T00:00:00Z\ncompleted: 2026-11-21T00:00:00Z\ndepends: []\ntags: []\n---\n",
            "tasks/xx-000003.md",
        )
        .unwrap();
        let owner_open = crate::history::fixture(
            &format!(
                "---\nformat: 2\nid: xx-000004\ntitle: D\nstatus: doing\npriority: 2\nopen_decisions: [{dec}]\ncreated: 2026-11-20T00:00:00Z\nupdated: 2026-11-20T00:00:00Z\ndepends: []\ntags: []\n---\n\n## Entries\n\n{dec} {{\"type\":\"decision\",\"at\":\"2026-12-07T00:00:00Z\",\"by\":\"agent\",\"subject\":{{\"scope\":null}},\"data\":{{\"kind\":\"question\",\"origin\":\"workflow\",\"text\":\"go?\"}}}}\n"
            ),
            "tasks/xx-000004.md",
        )
        .unwrap();
        let owner_resolved = crate::history::fixture(
            &format!(
                "---\nformat: 2\nid: xx-000005\ntitle: E\nstatus: doing\npriority: 2\nopen_decisions: []\ncreated: 2026-11-20T00:00:00Z\nupdated: 2026-11-20T00:00:00Z\ndepends: []\ntags: []\n---\n\n## Entries\n\n{dec} {{\"type\":\"decision\",\"at\":\"2026-12-07T00:00:00Z\",\"by\":\"agent\",\"subject\":{{\"scope\":null}},\"data\":{{\"kind\":\"question\",\"origin\":\"workflow\",\"text\":\"go?\"}}}}\n{res} {{\"type\":\"resolution\",\"at\":\"2026-12-07T01:00:00Z\",\"by\":\"user\",\"subject\":{{\"entry\":\"{dec}\"}},\"data\":{{\"outcome\":\"reply\",\"text\":\"yes\",\"source\":\"test\"}}}}\n"
            ),
            "tasks/xx-000005.md",
        )
        .unwrap();

        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("tasks")).unwrap();
        std::fs::write(dir.path().join("tasks/.config.toml"), "prefix = \"xx\"\n").unwrap();
        let project = Project::open(dir.path()).unwrap();

        let run_case = |depends: &[&str], park_entry: Park, extra: &[Task]| {
            let deps_yaml = if depends.is_empty() {
                "[]".to_string()
            } else {
                format!("[{}]", depends.join(", "))
            };
            let task = crate::history::fixture(
                &format!(
                    "---\nid: {ID}\ntitle: A\nstatus: todo\npriority: 2\ncreated: 2026-11-20T00:00:00Z\nupdated: 2026-11-20T00:00:00Z\ndepends: {deps_yaml}\ntags: []\n---\n"
                ),
                "tasks/xx-000001.md",
            )
            .unwrap();
            let mut scan = vec![task.clone()];
            scan.extend(extra.iter().cloned());
            let registry = Registry::default();
            let host = crate::config::HostConfig::default();
            let claims = ClaimSnapshot::from_parts(
                BTreeMap::new(),
                BTreeMap::from([(ID.into(), park_entry)]),
                BTreeMap::new(),
            );
            let hierarchy = crate::hierarchy::view_of(&scan, &["xx".into()], &registry);
            let mut actions = Actions::new(
                Observation {
                    registry: &registry,
                    host: &host,
                    projects: std::slice::from_ref(&project),
                    scan: &scan,
                    claims: &claims,
                    now: crate::time::parse("2026-12-07T02:00:00Z").unwrap(),
                },
                &hierarchy,
            );
            actions.explain_execution(&task)
        };

        let dep_park = |waiting_on, awaited| Park {
            waiting_on,
            reason: Some(Reason::Dependency),
            conditions: None,
            awaited_decision: awaited,
            ..park(waiting_on)
        };

        // 1. Agent dep park with open direct dep and no watch -> signal, dependency_open stays in reasons
        let acts = run_case(
            &["xx-000002"],
            dep_park(WaitingOn::Agent, None),
            std::slice::from_ref(&open_dep),
        );
        for a in &acts {
            assert!(reason(a, "dependency_open").is_some());
            assert!(reason(a, "park_wait").is_none());
            assert!(a.signals.iter().any(|s| s.code == "park_wait"));
        }

        // 2. Agent dep park with met dep and open decision watch -> reason, available == false
        let acts = run_case(
            &["xx-000003"],
            dep_park(
                WaitingOn::Agent,
                Some(crate::claims::AwaitedDecision {
                    task: "xx-000004".into(),
                    decision: dec.into(),
                }),
            ),
            &[done_dep.clone(), owner_open],
        );
        for a in &acts {
            assert!(!a.available);
            let pw = reason(a, "park_wait").expect("open watch holds pick_up and resume");
            assert_eq!(pw.evidence["host"], "h");
            assert_eq!(pw.evidence["wait"]["state"], "open");
            assert!(a.signals.iter().all(|s| s.code != "park_wait"));
        }

        // 3. Agent dep park with met dep and resolved decision watch -> signal, available == true
        let acts = run_case(
            &["xx-000003"],
            dep_park(
                WaitingOn::Agent,
                Some(crate::claims::AwaitedDecision {
                    task: "xx-000005".into(),
                    decision: dec.into(),
                }),
            ),
            &[done_dep.clone(), owner_resolved],
        );
        for a in &acts {
            assert!(a.available);
            assert!(reason(a, "park_wait").is_none());
            assert!(a.signals.iter().any(|s| s.code == "park_wait"));
        }

        // 4. User dep park -> user_handoff in reasons, park_wait in signals
        let acts = run_case(
            &["xx-000003"],
            dep_park(WaitingOn::User, None),
            std::slice::from_ref(&done_dep),
        );
        for a in &acts {
            assert!(reason(a, "user_handoff").is_some());
            assert!(reason(a, "park_wait").is_none());
            assert!(a.signals.iter().any(|s| s.code == "park_wait"));
        }

        // 5. Non-dep park without cycle -> no park_wait; in cycle -> signal with wait.state == cycle
        let acts = run_case(
            &["xx-000002"],
            Park {
                reason: Some(Reason::Session),
                conditions: None,
                ..park(WaitingOn::Agent)
            },
            std::slice::from_ref(&open_dep),
        );
        for a in &acts {
            assert!(reason(a, "park_wait").is_none());
            assert!(a.signals.iter().all(|s| s.code != "park_wait"));
        }
        let cyclic_b = crate::history::fixture(
            "---\nid: xx-000002\ntitle: B\nstatus: todo\npriority: 2\ncreated: 2026-11-20T00:00:00Z\nupdated: 2026-11-20T00:00:00Z\ndepends: [xx-000001]\ntags: []\n---\n",
            "tasks/xx-000002.md",
        )
        .unwrap();
        let acts = run_case(
            &["xx-000002"],
            Park {
                reason: Some(Reason::Session),
                conditions: None,
                ..park(WaitingOn::Agent)
            },
            std::slice::from_ref(&cyclic_b),
        );
        for a in &acts {
            assert!(reason(a, "park_wait").is_none());
            let sig = a.signals.iter().find(|s| s.code == "park_wait").unwrap();
            assert_eq!(sig.evidence["wait"]["state"], "cycle");
        }
    }
}
