use resource::Resource;
mod cli;
mod edit;
pub(crate) mod maintenance;
pub mod resource;
use anyhow::{Context, Result, ensure};
pub use cli::{Action, Browse, PlaybookBrowse, browse, manage, playbook};

use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

mod compiler;
pub mod hosts;
mod repository;
pub(crate) mod resolver;
pub mod service;

#[derive(Deserialize)]
struct Manifest {
    pack: Metadata,
}

#[derive(Clone, Serialize, Deserialize)]
struct Metadata {
    name: String,
    version: String,
    schema: u32,
    #[serde(default)]
    description: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    default_policies: Vec<String>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Catalog {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    indexed: bool,
    meta: Metadata,
    entries: BTreeMap<String, String>,
}

struct Installed {
    path: PathBuf,
    enabled: bool,
    revision: String,
    catalog: Catalog,
}

fn valid(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty()
            && name
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_')),
        "无效名称 {name}，请使用字母、数字、下划线或短横线"
    );
    Ok(())
}

fn read(path: &Path) -> Result<String> {
    ensure!(
        path.symlink_metadata()?.is_file(),
        "需要普通文件 {}",
        path.display()
    );
    let content = fs::read_to_string(path).with_context(|| path.display().to_string())?;
    ensure!(!content.trim().is_empty(), "空文件 {}", path.display());
    Ok(content)
}

fn manifest(path: &Path) -> Result<Metadata> {
    let meta = toml::from_str::<Manifest>(&read(&path.join("pack.toml"))?)?.pack;
    valid(&meta.name)?;
    for name in &meta.default_policies {
        valid(name)?;
    }
    ensure!(
        meta.schema == 1 && !meta.version.trim().is_empty(),
        "需要 schema = 1 和有效版本"
    );
    Ok(meta)
}

fn load(path: &Path) -> Result<Catalog> {
    let catalog = load_kind(path, None)?;
    ensure!(!catalog.entries.is_empty(), "包内至少需要一个资源");
    Ok(catalog)
}

fn folder(kind: &str) -> Result<&'static str> {
    Ok(match kind {
        "role" => "roles",
        "playbook" => "playbooks",
        "policy" => "policies",
        "lint" => "lints",
        "skill" => "skills",
        _ => anyhow::bail!("未知资源类型 {kind}"),
    })
}

fn extension(kind: &str) -> &'static str {
    if kind == "lint" { ".toml" } else { ".md" }
}

fn load_kind(path: &Path, selected: Option<&str>) -> Result<Catalog> {
    let meta = manifest(path)?;
    let mut entries = BTreeMap::new();
    for kind in ["role", "playbook", "skill", "policy", "lint"] {
        if selected.is_some_and(|choice| choice != kind) {
            continue;
        }
        let dir = path.join(folder(kind)?);
        if !dir.try_exists()? {
            continue;
        }
        ensure!(
            dir.symlink_metadata()?.is_dir(),
            "需要普通目录 {}",
            dir.display()
        );
        for item in fs::read_dir(dir)? {
            let item = item?;
            let file = item.path();
            let name = item
                .file_name()
                .into_string()
                .map_err(|_| anyhow::anyhow!("文件名需要 UTF-8"))?;
            if name.starts_with('.') {
                continue;
            }
            let (name, source) = if kind == "skill" {
                ensure!(item.file_type()?.is_dir(), "Skill 需为独立目录");
                (name.as_str(), file.join("SKILL.md"))
            } else {
                let Some(stem) = name.strip_suffix(extension(kind)) else {
                    continue;
                };
                (stem, file)
            };
            valid(name)?;
            entries.insert(format!("{kind}/{name}"), read(&source)?);
        }
    }

    if selected.is_none() {
        for name in &meta.default_policies {
            ensure!(
                entries.contains_key(&format!("policy/{name}")),
                "默认 Policy 不存在 {name}"
            );
        }
    }
    Ok(Catalog {
        meta,
        entries,
        indexed: false,
    })
}

pub fn hash(text: &str) -> String {
    format!("{:x}", Sha256::digest(text))
}

pub fn setup(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS packs(
        name TEXT PRIMARY KEY, path TEXT NOT NULL UNIQUE, enabled INTEGER NOT NULL,
        revision TEXT NOT NULL, catalog TEXT NOT NULL)",
    )?;
    repository::setup(db)
}

fn installed(db: &Connection, name: &str) -> Result<Installed> {
    let (path, enabled, revision, body) = db
        .query_row(
            "SELECT path,enabled,revision,catalog FROM packs WHERE name=?",
            [name],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get::<_, String>(3)?,
                ))
            },
        )
        .optional()?
        .with_context(|| format!("未导入资源包 {name}"))?;
    Ok(Installed {
        path: path.into(),
        enabled,
        revision,
        catalog: serde_json::from_str(&body)?,
    })
}

fn names(db: &Connection, enabled_only: bool) -> Result<Vec<String>> {
    let mut stmt = db.prepare("SELECT name FROM packs WHERE enabled OR NOT ? ORDER BY name")?;
    Ok(stmt
        .query_map([enabled_only], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}

pub fn resolve(db: &Connection, kind: &str, reference: &str) -> Result<Resource> {
    service::read(db, kind, reference, None)
}

fn file_reference(db: &Connection, root: &Path, file: &Path) -> Result<Option<String>> {
    let pack = resolver::sources(db)?
        .into_iter()
        .find(|s| s.path == root)
        .map(|s| format!("{}:{}", s.scope, s.name));
    let Some(pack) = pack else {
        ensure!(
            !root.join("pack.toml").try_exists()?,
            "请先用 --as user pack add 导入此资源包"
        );
        return Ok(None);
    };
    let name = file
        .file_stem()
        .and_then(|s| s.to_str())
        .context("文件名无效")?;
    valid(name)?;
    Ok(Some(format!("{pack}/{name}")))
}

pub fn validate_policy(id: &str, content: &str) -> Result<()> {
    compiler::parse(&format!("policy/{id}"), content)?;
    ensure!(!content.trim().is_empty(), "规则正文为空");
    Ok(())
}

/// Read-only catalog access for workflows and MCP.
#[derive(Clone, Copy)]
pub struct CatalogReader<'a>(&'a Connection);

impl<'a> CatalogReader<'a> {
    pub(crate) fn new(db: &'a Connection) -> Self {
        Self(db)
    }

    pub fn resolve(self, kind: &str, reference: &str) -> Result<Resource> {
        resolve(self.0, kind, reference)
    }

    pub fn file_reference(self, root: &Path, file: &Path) -> Result<Option<String>> {
        file_reference(self.0, root, file)
    }

    pub fn project_root(self, host: &str) -> Result<Option<PathBuf>> {
        hosts::project_root(self.0, host)
    }
}
