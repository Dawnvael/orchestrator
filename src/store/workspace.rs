//! Allocate participation and run numbers under the same write lock as the launch ticket.
use super::*;
use crate::{
    host::Profile,
    workspace::{self, Manifest, PreparedRun, Run, Workspace},
};
use std::path::PathBuf;

pub(super) fn setup(db: &Connection) -> Result<()> {
    db.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS external_workspaces(
            goal INTEGER PRIMARY KEY, terminal TEXT NOT NULL, cwd TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS workspaces(
            id INTEGER PRIMARY KEY, goal INTEGER NOT NULL, sequence INTEGER NOT NULL,
            claim INTEGER, manifest TEXT NOT NULL, cleaned INTEGER NOT NULL DEFAULT 0,
            UNIQUE(goal,sequence));
        CREATE TABLE IF NOT EXISTS run_terminals(
            ticket TEXT PRIMARY KEY,binding TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS workspace_runs(
            workspace INTEGER NOT NULL, sequence INTEGER NOT NULL, ticket TEXT UNIQUE NOT NULL,
            host TEXT NOT NULL, profile TEXT, config TEXT NOT NULL, prepared TEXT NOT NULL,
            created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
            state TEXT NOT NULL DEFAULT 'reserved', PRIMARY KEY(workspace,sequence));
    ",
    )?;
    Ok(())
}

impl Store {
    pub fn launch_context(
        &self,
        host: &str,
        skills_root: Option<&str>,
    ) -> Result<crate::context::LaunchContext> {
        let db = PathBuf::from(self.path()?).canonicalize()?;
        let configured = self.catalog().project_root(host)?;
        let registered: Option<String> = self
            .0
            .query_row("SELECT root FROM project_hosts LIMIT 1", [], |r| r.get(0))
            .optional()?;
        let rules = self.context()?;
        let parent = db.parent().context("工作库缺少上级目录")?;
        let default = if parent.ends_with(".orchestrator") {
            parent.parent().context("项目目录无效")?
        } else {
            parent
        };
        let scope = self.scope()?;
        let project = scope
            .root
            .clone()
            .map(|v| v.display().to_string())
            .or(registered)
            .map(PathBuf::from)
            .or_else(|| rules.lints.first().map(|l| l.root.clone()))
            .unwrap_or_else(|| default.to_owned());
        ensure!(
            project.is_dir() && project.canonicalize()? == project,
            "项目根目录已变化"
        );
        let mut skills = std::collections::BTreeMap::new();
        if let Some(folder) = skills_root {
            let base = project.join(folder).join("skills");
            let mut stmt = self
                .0
                .prepare("SELECT destination,source FROM managed_skills")?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let link = PathBuf::from(row.get::<_, String>(0)?);
                if link.parent() != Some(&base) {
                    continue;
                }
                let source = PathBuf::from(row.get::<_, String>(1)?);
                ensure!(
                    source.is_dir() && link.read_link().ok().as_ref() == Some(&source),
                    "Skill 链接已变化，请刷新资源包"
                );
                let name = link
                    .file_name()
                    .and_then(|v| v.to_str())
                    .context("Skill 名称无效")?;
                skills.insert(name.to_owned(), source);
            }
            if configured.is_some() && scope.id > 0 {
                let effective = crate::pack::resolver::effective(&self.0, "skill")?;
                ensure!(
                    skills.len() == effective.len()
                        && effective.iter().all(|(id, (record, _))| {
                            let Some((_, name)) = id.split_once('/') else {
                                return false;
                            };
                            skills.get(name).map(|p| p.as_path()) == record.path.parent()
                        }),
                    "Skill 来源已变化，请运行 orch --as user pack sync"
                );
            }
        }
        Ok(crate::context::LaunchContext {
            db_args: scope.args(&db)?,
            project,
            initialized: configured.is_some(),
            rules,
            skills,
        })
    }

    pub fn external_workspace(&self, target: Id) -> Result<Option<workspace::External>> {
        Ok(self
            .0
            .query_row(
                "SELECT terminal,cwd FROM external_workspaces WHERE goal=?",
                [target],
                |row| {
                    Ok(workspace::External {
                        terminal: row.get(0)?,
                        cwd: PathBuf::from(row.get::<_, String>(1)?),
                    })
                },
            )
            .optional()?)
    }

    pub fn prepared(&self, ticket: &str) -> Result<PreparedRun> {
        let body: String = self
            .0
            .query_row(
                "SELECT prepared FROM workspace_runs WHERE ticket=? AND state='confirmed'",
                [ticket],
                |r| r.get(0),
            )
            .context("缺少已确认的运行计划")?;
        Ok(serde_json::from_str(&body)?)
    }

    pub fn workspaces(&self, target: Option<Id>) -> Result<Vec<Workspace>> {
        let mut stmt=self.0.prepare(
            "SELECT manifest,cleaned=1 FROM workspaces WHERE ?1 IS NULL OR goal=?1 ORDER BY goal,sequence",
        )?;
        let mut rows = stmt.query([target])?;
        let mut workspaces = vec![];
        while let Some(row) = rows.next()? {
            let manifest: Manifest = serde_json::from_str(&row.get::<_, String>(0)?)?;
            let path = manifest.root();
            let mut runs = vec![];
            let mut query=self.0.prepare(
                "SELECT sequence,host,profile,config,created_at,state,binding
                 FROM workspace_runs LEFT JOIN run_terminals USING(ticket) WHERE workspace=? ORDER BY sequence",
            )?;
            let mut records = query.query([manifest.id])?;
            while let Some(record) = records.next()? {
                let sequence = record.get(0)?;
                let host: String = record.get(1)?;
                let binding: Option<Binding> = record
                    .get::<_, Option<String>>(6)?
                    .map(|s| serde_json::from_str(&s))
                    .transpose()?;
                runs.push(Run {
                    terminal: binding.as_ref().map(|b| b.address.clone()),
                    binding,
                    sequence,
                    path: manifest.layout(sequence, &host).run,
                    host,
                    profile: record.get(2)?,
                    config: serde_json::from_str(&record.get::<_, String>(3)?)?,
                    created_at: record.get(4)?,
                    state: record.get(5)?,
                });
            }
            workspaces.push(Workspace {
                scratch: path.join("scratch"),
                path,
                manifest,
                runs,
                cleaned: row.get(1)?,
            });
        }
        Ok(workspaces)
    }

    pub fn clean_workspace(&mut self, workspace: &Workspace, dry_run: bool) -> Result<()> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let id = workspace.manifest.id;
        let target = workspace.manifest.goal;
        ensure!(
            goal(&load(&tx)?, target)?.done() && pending(&tx, target)?.is_none(),
            "目标仍在使用"
        );
        let mut plans = vec![];
        {
            let mut stmt = tx.prepare(
                "SELECT prepared FROM workspace_runs WHERE workspace=? ORDER BY sequence",
            )?;
            let mut rows = stmt.query([id])?;
            while let Some(row) = rows.next()? {
                plans.push(serde_json::from_str(&row.get::<_, String>(0)?)?);
            }
        }
        ensure!(plans.len() == workspace.runs.len(), "运行记录已变化");
        // 0 = present, 2 = preflight succeeded and deletion may be retried, 1 = cleaned.
        let state: i64 = tx.query_row("SELECT cleaned FROM workspaces WHERE id=?", [id], |r| {
            r.get(0)
        })?;
        ensure!(state != 1, "已清理");
        workspace::files::clean(workspace, &plans, true, state == 2)?;
        if dry_run {
            return Ok(());
        }
        tx.execute("UPDATE workspaces SET cleaned=2 WHERE id=?", [id])?;
        tx.commit()?;

        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let deleting: bool =
            tx.query_row("SELECT cleaned=2 FROM workspaces WHERE id=?", [id], |r| {
                r.get(0)
            })?;
        ensure!(deleting, "已清理");
        workspace::files::clean(workspace, &plans, false, true)?;
        tx.execute("UPDATE workspaces SET cleaned=1 WHERE id=?", [id])?;
        tx.commit()?;
        Ok(())
    }
}

