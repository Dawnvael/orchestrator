//! Local operator view. Serve only the embedded UI and a read-only, allowlisted snapshot.
use crate::{herdr::Snapshot, project, store, work::Id};
use anyhow::{Context, Result, ensure};
use axum::{
    Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{Html, IntoResponse, Response},
    routing::get,
};
use rusqlite::{Connection, OpenFlags};
use serde::Serialize;
use serde_json::{Value, json};
use std::{collections::BTreeMap, env, path::PathBuf, sync::Arc, time::Duration};

#[derive(Default, Serialize)]
struct Activity {
    events: Vec<Value>,
    runs: Vec<Value>,
    messages: Vec<String>,
    queued: usize,
    launching: bool,
}

fn activity(db: &Connection) -> Result<BTreeMap<Id, Activity>> {
    let mut by_goal = BTreeMap::<Id, Activity>::new();
    // Never forward raw events, terminal labels, credentials or prepared launch plans.
    let mut stmt = db.prepare(
        "SELECT target,id,stamp,actor,action,
            coalesce(json_extract(body,'$.text'),json_extract(body,'$.result'),
                     json_extract(body,'$.reason'),json_extract(body,'$.title'),
                     json_extract(body,'$.session'),json_extract(body,'$.path'))
         FROM events ORDER BY id DESC",
    )?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        by_goal.entry(row.get(0)?).or_default().events.push(json!({
            "id":row.get::<_,Id>(1)?, "time":row.get::<_,String>(2)?,
            "actor":row.get::<_,String>(3)?, "action":row.get::<_,String>(4)?,
            "text":row.get::<_,Option<String>>(5)?,
        }));
    }
    let mut stmt =
        db.prepare("SELECT target,message,delivered FROM deliveries ORDER BY id DESC")?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let item = by_goal.entry(row.get(0)?).or_default();
        if !row.get::<_, bool>(2)? {
            item.queued += 1;
        }
        if let Some(message) = row.get(1)? {
            item.messages.push(message);
        }
    }
    let mut stmt = db.prepare("SELECT target FROM launches")?;
    for target in stmt.query_map([], |row| row.get::<_, Id>(0))? {
        by_goal.entry(target?).or_default().launching = true;
    }
    let mut stmt = db.prepare(
        "SELECT w.goal,w.sequence,r.sequence,r.host,r.profile,r.created_at,r.state,
                json_extract(r.config,'$.model'),w.cleaned
         FROM workspaces w JOIN workspace_runs r ON r.workspace=w.id
         ORDER BY w.sequence DESC,r.sequence DESC",
    )?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        by_goal.entry(row.get(0)?).or_default().runs.push(json!({
            "workspace":row.get::<_,Id>(1)?, "run":row.get::<_,Id>(2)?,
            "host":row.get::<_,String>(3)?, "profile":row.get::<_,Option<String>>(4)?,
            "time":row.get::<_,String>(5)?, "state":row.get::<_,String>(6)?,
            "model":row.get::<_,Option<String>>(7)?, "cleaned":row.get::<_,i64>(8)?==1
        }));
    }
    Ok(by_goal)
}

struct Tracker {
    path: PathBuf,
    host: String,
    limit: Arc<tokio::sync::Semaphore>,
}

fn open(path: &std::path::Path) -> Result<Connection> {
    ensure!(!path.is_symlink(), "用户工作库不能是符号链接");
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    db.busy_timeout(Duration::from_secs(3))?;
    Ok(db)
}

// Resolve relative paths and nested projects in the invoking shell, once per tab.
pub(crate) fn initial_project(
    path: &std::path::Path,
    selector: Option<&str>,
) -> Result<Option<Id>> {
    let entries = project::projects(&open(path)?)?;
    if let Some(key) = selector {
        return Ok(Some(project::select(&entries, key)?.0));
    }
    let cwd = env::current_dir()?.canonicalize()?;
    Ok(entries
        .iter()
        .filter(|p| cwd.starts_with(&p.2))
        .max_by_key(|p| p.2.components().count())
        .or_else(|| entries.last())
        .map(|p| p.0))
}

