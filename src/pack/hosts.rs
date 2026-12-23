use super::resolver;
use crate::changes::Changes;
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, Transaction};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

fn directory(root: &Path, component: &str) -> Result<PathBuf> {
    let path = root.join(component);
    if !path.try_exists()? {
        fs::create_dir(&path)?;
    }
    ensure!(
        path.symlink_metadata()?.is_dir(),
        "请使用普通目录 {}",
        path.display()
    );
    Ok(path)
}

fn skills(root: &Path, host: &str) -> Result<PathBuf> {
    let parent = crate::host::adapter(host)?
        .skills_root()
        .context("宿主不支持原生 Skill")?;
    directory(&directory(root, parent)?, "skills")
}

fn registered(db: &Connection) -> Result<Vec<(String, PathBuf)>> {
    let mut stmt = db.prepare("SELECT host,root FROM project_hosts ORDER BY host")?;
    Ok(stmt
        .query_map([], |row| {
            Ok((row.get(0)?, PathBuf::from(row.get::<_, String>(1)?)))
        })?
        .collect::<rusqlite::Result<_>>()?)
}

fn project_root(db: &Connection, host: &str) -> Result<Option<PathBuf>> {
    Ok(registered(db)?
        .into_iter()
        .find(|(name, _)| name == host)
        .map(|(_, path)| path))
}

// Both synchronization and launch use the same name collision and source checks.
fn skill_sources(sources: &[resolver::Source]) -> Result<BTreeMap<String, (PathBuf, String)>> {
    let mut desired = BTreeMap::new();
    for (id, (record, _)) in resolver::effective(sources, "skill")? {
        let (pack, skill) = id.split_once('/').context("Skill 名称无效")?;
        let source = record.path.parent().context("Skill 路径无效")?;
        ensure!(source.symlink_metadata()?.is_dir(), "Skill 目录无效");
        ensure!(
            desired
                .insert(skill.to_owned(), (source.to_owned(), pack.to_owned()))
                .is_none(),
            "Skill 同名冲突 {skill}"
        );
    }
    Ok(desired)
}

pub(super) fn bindings(
    db: &Connection,
    host: &str,
    project: &Path,
    sources: &[resolver::Source],
    context: &mut super::ResourceContext,
) -> Result<()> {
    let Some(folder) = crate::host::adapter(host)?.skills_root() else {
        return Ok(());
    };
    if let Some(root) = project_root(db, host)? {
        ensure!(
            crate::platform::same_path(&root, project),
            "工作库已关联其他项目，请核对项目根目录"
        );
        context.initialized = true;
    }
    let base = project.join(folder).join("skills");
    let mut stmt = db.prepare("SELECT destination,source FROM managed_skills")?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let link = PathBuf::from(row.get::<_, String>(0)?);
        if !link
            .parent()
            .is_some_and(|dir| crate::platform::same_path(dir, &base))
        {
            continue;
        }
        let source = PathBuf::from(row.get::<_, String>(1)?);
        ensure!(
            source.is_dir() && crate::platform::link_matches(&link, &source),
            "Skill 链接已变化，请刷新资源包"
        );
        let name = link
            .file_name()
            .and_then(|v| v.to_str())
            .context("Skill 名称无效")?;
        context.skills.insert(name.to_owned(), source);
    }
    if context.initialized {
        let effective = skill_sources(sources)?;
        ensure!(
            context.skills.len() == effective.len()
                && effective
                    .iter()
                    .all(|(name, (path, _))| context.skills.get(name) == Some(path)),
            "Skill 来源已变化，请运行 orch --as user pack sync"
        );
    }
    Ok(())
}

