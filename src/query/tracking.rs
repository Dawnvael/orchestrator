//! Local operator queries. Open read-only even when the event projection is stale.
//! Herdr/desktop calls always happen after the SQLite transaction is released.
use super::{Telemetry, View};
use crate::{
    herdr::{Snapshot, State},
    project,
    store::{self, activity},
    work::Id,
};
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::{cell::OnceCell, env, path::Path};

pub fn initial(
    path: &Path,
    selector: Option<&str>,
    terminal: Option<&str>,
    target: Option<Id>,
) -> Result<(Option<Id>, Option<Id>)> {
    let db = activity::open(path)?;
    let entries = project::projects(&db)?;
    let explicit = selector
        .map(|key| project::select(&entries, key).map(|p| p.0))
        .transpose()?;
    if let Some(address) = terminal {
        let bindings = activity::terminal_bindings(&db, address)?;
        if !bindings.is_empty()
            && let Ok(snapshot) = Snapshot::query(false)
        {
            let found: Vec<_> = bindings
                .into_iter()
                .filter(|(project, id, b)| {
                    explicit.is_none_or(|p| p == *project)
                        && target.is_none_or(|t| t == *id)
                        && snapshot.observe(b).is_ok_and(|r| r.state == State::Live)
                })
                .collect();
            if let [(project, id, _)] = found.as_slice() {
                return Ok((Some(*project), Some(*id)));
            }
        }
    }
    let project = if explicit.is_some() {
        explicit
    } else {
        project::enclosing(&entries, &env::current_dir()?.canonicalize()?, false)?
            .map(|p| p.0)
            .or(if let [p] = entries.as_slice() {
                Some(p.0)
            } else {
                None
            })
    };
    if let Some(id) = target {
        let project = project.context("请用 --project 指定目标所属项目")?;
        activity::bind(&db, path, project)?;
        store::read_one(&db, id)?;
    }
    Ok((project, target))
}

pub enum Read {
    Projects,
    Tree(Id),
    Goal(Id, Id),
    Events(Id, Option<Id>, Id),
    Messages(Id, Id, Id),
    Runs(Id, Id),
    Legacy(Option<Id>),
}

pub fn read(path: &Path, request: Read) -> Result<Value> {
    let mut db = activity::open(path)?;
    let tx = db.transaction()?;
    let project = match request {
        Read::Projects => return Ok(json!({"projects":activity::projects(&tx)?})),
        Read::Legacy(None) => match project::projects(&tx)?.last() {
            Some(p) => p.0,
            None => return Ok(json!({"projects":[],"goals":[]})),
        },
        Read::Tree(p)
        | Read::Legacy(Some(p))
        | Read::Goal(p, _)
        | Read::Events(p, _, _)
        | Read::Messages(p, _, _)
        | Read::Runs(p, _) => p,
    };
    activity::bind(&tx, path, project)?;
    match request {
        Read::Projects => unreachable!("handled before binding"),
        Read::Tree(_) | Read::Legacy(_) => tree(tx, project, matches!(request, Read::Legacy(_))),
        Read::Goal(_, id) => {
            let goal = store::read_one(&tx, id)?;
            View::visible([(id, goal)].into(), None)?.detail(id)
        }
        Read::Events(_, id, before) => activity::history(&tx, id, before, false),
        Read::Messages(_, id, before) => {
            let mut page = activity::messages(&tx, id, before, false)?;
            page["queued"] = json!(activity::queued(&tx, id)?);
            Ok(page)
        }
        Read::Runs(_, id) => Ok(json!({"runs":activity::runs(&tx,id)?,
            "queued":activity::queued(&tx,id)?, "workspace":activity::workspace(&tx,id)?.is_some(), "desktop":crate::platform::desktop_available()})),
    }
}

fn tree(tx: rusqlite::Transaction<'_>, project: Id, legacy: bool) -> Result<Value> {
    let view = View::visible(store::read_snapshot(&tx)?, None)?;
    let latest = activity::latest(&tx)?;
    let launching = activity::launching(&tx)?;
    let mut items = Vec::new();
    for (&id, g) in &view.goals {
        let mut item = json!({
            "id":id,"parent":g.parent,"title":g.title,"owner":g.owner,
            "phase":g.phase_key(),"state":if g.paused() {"paused"} else {g.phase_key()},
            "pausedBy":g.paused_by,"request":g.request(),"feedbackCount":g.pending.len(),
            "latest": latest.get(&id),
            "role":g.role_snapshot.as_ref().map(|r| &r.reference).or_else(||g.binding.as_ref()?.role.as_ref()),
            "host":g.binding.as_ref().map(|b|&b.host), "terminal":g.binding.as_ref().map(|b| &b.address),
            "activity":{"launching":launching.contains(&id)}
        });
        if legacy {
            let detail = view.detail(id)?;
            for key in [
                "check",
                "strategy",
                "strategy_reason",
                "plan",
                "why",
                "result",
                "evidence",
                "feedback",
                "replacement",
                "predecessor",
            ] {
                item[key] = detail[key].clone();
            }
            item["methods"] = detail["playbooks"].clone();
            let a = &mut item["activity"];
            a["events"] = activity::history(&tx, Some(id), 0, true)?["items"].take();
            a["runs"] = json!(activity::runs(&tx, id)?);
            a["queued"] = json!(activity::queued(&tx, id)?);
            let messages = activity::messages(&tx, id, 0, true)?;
            a["messages"] = messages["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| row["text"].clone())
                .collect();
        }
        items.push(item);
    }
    let mut result = json!({"project":project});
    if legacy {
        result["projects"] = json!(activity::projects(&tx)?);
    }
    tx.commit()?;

    let snapshot = OnceCell::new();
    for (&id, item) in view.goals.keys().zip(items.iter_mut()) {
        item["telemetry"] = match view.observed(id, &snapshot) {
            Telemetry::Unbound => Value::Null,
            Telemetry::Unknown => json!({"state":"unknown"}),
            Telemetry::Unavailable => json!({"state":"unavailable"}),
            Telemetry::Observed(t) => json!({
                "state":t.state,"status":t.status,"kind":t.kind,"turn":t.turn,
                "progress":t.progress,"exit_code":t.exit_code
            }),
        };
    }
    result["goals"] = Value::Array(items);
    Ok(result)
}
