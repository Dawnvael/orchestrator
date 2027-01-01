//! Coordinate durable control decisions with best-effort terminal effects.
use crate::{
    delivery, herdr,
    herdr::rpc::Rpc,
    runtime,
    store::Store,
    work::{Actor, Binding, Goals, Id, control::Control},
};
use anyhow::Result;
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Serialize)]
pub struct Report {
    pub target: Id,
    pub status: String,
    pub successor: Option<Id>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub strategy_warning: Option<String>,
    pub terminals: BTreeMap<Id, String>,
}

pub fn apply(store: &mut Store, actor: &Actor, target: Id, action: Control) -> Result<Report> {
    actor.authorize("user", None)?;
    // Serialize competing controls across CLI and MCP, without keeping a DB write
    // transaction open while Herdr observes an interrupt.
    let lock = store.operation_lock("control")?;
    lock.lock()?;
    let plan = store.control(target, action)?;
    let goals = store.snapshot()?;
    let mut terminals = BTreeMap::new();
    interrupt_all(
        store,
        &goals,
        plan.interrupt,
        actor.address.as_deref(),
        &mut terminals,
    );
    for id in plan.resume {
        let g = &goals[&id];
        let message = match &g.binding {
            None if g.session.is_none() => "等待认领".into(),
            None => "手动会话可继续，换窗口请用 resume".into(),
            Some(binding) => {
                delivery::kick(store, id);
                resume_status(store, actor, binding, id, g.request().is_some())
                    .unwrap_or_else(|err| format!("已解除暂停，终端待核对：{err}"))
            }
        };
        terminals.insert(id, message);
    }
    Ok(Report {
        target,
        status: goals[&target].status(),
        successor: plan.successor,
        strategy_warning: plan.strategy_warning,
        terminals,
    })
}

fn interrupt_all(
    store: &Store,
    goals: &Goals,
    ids: Vec<Id>,
    caller: Option<&str>,
    reports: &mut BTreeMap<Id, String>,
) {
    // Several goals of one owner can share a terminal. Send at most one stop key.
    let mut groups = BTreeMap::new();
    for id in ids {
        let g = &goals[&id];
        if let Some(binding) = &g.binding {
            let (_, ids) = groups
                .entry(binding.identity())
                .or_insert_with(|| (binding, Vec::new()));
            ids.push(id);
        } else {
            let state = if g.session.is_some() {
                "手动会话，请自行确认已停止"
            } else {
                "尚未认领"
            };
            reports.insert(id, state.into());
        }
    }
    let active = goals
        .values()
        .filter(|g| g.running_allowed())
        .filter_map(|g| g.binding.as_ref().map(Binding::identity))
        .collect::<std::collections::BTreeSet<_>>();
    let mut pending = vec![];
    let mut last = vec![];
    for (key, (binding, ids)) in groups {
        if active.contains(&key) {
            for id in ids {
                reports.insert(id, "终端与其他活动目标共享，请手动核对".into());
            }
            continue;
        }
        let mut in_flight = false;
        for id in &ids {
            // Only sends past the final queue check can still be in flight.
            if !store
                .operation_lock(&format!("G{id}.send"))
                .is_ok_and(|guard| guard.try_lock().is_ok())
            {
                in_flight = true;
            }
        }
        let job = (binding, ids, in_flight);
        if Some(binding.address.as_str()) == caller {
            last.push(job);
        } else {
            pending.push(job);
        }
    }
    // Complete the caller last. Bound simultaneous connections even for large trees.
    for chunk in pending.chunks(herdr::pool::LIMIT).chain(last.chunks(1)) {
        std::thread::scope(|scope| {
            let jobs = chunk
                .iter()
                .map(|(binding, ids, sending)| {
                    (ids, sending, scope.spawn(move || herdr::interrupt(binding)))
                })
                .collect::<Vec<_>>();
            for (ids, sending, job) in jobs {
                let mut result = match job.join() {
                    Ok(Ok(outcome)) => outcome,
                    Ok(Err(error)) => format!("中断未确认：{error}"),
                    Err(_) => "中断未确认，请核对现场".into(),
                };
                if *sending {
                    result.push_str("，有在途投递或无法核实，请重新核对");
                }
                for &id in ids {
                    reports.insert(id, result.clone());
                }
            }
        });
    }
}

fn resume_status(
    store: &mut Store,
    actor: &Actor,
    binding: &Binding,
    id: Id,
    reviewing: bool,
) -> Result<String> {
    if reviewing {
        return Ok("等待验收".into());
    }
    let info = Rpc::connect(false)?.observe(binding)?;
    if matches!(info.state, herdr::State::Removed | herdr::State::Finished) {
        if binding.ticket.is_none() {
            return Ok(format!("外部终端已退出，请重新 bind {id}"));
        }
        let address = runtime::restart(store, actor, id, binding)?;
        return Ok(format!("已重新启动 {} {address}", binding.host));
    }
    Ok(match info.state {
        herdr::State::Live if crate::host::is_console(&binding.host) => "练习终端可继续".into(),
        herdr::State::Live => "恢复提醒已登记，空闲时投递".into(),
        _ => "请核对终端状态".into(),
    })
}
