//! Explicit project selections. Refreshing a pack never silently changes active rules.
use super::*;
use crate::context::{ActiveLint, ProjectContext};
use crate::pack;
use std::path::PathBuf;

pub(crate) fn require_inactive(db: &Connection, pack: &str) -> Result<()> {
    let active: Option<String> = db.query_row(
        "SELECT kind || ' ' || reference FROM project_rules WHERE instr(reference, ? || '/')=1 LIMIT 1",
        [pack],
        |r|r.get(0),
    ).optional()?;
    if let Some(name) = active {
        anyhow::bail!("请先停用项目规则 {name}");
    }
    Ok(())
}

pub(crate) fn verify_project_root(db: &Connection, root: &Path) -> Result<()> {
    let mut stmt = db.prepare(
        "SELECT root FROM project_hosts UNION SELECT root FROM project_rules WHERE kind='lint'",
    )?;
    for saved in stmt.query_map([], |r| r.get::<_, String>(0))? {
        ensure!(
            crate::platform::same_path(Path::new(&saved?), root),
            "工作库已关联其他项目，请核对项目根目录"
        );
    }
    Ok(())
}

pub(crate) fn pinned_rules(db: &Connection) -> Result<ProjectContext> {
    let mut context = ProjectContext::default();
    let mut stmt = db.prepare(
        "SELECT kind,reference,root,snapshot FROM project_rules ORDER BY kind,reference",
    )?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let rule: Resource = serde_json::from_str(&row.get::<_, String>(3)?)?;
        ensure!(
            rule.reference == row.get::<_, String>(1)?
                && crate::fingerprint(&rule.content) == rule.version,
            "规则快照损坏"
        );
        match row.get::<_, String>(0)?.as_str() {
            "policy" => context.policies.push(rule),
            "lint" => context.lints.push(ActiveLint {
                root: PathBuf::from(row.get::<_, String>(2)?),
                rule,
            }),
            _ => anyhow::bail!("未知规则类型"),
        }
    }
    Ok(context)
}

impl Store {
    pub fn context(&self) -> Result<ProjectContext> {
        Ok(self.catalog().context(None)?.rules)
    }

    pub fn change_rule(
        &mut self,
        actor: &Actor,
        kind: pack::Kind,
        id: &str,
        enabled: bool,
    ) -> Result<()> {
        actor.authorize("user", None)?;
        ensure!(
            matches!(kind, pack::Kind::Policy | pack::Kind::Lint),
            "未知规则类型"
        );
        let project = self.scope()?.root;
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if enabled {
            let rule = pack::CatalogReader::new(&tx).resolve(kind.reference(id))?;
            let root = project.unwrap_or(std::env::current_dir()?.canonicalize()?);
            if kind == pack::Kind::Lint {
                verify_project_root(&tx, &root)?;
                crate::lint::Rule::parse(&rule.content)?.paths(&root)?;
            } else {
                rule.validate_policy()?;
            }
            tx.execute(
                "INSERT OR REPLACE INTO project_rules(kind,reference,root,snapshot) VALUES(?,?,?,?)",
                params![kind.as_str(),id,root.to_str(),serde_json::to_string(&rule)?],
            )?;
        } else {
            ensure!(
                changed(
                    &tx,
                    "DELETE FROM project_rules WHERE kind=? AND reference=?",
                    (kind.as_str(), id)
                )?,
                "项目规则未启用"
            );
        }
        tx.commit()?;
        Ok(())
    }
}
