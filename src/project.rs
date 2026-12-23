//! Resolve the project once per invocation. Children inherit the database and project ID.
use crate::{
    Command,
    store::{Store, scoped},
};
use anyhow::{Context, Result, bail, ensure};
use rusqlite::Connection;
use std::{
    env, fs,
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Default, Clone)]
pub struct Scope {
    pub id: i64,
    pub home: Option<PathBuf>,
    pub root: Option<PathBuf>,
}
impl Scope {
    pub fn user(&self) -> bool {
        self.home.is_some() && self.id == 0
    }
    pub fn args(&self, db: &Path) -> Result<Vec<String>> {
        let mut args = vec![
            "--db".into(),
            db.to_str().context("工作库路径无效")?.to_owned(),
        ];
        if self.id > 0 {
            args.extend(["--project".into(), self.id.to_string()]);
        }
        Ok(args)
    }
}

#[derive(clap::Subcommand)]
pub enum Action {
    List,
    Add {
        #[arg(default_value = ".")]
        path: PathBuf,
        #[arg(long)]
        name: Option<String>,
    },
    /// 导入当前目录的旧工作库，保留源文件
    Import {
        #[arg(default_value = ".orchestrator/work.sqlite3")]
        path: PathBuf,
    },
}

pub fn home() -> Result<PathBuf> {
    let path = match env::var_os("ORCH_HOME") {
        Some(path) => PathBuf::from(path),
        None => crate::platform::home_dir()?.join(".orchestrator"),
    };
    ensure!(path.is_absolute(), "ORCH_HOME 必须为绝对路径");
    Ok(path)
}

pub(crate) fn connect(path: &Path) -> Result<Connection> {
    fs::create_dir_all(path.parent().context("缺少用户目录")?)?;
    ensure!(!path.is_symlink(), "用户工作库不能是符号链接");
    let mut db = Connection::open(path)?;
    db.busy_timeout(Duration::from_secs(5))?;
    db.pragma_update(None, "journal_mode", "WAL")?;
    scoped::setup(&mut db)?;
    Ok(db)
}

pub(crate) type Project = (i64, String, PathBuf);

pub(crate) fn projects(db: &Connection) -> Result<Vec<Project>> {
    let mut stmt = db.prepare("SELECT id,name,root FROM projects ORDER BY id")?;
    Ok(stmt
        .query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, PathBuf::from(r.get::<_, String>(2)?)))
        })?
        .collect::<rusqlite::Result<_>>()?)
}

fn register(db: &Connection, root: &Path, name: Option<&str>) -> Result<i64> {
    ensure!(root.is_dir(), "项目路径必须为目录");
    #[cfg(windows)]
    if let Some((id, _, _)) = projects(db)?
        .iter()
        .find(|(_, _, saved)| crate::platform::same_path(saved, root))
    {
        return Ok(*id);
    }
    let name = name
        .or_else(|| root.file_name()?.to_str())
        .context("缺少项目名")?;
    ensure!(!name.trim().is_empty(), "项目名为空");
    let root = root.to_str().context("项目路径无效")?;
    db.execute(
        "INSERT OR IGNORE INTO projects(name,root) VALUES(?,?)",
        (name, root),
    )?;
    Ok(db.query_row("SELECT id FROM projects WHERE root=?", [root], |r| r.get(0))?)
}

pub fn global(command: &Command, actor: Option<&str>, explicit: Option<&Path>) -> Result<bool> {
    if !matches!(
        command,
        Command::Project { .. } | Command::Status { all: true }
    ) {
        return Ok(false);
    }
    ensure!(
        env::var_os("ORCH_TICKET").is_none() && actor.is_none_or(|a| a == "user"),
        "需要用户身份"
    );
    let path = database_path(explicit)?;
    let mut db = connect(&path)?;
    let home = path.parent().context("缺少用户目录")?.canonicalize()?;
    match command {
        Command::Project {
            action: Action::Add { path, name },
        } => {
            let root = path.canonicalize()?;
            let id = register(&db, &root, name.as_deref())?;
            println!("P{id} · {}", root.display());
        }
        Command::Project {
            action: Action::Import { path },
        } => {
            let root = env::current_dir()?.canonicalize()?;
            let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let id = register(&tx, &root, None)?;
            Store::import(tx, id, &home, &root, path)?;
            println!("已导入 P{id}");
        }
        _ => {
            for (id, name, root) in projects(&db)? {
                println!("P{id} · {name} · {}", root.display());
                if matches!(command, Command::Status { .. }) {
                    let mut store = Store::scoped(
                        connect(&path)?,
                        &Scope {
                            id,
                            home: Some(home.clone()),
                            root: Some(root),
                        },
                    )?;
                    crate::tree(&crate::query::View::load(&mut store, None)?, 0, "  ", None);
                }
            }
        }
    }
    Ok(true)
}

