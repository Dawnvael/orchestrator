//! The append-only events table is authoritative. Only project new events.
use crate::work::*;
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
pub(crate) mod activity;
mod control;
mod events;
mod operation;
pub(crate) use events::append;
use events::load;
pub(crate) use events::{apply_change, read_one, read_snapshot};
pub(crate) use operation::{finish_launch, once};
pub(crate) use rules::pinned_rules;
use std::{path::Path, time::Duration};

mod rules;
pub mod scoped;
pub mod workspace;
pub(crate) use rules::{require_inactive, verify_project_root};
mod queue;
pub(crate) use queue::enqueue;
pub struct Store(Connection);

/// SQLite reports zero affected rows for INSTEAD OF triggers. total_changes
/// counts the underlying write as well, on this connection only.
pub fn changed(db: &Connection, sql: &str, args: impl rusqlite::Params) -> Result<bool> {
    let before = db.total_changes();
    db.execute(sql, args)?;
    Ok(db.total_changes() > before)
}

pub fn scope(db: &Connection) -> Result<crate::project::Scope> {
    Ok(db.query_row("SELECT id,home,root FROM selection", [], |r| {
        Ok(crate::project::Scope {
            id: r.get(0)?,
            home: r.get::<_, Option<String>>(1)?.map(Into::into),
            root: r.get::<_, Option<String>>(2)?.map(Into::into),
        })
    })?)
}

impl Store {
    pub fn scoped(db: Connection, scope: &crate::project::Scope) -> Result<Self> {
        scoped::bind(&db, scope.id, scope.home.as_deref(), scope.root.as_deref())?;
        Ok(Self(db))
    }

    pub fn import(
        tx: rusqlite::Transaction<'_>,
        id: i64,
        home: &Path,
        root: &Path,
        path: &Path,
    ) -> Result<()> {
        scoped::bind(&tx, id, Some(home), Some(root))?;
        let empty: bool = tx.query_row(
            "SELECT imported_from IS NULL AND NOT EXISTS(SELECT 1 FROM events)
             FROM projects WHERE id=?",
            [id],
            |row| row.get(0),
        )?;
        ensure!(empty, "已有数据或已导入");
        scoped::import(&tx, id, path)?;
        verify_project_root(&tx, root)?;
        {
            let mut roots =
                tx.prepare("SELECT DISTINCT json_extract(manifest,'$.project') FROM workspaces")?;
            for saved in roots.query_map([], |r| r.get::<_, String>(0))? {
                ensure!(
                    crate::platform::same_path(Path::new(&saved?), root),
                    "工作区属于其他项目"
                );
            }
        }
        events::synchronize(&tx)?;
        crate::pack::sync_hosts(tx)
    }

    pub fn scope(&self) -> Result<crate::project::Scope> {
        scope(&self.0)
    }

    pub fn project_name(&self) -> Result<Option<String>> {
        let scope = self.scope()?;
        if scope.id == 0 {
            return Ok(None);
        }
        Ok(Some(self.0.query_row(
            "SELECT name FROM projects WHERE id=?",
            [scope.id],
            |row| row.get(0),
        )?))
    }

    pub fn verify_ticket(&self, ticket: &str) -> Result<()> {
        let valid:bool=self.0.query_row(
            "SELECT EXISTS(SELECT 1 FROM goal_view_v1 WHERE json_extract(state,'$.binding.ticket')=?)",
            [ticket], |row|row.get(0),
        )?;
        ensure!(valid, "当前终端不持有有效参与");
        Ok(())
    }

