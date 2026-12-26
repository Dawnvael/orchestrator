//! Resolve (pack, kind, item) independently. The winning source owns the
//! complete file, pack version, path and hash; Markdown is never concatenated.
use super::{Catalog, Installed, installed, load_kind, manifest, names, repository, valid};
use crate::{config::Layers, store::scope};
use anyhow::{Context, Result, ensure};
use rusqlite::Connection;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

pub const USER: &str = "user";
pub const PROJECT: &str = "project";

pub fn split(reference: &str) -> Result<(Option<&str>, &str)> {
    match reference.split_once(':') {
        Some((source @ (USER | PROJECT), id)) => Ok((Some(source), id)),
        Some(_) => anyhow::bail!("未知资源作用域"),
        None => Ok((None, reference)),
    }
}

pub struct Source {
    pub scope: &'static str,
    pub path: PathBuf,
    pub enabled: bool,
    pub version: String,
    pub name: String,
    pub revision: String,
    pub automatic: bool,
    fallback: Option<Catalog>,
}

impl Source {
    fn registered(scope: &'static str, p: Installed) -> Self {
        Self {
            scope,
            path: p.path,
            enabled: p.enabled,
            version: p.catalog.meta.version.clone(),
            name: p.catalog.meta.name.clone(),
            revision: p.revision,
            automatic: false,
            fallback: (!p.catalog.indexed).then_some(p.catalog),
        }
    }
    pub(super) fn catalog(&self, kind: Option<&str>) -> Result<Catalog> {
        if let Some(fallback) = &self.fallback
            && !self.path.try_exists()?
        {
            return Ok(fallback.clone());
        }
        let c = load_kind(&self.path, kind)?;
        ensure!(
            c.meta.name == self.name,
            "包名已变化 {}",
            self.path.display()
        );
        Ok(c)
    }

    fn read_item(&self, kind: &str, item: &str) -> Result<Option<(String, String)>> {
        if let Some(catalog) = &self.fallback
            && !self.path.try_exists()?
        {
            return Ok(catalog
                .entries
                .get(&format!("{kind}/{item}"))
                .map(|body| (catalog.meta.version.clone(), body.clone())));
        }
        let meta = manifest(&self.path)?;
        ensure!(meta.name == self.name, "包名已变化 {}", self.path.display());
        let folder = self.path.join(super::folder(kind)?);
        if !folder.try_exists()? {
            return Ok(None);
        }
        ensure!(
            folder.symlink_metadata()?.is_dir(),
            "需要普通目录 {}",
            folder.display()
        );
        let file = self.file(kind, item)?;
        let entry = if kind == "skill" {
            folder.join(item)
        } else {
            file.clone()
        };
        match entry.symlink_metadata() {
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(err.into()),
            Ok(meta) if kind == "skill" => ensure!(meta.is_dir(), "Skill 需为独立目录"),
            _ => {}
        }
        Ok(Some((meta.version, super::read(&file)?)))
    }

    pub fn file(&self, kind: &str, item: &str) -> Result<PathBuf> {
        let folder = self.path.join(super::folder(kind)?);
        Ok(if kind == "skill" {
            folder.join(item).join("SKILL.md")
        } else {
            folder.join(format!("{item}{}", super::extension(kind)))
        })
    }
}

type Sources = BTreeMap<(&'static str, String), Source>;

fn discover(all: &mut Sources, level: &'static str, root: &Path) -> Result<()> {
    if !root.try_exists()? {
        return Ok(());
    }
    ensure!(
        root.symlink_metadata()?.is_dir() && crate::platform::real_path(root)?,
        "Pack 目录必须为普通目录 {}",
        root.display()
    );
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let path = entry.path();
        if !entry.file_type()?.is_dir()
            || entry.file_name().to_string_lossy().starts_with('.')
            || !path.join("pack.toml").try_exists()?
        {
            continue;
        }
        let meta = manifest(&path)?;
        let key = (level, meta.name.clone());
        if let Some(existing) = all.get(&key) {
            ensure!(
                existing.path == path,
                "{level} 作用域内 Pack 重名 {}",
                meta.name
            );
            continue;
        }
        all.insert(
            key,
            Source {
                scope: level,
                path,
                name: meta.name,
                version: meta.version,
                revision: String::new(),
                enabled: true,
                automatic: true,
                fallback: None,
            },
        );
    }
    Ok(())
}

