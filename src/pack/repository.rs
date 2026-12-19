use super::{Catalog, Installed, hash, hosts, installed, load_kind, resolver};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use std::path::Path;

pub(super) fn setup(db: &Connection) -> Result<()> {
    db.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS project_hosts(
            host TEXT PRIMARY KEY, root TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS managed_skills(
            destination TEXT PRIMARY KEY, source TEXT NOT NULL, pack TEXT NOT NULL);
    ",
    )?;
    Ok(())
}

pub(super) fn fingerprints(catalog: &Catalog) -> Catalog {
    Catalog {
        meta: catalog.meta.clone(),
        entries: catalog
            .entries
            .iter()
            .map(|(key, raw)| (key.clone(), hash(raw)))
            .collect(),
        indexed: true,
    }
}

impl Installed {
    pub(super) fn current(&self) -> Result<Catalog> {
        if !self.catalog.indexed && !self.path.try_exists()? {
            return Ok(self.catalog.clone());
        }
        let result = load_kind(&self.path, None)?;
        ensure!(
            result.meta.name == self.catalog.meta.name,
            "包名已变化，请另行导入"
        );
        Ok(result)
    }
}

pub(super) fn historical(db: &Connection, pack: &str, revision: &str) -> Result<Catalog> {
    if crate::store::scope(db)?.home.is_some() || db.table_exists(None, "pack_versions")? {
        let snapshot: Option<String> = db
            .query_row(
                "SELECT snapshot FROM pack_versions WHERE name=? AND revision=?",
                (pack, revision),
                |row| row.get(0),
            )
            .optional()?;
        if let Some(snapshot) = snapshot {
            return Ok(serde_json::from_str(&snapshot)?);
        }
    }
    let installed = super::installed(db, pack)?;
    if !installed.catalog.indexed && installed.revision == revision {
        return Ok(installed.catalog);
    }
    let current = installed.current()?;
    ensure!(
        hash(&serde_json::to_string(&fingerprints(&current))?) == revision,
        "找不到历史版本，请从目标记录读取已选用的快照"
    );
    Ok(current)
}

pub(super) fn add(db: &Connection, path: &Path, c: &Catalog) -> Result<()> {
    let body = serde_json::to_string(&fingerprints(c))?;
    let tx = db.unchecked_transaction()?;
    let changed = crate::store::changed(
        &tx,
        "INSERT OR IGNORE INTO packs(name,path,enabled,revision,catalog) VALUES(?,?,1,?,?)",
        params![
            c.meta.name,
            path.to_str().context("需要 UTF-8 路径")?,
            hash(&body),
            body
        ],
    )?;
    ensure!(changed, "包名或路径已经登记，请使用 refresh");
    hosts::sync(tx)
}

pub(super) fn refresh(
    db: &Connection,
    name: &str,
    old: &Installed,
    revision: &str,
    body: &str,
) -> Result<()> {
    let tx = db.unchecked_transaction()?;
    let count = crate::store::changed(
        &tx,
        "UPDATE packs SET revision=?,catalog=? WHERE name=? AND revision=? AND path=? AND enabled=?",
        params![
            revision,
            body,
            name,
            old.revision,
            old.path.to_str(),
            old.enabled
        ],
    )?;
    ensure!(count, "并发更新，请重新检查差异");
    hosts::sync(tx)?;
    Ok(())
}

pub(super) fn set_enabled(db: &Connection, name: &str, enabled: bool) -> Result<Installed> {
    let tx = db.unchecked_transaction()?;
    let own = if crate::store::scope(&tx)?.user() {
        resolver::USER
    } else {
        resolver::PROJECT
    };
    if let Some(source) = resolver::sources(&tx)?
        .into_iter()
        .find(|s| s.scope == own && s.name == name && s.automatic)
    {
        let body = serde_json::to_string(&fingerprints(&source.catalog(None)?))?;
        tx.execute(
            "INSERT INTO packs(name,path,enabled,revision,catalog) VALUES(?,?,?,?,?)",
            params![name, source.path.to_str(), enabled, hash(&body), body],
        )?;
    }
    ensure!(
        crate::store::changed(
            &tx,
            "UPDATE packs SET enabled=? WHERE name=?",
            params![enabled, name]
        )?,
        "包不存在"
    );
    let pack = installed(&tx, name)?;
    if enabled {
        let current = pack.current()?;
        resolver::validate(&tx, &current)?;
    } else {
        crate::store::require_inactive(&tx, name)?;
    }
    hosts::sync(tx)?;
    Ok(pack)
}

pub(super) fn remove(db: &Connection, name: &str) -> Result<()> {
    let tx = db.unchecked_transaction()?;
    ensure!(
        crate::store::changed(&tx, "DELETE FROM packs WHERE name=?", [name])?,
        "包不存在"
    );
    crate::store::require_inactive(&tx, name)?;
    hosts::sync(tx)?;
    Ok(())
}
