//! A compact edge list keeps both routes through a shared decision visible.
use serde_json::Value;
use std::collections::BTreeMap;

fn text(v: &Value) -> &str {
    v.as_str().expect("intent text field")
}
fn rows<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v[key].as_array().expect("intent rows")
}
fn key(work: &Value) -> String {
    let task = text(&work["task"]);
    match text(&work["target"]) {
        "formulation" => task.to_owned(),
        id => format!("{task}/{id}"),
    }
}
fn label(p: &Value) -> &str {
    text(p.get("handle").unwrap_or(&p["id"]))
}

pub(super) fn render(v: &Value) -> String {
    if let Some(h) = v.get("statement_hash") {
        return format!(
            "Recorded {} on {}\n{}",
            text(h),
            key(&v["subject"]),
            text(&v["file"])
        );
    }
    let mut lines = vec![];
    for gap in rows(&v["coverage"], "gaps") {
        lines.push(format!("Coverage gap  {gap}"));
    }
    lines.push(format!(
        "{} work items · {} passages · {} to reassess",
        v["work_count"],
        rows(v, "passages").len(),
        v["reassess_count"]
    ));
    for e in rows(v, "entries") {
        lines.push(format!(
            "Entry {} · {} citations",
            key(e),
            e["citation_count"]
        ));
    }
    let mut names = BTreeMap::new();
    for row in rows(v, "statements") {
        let hash = text(&row["hash"]);
        let subject = &row["value"]["subject"];
        let work = rows(v, "works")
            .iter()
            .find(|w| w["statement_hash"] == hash);
        let owner = work.map_or_else(|| key(subject), |w| key(&w["key"]));
        names.insert(hash, format!("{owner} ({hash})"));
    }
    let name = |h: &Value| {
        names
            .get(text(h))
            .cloned()
            .unwrap_or_else(|| format!("unresolved {}", text(h)))
    };
    let passages = rows(v, "passages");
    let mut ids = BTreeMap::new();
    for p in passages {
        let a = &p["address"];
        let range = format!("[{},{})", a["range"][0], a["range"][1]);
        let display = format!("{} {range}", label(p));
        lines.push(format!("\n{display} · {} {}", a["of"], a["path"]));
        ids.insert(text(&p["id"]), display);
        for e in rows(p, "evidence") {
            let quote = e
                .get("quote")
                .map_or_else(|| "withheld".into(), Value::to_string);
            let conflict = if e["claim_disagreement"] == true {
                " · conflicting claims"
            } else {
                ""
            };
            lines.push(format!("  {quote}\n  {} reports {} · paste marking {} · speaker {} · bytes {}{conflict}\n  in {}",
                text(&e["author"]),text(&e["speaker"]),text(&e["marks_pastes"]),text(&e["speaker_check"]),text(&e["byte_check"]),name(&e["statement_hash"])));
        }
        for u in rows(p, "uses") {
            lines.push(format!(
                "  {} → {} {} {}",
                name(&u["statement_hash"]),
                text(&u["role"]),
                label(p),
                u["kinds"]
            ));
        }
    }
    for c in rows(v, "changes") {
        lines.push(format!(
            "Reported change by {} · {} {} → {}",
            name(&c["statement_hash"]),
            text(&c["relation"]),
            ids[text(&c["earlier_id"])],
            ids[text(&c["later_id"])]
        ));
    }
    for w in rows(v, "works") {
        lines.push(format!(
            "Work {} · {}",
            name(&w["statement_hash"]),
            text(&w["state"])
        ));
    }
    for row in rows(v, "statements") {
        let s = &row["value"];
        for edge in rows(s, "cites") {
            if let Some(t) = edge["to"].get("statement") {
                lines.push(format!(
                    "  {} → {} {}",
                    name(&row["hash"]),
                    text(&edge["role"]),
                    name(t)
                ));
            }
        }
        if let Some(r) = s.get("reading") {
            lines.push(format!(
                "  {} reading by {} on {} · {r}",
                text(&s["basis"]),
                text(&s["author"]),
                name(&row["hash"])
            ));
        }
    }
    for w in rows(v, "reassess") {
        lines.push(format!("Reassess {}", key(w)))
    }
    lines.join("\n")
}
