//! Assemble host instructions from the active project snapshots, never from chat history.
use crate::{
    host::Profile,
    store::Launch,
    work::{Goal, Id},
    workspace::Layout,
};
use anyhow::{Context, Result};
use std::collections::BTreeMap;

use crate::pack::resource::Resource;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Serialize, Deserialize)]
pub struct ActiveLint {
    pub root: PathBuf,
    #[serde(flatten)]
    pub rule: Resource,
}

#[derive(Default, Serialize, Deserialize)]
pub struct ProjectContext {
    pub policies: Vec<Resource>,
    pub lints: Vec<ActiveLint>,
}

impl ProjectContext {
    pub fn instructions(&self) -> String {
        let mut lines = Vec::new();
        for policy in &self.policies {
            lines.push(format!(
                "项目规则 {} @ {}\n{}",
                policy.reference, policy.version, policy.content
            ));
        }
        for ActiveLint { root, rule: lint } in &self.lints {
            lines.push(format!(
                "项目限制 {} · 根目录 {}\n{}",
                lint.reference,
                root.display(),
                lint.content
            ));
        }
        lines.join("\n\n")
    }
}

/// The adapter receives no terminal credentials or original chat history.
pub struct AgentSpec {
    pub profile: Profile,
    pub initialized: bool,
    pub db_args: Vec<String>,
    pub instructions: String,
    pub task: String,
    pub skills: BTreeMap<String, PathBuf>,
}

impl AgentSpec {
    pub fn project_prompt(&self) -> String {
        format!("{}\n\n{}", self.instructions, self.task)
    }
}

pub struct LaunchContext {
    pub db_args: Vec<String>,
    pub project: PathBuf,
    pub initialized: bool,
    pub rules: ProjectContext,
    pub skills: BTreeMap<String, PathBuf>,
}

impl LaunchContext {
    pub fn resolve(
        self,
        id: Id,
        goal: &Goal,
        op: &Launch,
        layout: &Layout,
        profile: Profile,
    ) -> Result<(AgentSpec, ProjectContext)> {
        let native = self.initialized || profile.mode == crate::host::Mode::Workspace;
        let guide = if native {
            "使用 orch MCP 的 get_goal 查看现场，按需发现 Playbook，完成后 submit 送审。".into()
        } else {
            let mut args = vec![
                std::env::current_exe()?
                    .to_str()
                    .context("路径编码")?
                    .to_owned(),
            ];
            args.extend(self.db_args.iter().cloned());
            args.extend(["--as".into(), goal.owner.clone()]);
            let prefix = shlex::try_join(args.iter().map(String::as_str))?;
            format!(
                "工作命令前缀：{prefix}。先 show {id}，完成后 submit {id} '结果' '证据' --notify。"
            )
        };
        let role = op
            .role_snapshot
            .as_ref()
            .map(|r| r.content.as_str())
            .unwrap_or_default();
        let instructions = format!(
            "# Orchestrator · G{id}\n\n你以{}身份负责 G{id}，承担者 {}，已认领。\n{role}\n\n实际项目目录：{}\n临时材料目录：{}\n{guide}\n每次继续前先检查目标状态和用户反馈，暂停或关闭时停止推进，恢复时按当前代码重新核对计划。遵守项目授权，未获授权时勿自行启动其他 Agent 或对外操作。\n\n{}",
            op.role,
            goal.owner,
            self.project.display(),
            layout.scratch().display(),
            self.rules.instructions()
        );
        Ok((
            AgentSpec {
                db_args: self.db_args,
                profile,
                initialized: self.initialized,
                instructions,
                task: format!("目标：{}\n验收：{}", goal.title, goal.check),
                skills: self.skills,
            },
            self.rules,
        ))
    }
}