    pub fn catalog(&self) -> crate::pack::CatalogReader<'_> {
        crate::pack::CatalogReader::new(&self.0)
    }

    pub fn init_hosts(&mut self, hosts: &[String], migrate: bool) -> Result<()> {
        crate::pack::init_hosts(&mut self.0, hosts, migrate)
    }

    pub fn path(&self) -> Result<&str> {
        self.0.path().context("缺少工作库路径")
    }

    pub fn in_memory() -> Result<Self> {
        let mut db = Connection::open_in_memory()?;
        scoped::setup(&mut db)?;
        // Demo and unit tests use the same project views without filesystem resources.
        scoped::bind(&db, 1, None, None)?;
        Ok(Self(db))
    }

    /// Auto-registration is provisional until the caller's entire first write succeeds.
    /// The user-catalog connection remains usable after any failure.
    pub(crate) fn project_write<T>(
        &mut self,
        cwd: Option<&Path>,
        write: impl FnOnce(&rusqlite::Transaction<'_>) -> Result<T>,
    ) -> Result<T> {
        let scope = self.scope()?;
        let mut fresh = if scope.user() {
            Some(crate::project::connect(Path::new(self.path()?))?)
        } else {
            None
        };
        let db = fresh.as_mut().unwrap_or(&mut self.0);
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if scope.user() {
            let root = cwd.context("首次创建目标请指定 cwd 或先 register_project")?;
            let (id, root) = crate::project::register_session(&tx, root)?;
            scoped::bind(&tx, id, scope.home.as_deref(), Some(&root))?;
        }
        events::synchronize(&tx)?;
        let result = write(&tx)?;
        tx.commit()?;
        if let Some(db) = fresh {
            self.0 = db;
        }
        Ok(result)
    }

    pub fn write<T>(&mut self, f: impl FnOnce(&Connection, &Goals) -> Result<T>) -> Result<T> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let goals = load(&tx)?;
        let value = f(&tx, &goals)?;
        tx.commit()?;
        Ok(value)
    }

    pub fn pending_launch(&self, id: Id) -> Result<Option<Launch>> {
        pending(&self.0, id)
    }

    pub fn snapshot(&mut self) -> Result<Goals> {
        let tx = self.0.transaction()?;
        let goals = load(&tx)?;
        tx.commit()?;
        Ok(goals)
    }

    pub fn participation_id(&self, target: Id) -> Result<Option<Id>> {
        Ok(self.0.query_row(
            "SELECT max(id) FROM events WHERE target=? AND action IN ('claim','resume')",
            [target],
            |row| row.get(0),
        )?)
    }

    pub fn history(&self, id: Id) -> Result<Vec<String>> {
        Ok(self.history_page(id, 0, None)?.0)
    }

    pub fn history_page(
        &self,
        id: Id,
        after: Id,
        limit: Option<u32>,
    ) -> Result<(Vec<String>, Option<Id>)> {
        ensure!(
            after >= 0 && limit.is_none_or(|size| (1..=500).contains(&size)),
            "after 应为非负事件编号，limit 应为 1 到 500"
        );
        let mut cursor = None;
        let mut stmt = self.0.prepare(
            "SELECT id,stamp,actor,action,json_remove(body,'$.terminal','$.content','$.role_snapshot.content')
             FROM events WHERE target=? AND id>? ORDER BY id LIMIT ?",
        )?;
        let size = limit.map_or(-1, |n| i64::from(n) + 1);
        let mut rows = stmt.query([id, after, size])?;
        let mut lines = Vec::new();
        while let Some(r) = rows.next()? {
            if limit.is_some_and(|n| lines.len() == n as usize) {
                return Ok((lines, cursor));
            }
            cursor = Some(r.get(0)?);
            lines.push(format!(
                "  #{} {} {} {} {}",
                r.get::<_, Id>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?
            ));
        }
        Ok((lines, None))
    }
}

pub fn placement(
    db: &Connection,
    owner: &str,
    preferred_space: Option<&str>,
    preferred_tab: Option<&str>,
) -> Result<(String, String)> {
    db.execute(
        "INSERT OR IGNORE INTO herdr_space VALUES(1,coalesce(?, 'orch-' || lower(hex(randomblob(12)))))",
        [preferred_space],
    )?;
    let space: String = db.query_row("SELECT space FROM herdr_space", [], |row| row.get(0))?;
    if preferred_space == Some(space.as_str())
        && let Some(tab) = preferred_tab
    {
        db.execute("INSERT OR IGNORE INTO herdr_tabs VALUES(?,?)", (owner, tab))?;
    }
    db.execute(
        "INSERT OR IGNORE INTO herdr_tabs VALUES(?, 'orch-' || lower(hex(randomblob(12))))",
        [owner],
    )?;
    let tab = db.query_row("SELECT tab FROM herdr_tabs WHERE owner=?", [owner], |row| {
        row.get(0)
    })?;
    Ok((space, tab))
}