/// Installation also respects disabled and externally registered user packs.
pub fn user_pack_exists(home: &Path, name: &str) -> Result<bool> {
    let path = home.join("orchestrator.sqlite3");
    if path.try_exists()? {
        let db = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        if db.table_exists(None, "scoped_packs")?
            && db.query_row(
                "SELECT EXISTS(SELECT 1 FROM scoped_packs WHERE project_id=0 AND name=?1)",
                [name],
                |row| row.get::<_, bool>(0),
            )?
        {
            return Ok(true);
        }
    }
    let mut found = Sources::new();
    discover(&mut found, USER, &home.join("packs"))?;
    Ok(found.contains_key(&(USER, name.to_owned())))
}

pub fn sources(db: &Connection) -> Result<Vec<Source>> {
    let selection = scope(db)?;
    let layers = Layers::load(&selection)?;
    sources_for(db, &selection, &layers)
}

pub(super) fn sources_for(
    db: &Connection,
    selection: &crate::project::Scope,
    layers: &Layers,
) -> Result<Vec<Source>> {
    let mut all = Sources::new();
    let own = if selection.user() { USER } else { PROJECT };
    for name in names(db, false)? {
        let p = installed(db, &name)?;
        all.insert((own, name), Source::registered(own, p));
    }
    if let Some(home) = &selection.home {
        if !selection.user() {
            let mut stmt = db.prepare(
                "SELECT name,path,enabled,revision,catalog FROM scoped_packs WHERE project_id=0",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let p = Installed {
                    path: PathBuf::from(row.get::<_, String>(1)?),
                    enabled: row.get(2)?,
                    revision: row.get(3)?,
                    catalog: serde_json::from_str(&row.get::<_, String>(4)?)?,
                };
                all.insert((USER, row.get(0)?), Source::registered(USER, p));
            }
        }
        discover(&mut all, USER, &home.join("packs"))?;
        if let Some(root) = &selection.root {
            discover(&mut all, PROJECT, &root.join(".orchestrator/packs"))?;
        }
        for source in all.values_mut() {
            if source.scope == USER
                && (layers.user.packs.disabled.contains(&source.name)
                    || layers.project.packs.disabled.contains(&source.name))
            {
                source.enabled = false;
            }
        }
    }
    // Project sources precede user sources; names remain deterministic within a scope.
    let mut ordered: Vec<_> = all.into_values().collect();
    ordered.sort_by_key(|source| source.scope == USER);
    Ok(ordered)
}

/// Only the user's enabled packs can supply defaults. Resolve their contents
/// through the ordinary layered namespace so a project can replace one file.
pub fn default_policies(sources: &[Source]) -> Result<Vec<String>> {
    let mut ids = Vec::new();
    for source in sources.iter().filter(|s| s.enabled && s.scope == USER) {
        if !source.path.try_exists()? {
            continue;
        }
        let meta = manifest(&source.path)?;
        ensure!(
            meta.name == source.name,
            "包名已变化 {}",
            source.path.display()
        );
        for name in meta.default_policies {
            ids.push(format!("{}/{name}", source.name));
        }
    }
    Ok(ids)
}

/// Validate references against the same layered namespace used by readers.
pub(super) fn validate(db: &Connection, candidate: &Catalog) -> Result<()> {
    if scope(db)?.id > 0
        && let Some(base) = sources(db)?
            .into_iter()
            .find(|s| s.scope == USER && s.enabled && s.name == candidate.meta.name)
    {
        let mut merged = base.catalog(None)?;
        merged.entries.extend(candidate.entries.clone());
        return super::compiler::validate(&merged);
    }
    super::compiler::validate(candidate)
}

