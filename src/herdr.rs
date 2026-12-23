//! Terminal identity checks, commands and observation over a local RPC connection.
mod observation;
pub mod pool;
pub mod rpc;
mod transport;

mod endpoint;
use crate::{store::Launch, work::*};
use anyhow::{Context, Result, ensure};
pub use endpoint::executable;
pub use observation::{AgentState, Observation, State};
use rpc::Rpc;
use serde_json::{Value, json};
use std::{collections::HashMap, env, process::Command};

fn verify(b: &Binding, core: &str, info: &Value) -> Result<()> {
    ensure!(b.core == core, "hc 实例已变化，请检查 HC_SESSION");
    if !info.is_null() {
        ensure!(
            info["address"] == b.address
                && info["created_ms"] == b.created_ms
                && b.ticket
                    .as_ref()
                    .is_none_or(|t| info["labels"]["orch"] == *t),
            crate::fault::Fault::new("TERMINAL_CHANGED", "终端身份已变化")
        );
    }
    Ok(())
}

pub fn status(info: &Value) -> Option<&str> {
    info["status"]["state"]
        .as_str()
        .or_else(|| info["status"].as_str())
}

/// Only interrupt a verified, active model turn. A blind control key could
/// cancel a shell command or dismiss a user's pending permission prompt.
pub fn interrupt(binding: &Binding) -> Result<String> {
    let mut rpc = Rpc::connect(false)?;
    let info = rpc.inspect(binding)?;
    if info.is_null() || info["state"] == "finished" {
        return Ok("终端已退出".into());
    }
    ensure!(info["state"] == "live", "终端状态未知");
    match status(&info) {
        Some("working") => {}
        Some("idle" | "done") => return Ok("当前无工作轮次".into()),
        Some("blocked") => return Ok("正在等待交互，请核对现场".into()),
        _ => return Ok("无法确认当前轮次，请核对现场".into()),
    }
    let result = rpc.call(
        "terminal.interrupt",
        json!({"terminal": binding.address, "timeout": 2.0}),
    )?;
    Ok(match result["outcome"].as_str() {
        Some("stopped") => "当前轮次已中断",
        Some("exited") => "终端已退出",
        Some("still_working") => "仍在执行，请重新核对",
        _ => "中断结果未知，请核对现场",
    }
    .into())
}

pub struct Snapshot {
    core: String,
    terminals: HashMap<String, Value>,
}

impl Snapshot {
    pub fn from_list(core: String, mut list: Value) -> Result<Self> {
        let mut terminals = HashMap::new();
        for info in list["terminals"].as_array_mut().context("缺少终端列表")? {
            let address = info["address"].as_str().context("终端地址缺失")?.to_owned();
            terminals.insert(address, info.take());
        }
        Ok(Self { core, terminals })
    }
    pub fn query(start: bool) -> Result<Self> {
        let mut rpc = Rpc::connect(start)?;
        let list = rpc.call("terminal.list", json!({"all":true}))?;
        Self::from_list(rpc.core.clone(), list)
    }
    /// Apply only fields belonging to this event. In a turn event, "state"
    /// refers to the agent, not the terminal lifecycle.
    pub fn apply_event(&mut self, address: &str, event: &Value) -> Result<()> {
        let data = &event["data"];
        let fields: &[&str] = match event["type"].as_str() {
            Some("created") => {
                ensure!(data["address"] == address, "事件终端不匹配");
                self.terminals.insert(address.to_owned(), data.clone());
                return Ok(());
            }
            Some("removed") => {
                self.terminals.remove(address);
                return Ok(());
            }
            Some("lost" | "restarted") => anyhow::bail!("终端已重新分配，刷新快照"),
            Some("status") => &["status", "reported", "status_ms"],
            Some("labels") => &["labels"],
            Some("turn") => &["turn"],
            Some("finished") => &["reason", "signal", "exit_code", "finished_ms"],
            Some("foreground") => &[],
            _ => return Ok(()),
        };
        let info = self.terminals.get_mut(address).context("终端不在快照中")?;
        match event["type"].as_str() {
            Some("finished") => info["state"] = json!("finished"),
            Some("foreground") => info["foreground"] = data.clone(),
            _ => {}
        }
        for &field in fields {
            info[field] = data[field].clone();
        }
        Ok(())
    }

    pub fn observe(&self, b: &Binding) -> Result<Observation> {
        let info = self.terminals.get(&b.address).unwrap_or(&Value::Null);
        verify(b, &self.core, info)?;
        Observation::parse(info)
    }
}

pub fn layout_label<'a>(info: &'a Value, key: &str) -> Option<&'a str> {
    info["labels"][key]
        .as_str()
        .filter(|value| !value.trim().is_empty() && !value.contains('/'))
}

pub fn binding(info: &Value, core: &str, launch: Option<&Launch>) -> Result<Binding> {
    let mut b = Binding {
        core: core.into(),
        address: info["address"].as_str().context("找不到终端")?.into(),
        created_ms: info["created_ms"].as_i64().context("缺少终端创建时间")?,
        host: "existing".into(),
        ticket: None,
        role: None,
    };
    if let Some(op) = launch {
        ensure!(
            op.core == core && info["labels"]["orch"] == op.ticket,
            "终端标识与启动操作不符"
        );
        b.ticket = Some(op.ticket.clone());
        b.host = op.host.clone();
        b.role = Some(op.role.clone());
    } else {
        ensure!(info["state"] == "live", "只能关联运行中的终端");
    }
    Ok(b)
}

impl Rpc {
    pub fn observe(&mut self, binding: &Binding) -> Result<Observation> {
        Observation::parse(&self.inspect(binding)?)
    }