pub struct Launch {
    pub ticket: String,
    pub core: String,
    pub host: String,
    pub role: String,
    pub actor: String,
    pub role_snapshot: Option<Resource>,
}

pub fn pending(db: &Connection, id: Id) -> Result<Option<Launch>> {
    Ok(db
        .query_row(
            "SELECT ticket,core,host,role,actor,snapshot FROM launches LEFT JOIN launch_roles USING(ticket) WHERE target=?",
            [id],
            |r| {
                Ok(Launch {
                    ticket: r.get(0)?,
                    core: r.get(1)?,
                    host: r.get(2)?,
                    role: r.get(3)?,
                    actor: r.get(4)?,
                    role_snapshot:r.get::<_,Option<String>>(5)?.map(|body|serde_json::from_str(&body)).transpose()
                        .map_err(|e|rusqlite::Error::FromSqlConversionFailure(5,rusqlite::types::Type::Text,Box::new(e)))?,
                })
            },
        )
        .optional()?)
}

pub fn reserve(
    db: &Connection,
    id: Id,
    core: String,
    host: String,
    role: String,
    actor: &str,
) -> Result<Launch> {
    let ticket: String = db.query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))?;
    db.execute(
        "INSERT INTO launches(target,ticket,core,host,role,actor) VALUES(?,?,?,?,?,?)",
        params![id, ticket, core, host, role, actor],
    )?;
    Ok(Launch {
        role_snapshot: None,
        ticket,
        core,
        host,
        role,
        actor: actor.to_owned(),
    })
}

pub fn pin_role(db: &Connection, launch: &mut Launch, role: Resource) -> Result<()> {
    db.execute(
        "INSERT INTO launch_roles VALUES(?,?)",
        params![launch.ticket, serde_json::to_string(&role)?],
    )?;
    launch.role_snapshot = Some(role);
    Ok(())
}

pub fn release(db: &Connection, id: Id, ticket: &str) -> Result<bool> {
    changed(
        db,
        "DELETE FROM launches WHERE target=? AND ticket=?",
        params![id, ticket],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_events_and_rebuilt_state_agree() -> Result<()> {
        let mut store = Store::in_memory()?;
        store.0.execute_batch(
            r#"
          INSERT INTO events(actor,action,target,body) VALUES
          ('user','new',1,'{"title":"repair","owner":"A","check":"v2"}'),
          ('A','claim',1,'{"session":"manual"}'),
          ('A','use',1,'{"path":"file.md","content":"pinned","reason":"test","version":"001"}');
        "#,
        )?;
        let actor = Actor {
            name: "A".into(),
            address: None,
            ticket: None,
        };
        crate::workflow::record(
            &mut store,
            &actor,
            Change {
                target: 1,
                fact: Fact::Submit {
                    result: "done".into(),
                    evidence: "report".into(),
                },
                notify: false,
            },
        )?;
        store.0.execute("DELETE FROM goal_view_v1", [])?;
        let goals = store.snapshot()?;
        assert_eq!(goals[&1].request(), Some(4));
        assert_eq!(goals[&1].method.as_ref().unwrap().content, "pinned");
        assert_eq!(store.history(1)?.len(), 4);
        Ok(())
    }

    #[test]
    fn failed_reservation_rolls_back_and_stale_cleanup_cannot_cancel_retry() -> Result<()> {
        let mut store = Store::in_memory()?;
        let reserve_once = |db: &Connection| {
            reserve(
                db,
                1,
                "core".into(),
                "console".into(),
                "role".into(),
                "user",
            )
        };
        let failed: Result<()> = store.write(|db, _| {
            reserve_once(db)?;
            anyhow::bail!("injected failure")
        });
        assert!(failed.is_err());
        assert!(store.pending_launch(1)?.is_none());
        store.write(|db, _| {
            let first = reserve_once(db)?;
            assert!(release(db, 1, &first.ticket)?);
            let second = reserve_once(db)?;
            assert!(!release(db, 1, &first.ticket)?);
            assert_eq!(pending(db, 1)?.unwrap().ticket, second.ticket);
            Ok(())
        })
    }
}