pub fn allocate(
    db: &Connection,
    id: Id,
    goal: &Goal,
    op: &Launch,
    project: &Path,
) -> Result<(Manifest, Id, bool)> {
    let claim: Option<Id> = db.query_row(
        "SELECT max(id) FROM events WHERE target=? AND action='claim'",
        [id],
        |r| r.get(0),
    )?;
    let existing: Option<String> = db.query_row(
        "SELECT manifest FROM workspaces WHERE goal=? AND claim IS ? AND cleaned=0 ORDER BY sequence DESC LIMIT 1",
        (id,claim),
        |r|r.get(0),
    ).optional()?;
    let first = existing.is_none();
    let manifest: Manifest = if let Some(body) = existing {
        serde_json::from_str(&body)?
    } else {
        let (sequence, created_at) = db.query_row(
            "SELECT coalesce(max(sequence),0)+1,CURRENT_TIMESTAMP FROM workspaces WHERE goal=?",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        db.execute(
            "INSERT INTO workspaces(goal,sequence,claim,manifest) VALUES(?,?,?,'')",
            (id, sequence, claim),
        )?;
        let manifest = Manifest {
            schema: 1,
            id: db.query_row("SELECT max(id) FROM workspaces", [], |r| r.get(0))?,
            goal: id,
            sequence,
            parent: goal.parent,
            title: goal.title.clone(),
            slug: goal.slug.clone().unwrap_or_else(|| goal.title.clone()),
            actor: goal.owner.clone(),
            role: op.role.clone(),
            project: project.to_owned(),
            created_at,
        };
        db.execute(
            "UPDATE workspaces SET manifest=? WHERE id=?",
            (serde_json::to_string(&manifest)?, manifest.id),
        )?;
        manifest
    };
    ensure!(
        manifest.project == project && manifest.actor == goal.owner && manifest.role == op.role,
        "参与身份或项目已变化"
    );
    let sequence: Id = db.query_row(
        "SELECT coalesce(max(sequence),0)+1 FROM workspace_runs WHERE workspace=?",
        [manifest.id],
        |r| r.get(0),
    )?;
    Ok((manifest, sequence, first))
}

pub fn save_run(
    db: &Connection,
    workspace: Id,
    sequence: Id,
    op: &Launch,
    profile: Option<&str>,
    config: &Profile,
    run: &PreparedRun,
) -> Result<()> {
    db.execute(
        "INSERT INTO workspace_runs(workspace,sequence,ticket,host,profile,config,prepared)
        VALUES(?,?,?,?,?,?,?)",
        params![
            workspace,
            sequence,
            op.ticket,
            op.host,
            profile,
            serde_json::to_string(config)?,
            serde_json::to_string(run)?
        ],
    )?;
    Ok(())
}

pub fn confirm(db: &Connection, ticket: &str, binding: Option<&Binding>) -> Result<()> {
    let state = if let Some(binding) = binding {
        db.execute(
            "INSERT INTO run_terminals(ticket,binding) VALUES(?,?)",
            (ticket, serde_json::to_string(binding)?),
        )?;
        "confirmed"
    } else {
        "cancelled"
    };
    db.execute(
        "UPDATE workspace_runs SET state=? WHERE ticket=?",
        (state, ticket),
    )?;
    Ok(())
}

pub fn attach_claim(db: &Connection, ticket: &str, event: Id) -> Result<()> {
    db.execute(
        "UPDATE workspaces SET claim=? WHERE claim IS NULL AND id=(SELECT workspace FROM workspace_runs WHERE ticket=?)",
        (event,ticket),
    )?;
    Ok(())
}

pub fn record_external(db: &Connection, goal: Id, terminal: &str, cwd: Option<&str>) -> Result<()> {
    db.execute("DELETE FROM external_workspaces WHERE goal=?", [goal])?;
    if let Some(path) = cwd.filter(|p| Path::new(p).is_absolute()) {
        db.execute(
            "INSERT INTO external_workspaces VALUES(?,?,?)",
            (goal, terminal, path),
        )?;
    }
    Ok(())
}
