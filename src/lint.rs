//! Restrict filesystem writes in the managed process tree. User paths are
//! sandbox parameters, never interpolated into executable profile syntax.
use crate::context::ProjectContext;
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::{
    collections::BTreeSet,
    ffi::OsStr,
    path::{Component, Path, PathBuf},
    process::Command,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub description: String,
    deny_write: Vec<PathBuf>,
}

impl Rule {
    pub fn parse(text: &str) -> Result<Self> {
        let rule: Self = toml::from_str(text)?;
        ensure!(
            !rule.description.trim().is_empty() && !rule.deny_write.is_empty(),
            "需要说明和受保护目录"
        );
        for path in &rule.deny_write {
            ensure!(
                !path.as_os_str().is_empty()
                    && path.components().all(|c| matches!(c, Component::Normal(_))),
                "受保护目录必须是项目相对路径，禁止 . 或 .."
            );
        }
        Ok(rule)
    }

    pub fn paths(&self, root: &Path) -> Result<Vec<PathBuf>> {
        ensure!(
            cfg!(target_os = "macos") && Path::new(SANDBOX).is_file(),
            "当前平台无法实施目录保护"
        );
        ensure!(
            root.is_absolute() && root.canonicalize()? == root,
            "项目根目录已变化"
        );
        let mut paths = Vec::new();
        for relative in &self.deny_write {
            let path = root.join(relative);
            let actual = path
                .canonicalize()
                .with_context(|| format!("受保护目录不可用 {}", path.display()))?;
            ensure!(
                actual == path && actual.is_dir(),
                "受保护目录必须为真实目录 {}",
                path.display()
            );
            paths.push(actual);
        }
        Ok(paths)
    }
}

const SANDBOX: &str = "/usr/bin/sandbox-exec";

pub fn command(context: &ProjectContext, program: &OsStr) -> Result<Command> {
    if context.lints.is_empty() {
        return Ok(Command::new(program));
    }
    ensure!(
        !program.as_encoded_bytes().starts_with(b"-"),
        "请指定有效程序路径"
    );
    let mut command = Command::new(SANDBOX);
    let mut profile = String::from("(version 1)(allow default)");
    let mut protected = BTreeSet::new();
    for crate::context::ActiveLint {
        root,
        rule: resource,
    } in &context.lints
    {
        let rule = Rule::parse(&resource.content)?;
        for path in rule
            .paths(root)
            .with_context(|| format!("无法应用 {}", resource.reference))?
        {
            protected.insert(path);
        }
    }
    // Moving a parent would relocate the protected subtree outside its path filter.
    let parents: BTreeSet<_> = protected
        .iter()
        .flat_map(|path| path.ancestors().skip(1))
        .collect();
    for (index, parent) in parents.iter().enumerate() {
        let parent = parent.to_str().context("受保护路径需要 UTF-8")?;
        command.arg("-D").arg(format!("PARENT{index}={parent}"));
        profile.push_str(&format!(
            r#"(deny file-write-unlink (literal (param "PARENT{index}")))"#
        ));
    }
    for (index, path) in protected.iter().enumerate() {
        let path = path.to_str().context("受保护路径需要 UTF-8")?;
        command.arg("-D").arg(format!("PATH{index}={path}"));
        profile.push_str(&format!(
            "(deny file-write* (subpath (param \"PATH{index}\")))"
        ));
    }
    command.arg("-p").arg(profile).arg(program);
    Ok(command)
}
