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

pub(crate) const DELEGATION: &str = "已认领目标跨模块、范围扩大或受阻时，可用 analyze_work 梳理工作。依据目标策略和实际授权决定是否分工或独立复查。获准安排其他 Agent（含并行调研、下级再委托）时，统一由 herdr-core 启动和管理。\
    用 list_hosts 核对宿主，逐项 delegate 创建直属子目标。用 get_goal 核对子目标的 continuation，需启动时调用 launch_agent，target 传子目标编号。\
    用 get_runtime 核实现场。启动回执不明先 recover_launch，受阻时保留子目标并报告。禁止改用宿主原生子 Agent 或自行拉起其他 Agent。";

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
        let guide = "先用 orch MCP 的 get_session({}) 核实受托身份和目标，读取 orchestrator Skill（如已安装）。用 get_goal 和 get_context 查看现场与规则，按需读取资源。用 submit 送审。身份、项目或 MCP 连接异常时停止写入并报告，不得切换身份或改用业务 CLI。";
        let role = op
            .role_snapshot
            .as_ref()
            .map(|r| r.content.as_str())
            .unwrap_or_default();
        let strategy = goal.effective_strategy();
        let instructions = format!(
            "# Orchestrator · G{id}\n\n你以{}身份负责 G{id}，承担者 {}，已认领。\n{role}\n\n实际项目目录：{}\n临时材料目录：{}\n{guide}\n当前工作策略 {}（{}）\n{}\n{DELEGATION}\n每次继续前先检查目标状态和用户反馈，暂停或关闭时停止推进，恢复时按当前代码重新核对计划。遵守项目授权，未获授权时勿自行启动其他 Agent 或对外操作。\n\n{}",
            op.role,
            goal.owner,
            crate::platform::external_path(&self.project).display(),
            crate::platform::external_path(&layout.scratch()).display(),
            strategy.resource.reference,
            strategy.reason,
            strategy.resource.content,
            self.resources.rules.instructions()
        );
        Ok((
            AgentSpec {
                db_args: self.db_args,
                http_port: None,
                profile,
                initialized: self.resources.initialized,
                instructions,
                task: format!("目标：{}\n验收：{}", goal.title, goal.check),
                skills: self.resources.skills,
            },
            self.resources.rules,
        ))
    }
}
