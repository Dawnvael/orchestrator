//! Orchestrator consumes the typed resource protocol through CatalogReader.
//! Adapters and maintenance have their own entry points. Storage and lookup stay private.
mod cli;
mod compiler;
mod context;
mod edit;
mod hosts;
mod maintenance;
mod protocol;
mod repository;
mod resolver;
mod service;

pub(crate) use cli::{
    Action, Browse, PlaybookBrowse, browse, cli_method, cli_method_id, manage, playbook,
};
pub(crate) use edit::write_playbook;
pub(crate) use hosts::{init as init_hosts, sync as sync_hosts};
pub(crate) use maintenance::{Maintenance, Operation};
pub(crate) use protocol::{
    ActiveLint, Inspection, Kind, ProjectContext, Resource, ResourceContext, ResourceRef, Summary,
};
pub(crate) use resolver::user_pack_exists;
pub(crate) use service::Index;

use crate::fingerprint as hash;
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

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

fn initial_manifest(name: &str) -> String {
    format!("[pack]\nname = \"{name}\"\nversion = \"0.1.0\"\nschema = 1\n")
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
        "strategy" => "strategies",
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
    for kind in ["role", "playbook", "strategy", "skill", "policy", "lint"] {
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

/// Read-only catalog access for workflows and MCP.
#[derive(Clone, Copy)]
pub struct CatalogReader<'a>(&'a Connection);

impl<'a> CatalogReader<'a> {
    pub(crate) fn new(db: &'a Connection) -> Self {
        Self(db)
    }
}
