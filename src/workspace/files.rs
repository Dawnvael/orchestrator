//! Only create new managed paths. Never traverse links while checking or removing a workspace.
use super::{Manifest, PreparedRun, Workspace};
use anyhow::{Context, Result, ensure};
use std::{
    collections::BTreeSet,
    fs,
    io::Write,
    path::{Component, Path, PathBuf},
};

fn directory(path: &Path) -> Result<()> {
    ensure!(
        path.symlink_metadata()?.is_dir() && crate::platform::real_path(path)?,
        "工作区路径无效或含链接 {}",
        path.display()
    );
    Ok(())
}

fn create(path: &Path) -> Result<()> {
    crate::platform::create_private_dir(path)
        .with_context(|| format!("无法创建专属目录 {}", path.display()))
}

fn ensure_directory(path: &Path) -> Result<()> {
    match create(path) {
        Ok(()) => Ok(()),
        Err(_) if path.exists() => directory(path),
        Err(error) => Err(error),
    }
}

fn write(path: &Path, content: &str) -> Result<()> {
    let mut file = crate::platform::create_private_file(path)?;
    file.write_all(content.as_bytes())?;
    Ok(())
}

fn managed_path(root: &Path, relative: &Path) -> Result<PathBuf> {
    ensure!(
        !relative.as_os_str().is_empty()
            && relative
                .components()
                .all(|c| matches!(c, Component::Normal(_))),
        "非法工作区文件名"
    );
    Ok(root.join(relative))
}

fn verify_file(path: &Path, text: &str) -> Result<()> {
    ensure!(
        path.symlink_metadata()?.is_file() && fs::read(path)? == text.as_bytes(),
        "文件已被改动 {}",
        path.display()
    );
    Ok(())
}

/// Rolls back only a newly allocated directory if the enclosing reservation fails.
pub struct Publication(Option<PathBuf>);

impl Publication {
    pub fn create(manifest: &Manifest, run: &PreparedRun, first: bool) -> Result<Self> {
        let layout = &run.layout;
        let root = &layout.root;
        let base = layout.project.join(".orchestrator");
        ensure_directory(&base)?;
        ensure_directory(&base.join("workspaces"))?;
        let guard = if first {
            create(root)?;
            let guard = Self(Some(root.clone()));
            write(
                &root.join("workspace.toml"),
                &toml::to_string_pretty(manifest)?,
            )?;
            create(&layout.scratch())?;
            create(&root.join("runs"))?;
            create(&layout.run)?;
            guard
        } else {
            directory(root)?;
            verify_file(
                &root.join("workspace.toml"),
                &toml::to_string_pretty(manifest)?,
            )?;
            directory(&layout.scratch())?;
            directory(&root.join("runs"))?;
            create(&layout.run)?;
            Self(Some(layout.run.clone()))
        };
        for relative in run.plan.files.keys().chain(run.plan.links.keys()) {
            let path = managed_path(&layout.run, relative)?;
            fs::create_dir_all(path.parent().context("缺少配置目录")?)?;
        }
        for (relative, text) in &run.plan.files {
            write(&layout.run.join(relative), text)?;
        }
        for (relative, source) in &run.plan.links {
            crate::platform::link_directory(source, layout.run.join(relative))?;
        }
        Ok(guard)
    }

    pub fn commit(mut self) {
        self.0 = None;
    }
}

impl Drop for Publication {
    fn drop(&mut self) {
        if let Some(path) = self.0.take()
            && let Err(error) = fs::remove_dir_all(&path)
        {
            eprintln!("清理未提交的启动目录失败 {} · {error}", path.display());
        }
    }
}

pub fn verify(run: &PreparedRun) -> Result<()> {
    directory(&run.layout.run)?;
    for (relative, text) in &run.plan.files {
        let file = managed_path(&run.layout.run, relative)?;
        directory(file.parent().context("缺少配置目录")?)?;
        verify_file(&file, text)?;
    }
    for (relative, source) in &run.plan.links {
        let path = managed_path(&run.layout.run, relative)?;
        directory(path.parent().context("缺少链接目录")?)?;
        ensure!(
            crate::platform::link_matches(&path, source),
            "Skill 链接已变化"
        );
    }
    Ok(())
}

/// Fresh cleanups require an exact match. On a retry, already removed files
/// are allowed, but every remaining file must still match the recorded plan.
pub fn clean(
    workspace: &Workspace,
    runs: &[PreparedRun],
    dry_run: bool,
    resuming: bool,
) -> Result<()> {
    let root = &workspace.path;
    let present = |path: &Path| -> Result<bool> {
        match path.symlink_metadata() {
            Ok(_) => Ok(true),
            Err(e) if resuming && e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e.into()),
        }
    };
    if !present(root)? {
        return Ok(());
    }
    directory(root)?;
    let manifest_path = root.join("workspace.toml");
    if present(&manifest_path)? {
        verify_file(
            &manifest_path,
            &toml::to_string_pretty(&workspace.manifest)?,
        )?;
    }
    let mut files = vec![manifest_path];
    let mut dirs = BTreeSet::from([root.clone(), workspace.scratch.clone(), root.join("runs")]);
    for (record, run) in workspace.runs.iter().zip(runs) {
        ensure!(
            run.layout.root == *root
                && run.layout.run == record.path
                && record.path.parent() == Some(root.join("runs").as_path()),
            "运行路径不匹配"
        );
        dirs.insert(record.path.clone());
        for relative in run.plan.files.keys().chain(run.plan.links.keys()) {
            let path = managed_path(&record.path, relative)?;
            if present(&path)? {
                directory(path.parent().context("缺少配置目录")?)?;
                if let Some(text) = run.plan.files.get(relative) {
                    verify_file(&path, text)?;
                } else {
                    ensure!(
                        crate::platform::link_matches(&path, &run.plan.links[relative]),
                        "Skill 链接已变化"
                    );
                }
            }
            for ancestor in path.ancestors().skip(1).take_while(|p| *p != record.path) {
                dirs.insert(ancestor.to_owned());
            }
            files.push(path);
        }
    }
    for dir in &dirs {
        if !present(dir)? {
            continue;
        }
        directory(dir)?;
        for entry in fs::read_dir(dir)? {
            let path = entry?.path();
            ensure!(
                dirs.contains(&path) || files.contains(&path),
                "存在未托管文件 {}",
                path.display()
            );
        }
    }
    if !dry_run {
        for file in files.into_iter().rev() {
            if present(&file)? {
                if file.read_link().is_ok() {
                    crate::platform::unlink_directory(file)?;
                } else {
                    fs::remove_file(file)?;
                }
            }
        }
        for dir in dirs.into_iter().rev() {
            if present(&dir)? {
                fs::remove_dir(dir)?;
            }
        }
    }
    Ok(())
}
