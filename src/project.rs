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

fn connect(path: &Path) -> Result<Connection> {
    fs::create_dir_all(path.parent().context("缺少用户目录")?)?;
    let mut db = Connection::open(path)?;
    db.busy_timeout(Duration::from_secs(5))?;
    db.pragma_update(None, "journal_mode", "WAL")?;
    scoped::setup(&mut db)?;
    Ok(db)
}

type Project = (i64, String, PathBuf);

fn projects(db: &Connection) -> Result<Vec<Project>> {
    let mut stmt = db.prepare("SELECT id,name,root FROM projects ORDER BY id")?;
    Ok(stmt
        .query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, PathBuf::from(r.get::<_, String>(2)?)))
        })?
        .collect::<rusqlite::Result<_>>()?)
}

fn register(db: &Connection, root: &Path, name: Option<&str>) -> Result<i64> {
    ensure!(root.is_dir(), "项目路径必须为目录");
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
    let inherited = env::var_os("ORCH_DB").map(PathBuf::from);
    let path = if let Some(path) = explicit.or(inherited.as_deref()) {
        ensure!(is_shared(path)?, "项目管理需要用户级工作库");
        path.canonicalize()?
    } else {
        home()?.join("orchestrator.sqlite3")
    };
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

fn is_shared(path: &Path) -> Result<bool> {
    Ok(path.is_file()
        && Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?
            .table_exists(None, "projects")?)
}

fn select<'a>(entries: &'a [Project], key: &str) -> Result<&'a Project> {
    if let Ok(number) = key.parse::<i64>()
        && let Some(project) = entries.iter().find(|(id, _, _)| *id == number)
    {
        return Ok(project);
    }
    if let Ok(path) = Path::new(key).canonicalize()
        && let Some(project) = entries.iter().find(|(_, _, root)| *root == path)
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
    for dir in cwd.ancestors() {
        if let Some((id, _, root)) = entries.iter().find(|(_, _, root)| root == dir) {
            return Ok(Some((*id, root.clone())));
        }
        ensure!(
            !dir.join(".orchestrator/work.sqlite3").is_file(),
            "发现旧工作库，请先在项目根目录执行 orch project import"
        );
        if matches!(command, Command::Init { .. }) {
            break;
        }
    }
    if allows_user_catalog(command) || (!managed && matches!(command, Command::Mcp { .. })) {
        return Ok(None);
    }
    if !managed
        && matches!(
            command,
            Command::Init { .. }
                | Command::New { .. }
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
        if let (Some(path), Some(original)) = (&explicit, env::var_os("ORCH_DB")) {
            ensure!(
                path.canonicalize()? == PathBuf::from(original).canonicalize()?,
                "托管进程禁止切换工作库"
            );
        }
    }
    let requested = explicit.or_else(|| env::var_os("ORCH_DB").map(PathBuf::from));
    let path = if let Some(path) = requested {
        if !is_shared(&path)? {
            ensure!(selector.is_none() && !user, "独立工作库不支持跨项目参数");
            return Store::open(&path);
        }
        path.canonicalize()?
    } else {
        home()?.join("orchestrator.sqlite3")
    };
    let db = connect(&path)?;
    let home = path.parent().context("缺少用户目录")?.canonicalize()?;
    let selected = selector.or(inherited);
    let project = if user {
        None
    } else {
        locate(&db, command, selected.as_deref(), managed)?
    };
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
    let store = Store::scoped(db, &scope)?;
    if managed
        && !matches!(
            command,
            Command::Worker { .. } | Command::Deliver { .. } | Command::Dispatcher { .. }
        )
    {
        store.verify_ticket()?;
    }
    Ok(store)
}

/// A newly opened global MCP session has a catalog but no goal namespace.
/// Bind it once, without copying the user catalog or changing process cwd.
pub fn bind_project(store: &mut Store, requested: Option<&Path>) -> Result<()> {
    let scope = store.scope()?;
    ensure!(scope.user(), "会话已有项目，不能切换");
    let cwd = env::current_dir()?.canonicalize()?;
    let root = match requested {
        Some(path) => {
            ensure!(path.is_absolute(), "请提供项目根目录的绝对路径");
            path.canonicalize()?
        }
        None => cwd,
    };
    ensure!(root.is_dir() && root.parent().is_some(), "请选择项目根目录");
    let mut db = connect(Path::new(store.path()?))?;
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let entries = projects(&tx)?;
    let mut found = None;
    for dir in root.ancestors() {
        if let Some((id, _, path)) = entries.iter().find(|(_, _, r)| r == dir) {
            found = Some((*id, path.clone()));
            break;
        }
        ensure!(
            !dir.join(".orchestrator/work.sqlite3").is_file(),
            "发现旧工作库，请执行 orch project import"
        );
    }
    let (id, root) = match found {
        Some(existing) => existing,
        None => (register(&tx, &root, None)?, root),
    };
    tx.commit()?;
    *store = Store::scoped(
        db,
        &Scope {
            id,
            root: Some(root),
            home: scope.home,
        },
    )?;
    Ok(())
}

pub fn list(store: &Store) -> Result<serde_json::Value> {
    ensure!(store.scope()?.home.is_some(), "独立工作库没有项目目录");
    let db =
        Connection::open_with_flags(store.path()?, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    Ok(serde_json::Value::Array(
        projects(&db)?
            .into_iter()
            .map(|(id, name, root)| serde_json::json!({"id":id,"name":name,"root":root}))
            .collect(),
    ))
}
