//! Edits to individual Playbooks. Only user operations may target the user layer.
use super::{CatalogReader, compiler, hash, initial_manifest, resolver, valid};
use crate::changes::{Changes, read_config};
use crate::work::Actor;
use anyhow::{Context, Result, ensure};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::{fs, io::Write, path::Path};

fn materialize(base: &Path, relative: &str) -> Result<std::path::PathBuf> {
    ensure!(crate::platform::real_path(base)?, "目录含链接");
    let path = base.join(relative);
    if !path.try_exists()? {
        fs::create_dir(&path)?;
    }
    ensure!(
        path.symlink_metadata()?.is_dir() && crate::platform::real_path(&path)?,
        "目录含链接"
    );
    Ok(path)
}

fn check_references(
    db: &Connection,
    sources: &[resolver::Source],
    document: &compiler::Document,
    pack: &str,
    name: &str,
    user_only: bool,
) -> Result<()> {
    let (prefix, layer) = if user_only {
        ("user:", "用户包")
    } else {
        ("", "资源包")
    };
    let current = format!("playbook/{name}");
    for (_, target) in &document.references {
        if target == &current {
            continue;
        }
        let (kind, item) = target.split_once('/').context("引用无效")?;
        resolver::resolve(db, sources, kind, &format!("{prefix}{pack}/{item}"), None)
            .with_context(|| format!("{layer}缺少依赖 {target}"))?;
    }
    Ok(())
}

pub(crate) fn write_playbook(
    db: &Connection,
    changes: &mut Changes,
    id: &str,
    content: &str,
) -> Result<Value> {
    let (pack, name) = id.split_once('/').context("需要包名/方法名")?;
    valid(pack)?;
    valid(name)?;
    ensure!(!content.trim().is_empty(), "Playbook 正文不能为空");
    let document = compiler::parse(&format!("playbook/{name}"), content)?;
    let sources = resolver::sources(db)?;
    check_references(db, &sources, &document, pack, name, false)?;

    let scope = crate::store::scope(db)?;
    let root = scope.root.context("需要当前项目")?;
    let home = scope.home.context("缺少用户目录")?;
    let destination = sources
        .iter()
        .find(|s| s.scope == resolver::PROJECT && s.name == pack);
    let directory = if let Some(source) = destination {
        ensure!(source.enabled, "项目资源包已停用");
        ensure!(crate::platform::real_path(&source.path)?, "项目包路径异常");
        ensure!(super::manifest(&source.path)?.name == pack, "包名已变化");
        source.path.clone()
    } else {
        root.join(".orchestrator/packs").join(pack)
    };
    ensure!(
        directory.starts_with(&root),
        "只允许写入当前项目目录内的 Playbook"
    );
    ensure!(
        !directory.starts_with(home.canonicalize()?.join("packs"))
            && !sources
                .iter()
                .any(|s| s.scope == resolver::USER && directory.starts_with(&s.path)),
        "不能写入用户资源包"
    );
    let folder = directory.join("playbooks");
    for lint in CatalogReader::new(db).context(None)?.rules.lints {
        let rule = crate::lint::Rule::parse(&lint.rule.content)?;
        ensure!(
            !rule.denies_write(&lint.root, &folder),
            "目录受 {} 保护",
            lint.rule.reference
        );
    }
    if destination.is_none() {
        let base = materialize(&root, ".orchestrator")?;
        let packs = materialize(&base, "packs")?;
        materialize(&packs, pack)?;
        // A new manifest must not silently enable unrelated resources left on disk.
        for entry in fs::read_dir(&directory)? {
            ensure!(entry?.file_name() == "playbooks", "包目录已被占用");
        }
    }
    let path = materialize(&directory, "playbooks")?.join(format!("{name}.md"));
    let old = read_config(&path)?;
    let action = if old.is_some() { "updated" } else { "created" };
    changes.config(
        path,
        content.as_bytes().to_vec(),
        old.map(String::into_bytes),
    )?;
    // Publish a new pack only after its first method is readable.
    if destination.is_none() {
        changes.config(
            directory.join("pack.toml"),
            initial_manifest(pack).into_bytes(),
            None,
        )?;
    }
    let sections: Vec<_> = document.sections.into_iter().map(|s| s.title).collect();
    Ok(json!({"id":id, "source":resolver::PROJECT, "action":action,
        "title":document.title, "sections":sections}))
}

