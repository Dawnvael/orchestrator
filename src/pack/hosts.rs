use super::resolver;
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, Transaction};
use std::{
    collections::BTreeMap,
    env, fs,
    io::Write,
    os::unix::fs::symlink,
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

pub fn project_root(db: &Connection, host: &str) -> Result<Option<PathBuf>> {
    Ok(registered(db)?
        .into_iter()
        .find(|(name, _)| name == host)
        .map(|(_, path)| path))
}

enum Undo {
    Unlink(PathBuf, PathBuf),
    Restore(PathBuf, PathBuf),
    Config(PathBuf, Vec<u8>, Option<Vec<u8>>),
}

#[derive(Default)]
struct Changes(Vec<Undo>);

impl Drop for Changes {
    fn drop(&mut self) {
        for change in self.0.drain(..).rev() {
            let result = match change {
                Undo::Unlink(path, source) if fs::read_link(&path).ok() == Some(source.clone()) => {
                    fs::remove_file(path)
                }
                Undo::Restore(path, source) => symlink(source, path),
                Undo::Config(path, written, old)
                    if fs::read(&path).ok().as_ref() == Some(&written) =>
                {
                    match old {
                        Some(bytes) => fs::write(path, bytes),
                        None => fs::remove_file(path),
                    }
                }
                _ => continue,
            };
            if let Err(error) = result {
                eprintln!("恢复安装现场失败：{error}");
            }
        }
    }
}

impl Changes {
    fn config(&mut self, path: PathBuf, bytes: Vec<u8>, old: Option<Vec<u8>>) -> Result<()> {
        let temp = path.with_extension(format!("orch-{}.tmp", std::process::id()));
        let mut file = fs::File::create_new(&temp)?;
        let mut write = || -> Result<()> {
            file.write_all(&bytes)?;
            if old.is_some() {
                ensure!(fs::read(&path).ok() == old, "配置已变化，请重试");
                fs::set_permissions(&temp, fs::metadata(&path)?.permissions())?;
                fs::rename(&temp, &path)?;
            } else {
                fs::hard_link(&temp, &path)?;
            }
            Ok(())
        };
        let result = write();
        let _ = fs::remove_file(temp);
        result?;
        self.0.push(Undo::Config(path, bytes, old));
        Ok(())
    }

    fn apply(&mut self, db: &Connection) -> Result<()> {
        let hosts = registered(db)?;
        if hosts.is_empty() {
            return Ok(());
        }
        let mut desired = BTreeMap::new();
        let mut roots = Vec::new();
        let effective = resolver::effective(db, "skill")?;
        for (host, root) in hosts {
            let folder = skills(&root, &host)?;
            for (id, (record, _)) in &effective {
                let (pack, skill) = id.split_once('/').context("Skill 名称无效")?;
                let source = record
                    .path
                    .parent()
                    .context("Skill 路径无效")?
                    .to_path_buf();
                ensure!(source.symlink_metadata()?.is_dir(), "Skill 目录无效");
                ensure!(
                    desired
                        .insert(folder.join(skill), (source, pack.to_owned()))
                        .is_none(),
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
                roots.iter().any(|root| path.parent() == Some(root)),
                "链接已超出项目目录"
            );
            let matches = fs::read_link(path).as_ref().ok() == Some(source);
            if desired.get(path).map(|(p, _)| p) == Some(source) && matches {
                desired.remove(path);
                continue;
            }
            if matches {
                fs::remove_file(path)?;
                self.0.push(Undo::Restore(path.clone(), source.clone()));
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
            symlink(&source, &path)
                .with_context(|| format!("安装 Skill 失败 {}", path.display()))?;
            self.0.push(Undo::Unlink(path.clone(), source.clone()));
            db.execute(
                "INSERT INTO managed_skills VALUES(?,?,?)",
                (path.to_str(), source.to_str(), name),
            )?;
        }
        Ok(())
    }
}

pub(super) fn sync(tx: Transaction<'_>) -> Result<()> {
    let mut changes = Changes::default();
    changes.apply(&tx)?;
    tx.commit()?;
    changes.0.clear();
    Ok(())
}

fn configure(
    changes: &mut Changes,
    host: &str,
    root: &Path,
    args: &[String],
    previous: Option<&[String]>,
) -> Result<()> {
    let adapter = crate::host::adapter(host)?;
    let config = adapter.config_path().context("宿主不支持项目初始化")?;
    if let Some((dir, _)) = config.split_once('/') {
        directory(root, dir)?;
    }
    let path = root.join(config);
    let old = match path.symlink_metadata() {
        Ok(meta) => {
            ensure!(meta.is_file(), "配置必须是普通文件 {}", path.display());
            Some(fs::read(&path)?)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };
    let original = std::str::from_utf8(old.as_deref().unwrap_or_default())?;
    let Some(text) = adapter.merge_config(original, args, previous)? else {
        return Ok(());
    };
    changes.config(path, text.into_bytes(), old)
}

/// Keep host files and the project registry in sync if import fails partway.
pub fn migrate(tx: Transaction<'_>, root: &Path, legacy: &Path) -> Result<()> {
    let mut changes = Changes::default();
    let mut previous = crate::project::Scope::default().args(legacy)?;
    previous.push("mcp".into());
    let mut args =
        crate::store::scope(&tx)?.args(Path::new(tx.path().context("缺少用户工作库")?))?;
    args.push("mcp".into());
    for (host, _) in registered(&tx)? {
        configure(&mut changes, &host, root, &args, Some(&previous))?;
    }
    changes.apply(&tx)?;
    tx.commit()?;
    changes.0.clear();
    Ok(())
}

pub fn init(db: &mut Connection, hosts: &[String]) -> Result<()> {
    for name in hosts {
        ensure!(
            crate::host::adapter(name)?.config_path().is_some(),
            "宿主 {name} 不支持项目初始化"
        );
    }
    let scope = crate::store::scope(db)?;
    let root = scope
        .root
        .clone()
        .unwrap_or(env::current_dir()?.canonicalize()?);
    let path = PathBuf::from(db.path().context("需要文件工作库")?).canonicalize()?;
    let mut args = scope.args(&path)?;
    args.push("mcp".into());
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let mut changes = Changes::default();
    ensure!(
        registered(&tx)?.iter().all(|(_, saved)| *saved == root),
        "此工作库已经关联其他项目"
    );
    crate::store::verify_project_root(&tx, &root)?;
    for host in hosts {
        configure(&mut changes, host, &root, &args, None)?;
        tx.execute(
            "INSERT OR IGNORE INTO project_hosts VALUES(?,?)",
            (host, root.to_str()),
        )?;
        skills(&root, host)?;
    }
    changes.apply(&tx)?;
    tx.commit()?;
    changes.0.clear();
    println!("已初始化 {}", root.display());
    Ok(())
}
