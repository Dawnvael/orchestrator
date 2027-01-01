//! Restrict filesystem writes in the managed process tree. User paths are
//! sandbox parameters, never interpolated into executable profile syntax.
pub use crate::sandbox::command;
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::path::{Component, Path, PathBuf};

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

    pub(crate) fn denies_write(&self, root: &Path, path: &Path) -> bool {
        self.deny_write
            .iter()
            .any(|dir| path.starts_with(root.join(dir)))
    }

    pub fn paths(&self, root: &Path) -> Result<Vec<PathBuf>> {
        ensure!(crate::sandbox::available(), "当前平台无法实施目录保护");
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