pub fn resolve(
    db: &Connection,
    sources: &[Source],
    kind: &str,
    id: &str,
    revision: Option<&str>,
) -> Result<(String, String, String)> {
    let (requested, plain) = split(id)?;
    let (pack, item) = plain.split_once('/').context("请使用 包名/资源名")?;
    valid(pack)?;
    valid(item)?;
    let key = format!("{kind}/{item}");
    let mut disabled = false;
    for source in sources
        .iter()
        .filter(|s| s.name == pack && requested.is_none_or(|r| r == s.scope))
    {
        if !source.enabled && revision.is_none() && !(kind == "lint" && requested == Some(USER)) {
            disabled = true;
            continue;
        }
        let Some(rev) = revision else {
            if let Some((version, body)) = source.read_item(kind, item)? {
                return Ok((source.scope.into(), version, body));
            }
            continue;
        };
        let mut catalog = {
            if source.scope == PROJECT && !source.automatic {
                repository::historical(db, pack, rev)?
            } else {
                let c = source.catalog(None)?;
                let body = serde_json::to_string(&repository::fingerprints(&c))?;
                ensure!(super::hash(&body) == rev, "找不到历史版本");
                c
            }
        };
        if let Some(body) = catalog.entries.remove(&key) {
            return Ok((source.scope.into(), catalog.meta.version, body));
        }
    }
    if kind == "strategy" && id == "basic/balanced" && revision.is_none() {
        let builtin = super::Resource::balanced();
        return Ok(("builtin".into(), builtin.pack_version, builtin.content));
    }
    ensure!(!disabled, "资源包 {pack} 已停用");
    anyhow::bail!(crate::fault::Fault::new(
        "RESOURCE_NOT_FOUND",
        format!("找不到 {kind} {id}")
    ))
}

pub fn effective(
    sources: &[Source],
    kind: &str,
) -> Result<BTreeMap<String, (SourceRecord, String)>> {
    let mut items = BTreeMap::new();
    let prefix = format!("{kind}/");
    for source in sources.iter().filter(|s| s.enabled) {
        let catalog = source.catalog(Some(kind))?;
        for (key, raw) in catalog.entries {
            if let Some(name) = key.strip_prefix(&prefix) {
                let id = format!("{}/{name}", source.name);
                let record = SourceRecord {
                    scope: source.scope,
                    version: catalog.meta.version.clone(),
                    path: source.file(kind, name)?,
                };
                items.entry(id).or_insert((record, raw));
            }
        }
    }
    if kind == "strategy" {
        let builtin = super::Resource::balanced();
        items.entry(builtin.reference).or_insert_with(|| {
            let source = SourceRecord {
                scope: "builtin",
                version: builtin.pack_version,
                path: PathBuf::new(),
            };
            (source, builtin.content)
        });
    }
    Ok(items)
}

pub struct SourceRecord {
    pub scope: &'static str,
    pub version: String,
    pub path: PathBuf,
}

pub fn explain(db: &Connection, kind: &str, id: &str) -> Result<serde_json::Value> {
    let sources = sources(db)?;
    let (winner, version, body) = resolve(db, &sources, kind, id, None)?;
    let (_, plain) = split(id)?;
    let (pack, item) = plain.split_once('/').context("需要包名/资源名")?;
    let mut candidates = vec![];
    if winner == "builtin" {
        candidates.push(serde_json::json!({"scope":"builtin","enabled":true,"selected":true}));
    }
    for source in sources.into_iter().filter(|s| s.name == pack) {
        let path = source.file(kind, item)?;
        if path.is_file() || source.fallback.is_some() {
            candidates.push(serde_json::json!({
                "scope":source.scope,
                "path":path,
                "enabled":source.enabled,
                "selected":source.scope==winner,
            }));
        }
    }
    Ok(
        serde_json::json!({"id":id,"source":winner,"version":version,"hash":super::hash(&body),"candidates":candidates}),
    )
}
