use crate::{context::ProjectContext, lint::Rule};
use anyhow::{Context, Result, ensure};
use std::{collections::BTreeSet, ffi::OsStr, path::Path, process::Command};

pub fn available() -> bool {
    Path::new(SANDBOX).is_file()
}
const SANDBOX: &str = "/usr/bin/sandbox-exec";

pub fn command(context: &ProjectContext, program: &OsStr) -> Result<Command> {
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