pub fn copy(
    db: &Connection,
    actor: Option<&Actor>,
    id: &str,
    promote: bool,
    expected: Option<String>,
) -> Result<std::path::PathBuf> {
    actor.context("需要 --as user")?.authorize("user", None)?;
    ensure!(
        std::env::var_os("ORCH_TICKET").is_none(),
        "托管进程不能修改 Pack"
    );
    let lock = rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)?;
    let scope = crate::store::scope(db)?;
    let root = scope.root.context("需要当前项目")?;
    let (pack, name) = id.split_once('/').context("需要包名/方法名")?;
    valid(pack)?;
    valid(name)?;
    let (from, to) = if promote {
        ("project", "user")
    } else {
        ("user", "project")
    };
    let sources = resolver::sources(db)?;
    let (_, _, text) = resolver::resolve(db, &sources, "playbook", &format!("{from}:{id}"), None)?;
    let document = compiler::parse(&format!("playbook/{name}"), &text)?;
    let destination = sources.iter().find(|s| s.scope == to && s.name == pack);
    if promote {
        ensure!(
            expected.is_none() || destination.is_some(),
            "目标版本已变化"
        );
        check_references(db, &sources, &document, pack, name, true)?;
    }
    let directory = if let Some(source) = destination {
        ensure!(
            source.enabled && crate::platform::real_path(&source.path)?,
            "目标资源包已停用或路径异常"
        );
        source.path.clone()
    } else {
        let base = if promote {
            scope.home.context("缺少用户目录")?
        } else {
            materialize(&root, ".orchestrator")?
        };
        let packs = materialize(&base, "packs")?;
        let dir = materialize(&packs, pack)?;
        let manifest = dir.join("pack.toml");
        let mut file = fs::File::create_new(&manifest)?;
        file.write_all(initial_manifest(pack).as_bytes())?;
        dir
    };
    let folder = materialize(&directory, "playbooks")?;
    let path = folder.join(format!("{name}.md"));
    let tmp = folder.join(format!(".orch-{}.tmp", std::process::id()));
    let mut file = fs::File::create_new(&tmp)?;
    let result = (|| -> Result<()> {
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        if let Some(old) = expected {
            ensure!(
                promote && hash(&super::read(&path)?) == old,
                "目标版本已变化"
            );
            fs::rename(&tmp, &path)?;
        } else {
            fs::hard_link(&tmp, &path)
                .context("目标已存在或无法创建，提升前请先 diff 并提供 --expected")?;
        }
        Ok(())
    })();
    let _ = fs::remove_file(tmp);
    result?;
    lock.commit()?;
    Ok(path)
}

pub fn diff(db: &Connection, id: &str) -> Result<String> {
    use std::fmt::Write;
    let mut output = String::new();
    let sources = resolver::sources(db)?;
    let (_, _, a) = resolver::resolve(db, &sources, "playbook", &format!("user:{id}"), None)?;
    let (_, _, b) = resolver::resolve(db, &sources, "playbook", &format!("project:{id}"), None)?;
    writeln!(output, "user:{id} · {}", hash(&a))?;
    if a == b {
        writeln!(output, "无变化")?;
        return Ok(output);
    }
    let old: Vec<_> = a.lines().collect();
    let new: Vec<_> = b.lines().collect();
    let prefix = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let suffix = old[prefix..]
        .iter()
        .rev()
        .zip(new[prefix..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    writeln!(output, "project:{id} · 第 {} 行起", prefix + 1)?;
    for line in &old[prefix..old.len() - suffix] {
        writeln!(output, "- {line}")?;
    }
    for line in &new[prefix..new.len() - suffix] {
        writeln!(output, "+ {line}")?;
    }
    Ok(output)
}
