//! The browser chooses a goal. Only the backend resolves local destinations.
use crate::{
    herdr::{Snapshot, State},
    platform,
    store::{self, activity},
    work::Id,
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{path::Path, process::Command};

pub enum Destination {
    Herdr,
    Workspace,
}

pub fn navigate(path: &Path, project: Id, id: Id, destination: Destination) -> Result<Value> {
    let mut db = activity::open(path)?;
    let tx = db.transaction()?;
    activity::bind(&tx, path, project)?;
    let goal = store::read_one(&tx, id)?;
    match destination {
        Destination::Herdr => {
            let binding = goal.binding.context("目标未绑定终端")?;
            tx.commit()?;
            ensure!(
                Snapshot::query(false)?.observe(&binding)?.state == State::Live,
                "终端已退出"
            );
            let app = platform::executable("herdr-app").context("未找到 Herdr App")?;
            let status = Command::new(app)
                .args(["do", "agent.focus", "--terminal", &binding.address])
                .stdout(std::process::Stdio::null())
                .status()?;
            ensure!(status.success(), "请先打开 Herdr App 并核对终端");
        }
        Destination::Workspace => {
            let folder = activity::workspace(&tx, id)?.context("没有可打开的托管工作区")?;
            tx.commit()?;
            ensure!(
                folder.is_dir() && platform::real_path(&folder)?,
                "工作区路径已变化"
            );
            if !platform::desktop_available() {
                return Ok(json!({"path":platform::external_path(&folder)}));
            }
            platform::open_directory(&folder)?;
        }
    }
    Ok(json!({"ok":true}))
}
