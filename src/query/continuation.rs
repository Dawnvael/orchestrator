//! Read-only hints. Commands recheck scope, participation, launch reservations
//! and terminal identity before carrying out the selected operation.
use super::{Telemetry, View};
use crate::{
    fault::Fault,
    herdr::{AgentState, State},
    work::{Actor, Id},
};
use anyhow::{Result, ensure};
use serde_json::{Value, json};

pub struct Participation<'a> {
    pub actor: Option<&'a Actor>,
    pub interactive: bool,
    pub terminal: Option<&'a str>,
    pub enrolled: bool,
}

impl View {
    pub fn candidate(&self, terminal: Option<&str>) -> Result<Id> {
        let open: Vec<_> = self
            .goals
            .iter()
            .filter(|(id, g)| self.full(**id) && !g.done() && !g.closed)
            .map(|(&id, _)| id)
            .collect();
        if let Some(address) = terminal {
            let snapshot = std::cell::OnceCell::new();
            let matches: Vec<_> = open.iter().copied().filter(|&id| {
                self.binding(id).is_some_and(|b| b.address == address)
                    && matches!(self.observed(id, &snapshot), Telemetry::Observed(t) if t.state == State::Live)
            }).collect();
            if let [id] = matches.as_slice() {
                return Ok(*id);
            }
        }
        ensure!(
            !open.is_empty(),
            Fault::new("TARGET_REQUIRED", "没有可接续的目标，请指定目标编号")
        );
        ensure!(
            open.len() == 1,
            Fault::new(
                "TARGET_AMBIGUOUS",
                format!(
                    "有多个未结束目标（{}），请用 get_tree 核对后指定 target",
                    open.iter()
                        .take(8)
                        .map(|id| format!("G{id}"))
                        .collect::<Vec<_>>()
                        .join("、")
                )
            )
        );
        Ok(open[0])
    }

    pub fn continuation(
        &self,
        id: Id,
        caller: Participation<'_>,
        pending: bool,
        runtime: Option<&Telemetry>,
    ) -> Result<Value> {
        let goal = self.get(id)?;
        let hint = |tool: &str, reason: &str| json!({"action":tool,"target":id, "reason":reason});
        let stop = |reason: &str| json!({"action":null,"reason":reason});
        let ready = |reason: &str| json!({"action":null,"ready":true,"reason":reason});
        let Some(actor) = caller.actor else {
            return Ok(stop("只读会话"));
        };
        let admin = actor.authorize("user", None).is_ok();
        let owner = actor.authorize(&goal.owner, Some(goal)).is_ok();
        let can_claim =
            self.full(id) && (owner || (caller.interactive && admin && !caller.enrolled));
        if goal.closed || goal.done() {
            return Ok(stop("工作已结束"));
        }
        if goal.paused() {
            return Ok(if admin && goal.paused_by.contains(&id) {
                hint(
                    "continue_goal",
                    "按用户决定解除本目标设置的暂停，其他暂停来源仍然有效",
                )
            } else {
                stop("请由用户从设置暂停的目标继续")
            });
        }
        if goal.request().is_some() {
            return Ok(stop("已提交，等待验收"));
        }
        if actor.manage(&self.goals, goal).is_err() {
            return Ok(stop("需要用户或负责人的身份"));
        }
        if pending {
            return Ok(hint("recover_launch", "先核对未确认的启动"));
        }
        if goal.session.is_none() && self.binding(id).is_none() {
            if !self.full(id) {
                return Ok(json!({
                    "action":"launch_agent","target":id,
                    "reason":"直属子目标尚未启动。获准后可根据已有运行配置或指定宿主启动。"
                }));
            }
            return Ok(if can_claim {
                hint("claim_goal", "目标待认领")
            } else {
                stop("等待负责人认领")
            });
        }
        if let Some(binding) = self.binding(id) {
            let Some(runtime) = runtime else {
                return Ok(hint("get_runtime", "核对原终端现场"));
            };
            let Telemetry::Observed(report) = runtime else {
                return Ok(stop("无法核实原终端，请检查 Herdr 连接"));
            };
            match report.state {
                State::Finished | State::Removed if binding.ticket.is_some() => {
                    return Ok(if actor.ticket.is_none() || !owner {
                        json!({"action":"launch_agent","target":id,"restart":true,"reason":"原托管终端已退出，按授权使用原配置恢复"})
                    } else {
                        stop("请由上级或用户恢复托管终端")
                    });
                }
                State::Finished | State::Removed => {
                    return Ok(if can_claim && actor.ticket.is_none() {
                        hint("bind_terminal", "外部终端已退出，请关联新的现场")
                    } else {
                        stop("外部终端已退出，请负责人重新绑定")
                    });
                }
                State::Unknown => return Ok(stop("原终端状态未知")),
                State::Live => {}
            }
            if !can_claim
                || caller.terminal != Some(binding.address.as_str())
                || binding.ticket.is_some()
            {
                return Ok(
                    if owner && caller.terminal == Some(binding.address.as_str()) {
                        ready("在当前终端继续")
                    } else if matches!(report.status, Some(AgentState::Idle | AgentState::Done)) {
                        hint("notify_agent", "原终端空闲，可提醒负责人继续")
                    } else {
                        stop("原终端在线，请查看现有现场")
                    },
                );
            }
        }
        Ok(if !can_claim {
            stop("请由原负责人继续")
        } else if owner && (!caller.interactive || caller.enrolled) {
            ready("当前身份可以继续")
        } else if self.binding(id).is_none() && caller.terminal.is_some() {
            hint("resume", "在当前终端恢复手动工作")
        } else {
            hint("restore_participation", "先核对参与编号，恢复原会话身份")
        })
    }
}