/// Old launch plans pass the database path. Treat it as an assertion only.
pub(crate) fn database_path(explicit: Option<&Path>) -> Result<PathBuf> {
    let path = home()?.join("orchestrator.sqlite3");
    let inherited = env::var_os("ORCH_DB").map(PathBuf::from);
    for requested in explicit.into_iter().chain(inherited.as_deref()) {
        if requested == path {
            continue;
        }
        let resolved = requested.canonicalize().ok().zip(path.canonicalize().ok());
        ensure!(
            resolved.is_some_and(|(requested, current)| requested == current),
            "--db 和 ORCH_DB 只能指向当前用户工作库，请使用 ORCH_HOME 选择用户目录。迁移旧库请取消路径参数后执行 orch project import"
        );
    }
    Ok(path)
}

pub(crate) fn select<'a>(entries: &'a [Project], key: &str) -> Result<&'a Project> {
    if let Ok(number) = key.parse::<i64>()
        && let Some(project) = entries.iter().find(|(id, _, _)| *id == number)
    {
        return Ok(project);
    }
    if let Ok(path) = Path::new(key).canonicalize()
        && let Some(project) = entries
            .iter()
            .find(|(_, _, root)| crate::platform::same_path(root, &path))
    {
        return Ok(project);
    }
    let mut names = entries.iter().filter(|(_, name, _)| name == key);
    let one = names.next().context("项目不存在")?;
    ensure!(names.next().is_none(), "项目重名，请使用编号或路径");
    Ok(one)
}

fn allows_user_catalog(command: &Command) -> bool {
    use crate::{
        pack::Action as Pack,
        rules_cli::{LintAction::Manage, RuleAction::Browse},
    };
    matches!(
        command,
        Command::Context
            | Command::Policy { action: Browse(_) }
            | Command::Lint {
                action: Manage(Browse(_))
            }
            | Command::Role { .. }
            | Command::Playbook { .. }
            | Command::Skill { .. }
            | Command::Pack {
                action: Pack::List | Pack::Show { .. } | Pack::Validate { .. } | Pack::Init { .. },
                ..
            }
    )
}

fn locate(
    db: &Connection,
    command: &Command,
    selected: Option<&str>,
    managed: bool,
) -> Result<Option<(i64, PathBuf)>> {
    let entries = projects(db)?;
    if let Some(key) = selected {
        let (id, _, root) = select(&entries, key)?;
        return Ok(Some((*id, root.clone())));
    }
    let cwd = env::current_dir()?.canonicalize()?;
    if let Some(found) = enclosing(&entries, &cwd, matches!(command, Command::Init { .. }))? {
        return Ok(Some(found));
    }
    if allows_user_catalog(command)
        || (!managed && matches!(command, Command::Mcp { .. } | Command::New { .. }))
    {
        return Ok(None);
    }
    if !managed
        && matches!(
            command,
            Command::Init { .. }
                | Command::Pack {
                    action: crate::pack::Action::Add { .. },
                    ..
                }
        )
    {
        return Ok(Some((register(db, &cwd, None)?, cwd)));
    }
    bail!("当前目录未登记项目，请执行 orch project add . 或使用 --project")
}