impl Tracker {
    fn snapshot(&self, requested: Option<Id>) -> Result<Value> {
        let mut db = open(&self.path)?;
        let tx = db.transaction()?;
        let entries = project::projects(&tx)?;
        let projects = entries
            .iter()
            .map(|(id, name, root)| {
                json!({
                    "id":id,"name":name,"root":root
                })
            })
            .collect::<Vec<_>>();
        let selected = match requested {
            Some(id) => entries.iter().find(|p| p.0 == id).context("项目不存在")?,
            None => {
                let Some(last) = entries.last() else {
                    return Ok(json!({"projects":projects,"goals":[]}));
                };
                last
            }
        };
        let (id, _, root) = selected;
        store::scoped::bind(&tx, *id, self.path.parent(), Some(root))?;
        let goals = store::read_snapshot(&tx)?;
        let mut activity = activity(&tx)?;
        tx.commit()?;

        // Observe all bound terminals once, outside the SQLite transaction.
        let terminals = std::cell::OnceCell::new();
        let items = goals
            .iter()
            .map(|(&target, g)| {
                let telemetry = g.binding.as_ref().and_then(|binding| {
                    let snapshot = terminals.get_or_init(|| Snapshot::query(false).ok());
                    let status = snapshot.as_ref()?.observe(binding).ok()?;
                    Some(json!({
                        "state":status.state, "status":status.status, "kind":status.kind,
                        "turn":status.turn, "progress":status.progress, "exit_code":status.exit_code
                    }))
                });
                let state = if g.closed {
                    "closed"
                } else if g.done() {
                    "done"
                } else if g.paused() {
                    "paused"
                } else if g.request().is_some() {
                    "review"
                } else if g.session.is_some() {
                    "active"
                } else {
                    "waiting"
                };
                json!({
                    "id":target, "parent":g.parent, "title":g.title, "owner":g.owner,
                    "state":state, "check":g.check, "plan":g.plan, "why":g.why,
                    "role":g.role_snapshot.as_ref().map(|r| &r.reference)
                        .or_else(||g.binding.as_ref()?.role.as_ref()),
                    "methods":g.methods().map(|m| &m.path).collect::<Vec<_>>(),
                    "result":g.result, "evidence":g.evidence, "request":g.request(),
                    "feedback":g.pending, "pausedBy":g.paused_by,
                    "replacement":g.replacement, "predecessor":g.predecessor,
                    "host":g.binding.as_ref().map(|b|&b.host),
                    "terminal":g.binding.as_ref().map(|b| &b.address),
                    "telemetry":telemetry, "activity":activity.remove(&target).unwrap_or_default()
                })
            })
            .collect::<Vec<_>>();
        Ok(json!({"projects":projects,"project":id,"goals":items}))
    }
}

async fn data(tracker: Arc<Tracker>, requested: Option<Id>, headers: HeaderMap) -> Response {
    if headers.get("host").and_then(|h| h.to_str().ok()) != Some(tracker.host.as_str())
        || headers.get("x-orch-view").is_none_or(|value| value != "1")
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Ok(permit) = tracker.limit.clone().try_acquire_owned() else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let result = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        tracker.snapshot(requested)
    })
    .await;
    let (status, body) = match result {
        Ok(Ok(value)) => (StatusCode::OK, value),
        Ok(Err(e)) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            json!({"error":e.to_string()}),
        ),
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            json!({"error":"读取工作库失败"}),
        ),
    };
    (
        status,
        [
            ("content-type", "application/json"),
            ("cache-control", "no-store"),
        ],
        body.to_string(),
    )
        .into_response()
}

async fn page() -> impl IntoResponse {
    let policy = concat!(
        "default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; ",
        "connect-src 'self'; frame-ancestors 'none'; base-uri 'none'"
    );
    (
        [
            ("cache-control", "no-store"),
            ("referrer-policy", "no-referrer"),
            ("content-security-policy", policy),
        ],
        Html(include_str!("../docs/track.html")),
    )
}

pub(crate) fn router(path: PathBuf, address: std::net::SocketAddr, key: &str) -> Router {
    let prefix = format!("/{key}/");
    let tracker = Arc::new(Tracker {
        path,
        host: address.to_string(),
        limit: Arc::new(tokio::sync::Semaphore::new(4)),
    });
    Router::new()
        .route(&prefix, get(page))
        .route(
            &format!("{prefix}snapshot"),
            get(|State(tracker), headers: HeaderMap| data(tracker, None, headers)),
        )
        .route(
            &format!("{prefix}snapshot/{{id}}"),
            get(|State(tracker), Path(id): Path<Id>, headers: HeaderMap| {
                data(tracker, Some(id), headers)
            }),
        )
        .with_state(tracker)
}
