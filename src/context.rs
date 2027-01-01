//! Assemble host instructions from the active project snapshots, never from chat history.
use crate::{
    host::Profile,
    store::Launch,
    work::{Goal, Id},
    workspace::Layout,
};
use anyhow::Result;
use std::collections::BTreeMap;

use crate::pack::ResourceContext;
pub(crate) use crate::pack::{ActiveLint, ProjectContext};
use std::path::PathBuf;

pub(crate) const PRINCIPLES: &str = include_str!("../core/principles.md");

pub(crate) const DELEGATION: &str = "获准协作后各级统一通过 orch MCP 和 herdr-core 管理直属 Agent，禁止使用宿主原生子 Agent。delegate 可附带 launch，已有目标用 launch_agent。按需用 get_runtime 核实现场，启动仍待确认时用 recover_launch。";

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
    pub http_port: Option<u16>,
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
    pub resources: ResourceContext,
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
        let guide = "先用 orch MCP 的 get_session({}) 核实受托身份和目标，读取 orchestrator Skill（如已安装）。用 open_goal 核对工作现场，按需读取资源。用 submit 送审。身份、项目或 MCP 连接异常时停止写入并报告，不得切换身份或改用业务 CLI。";
        let mut sections = vec![
            format!(
                "# Orchestrator · G{id}\n\n你是目标 G{id} 的负责人（Owner），承担者 {}，已认领。",
                goal.owner
            ),
            PRINCIPLES.trim().to_owned(),
            format!(
                "# 工作现场\n\n实际项目目录：{}\n临时材料目录：{}\n{guide}\n{DELEGATION}\n每次继续前先检查目标状态和用户反馈，暂停或关闭时停止推进，恢复时按当前代码重新核对计划。遵守项目授权，未获授权时勿自行启动其他 Agent 或对外操作。",
                crate::platform::external_path(&self.project).display(),
                crate::platform::external_path(&layout.scratch()).display()
            ),
            format!("专业角色：{}", op.role),
        ];
        if let Some(role) = &op.role_snapshot {
            sections.push(role.content.clone());
        }
        if let Some(strategy) = &goal.strategy {
            sections.push(format!(
                "当前工作策略 {}（{}）\n{}",
                strategy.resource.reference, strategy.reason, strategy.resource.content
            ));
        }
        let rules = self.resources.rules.instructions();
        if !rules.is_empty() {
            sections.push(rules);
        }
        Ok((
            AgentSpec {
                db_args: self.db_args,
                http_port: None,
                profile,
                initialized: self.resources.initialized,
                instructions: sections.join("\n\n"),
                task: format!("目标：{}\n验收：{}", goal.title, goal.check),
                skills: self.resources.skills,
            },
            self.resources.rules,
        ))
    }
}
