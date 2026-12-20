use super::Ctx;
use crate::activity::ActivityIndex;
use crate::error::Result;
use crate::model::{Task, TaskId};
use crate::output::{GraphOut, Output};
use crate::palette::Rgb;
use crate::query::{GraphActivity, GraphFormat, render_graph};
use crate::registry::Registry;
use time::OffsetDateTime;

const MERMAID_MAX_UTF16_UNITS: usize = 50_000;
const MERMAID_SIZE_WARNING: &str = "Styled Mermaid source exceeds 50,000 UTF-16 units and may exceed the renderer limit. Use --format dot for large graphs.";

pub fn run(ctx: Ctx, format: String, all: bool, activity: bool) -> Result<Output> {
    let format = GraphFormat::parse(&format)?;
    let tasks = ctx.project.scan()?;
    let at = activity.then(OffsetDateTime::now_utc);
    Ok(Output::Graph(graph_output(
        tasks,
        &ctx.registry,
        ctx.project.color,
        format,
        all,
        at,
        ctx.warnings,
    )?))
}

fn graph_output(
    mut tasks: Vec<Task>,
    registry: &Registry,
    base: Option<Rgb>,
    format: GraphFormat,
    all: bool,
    at: Option<OffsetDateTime>,
    mut warnings: Vec<String>,
) -> Result<GraphOut> {
    let index = at.map(|now| ActivityIndex::of_scan(&tasks, registry, now));
    if !all {
        tasks.retain(|task| task.status.is_open());
    }
    let text = if let Some(index) = &index {
        let lookup = |id: &TaskId| index.parts(&registry.canonical_id(id));
        render_graph(
            &tasks,
            format,
            Some(GraphActivity {
                base,
                parts: &lookup,
            }),
        )?
    } else {
        render_graph(&tasks, format, None)?
    };
    if index.is_some()
        && format == GraphFormat::Mermaid
        && text.encode_utf16().count() > MERMAID_MAX_UTF16_UNITS
    {
        warnings.push(MERMAID_SIZE_WARNING.into());
    }
    Ok(GraphOut {
        format: format.as_str().into(),
        text,
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Size, Status, Task, TaskId};
    use crate::output::{Format, render};
    use crate::palette::Rgb;
    use crate::registry::Registry;
    use crate::style::{ColorMode, Painter};
    use crate::table::Layout;

    fn task(id: &str, status: Status, title: &str, stamp: &str, deps: &[&str]) -> Task {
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
            status,
            priority: 2,
            size: Some(Size::S),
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
            created: stamp.into(),
            updated: stamp.into(),
            started: None,
            completed: None,
            last_done: None,
            depends: deps.iter().map(|d| TaskId::parse(d).unwrap()).collect(),
            related: vec![],
            follows: vec![],
            pieces: vec![],
            parent: None,
            tags: vec![],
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
    fn graph_filters_after_scoring() {
        let now = crate::time::parse("2026-12-19T12:00:00Z").unwrap();
        let old = "2026-06-01T00:00:00Z";
        let hot = "2026-12-19T12:00:00Z";
        let mut registry = Registry::default();
        registry.aliases.insert("old".into(), "demo".into());
        let base = Rgb::parse_hex("#aa8c0e");

        let mut a = task("demo-000001", Status::Done, "Write guide", old, &[]);
        a.closed = Some(hot.into());
        let b = task(
            "demo-000002",
            Status::Todo,
            "Edit guide",
            old,
            &["demo-000001"],
        );
        let c = task(
            "demo-000003",
            Status::Todo,
            "Publish guide",
            old,
            &["demo-000002"],
        );
        let isolated = task("demo-000004", Status::Todo, "Isolated", old, &[]);
        let parent = task("demo-000005", Status::Doing, "Parent", hot, &[]);
        let mut child = task("demo-000006", Status::Todo, "Child", old, &[]);
        child.parent = Some(TaskId::parse("demo-000005").unwrap());
        let retired_dep = task(
            "demo-000007",
            Status::Todo,
            "Retired dep",
            old,
            &["old-000001"],
        );
        let foreign_dep = task(
            "demo-000008",
            Status::Todo,
            "Out of scan",
            old,
            &["other-000001"],
        );

        let all_tasks = vec![a, b, c, isolated, parent, child, retired_dep, foreign_dep];

        let open_mmd = graph_output(
            all_tasks.clone(),
            &registry,
            base,
            GraphFormat::Mermaid,
            false,
            Some(now),
            vec![],
        )
        .unwrap();
        let all_mmd = graph_output(
            all_tasks.clone(),
            &registry,
            base,
            GraphFormat::Mermaid,
            true,
            Some(now),
            vec![],
        )
        .unwrap();
        let open_dot = graph_output(
            all_tasks.clone(),
            &registry,
            base,
            GraphFormat::Dot,
            false,
            Some(now),
            vec![],
        )
        .unwrap();
        let all_dot = graph_output(
            all_tasks,
            &registry,
            base,
            GraphFormat::Dot,
            true,
            Some(now),
            vec![],
        )
        .unwrap();

        // Hiding closed A removes A and its arrow; B keeps a01 / penwidth=3 and identical line.
        assert!(!open_mmd.text.contains("demo_000001"));
        assert!(!open_mmd.text.contains("demo_000001 --> demo_000002"));
        assert!(
            all_mmd
                .text
                .contains("demo_000001[\"demo-000001 P2 s done: Write guide\"]:::a30\n")
        );
        assert!(all_mmd.text.contains("demo_000001 --> demo_000002\n"));

        let b_mmd_line = "  demo_000002[\"demo-000002 P2 s todo: Edit guide\"]:::a01";
        let a01_def = "  classDef a01 fill:#d2d2d2,color:#555555,stroke:#626262,stroke-width:3px,font-weight:normal";
        assert!(open_mmd.text.lines().any(|l| l == b_mmd_line));
        assert!(all_mmd.text.lines().any(|l| l == b_mmd_line));
        assert!(open_mmd.text.lines().any(|l| l == a01_def));
        assert!(all_mmd.text.lines().any(|l| l == a01_def));

        let b_dot_line = "  \"demo-000002\" [label=\"demo-000002 P2 s todo: Edit guide\",style=filled,fillcolor=\"#d2d2d2\",fontcolor=\"#555555\",fontname=\"Helvetica\",color=\"#626262\",penwidth=3];";
        assert!(open_dot.text.lines().any(|l| l == b_dot_line));
        assert!(all_dot.text.lines().any(|l| l == b_dot_line));

        // C, isolated, and out-of-scan stay a00; non-lane parent warms child to a01 without arrow.
        assert!(
            open_mmd
                .text
                .contains("demo_000003[\"demo-000003 P2 s todo: Publish guide\"]:::a00\n")
        );
        assert!(
            open_mmd
                .text
                .contains("demo_000004[\"demo-000004 P2 s todo: Isolated\"]:::a00\n")
        );
        assert!(
            open_mmd
                .text
                .contains("demo_000006[\"demo-000006 P2 s todo: Child\"]:::a01\n")
        );
        assert!(!open_mmd.text.contains("demo_000005 --> demo_000006"));

        // Retired alias transfers heat without inventing or retargeting an arrow.
        assert!(
            open_mmd
                .text
                .contains("demo_000007[\"demo-000007 P2 s todo: Retired dep\"]:::a01\n")
        );
        assert!(!open_mmd.text.contains("old_000001"));
        assert!(!open_mmd.text.contains("--> demo_000007"));
        assert!(!all_mmd.text.contains("old_000001"));
        assert!(!all_mmd.text.contains("--> demo_000007"));

        // Out-of-scan endpoint supplies neither heat nor arrow.
        assert!(
            open_mmd
                .text
                .contains("demo_000008[\"demo-000008 P2 s todo: Out of scan\"]:::a00\n")
        );
        assert!(!open_mmd.text.contains("other_000001"));

        // Output::render keeps JSON text identical to pretty (before CLI framing) and needs no theme.
        let output = Output::Graph(open_mmd);
        assert!(!output.meta().needs_theme);
        let painter = Painter::new(ColorMode::Always, Format::Pretty, true);
        let layout = Layout::default();
        let json_str = render(&output, Format::Json, &painter, &layout);
        let pretty_str = render(&output, Format::Pretty, &painter, &layout);
        let parsed: serde_json::Value = serde_json::from_str(&json_str).unwrap();
        assert_eq!(parsed["text"].as_str().unwrap(), pretty_str);
        assert!(!pretty_str.contains('\x1b'));
    }

    #[test]
    fn graph_size_warning_uses_payload_units() {
        const WARNING: &str = "Styled Mermaid source exceeds 50,000 UTF-16 units and may exceed the renderer limit. Use --format dot for large graphs.";
        let now = crate::time::parse("2026-12-19T12:00:00Z").unwrap();
        let old = "2026-06-01T00:00:00Z";
        let registry = Registry::default();
        let base = Rgb::parse_hex("#aa8c0e");

        // Probe base length with supplementary character U+1D11E (2 UTF-16 units, 4 UTF-8 bytes).
        let probe = vec![task("demo-000001", Status::Todo, "\u{1D11E}", old, &[])];
        let probe_out = graph_output(
            probe,
            &registry,
            base,
            GraphFormat::Mermaid,
            false,
            Some(now),
            vec![],
        )
        .unwrap();
        let base_units = probe_out.text.encode_utf16().count();
        assert_eq!(
            probe_out.text.chars().filter(|&c| c == '\u{1D11E}').count(),
            1
        );
        assert!(probe_out.text.ends_with('\n'));
        assert!(base_units < 49_999);

        for target_units in [49_999usize, 50_000, 50_001] {
            let pad = target_units - base_units;
            let title = format!("\u{1D11E}{}", "x".repeat(pad));
            let rows = vec![task("demo-000001", Status::Todo, &title, old, &[])];

            for (format, all, at) in [
                (GraphFormat::Mermaid, false, Some(now)),
                (GraphFormat::Mermaid, true, Some(now)),
                (GraphFormat::Mermaid, false, None),
                (GraphFormat::Dot, false, Some(now)),
                (GraphFormat::Dot, true, Some(now)),
            ] {
                let styled_mermaid = format == GraphFormat::Mermaid && at.is_some();
                let out = graph_output(
                    rows.clone(),
                    &registry,
                    base,
                    format,
                    all,
                    at,
                    vec!["prior".into()],
                )
                .unwrap();
                if styled_mermaid {
                    assert_eq!(out.text.encode_utf16().count(), target_units);
                    let index = crate::activity::ActivityIndex::of_scan(&rows, &registry, now);
                    let lookup = |id: &TaskId| index.parts(&registry.canonical_id(id));
                    let direct = render_graph(
                        &rows,
                        GraphFormat::Mermaid,
                        Some(crate::query::GraphActivity {
                            base,
                            parts: &lookup,
                        }),
                    )
                    .unwrap();
                    assert_eq!(out.text, direct);
                }
                let expected_warnings = if styled_mermaid && target_units > 50_000 {
                    vec!["prior".to_string(), WARNING.to_string()]
                } else {
                    vec!["prior".to_string()]
                };
                assert_eq!(
                    out.warnings,
                    expected_warnings,
                    "units={target_units} format={format:?} all={all} at={}",
                    at.is_some()
                );
            }
        }

        // Empty graph and realistic 419-node fixture never trigger the size warning.
        let empty = graph_output(
            vec![],
            &registry,
            base,
            GraphFormat::Mermaid,
            false,
            Some(now),
            vec!["prior".into()],
        )
        .unwrap();
        assert_eq!(empty.warnings, vec!["prior"]);

        let realistic: Vec<Task> = (1..=419usize)
            .map(|i| {
                let id = format!("demo-{i:06x}");
                let dep = (2..=104)
                    .contains(&i)
                    .then(|| format!("demo-{:06x}", i - 1));
                let deps: Vec<&str> = dep.as_deref().into_iter().collect();
                task(&id, Status::Todo, &format!("task {i:031}"), old, &deps)
            })
            .collect();
        let realistic_out = graph_output(
            realistic,
            &registry,
            base,
            GraphFormat::Mermaid,
            false,
            Some(now),
            vec!["prior".into()],
        )
        .unwrap();
        assert!(realistic_out.text.encode_utf16().count() < 50_000);
        assert_eq!(realistic_out.warnings, vec!["prior"]);
    }
}
