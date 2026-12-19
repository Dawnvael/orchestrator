use super::*;
use crate::{
    herdr::{Snapshot, State},
    query::View,
    store::Store,
    work::Actor,
};
use anyhow::{Context, Result, ensure};
use std::process::Command;

#[derive(clap::Subcommand)]
pub enum Action {
    List,
    Show {
        target: Id,
    },
    Path {
        target: Id,
    },
    Open {
        target: Id,
    },
    /// 只清理已完成、已退出、无用户文件的参与目录
    Gc {
        #[arg(long)]
        dry_run: bool,
        #[arg(long)]
        target: Option<Id>,
    },
}

pub fn manage(store: &mut Store, actor: Option<&Actor>, action: Action) -> Result<()> {
    let view = View::load(store, actor)?;
    match action {
        Action::List => {
            for (&id, g) in &view.goals {
                if view.full(id)
                    && g.binding.as_ref().is_some_and(|b| b.ticket.is_none())
                    && let Some(external) = store.external_workspace(id)?
                {
                    println!("G{id} · {} · 外部 · {}", g.owner, external.cwd.display());
                }
            }
            for w in store
                .workspaces(None)?
                .into_iter()
                .filter(|w| view.full(w.manifest.goal))
            {
                let state = if w.cleaned { "已清理" } else { "托管" };
                println!(
                    "G{} · {} · {} · {} · {state} · {}",
                    w.manifest.goal,
                    w.manifest.actor,
                    w.manifest.role,
                    w.runs.last().map(|r| r.host.as_str()).unwrap_or("-"),
                    w.path.display()
                );
            }
        }
        Action::Show { target } => {
            view.private(target)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&super::details(store, target)?)?
            );
        }
        Action::Path { target } | Action::Open { target } => {
            view.private(target)?;
            let rows = store.workspaces(Some(target))?;
            let path = match store.external_workspace(target)? {
                Some(external) => external.cwd,
                None => rows
                    .iter()
                    .rev()
                    .find(|w| !w.cleaned)
                    .context("没有托管工作区")?
                    .path
                    .clone(),
            };
            ensure!(
                path.is_dir() && path.canonicalize()? == path,
                "工作区路径已变化"
            );
            if matches!(action, Action::Open { .. }) {
                let opener = if cfg!(target_os = "macos") {
                    "open"
                } else {
                    "xdg-open"
                };
                ensure!(
                    Command::new(opener).arg(&path).status()?.success(),
                    "无法打开目录"
                );
            } else {
                println!("{}", path.display());
            }
        }
        Action::Gc { dry_run, target } => {
            if !dry_run || actor.is_some() {
                actor.context("需要 --as user")?.authorize("user", None)?;
            }
            let rows = store.workspaces(target)?;
            let snapshot = std::cell::OnceCell::new();
            for w in rows.iter().filter(|w| !w.cleaned) {
                let goal = view.private(w.manifest.goal)?;
                let result = (|| -> Result<()> {
                    ensure!(goal.done(), "目标未完成");
                    for run in &w.runs {
                        if run.state == "cancelled" {
                            continue;
                        }
                        let binding = run.binding.as_ref().context("无法核实终端")?;
                        let core = snapshot
                            .get_or_init(|| Snapshot::query(false))
                            .as_ref()
                            .map_err(|_| anyhow::anyhow!("无法连接 Core"))?;
                        ensure!(
                            matches!(
                                core.observe(binding)?.state,
                                State::Removed | State::Finished
                            ),
                            "终端仍在线或状态未知"
                        );
                    }
                    store.clean_workspace(w, dry_run)
                })();
                match result {
                    Ok(()) => println!(
                        "{} {}",
                        if dry_run { "可清理" } else { "已清理" },
                        w.path.display()
                    ),
                    Err(e) => println!("保留 {} · {e}", w.path.display()),
                }
            }
        }
    }
    Ok(())
}
