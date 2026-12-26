use super::*;
use serde_json::{Value, json};

#[derive(Deserialize, rmcp::schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "snake_case")]
pub enum Operation {
    Init,
    Add,
    Enable,
    Disable,
    Remove,
}

pub(super) fn init(path: &Path) -> Result<()> {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .context("缺少包名")?;
    valid(name)?;
    fs::create_dir(path)?;
    fs::write(
        path.join("pack.toml"),
        format!("[pack]\nname = \"{name}\"\nversion = \"0.1.0\"\nschema = 1\n"),
    )?;
    for dir in [
        "roles",
        "playbooks",
        "strategies",
        "skills",
        "policies",
        "lints",
    ] {
        fs::create_dir(path.join(dir))?;
    }
    Ok(())
}
pub(super) fn add(db: &Connection, path: &Path) -> Result<Catalog> {
    let path = path.canonicalize()?;
    let c = load(&path)?;
    resolver::validate(db, &c)?;
    let own = if crate::store::scope(db)?.user() {
        resolver::USER
    } else {
        resolver::PROJECT
    };
    ensure!(
        !resolver::sources(db)?
            .iter()
            .any(|p| p.scope == own && p.name == c.meta.name && p.path != path),
        "作用域内 Pack 重名"
    );
    repository::add(db, &path, &c)?;
    Ok(c)
}

#[derive(Serialize)]
pub(super) struct Report {
    pub changed: bool,
    pub previous: String,
    pub version: String,
    pub revision: String,
    pub changes: Vec<String>,
}
pub(super) fn diff(db: &Connection, name: &str, refresh: bool) -> Result<Report> {
    let old = installed(db, name)?;
    let new = load_kind(&old.path, None)?;
    resolver::validate(db, &new)?;
    ensure!(new.meta.name == name, "包名已变化，请另行导入");
    let baseline = if old.catalog.indexed {
        old.catalog.clone()
    } else {
        repository::fingerprints(&old.catalog)
    };
    let latest = repository::fingerprints(&new);
    let body = serde_json::to_string(&latest)?;
    let revision = hash(&body);
    let mut changes = Vec::new();
    for (key, value) in &latest.entries {
        match baseline.entries.get(key) {
            None => changes.push(format!("+ {key}")),
            Some(old) if old != value => changes.push(format!("~ {key}")),
            _ => {}
        }
    }
    for key in baseline
        .entries
        .keys()
        .filter(|key| !latest.entries.contains_key(*key))
    {
        changes.push(format!("- {key}"));
    }
    if refresh {
        repository::refresh(db, name, &old, &revision, &body)?;
    }
    Ok(Report {
        changed: revision != old.revision,
        previous: old.catalog.meta.version,
        version: new.meta.version,
        revision,
        changes,
    })
}

/// A maintenance handle is created only after checking the operator identity.
/// A plain CatalogReader cannot change a pack or synchronize host files.
#[derive(Clone, Copy)]
pub struct Maintenance<'a> {
    db: &'a Connection,
    actor: &'a crate::work::Actor,
}

impl Maintenance<'_> {
    pub fn with_scope(
        store: &crate::store::Store,
        actor: &crate::work::Actor,
        user: bool,
        operation: impl FnOnce(Maintenance<'_>) -> Result<Value>,
    ) -> Result<Value> {
        actor.authorize("user", None)?;
        let scope = store.scope()?;
        // A user-level operation must not rebind the caller's project connection.
        let user_store;
        let catalog = if user && !scope.user() {
            let home = scope.home.context("缺少用户工作目录")?;
            user_store = crate::store::Store::open_existing(
                Path::new(store.path()?),
                &crate::project::Scope {
                    home: Some(home),
                    ..Default::default()
                },
            )?;
            user_store.catalog()
        } else {
            store.catalog()
        };
        operation(Maintenance {
            db: catalog.0,
            actor,
        })
    }

    pub fn manage(
        self,
        operation: Operation,
        name: Option<String>,
        path: Option<PathBuf>,
    ) -> Result<Value> {
        match operation {
            Operation::Init | Operation::Add => {
                ensure!(name.is_none(), "请仅指定 path");
                let path = path.context("缺少包目录")?;
                ensure!(path.is_absolute(), "请使用绝对路径");
                if matches!(operation, Operation::Init) {
                    init(&path)?;
                    Ok(json!({"path":path}))
                } else {
                    let c = add(self.db, &path)?;
                    Ok(json!({"name":c.meta.name,"path":path}))
                }
            }
            Operation::Enable | Operation::Disable | Operation::Remove => {
                ensure!(path.is_none(), "请仅指定 name");
                let name = name.context("缺少包名")?;
                valid(&name)?;
                if matches!(operation, Operation::Remove) {
                    repository::remove(self.db, &name)?;
                } else {
                    repository::set_enabled(
                        self.db,
                        &name,
                        matches!(operation, Operation::Enable),
                    )?;
                }
                Ok(json!({"name":name}))
            }
        }
    }
    pub fn user_scope(self) -> Result<bool> {
        Ok(crate::store::scope(self.db)?.user())
    }
    pub fn packs(self, name: Option<&str>) -> Result<Value> {
        let (level, plain) = resolver::split(name.unwrap_or_default())?;
        let mut items = vec![];
        for source in resolver::sources(self.db)? {
            if name.is_some() && (plain != source.name || level.is_some_and(|l| l != source.scope))
            {
                continue;
            }
            let mut item = json!({"name":source.name,"scope":source.scope,"path":source.path,"enabled":source.enabled,"automatic":source.automatic,"version":source.version,"revision":source.revision});
            if name.is_some() {
                item["resources"] = json!(source.catalog(None)?.entries.keys().collect::<Vec<_>>());
            }
            items.push(item);
        }
        ensure!(name.is_none() || !items.is_empty(), "找不到资源包");
        Ok(json!({"packs":items}))
    }

    pub fn explain(self, reference: ResourceRef<'_>) -> Result<Value> {
        resolver::explain(self.db, reference.kind.as_str(), reference.id)
    }
    pub fn check_pack(self, path: &Path) -> Result<Value> {
        let c = load(path)?;
        resolver::validate(self.db, &c)?;
        Ok(json!({"name":c.meta.name,"resources":c.entries.len()}))
    }
    pub fn diff_pack(self, name: &str, refresh: bool) -> Result<Value> {
        Ok(serde_json::to_value(diff(self.db, name, refresh)?)?)
    }
    pub fn sync_skills(self) -> Result<()> {
        ensure!(!crate::store::scope(self.db)?.user(), "请先登记项目");
        hosts::sync(self.db.unchecked_transaction()?)
    }
    pub fn playbook_copy(self, id: &str, promote: bool, expected: Option<String>) -> Result<Value> {
        let path = edit::copy(self.db, Some(self.actor), id, promote, expected)?;
        Ok(json!({"path":path}))
    }
    pub fn playbook_diff(self, id: &str) -> Result<Value> {
        Ok(json!({"diff":edit::diff(self.db,id)?}))
    }
}
