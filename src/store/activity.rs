//! Project-scoped, read-only tracking queries. Only selected event fields cross
//! the HTTP boundary. Never return raw binding, ticket or launch-plan data.
use super::*;
use rusqlite::{OpenFlags, Row};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub fn open(path: &Path) -> Result<Connection> {
    ensure!(!path.is_symlink(), "用户工作库不能是符号链接");
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    db.busy_timeout(Duration::from_secs(3))?;
    Ok(db)
}

pub fn bind(db: &rusqlite::Connection, path: &Path, project: Id) -> Result<()> {
    let root = db
        .query_row("SELECT root FROM projects WHERE id=?", [project], |row| {
            row.get::<_, String>(0)
        })
        .optional()?
        .context("项目不存在")?;
    scoped::bind(db, project, path.parent(), Some(Path::new(&root)))
}

pub fn projects(db: &Connection) -> Result<Vec<Value>> {
    let mut stmt = db.prepare(
        "SELECT id,name,root,(SELECT stamp FROM scoped_events WHERE project_id=projects.id
          ORDER BY id DESC LIMIT 1) FROM projects ORDER BY 4 DESC, id DESC",
    )?;
    Ok(stmt
        .query_map([], |r| {
            Ok(json!({
                "id":r.get::<_,Id>(0)?, "name":r.get::<_,String>(1)?,
                "root":r.get::<_,String>(2)?, "updated":r.get::<_,Option<String>>(3)?
            }))
        })?
        .collect::<rusqlite::Result<_>>()?)
}

pub fn terminal_bindings(db: &Connection, address: &str) -> Result<Vec<(Id, Id, Binding)>> {
    let mut stmt = db.prepare(
        "SELECT project_id,target,json_extract(state,'$.binding') FROM scoped_goal_view_v1
         WHERE json_extract(state,'$.binding.address')=?",
    )?;
    let mut rows = stmt.query([address])?;
    let mut items = Vec::new();
    while let Some(row) = rows.next()? {
        items.push((
            row.get(0)?,
            row.get(1)?,
            serde_json::from_str(&row.get::<_, String>(2)?)?,
        ));
    }
    Ok(items)
}

pub fn latest(db: &Connection) -> Result<BTreeMap<Id, Value>> {
    let mut stmt = db.prepare(
        "SELECT e.target,e.id,e.stamp,e.action FROM events e JOIN
         (SELECT target,max(id) AS last FROM events GROUP BY target) g ON g.last=e.id",
    )?;
    Ok(stmt.query_map([], |r| Ok((r.get(0)?,json!({
        "id":r.get::<_,Id>(1)?,"time":r.get::<_,String>(2)?,"action":r.get::<_,String>(3)?
    }))))?.collect::<rusqlite::Result<_>>()?)
}

pub fn launching(db: &Connection) -> Result<std::collections::BTreeSet<Id>> {
    let mut stmt = db.prepare("SELECT target FROM launches")?;
    Ok(stmt
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}

const PAGE: usize = 30;

fn page(
    db: &Connection,
    sql: &str,
    target: Option<Id>,
    before: Id,
    limit: Option<usize>,
    map: impl Fn(&Row<'_>) -> rusqlite::Result<Value>,
) -> Result<Value> {
    ensure!(before >= 0, "游标无效");
    let before = if before == 0 { i64::MAX } else { before };
    let mut stmt = db.prepare(sql)?;
    let size = limit.map_or(-1, |n| n as i64 + 1);
    let mut items = stmt
        .query_map((target, before, size), map)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut next = Value::Null;
    if limit.is_some_and(|n| items.len() > n) {
        items.pop();
        next = items.last().unwrap()["id"].clone();
    }
    Ok(json!({"items":items, "before":next}))
}

pub fn history(db: &Connection, target: Option<Id>, before: Id, all: bool) -> Result<Value> {
    // Keep target equality visible to SQLite so it can use event_targets.
    let predicate = if target.is_some() {
        "target=?1"
    } else {
        "?1 IS NULL"
    };
    page(
        db,
        &format!(
            "SELECT target,id,stamp,actor,action,
            coalesce(json_extract(body,'$.text'),json_extract(body,'$.result'),
                     json_extract(body,'$.reason'),json_extract(body,'$.title'),
                     json_extract(body,'$.session'),json_extract(body,'$.path'),
                     json_extract(body,'$.scope'))
         FROM events WHERE {predicate} AND id<?2 ORDER BY id DESC LIMIT ?3"
        ),
        target,
        before,
        (!all).then_some(PAGE),
        |r| {
            Ok(json!({
                "target":r.get::<_,Id>(0)?, "id":r.get::<_,Id>(1)?, "time":r.get::<_,String>(2)?,
                "actor":r.get::<_,String>(3)?, "action":r.get::<_,String>(4)?, "text":r.get::<_,Option<String>>(5)?
            }))
        },
    )
}

impl Store {
    pub fn recent_history(&self, target: Id) -> Result<Value> {
        history(&self.0, Some(target), 0, false)
    }
}

pub fn messages(db: &Connection, target: Id, before: Id, all: bool) -> Result<Value> {
    page(
        db,
        "SELECT id,message,delivered FROM deliveries WHERE target=?1 AND message IS NOT NULL
        AND id<?2 ORDER BY id DESC LIMIT ?3",
        Some(target),
        before,
        (!all).then_some(PAGE),
        |r| {
            Ok(json!({
                "id":r.get::<_,Id>(0)?, "text":r.get::<_,String>(1)?, "delivered":r.get::<_,bool>(2)?
            }))
        },
    )
}

pub fn queued(db: &Connection, target: Id) -> Result<Id> {
    Ok(db.query_row(
        "SELECT count(*) FROM deliveries WHERE target=? AND delivered=0",
        [target],
        |r| r.get(0),
    )?)
}

pub fn runs(db: &Connection, target: Id) -> Result<Vec<Value>> {
    let mut stmt = db.prepare(
        "SELECT w.sequence,r.sequence,r.host,r.profile,r.created_at,r.state,
                json_extract(r.config,'$.model'),w.cleaned
         FROM workspaces w JOIN workspace_runs r ON r.workspace=w.id
         WHERE w.goal=? ORDER BY w.sequence DESC,r.sequence DESC",
    )?;
    Ok(stmt
        .query_map([target], |r| {
            Ok(json!({
                "workspace":r.get::<_,Id>(0)?, "run":r.get::<_,Id>(1)?,
                "host":r.get::<_,String>(2)?, "profile":r.get::<_,Option<String>>(3)?,
                "time":r.get::<_,String>(4)?, "state":r.get::<_,String>(5)?,
                "model":r.get::<_,Option<String>>(6)?, "cleaned":r.get::<_,i64>(7)?==1
            }))
        })?
        .collect::<rusqlite::Result<_>>()?)
}

pub fn workspace(db: &Connection, target: Id) -> Result<Option<std::path::PathBuf>> {
    let root = scope(db)?.root.context("缺少项目根目录")?;
    let manifest: Option<String> = db.query_row(
        "SELECT manifest FROM workspaces WHERE goal=? AND cleaned=0 ORDER BY sequence DESC LIMIT 1",
        [target], |row|row.get(0)).optional()?;
    let Some(manifest) = manifest else {
        return Ok(None);
    };
    let record: crate::workspace::Manifest = serde_json::from_str(&manifest)?;
    ensure!(
        crate::platform::same_path(&record.project, &root) && record.goal == target,
        "工作区归属已变化"
    );
    Ok(Some(record.root()))
}