pub(crate) fn enclosing(
    entries: &[Project],
    cwd: &Path,
    exact: bool,
) -> Result<Option<(i64, PathBuf)>> {
    for dir in cwd.ancestors() {
        if let Some((id, _, root)) = entries
            .iter()
            .find(|(_, _, root)| crate::platform::same_path(root, dir))
        {
            return Ok(Some((*id, root.clone())));
        }
        ensure!(
            !dir.join(".orchestrator/work.sqlite3").is_file(),
            "发现旧工作库，请先在项目根目录执行 orch project import"
        );
        if exact {
            break;
        }
    }
    Ok(None)
}

pub fn open_http(home: &Path, project: Option<i64>, cwd: Option<&Path>) -> Result<Store> {
    let db = connect(&home.join("orchestrator.sqlite3"))?;
    let entries = projects(&db)?;
    let located = cwd
        .map(|dir| enclosing(&entries, dir, false))
        .transpose()?
        .flatten();
    let selected = match project {
        Some(id) => {
            let (_, _, root) = entries.iter().find(|p| p.0 == id).context("项目不存在")?;
            if cwd.is_some() {
                ensure!(
                    located.as_ref().map(|v| v.0) == Some(id),
                    "工作目录与项目不符"
                );
            }
            Some((id, root.clone()))
        }
        None => located,
    };
    scoped_store(db, home.to_owned(), selected)
}

pub fn open(
    command: &Command,
    explicit: Option<PathBuf>,
    selector: Option<String>,
) -> Result<Store> {
    let user = matches!(command, Command::Pack { user: true, .. });
    let managed = env::var_os("ORCH_TICKET").is_some();
    let inherited = env::var("ORCH_PROJECT_ID").ok();
    if managed {
        ensure!(
            !user
                && selector
                    .as_ref()
                    .zip(inherited.as_ref())
                    .is_none_or(|(s, id)| s == id),
            "托管进程禁止切换项目"
        );
    }
    let path = database_path(explicit.as_deref())?;
    let db = connect(&path)?;
    let home = path.parent().context("缺少用户目录")?.canonicalize()?;
    let selected = selector.or(inherited);
    let project = if user {
        None
    } else {
        locate(&db, command, selected.as_deref(), managed)?
    };
    let store = scoped_store(db, home, project)?;
    if managed
        && !matches!(
            command,
            Command::Worker { .. } | Command::Deliver { .. } | Command::Dispatcher { .. }
        )
    {
        store.verify_ticket(&env::var("ORCH_TICKET")?)?;
    }
    Ok(store)
}

fn scoped_store(db: Connection, home: PathBuf, project: Option<(i64, PathBuf)>) -> Result<Store> {
    let mut scope = Scope {
        home: Some(home),
        ..Scope::default()
    };
    if let Some((id, root)) = project {
        if root.join(".orchestrator/work.sqlite3").is_file() {
            let imported: bool = db.query_row(
                "SELECT imported_from IS NOT NULL FROM projects WHERE id=?",
                [id],
                |r| r.get(0),
            )?;
            ensure!(
                imported,
                "发现旧工作库，请先在项目根目录执行 orch project import"
            );
        }
        scope.id = id;
        scope.root = Some(root);
    }
    Store::scoped(db, &scope)
}

pub(crate) fn register_session(db: &Connection, requested: &Path) -> Result<(i64, PathBuf)> {
    ensure!(requested.is_absolute(), "请提供项目根目录的绝对路径");
    let root = requested.canonicalize()?;
    ensure!(root.is_dir() && root.parent().is_some(), "请选择项目根目录");
    match enclosing(&projects(db)?, &root, false)? {
        Some(existing) => Ok(existing),
        None => Ok((register(db, &root, None)?, root)),
    }
}

pub fn bind_project(store: &mut Store, requested: &Path) -> Result<()> {
    ensure!(store.scope()?.user(), "会话已有项目，不能切换");
    store.project_write(Some(requested), |_| Ok(()))
}

pub fn list(store: &Store) -> Result<serde_json::Value> {
    let db =
        Connection::open_with_flags(store.path()?, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    Ok(serde_json::Value::Array(
        projects(&db)?
            .into_iter()
            .map(|(id, name, root)| serde_json::json!({"id":id,"name":name,"root":root}))
            .collect(),
    ))
}