    pub fn send_input(
        &mut self,
        binding: &Binding,
        text: String,
        require_idle: bool,
    ) -> Result<()> {
        let mut params = json!({"terminal":binding.address,"text":text});
        if require_idle {
            params["if"] = json!("idle");
        }
        self.call("terminal.send", params)?;
        Ok(())
    }

    pub fn inspect(&mut self, b: &Binding) -> Result<Value> {
        ensure!(self.core == b.core, "请切回原 hc 实例");
        let info = self.call("terminal.get", json!({"terminal":b.address}))?;
        verify(b, &self.core, &info)?;
        Ok(info)
    }
    pub fn available(&mut self, g: &Goal) -> Result<()> {
        if let Some(b) = &g.binding {
            let info = self.inspect(b)?;
            ensure!(
                info.is_null() || info["state"] == "finished",
                crate::fault::Fault::new("TERMINAL_ACTIVE", "已有在线终端，请使用 attach")
            );
        }
        Ok(())
    }
    pub fn local_terminal(&mut self, address: &str) -> Result<Value> {
        ensure!(
            !address.contains('/') && !address.starts_with('-'),
            "仅支持本地终端"
        );
        self.call("terminal.get", json!({"terminal":address}))
    }
    pub fn start(
        &mut self,
        op: &Launch,
        id: Id,
        project: (&crate::project::Scope, &std::path::Path),
        program: &str,
        placement: (String, String),
        parent: Option<&str>,
    ) -> Result<Binding> {
        let (space, tab) = placement;
        let mut argv = vec![
            env::current_exe()?
                .to_str()
                .context("程序路径无效")?
                .to_owned(),
        ];
        let (scope, db) = project;
        argv.extend(scope.args(db)?);
        argv.extend([
            "worker".into(),
            id.to_string(),
            op.ticket.clone(),
            program.to_owned(),
        ]);
        let request = json!({
            "argv":argv,
            "cwd":crate::platform::external_path(scope.root.as_deref().context("缺少项目路径")?),
            "name":format!("orch-{}",&op.ticket[..16]),
            "labels":{"orch":op.ticket,"goal":id.to_string(),"herdr.space":space,"herdr.tab":tab},
            "parent":parent,
            "no_parent":parent.is_none(),
            "outlive_parent":parent.is_some(),
            "no_notify":true,
            "wait":false,
            "env":endpoint::worker_env(db)?,
        });
        let info = self.call("terminal.run", request)?;
        binding(&info, &self.core, Some(op))
    }
    pub fn lookup(&mut self, op: &Launch) -> Result<Option<Binding>> {
        ensure!(self.core == op.core, "请切回原 hc 实例");
        let list = self.call(
            "terminal.list",
            json!({"all":true,"labels":{"orch":op.ticket}}),
        )?;
        let terms = list["terminals"].as_array().context("无法核对终端列表")?;
        ensure!(terms.len() <= 1, "同一操作存在多个终端，需人工核对");
        terms
            .first()
            .map(|info| binding(info, &self.core, Some(op)))
            .transpose()
    }
}

pub fn read_screen(b: &Binding) -> Result<String> {
    let mut rpc = Rpc::connect(true)?;
    ensure!(!rpc.inspect(b)?.is_null(), "终端已移除");
    let screen = rpc.call("terminal.read", json!({"terminal":b.address,"lines":50}))?;
    Ok(screen["text"].as_str().context("无法读取屏幕")?.to_owned())
}

pub fn interact(g: &Goal, action: &str) -> Result<()> {
    let b = g.binding.as_ref().context("没有关联终端")?;
    if action == "read" {
        println!("{}", read_screen(b)?);
        return Ok(());
    }
    let mut rpc = Rpc::connect(true)?;
    let info = rpc.inspect(b)?;
    ensure!(!info.is_null(), "终端已移除");
    let addr = &b.address;
    ensure!(info["state"] == "live", "终端已退出");
    drop(rpc);
    pool::close_idle();
    crate::platform::foreground(Command::new(executable()?).args(["attach", addr]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_and_turn_events_update_the_same_verified_terminal() -> Result<()> {
        let mut snapshot = Snapshot::from_list("core".into(), json!({"terminals":[] }))?;
        let b = Binding {
            core: "core".into(),
            address: "t2".into(),
            created_ms: 1,
            host: "codex".into(),
            role: None,
            ticket: Some("bound".into()),
        };
        snapshot.apply_event(
            "t2",
            &json!({"type":"created","data":{
                "address":"t2","created_ms":1,"state":"live","labels":{"orch":"bound"},"parent":"t1"
            }}),
        )?;
        snapshot.apply_event("t2",&json!({"type":"status","data":{"status":{"state":"done"},"reported":true,"status_ms":42}}))?;
        snapshot.apply_event(
            "t2",
            &json!({"type":"turn","data":{"state":"done","turn":3}}),
        )?;
        let report = snapshot.observe(&b)?;
        assert_eq!(report.state, State::Live);
        assert_eq!(report.status, Some(AgentState::Done));
        assert_eq!(report.turn, Some(3));
        assert_eq!(report.parent.as_deref(), Some("t1"));
        snapshot.apply_event("t2", &json!({"type":"finished","data":{"exit_code":1}}))?;
        assert_eq!(snapshot.observe(&b)?.state, State::Finished);
        snapshot.apply_event("t2", &json!({"type":"labels","data":{"labels":{}}}))?;
        assert!(snapshot.observe(&b).is_err());
        snapshot.apply_event("t2", &json!({"type":"removed"}))?;
        assert_eq!(snapshot.observe(&b)?.state, State::Removed);
        Ok(())
    }
}
