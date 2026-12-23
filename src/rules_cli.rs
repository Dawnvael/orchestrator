use crate::{pack, store::Store, work::Actor};
use anyhow::{Context, Result, ensure};
use clap::Subcommand;
use std::ffi::OsString;

#[derive(Subcommand)]
pub enum RuleAction {
    #[command(flatten)]
    Browse(pack::Browse),
    /// 启用或更新此项目的固定快照
    Enable {
        id: String,
    },
    Disable {
        id: String,
    },
    /// 显示当前项目已启用的原文
    Active,
}

#[derive(Subcommand)]
pub enum LintAction {
    #[command(flatten)]
    Manage(RuleAction),
    /// 在已启用的项目限制内执行命令
    Run {
        #[arg(required = true, last = true)]
        command: Vec<OsString>,
    },
}

pub fn manage(
    store: &mut Store,
    actor: Option<&Actor>,
    kind: pack::Kind,
    action: RuleAction,
) -> Result<()> {
    let enabled = matches!(action, RuleAction::Enable { .. });
    match action {
        RuleAction::Browse(browse) => pack::browse(store.catalog(), kind, browse),
        RuleAction::Enable { id } | RuleAction::Disable { id } => {
            store.change_rule(actor.context("需要 --as user")?, kind, &id, enabled)?;
            let state = if enabled { "已启用" } else { "已停用" };
            let kind = kind.as_str();
            println!("{state} {kind} {id} · 新启动的托管进程使用当前配置");
            Ok(())
        }
        RuleAction::Active => {
            let mut context = store.context()?;
            if kind == pack::Kind::Lint {
                context.policies.clear();
            } else {
                context.lints.clear();
            }
            println!("{}", context.instructions());
            Ok(())
        }
    }
}

pub fn lint(store: &mut Store, actor: Option<&Actor>, action: LintAction) -> Result<()> {
    match action {
        LintAction::Manage(action) => manage(store, actor, pack::Kind::Lint, action),
        LintAction::Run { command } => {
            let context = store.context()?;
            ensure!(!context.lints.is_empty(), "没有已启用的 Lint");
            for crate::context::ActiveLint { root, rule } in &context.lints {
                eprintln!(
                    "Lint {} · {} · {}",
                    rule.reference,
                    root.display(),
                    rule.content
                );
            }
            let mut child = crate::lint::command(&context, &command[0])?;
            crate::platform::foreground(child.args(&command[1..]))
        }
    }
}