impl Changes {
    fn apply(&mut self, db: &Connection) -> Result<()> {
        let hosts = registered(db)?;
        if hosts.is_empty() {
            return Ok(());
        }
        let mut desired = BTreeMap::new();
        let mut roots = Vec::new();
        let effective = skill_sources(&resolver::sources(db)?)?;
        for (host, root) in hosts {
            let folder = skills(&root, &host)?;
            for (skill, entry) in &effective {
                ensure!(
                    desired.insert(folder.join(skill), entry.clone()).is_none(),
                    "Skill 同名冲突 {skill}"
                );
            }
            roots.push(folder);
        }
        let mut stmt = db.prepare("SELECT destination,source FROM managed_skills")?;
        let owned = stmt
            .query_map([], |r| {
                Ok((
                    PathBuf::from(r.get::<_, String>(0)?),
                    PathBuf::from(r.get::<_, String>(1)?),
                ))
            })?
            .collect::<rusqlite::Result<BTreeMap<_, _>>>()?;
        for (path, source) in &owned {
            ensure!(
                roots.iter().any(|root| path
                    .parent()
                    .is_some_and(|dir| crate::platform::same_path(dir, root))),
                "链接已超出项目目录"
            );
            let matches = crate::platform::link_matches(path, source);
            if desired.get(path).map(|(p, _)| p) == Some(source) && matches {
                desired.remove(path);
                continue;
            }
            if matches {
                self.unlink(path, source)?;
            }
            db.execute(
                "DELETE FROM managed_skills WHERE destination=?",
                [path.to_str()],
            )?;
        }
        for (path, (source, name)) in desired {
            ensure!(
                path.symlink_metadata().is_err(),
                "Skill 同名冲突，已有文件或链接 {}",
                path.display()
            );
            self.link(path.clone(), source.clone())
                .with_context(|| format!("安装 Skill 失败 {}", path.display()))?;
            db.execute(
                "INSERT INTO managed_skills VALUES(?,?,?)",
                (path.to_str(), source.to_str(), name),
            )?;
        }
        Ok(())
    }
}

pub(crate) fn sync(tx: Transaction<'_>) -> Result<()> {
    let mut changes = Changes::default();
    changes.apply(&tx)?;
    tx.commit()?;
    changes.commit();
    Ok(())
}

pub fn init(db: &mut Connection, hosts: &[String], migrate: bool) -> Result<()> {
    for name in hosts {
        ensure!(
            crate::host::adapter(name)?.config_path().is_some(),
            "宿主 {name} 不支持项目初始化"
        );
    }
    let scope = crate::store::scope(db)?;
    let root = scope.root.as_deref().context("缺少项目目录")?;
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let mut changes = Changes::default();
    ensure!(
        registered(&tx)?
            .iter()
            .all(|(_, saved)| crate::platform::same_path(saved, root)),
        "此工作库已经关联其他项目"
    );
    crate::store::verify_project_root(&tx, root)?;
    let mut candidates = Vec::new();
    if migrate {
        ensure!(!hosts.is_empty(), "迁移需要 --host 指定宿主");
        let path = Path::new(tx.path().context("缺少用户工作库")?).canonicalize()?;
        let mut args = scope.args(&path)?;
        args.push("mcp".into());
        candidates.push(args);
        let imported: Option<String> = tx.query_row(
            "SELECT imported_from FROM projects WHERE id=?",
            [scope.id],
            |r| r.get(0),
        )?;
        if let Some(legacy) = imported {
            candidates.push(vec!["--db".into(), legacy, "mcp".into()]);
        }
    }
    for host in hosts {
        if migrate {
            let config = crate::host::adapter(host)?
                .config_path()
                .context("未知宿主")?;
            let path = root.join(config);
            if path.try_exists()? {
                ensure!(
                    path.symlink_metadata()?.is_file() && crate::platform::real_path(&path)?,
                    "配置必须为项目中的普通文件"
                );
                let original = fs::read_to_string(&path)?;
                if let Some(updated) =
                    crate::install::registration::migrate(host, &original, &candidates)?
                {
                    changes.config(path, updated.into_bytes(), Some(original.into_bytes()))?;
                }
            }
        }
        tx.execute(
            "INSERT OR IGNORE INTO project_hosts VALUES(?,?)",
            (host, root.to_str()),
        )?;
        skills(root, host)?;
    }
    changes.apply(&tx)?;
    tx.commit()?;
    changes.commit();
    println!("已初始化 {}", root.display());
    Ok(())
}
