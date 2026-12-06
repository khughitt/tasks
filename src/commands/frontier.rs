//! Report the observed actions and waits reachable from one open task.

mod graph;

use super::ReadCtx;
use super::actions::{Actions, Observation};
use crate::claims::{ClaimSnapshot, Park, Reason, WaitingOn};
use crate::entries::{DecisionKind, Subject};
use crate::error::{Error, Result};
use crate::membership::Membership;
use crate::model::{Task, TaskId};
use crate::output::{
    ActionEvidence, ActionExplanation, ActionKind, AnswerSubject, FrontierCoverage,
    FrontierEvidence as Evidence, FrontierGap, FrontierGapCategory as Category, FrontierOut,
    FrontierOwner as Owner, FrontierRow, Output,
};
use crate::review;
use graph::Impact;
use serde_json::{Value, json};
use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn run(mut ctx: ReadCtx, id: &str) -> Result<Output> {
    let id = super::parse_id(&ctx.registry, &ctx.shorthand, id)?;
    let [project] = ctx.scope.projects() else {
        unreachable!("a tree rooted at an id has one project in scope");
    };
    let prefix = ctx.registry.canonical_prefix(&project.prefix).to_owned();
    if id.prefix != prefix {
        return Err(Error::TaskNotFound(id.to_string()));
    }

    let mut projects = ctx.scope.projects().to_vec();
    let mut scan = ctx.scan_mixed()?;
    let mut membership = Membership::new(&ctx.registry, &[prefix], &scan);
    let root = graph::resolve(&ctx.registry, &mut membership, &id)?
        .ok_or_else(|| Error::TaskNotFound(id.to_string()))?;
    let root_id = ctx.registry.canonical_id(&root.id);
    let graph = graph::capture(&ctx.registry, &mut membership, root)?;
    let deps = review::Deps::of_scan(&graph.tasks, |id| {
        graph::resolve(
            &ctx.registry,
            &mut membership,
            &ctx.registry.canonical_id(id),
        )
    })?;
    for warning in membership
        .take_warnings()
        .into_iter()
        .chain(deps.warnings(&graph.tasks))
    {
        if !ctx.warnings.contains(&warning) {
            ctx.warnings.push(warning);
        }
    }
    for (project, mut records) in membership.into_foreign_scans() {
        projects.push(project);
        scan.append(&mut records);
    }

    let prefixes: Vec<_> = projects.iter().map(|p| p.prefix.clone()).collect();
    let observed_at = crate::time::now();
    let now = crate::time::parse(&observed_at)?;
    let mut claims = ClaimSnapshot::load_at(prefixes.iter(), now)?;
    claims.observe_resolved_parks(&scan);
    claims.evaluate_park_validities(&ctx.registry, &crate::claims::hostname());
    let hierarchy = crate::hierarchy::view_of(&scan, &prefixes, &ctx.registry);
    let mut engine = Actions::new(
        Observation {
            registry: &ctx.registry,
            host: &ctx.host,
            projects: &projects,
            scan: &scan,
            claims: &claims,
            now,
        },
        &hierarchy,
    );
    let goals = graph
        .tasks
        .iter()
        .filter_map(|task| {
            let id = ctx.registry.canonical_id(&task.id);
            crate::hierarchy::is_goal(task, hierarchy.child_count(&id) != 0).then_some(id)
        })
        .collect();
    let paths = graph::Paths::new(&graph.edges, goals, &graph.closed);
    let mut structural_gaps = BTreeMap::<_, Vec<_>>::new();
    let mut rows = Rows::default();
    for (subject, gap) in graph.gaps {
        // The graph preserves the declaring branch. The closeout evaluator's
        // membership reasons name only the target and can repeat it on goals.
        let targets = match gap.code {
            "member_unknown" => std::slice::from_ref(&gap.evidence["task"]),
            "cycle" => gap.evidence["tasks"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or(&[]),
            _ => &[],
        };
        rows.captured_members
            .extend(targets.iter().filter_map(Value::as_str).map(str::to_owned));
        structural_gaps.entry(subject).or_default().push(gap);
    }
    for task in &graph.tasks {
        let id = ctx.registry.canonical_id(&task.id);
        let review = review::state(task, hierarchy.child_count(&id), &deps, now);
        let explanations = engine.explain(task, review);
        rows.project(
            task,
            &id,
            &explanations,
            claims.park(&task.id),
            &paths,
            structural_gaps.remove(&id).unwrap_or_default(),
        );
    }

    // Any remaining subjects are done membership connectors. Their gaps
    // affect the open records that reached them without creating a closed action.
    for (subject, gaps) in structural_gaps {
        let impact = paths.impact(&subject);
        for gap in gaps {
            rows.wait(&subject, &impact, gap);
        }
    }

    let gaps: Vec<_> = rows.gaps.into_values().collect();
    let colors = projects
        .iter()
        .filter_map(|p| {
            Some((
                ctx.registry.canonical_prefix(&p.prefix).to_owned(),
                p.color?,
            ))
        })
        .collect();
    Ok(Output::Frontier(FrontierOut {
        root: root_id,
        host: engine.hostname().to_owned(),
        observed_at,
        actions: rows.actions.into_values().collect(),
        waits: rows.waits.into_values().collect(),
        edges: graph.edges,
        coverage: FrontierCoverage {
            complete: gaps.is_empty(),
            gaps,
        },
        warnings: ctx.warnings,
        colors,
    }))
}

type RowKey = (u8, TaskId, &'static str, String);
type GapKey = (TaskId, Category, &'static str, String);

#[derive(Default)]
struct Rows {
    actions: BTreeMap<RowKey, FrontierRow>,
    waits: BTreeMap<RowKey, FrontierRow>,
    gaps: BTreeMap<GapKey, FrontierGap>,
    captured_members: BTreeSet<String>,
}

impl Rows {
    fn project(
        &mut self,
        task: &Task,
        id: &TaskId,
        explanations: &[ActionExplanation],
        park: Option<&Park>,
        paths: &graph::Paths<'_>,
        graph_gaps: Vec<ActionEvidence>,
    ) {
        let available = |kind| explanations.iter().any(|a| a.available && a.action == kind);
        let impact = OnceCell::new();
        let impact = || impact.get_or_init(|| paths.impact(id));
        let user_park = park.filter(|p| p.waiting_on == WaitingOn::User);
        let mut park_answered = false;
        let mut has_action = false;
        let mut waits = graph_gaps;
        let mut lifecycle = None;
        let mut has_blocking_path = false;

        for action in explanations {
            if matches!(action.action, ActionKind::Curate) {
                continue;
            }
            waits.extend(
                action
                    .signals
                    .iter()
                    .filter(|s| s.code == "wake_target_unknown")
                    .cloned(),
            );
            if action.available {
                if matches!(action.action, ActionKind::PickUp)
                    && (available(ActionKind::Resume) || available(ActionKind::Assess))
                {
                    continue;
                }
                let (mut row, support, matched_park) =
                    available_row(task, id, action, park, user_park);
                let drop_answer = matches!(
                    action.subject,
                    Some(AnswerSubject::Decision {
                        kind: DecisionKind::Drop,
                        ..
                    })
                );
                if !matches!(action.action, ActionKind::Answer) || matched_park || drop_answer {
                    (row.affected, row.goals) = impact().clone();
                }
                row.evidence
                    .extend(action.signals.iter().cloned().map(Evidence::Evaluator));
                self.actions.insert(row_key(&row, support), row);
                park_answered |= matched_park;
                has_action = true;
            }
            for reason in &action.reasons {
                match reason.code {
                    "dependency_open" | "member_open" => has_blocking_path = true,
                    "member_unknown"
                        if reason.evidence["task"]
                            .as_str()
                            .is_some_and(|target| self.captured_members.contains(target)) =>
                    {
                        has_blocking_path = true;
                    }

                    "decision_open" | "host_condition" | "user_handoff" | "assessment_current"
                    | "sample_recent" => {}
                    "goal" | "lifecycle_ineligible" | "shelved" => {
                        if lifecycle.is_none_or(|current: &ActionEvidence| current.code == "goal") {
                            lifecycle = Some(reason);
                        }
                    }
                    _ => waits.push(reason.clone()),
                }
            }
        }

        if let Some(park) = user_park.filter(|_| !park_answered) {
            let kind = match park.reason {
                Some(Reason::Quiet | Reason::Environment) => "host_condition",
                _ => "user_handoff",
            };
            let mut row = row(
                id,
                kind,
                Some(Owner::User),
                park.next_step.clone(),
                park_evidence(id, park),
            );
            (row.affected, row.goals) = impact().clone();
            self.actions.insert(row_key(&row, park_key(park)), row);
            has_action = true;
        }
        if !has_action
            && !has_blocking_path
            && waits.is_empty()
            && let Some(reason) = lifecycle
        {
            waits.push(reason.clone());
        }
        for reason in waits {
            self.wait(id, impact(), reason);
        }
    }

    fn wait(&mut self, id: &TaskId, impact: &Impact, reason: ActionEvidence) {
        let code = reason.code;
        let owner = match code {
            "resource_held" => Some(Owner::Host),
            "already_active" | "claim_held" => Some(Owner::Agent),
            _ => None,
        };
        let category = match code {
            "claim_unknown" => Some(Category::HostEvidence),
            "evidence_unknown"
                if reason.evidence["source"] != "membership"
                    && reason.evidence["source"] != "halt"
                    && reason.evidence["project"].is_null() =>
            {
                Some(Category::HostEvidence)
            }
            "resource_held"
            | "already_active"
            | "claim_held"
            | "deferred"
            | "recurrence_not_due"
            | "shelf_sleeping"
            | "halt"
            | "lane_paused"
            | "blocked"
            | "goal"
            | "lifecycle_ineligible"
            | "shelved" => None,
            _ => Some(Category::Structural),
        };
        let support = reason_key(&reason.evidence);
        if let Some(category) = category {
            self.gaps
                .entry((id.clone(), category, code, support.clone()))
                .or_insert_with(|| FrontierGap {
                    subject: id.clone(),
                    category,
                    source: reason.clone(),
                });
        }

        let mut row = row(
            id,
            code,
            owner,
            wait_text(&reason),
            Evidence::Evaluator(reason),
        );
        (row.affected, row.goals) = impact.clone();
        self.waits.insert(row_key(&row, support), row);
    }
}

fn row(
    id: &TaskId,
    kind: &'static str,
    owner: Option<Owner>,
    text: String,
    evidence: Evidence,
) -> FrontierRow {
    FrontierRow {
        kind,
        subject: id.clone(),
        owner,
        text,
        evidence: vec![evidence],
        affected: vec![],
        goals: vec![],
    }
}

fn row_key(row: &FrontierRow, support: String) -> RowKey {
    (
        row.owner.map_or(u8::MAX, |owner| owner as u8),
        row.subject.clone(),
        row.kind,
        support,
    )
}

fn reason_key(evidence: &Value) -> String {
    let mut identity = evidence.clone();
    if let Some(fields) = identity.as_object_mut() {
        for field in ["observed_at", "seen", "text", "next_step"] {
            fields.remove(field);
        }
    }
    json!([identity["source"], identity]).to_string()
}

fn park_key(park: &Park) -> String {
    json!([park.host, park.at]).to_string()
}

fn park_evidence(id: &TaskId, park: &Park) -> Evidence {
    Evidence::Park {
        task: id.clone(),
        host: park.host.clone(),
        at: park.at.clone(),
        next_step: park.next_step.clone(),
        reason: park.reason,
        decision_id: park.decision_id.clone(),
    }
}

fn available_row(
    task: &Task,
    id: &TaskId,
    action: &ActionExplanation,
    park: Option<&Park>,
    user_park: Option<&Park>,
) -> (FrontierRow, String, bool) {
    if let Some(subject) = &action.subject {
        return answer_row(task, id, subject, user_park);
    }
    let kind = action.action.as_str();
    if matches!(action.action, ActionKind::Resume) {
        let park = park.expect("an available resume has an observed park");
        return (
            row(
                id,
                kind,
                Some(Owner::Agent),
                park.next_step.clone(),
                park_evidence(id, park),
            ),
            park_key(park),
            false,
        );
    }
    let (verb, evidence) = match action.action {
        ActionKind::PickUp => (
            "Start",
            Evidence::TaskField {
                task: id.clone(),
                field: "title",
            },
        ),
        ActionKind::Assess => (
            "Assess",
            Evidence::TaskField {
                task: id.clone(),
                field: "process",
            },
        ),
        ActionKind::Reconsider => (
            "Reconsider",
            Evidence::TaskField {
                task: id.clone(),
                field: "status",
            },
        ),
        ActionKind::CloseGoal => (
            "Close",
            Evidence::Evaluator(ActionEvidence {
                code: "close_goal",
                evidence: json!({"task": id, "verdict": "available"}),
            }),
        ),
        ActionKind::Resume | ActionKind::Curate | ActionKind::Answer => {
            unreachable!("handled before projecting ordinary agent actions")
        }
    };
    let mut row = row(
        id,
        kind,
        Some(Owner::Agent),
        format!("{verb} {}", task.title),
        evidence,
    );
    if matches!(action.action, ActionKind::Assess) && task.status == crate::model::Status::Idea {
        row.evidence[0] = Evidence::TaskField {
            task: id.clone(),
            field: "reviewed",
        };
    }
    (row, String::new(), false)
}

fn answer_row(
    task: &Task,
    id: &TaskId,
    subject: &AnswerSubject,
    park: Option<&Park>,
) -> (FrontierRow, String, bool) {
    let kind = "answer";
    let owner = Some(Owner::User);
    match subject {
        AnswerSubject::Decision { entry, .. } => {
            let (decision, data) = crate::decisions::actionable_open_decisions(task)
                .into_iter()
                .find(|(decision, _)| decision.id == *entry)
                .expect("evaluator answer refers to a captured open decision");
            let pin = match &decision.subject {
                subject @ (Subject::CommitPin(_) | Subject::DigestPin(_)) => Some(subject.clone()),
                _ => None,
            };
            let mut row = row(
                id,
                kind,
                owner,
                data.text.clone(),
                Evidence::Decision {
                    task: id.clone(),
                    entry: entry.clone(),
                    decision_kind: data.kind,
                    text: data.text.clone(),
                    pin,
                },
            );
            let matching_park = park.filter(|p| p.decision_id.as_ref() == Some(entry));
            if let Some(park) = matching_park {
                row.evidence.push(park_evidence(id, park));
            }
            (row, entry.clone(), matching_park.is_some())
        }
        AnswerSubject::Park { .. } => {
            let park = park.expect("evaluator answer refers to a captured user park");
            (
                row(
                    id,
                    kind,
                    owner,
                    park.next_step.clone(),
                    park_evidence(id, park),
                ),
                park_key(park),
                true,
            )
        }
        AnswerSubject::LatestNote { note_index, .. } => {
            let text = crate::proposal::pending(task)
                .expect("evaluator answer refers to a captured proposal");
            (
                row(
                    id,
                    kind,
                    owner,
                    text.to_string(),
                    Evidence::Legacy(subject.clone()),
                ),
                format!("latest_note:{note_index}"),
                false,
            )
        }
        AnswerSubject::AwaitingUser { .. } => (
            row(
                id,
                kind,
                owner,
                format!("Respond to {}", task.title),
                Evidence::Legacy(subject.clone()),
            ),
            "awaiting_user".into(),
            false,
        ),
    }
}

fn wait_text(reason: &ActionEvidence) -> String {
    let field = |key| reason.evidence[key].as_str().unwrap_or("");
    match reason.code {
        "deferred" | "recurrence_not_due" => format!("Wait until {}", field("date")),
        "shelf_sleeping" => {
            let mut text = format!("Wait for the shelf checkpoint on {}", field("date"));
            let targets: Vec<_> = reason.evidence["wake_on"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            if !targets.is_empty() {
                text.push_str(" or ");
                text.push_str(&targets.join(", "));
            }
            text
        }
        "blocked" => "Task is blocked".into(),
        "goal" => "Goal needs an eligible closeout".into(),
        "shelved" | "lifecycle_ineligible" => format!("Task status is {}", field("status")),
        "halt" => format!("Project halt {}", field("task")),
        "lane_paused" => format!("Lane {} is paused", field("task")),
        "claim_held" | "already_active" => {
            format!("{} holds the claim on {}", field("owner"), field("host"))
        }
        "claim_unknown" => format!("Claim on {} could not be verified", field("host")),
        "resource_held" => format!(
            "Wait for {} on {} · held by {}",
            field("resource"),
            field("host"),
            field("task")
        ),
        "evidence_unknown" if field("source") == "park" => format!(
            "Resume availability unknown · no park or claim observed on {}",
            field("host")
        ),
        "dependency_unknown" => format!("Dependency {} could not be resolved", field("task")),
        "member_unknown" => format!("Member {} could not be resolved", field("task")),
        "parent_unknown" => format!("Parent {} could not be resolved", field("task")),
        "wake_target_unknown" => format!("Wake target {} could not be resolved", field("task")),
        "cycle" => {
            let ids: Vec<_> = reason.evidence["tasks"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            format!("Directed cycle involving {}", ids.join(", "))
        }
        code => format!("Evidence incomplete · {code}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frontier_wait_order_is_independent_of_insertion_and_observation_time() {
        let convert = |id: &str| TaskId::parse(id).unwrap();
        let facts = [
            (
                "sci-000006",
                "claim_held",
                json!({"host":"here", "owner":"reader"}),
            ),
            (
                "sci-000004",
                "resource_held",
                json!({"resource":"quiet", "task":"sci-000009", "host":"here"}),
            ),
            (
                "sci-000004",
                "resource_held",
                json!({"resource":"quiet", "task":"sci-000008", "host":"here"}),
            ),
            (
                "sci-000002",
                "future_reason",
                json!({"source":"one", "detail":"keep me"}),
            ),
            (
                "sci-000002",
                "future_reason",
                json!({"source":"two", "detail":"keep me too"}),
            ),
        ];
        let build = |reverse| {
            let mut rows = Rows::default();
            let mut indexes: Vec<_> = (0..facts.len()).collect();
            if reverse {
                indexes.reverse();
            }
            for index in indexes {
                let (subject, code, evidence) = &facts[index];
                let mut later = evidence.clone();
                later["observed_at"] = json!("later");
                for evidence in [later, evidence.clone()] {
                    rows.wait(
                        &convert(subject),
                        &(vec![], vec![]),
                        ActionEvidence { code, evidence },
                    );
                }
            }
            let waits: Vec<_> = rows.waits.into_values().collect();
            let gaps: Vec<_> = rows.gaps.into_values().collect();
            (
                serde_json::to_value(waits).unwrap(),
                serde_json::to_value(gaps).unwrap(),
            )
        };
        let (waits, gaps) = build(false);
        assert_eq!((waits.clone(), gaps.clone()), build(true));
        let rows = waits.as_array().unwrap();
        assert_eq!(
            rows.iter().map(|row| &row["kind"]).collect::<Vec<_>>(),
            [
                "claim_held",
                "resource_held",
                "resource_held",
                "future_reason",
                "future_reason",
            ]
        );
        assert_eq!(rows[1]["evidence"][0]["evidence"]["task"], "sci-000008");
        assert_eq!(rows[2]["evidence"][0]["evidence"]["task"], "sci-000009");
        assert!(rows[3].get("owner").is_none());
        assert_eq!(gaps.as_array().unwrap().len(), 2);
        assert_eq!(gaps[0]["source"]["evidence"]["detail"], "keep me");
        assert_eq!(gaps[1]["source"]["evidence"]["detail"], "keep me too");
    }
}
