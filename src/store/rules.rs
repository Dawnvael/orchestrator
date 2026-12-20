//! Explicit project selections. Refreshing a pack never silently changes active rules.
use super::*;
use crate::context::{ActiveLint, ProjectContext};
use crate::pack;
use std::path::PathBuf;

pub(super) fn setup(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS project_rules(
        kind TEXT NOT NULL, reference TEXT NOT NULL, root TEXT NOT NULL,
        snapshot TEXT NOT NULL, PRIMARY KEY(kind,reference));",
    )?;
    Ok(())
}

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
    let other: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM project_hosts WHERE root<>?1)
                    OR EXISTS(SELECT 1 FROM project_rules WHERE kind='lint' AND root<>?1)",
        [root.to_str()],
        |r| r.get(0),
    )?;
    ensure!(!other, "工作库已关联其他项目，请核对项目根目录");
    Ok(())
}

impl Store {
    pub fn context(&self) -> Result<ProjectContext> {
        let mut context = ProjectContext::default();
        let mut stmt = self.0.prepare(
            "SELECT kind,reference,root,snapshot FROM project_rules ORDER BY kind,reference",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let rule: Resource = serde_json::from_str(&row.get::<_, String>(3)?)?;
            ensure!(
                rule.reference == row.get::<_, String>(1)?
                    && pack::hash(&rule.content) == rule.version,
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
        let scope = self.scope()?;
        if scope.home.is_some() {
            let layers = crate::config::Layers::load(&scope)?;
            let defaults = pack::resolver::default_policies(&self.0)?;
            for id in defaults
                .iter()
                .filter(|id| !layers.user.policies.disabled.contains(id))
                .chain(&layers.user.policies.enabled)
                .filter(|id| !layers.project.policies.disabled.contains(id))
                .chain(&layers.project.policies.enabled)
            {
                if context.policies.iter().any(|p| p.reference == *id) {
                    continue;
                }
                let policy = pack::resolve(&self.0, "policy", id)?;
                pack::validate_policy(id, &policy.content)?;
                context.policies.push(policy);
            }
            let Some(root) = scope.root.as_ref() else {
                return Ok(context);
            };
            for id in &layers.user.lints.enabled {
                let (_, plain) = pack::resolver::split(id)?;
                let reference = format!("user:{plain}");
                let rule = pack::resolve(&self.0, "lint", &reference)?;
                context.lints.push(ActiveLint {
                    root: root.clone(),
                    rule,
                });
            }
            for id in &layers.project.lints.enabled {
                if context.lints.iter().any(|p| p.rule.reference == *id) {
                    continue;
                }
                let rule = pack::resolve(&self.0, "lint", id)?;
                context.lints.push(ActiveLint {
                    root: root.clone(),
                    rule,
                });
            }
        }
        Ok(context)
    }

    pub fn change_rule(
        &mut self,
        actor: &Actor,
        kind: &str,
        id: &str,
        enabled: bool,
    ) -> Result<()> {
        actor.authorize("user", None)?;
        ensure!(matches!(kind, "policy" | "lint"), "未知规则类型");
        let project = self.scope()?.root;
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if enabled {
            let rule = pack::resolve(&tx, kind, id)?;
            let root = project.unwrap_or(std::env::current_dir()?.canonicalize()?);
            if kind == "lint" {
                verify_project_root(&tx, &root)?;
                crate::lint::Rule::parse(&rule.content)?.paths(&root)?;
            } else {
                pack::validate_policy(id, &rule.content)?;
            }
            tx.execute(
                "INSERT OR REPLACE INTO project_rules(kind,reference,root,snapshot) VALUES(?,?,?,?)",
                params![kind,id,root.to_str(),serde_json::to_string(&rule)?],
            )?;
        } else {
            ensure!(
                changed(
                    &tx,
                    "DELETE FROM project_rules WHERE kind=? AND reference=?",
                    (kind, id)
                )?,
                "项目规则未启用"
            );
        }
        tx.commit()?;
        Ok(())
    }
}
