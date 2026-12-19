//! CLI rendering and subscription. Core reports are ephemeral, independent of work facts.
use crate::{
    herdr::{self, AgentState, Observation, State},
    query, rpc,
    store::Store,
    work::{Actor, Id},
};
use anyhow::Result;
use std::{
    io::{self, Write},
    time::{SystemTime, UNIX_EPOCH},
};

pub fn feedback_notice(view: &query::View, id: Id, indent: &str) {
    let count = view.pending_feedback_count(id);
    if !view.full(id) && count > 0 {
        println!("{indent}待答复用户反馈 {count} 条，验收通过后将关闭");
    }
}

pub fn tree(view: &query::View, parent: Id, indent: &str, live: Option<&herdr::Snapshot>) {
    let goals = &view.goals;
    for (&id, g) in goals
        .iter()
        .filter(|(_, g)| g.parent == parent || (parent == 0 && !goals.contains_key(&g.parent)))
    {
        print!("{indent}G{id}  {}  · {}", g.title, g.owner);
        if let Some(snapshot) = live
            && let Some((host, address)) = view.terminal(id)
        {
            let state = describe(view, id, snapshot);
            print!(" @ {host} {address} · {state}");
        } else if let Some(b) = &g.binding {
            print!(" @ {} {}", b.host, b.address);
        } else if let Some(s) = &g.session {
            print!(" @ {s}");
        }
        println!(" · {}", g.status());
        for (name, value) in [
            ("委托理由", &g.why),
            ("方案", &g.plan),
            ("最近送审", &g.result),
        ] {
            if !value.is_empty() {
                println!("{indent}    {name}  {value}");
            }
        }
        for (n, msg) in &g.pending {
            println!("{indent}    用户反馈 #{n}  {msg}")
        }
        let child_indent = format!("{indent}    ");
        feedback_notice(view, id, &child_indent);
        tree(view, id, &child_indent, live);
    }
}

fn describe(view: &query::View, id: Id, snapshot: &herdr::Snapshot) -> String {
    match view.observe(id, snapshot) {
        Ok(report) => format_report(&report),
        Err(error) => format!("状态未知 · {error}"),
    }
}

fn format_report(report: &Observation) -> String {
    let mut parts = Vec::new();
    match report.state {
        State::Removed => return "终端已移除".into(),
        State::Unknown => return "状态未知".into(),
        State::Finished => {
            parts.push(format!(
                "已退出 ({})",
                report.reason.as_deref().unwrap_or("未知原因")
            ));
            if let Some(code) = report.exit_code {
                parts.push(format!("退出码 {code}"));
            }
            if let Some(signal) = report.signal {
                parts.push(format!("信号 {signal}"));
            }
        }
        State::Live => {
            parts.push("在线".to_owned());
            let state = match report.status {
                Some(AgentState::Idle) => "idle 空闲",
                Some(AgentState::Working) => "working 工作中",
                Some(AgentState::Done) => "done 本轮结束",
                Some(AgentState::Blocked) => match report.kind.as_deref() {
                    Some("permission") => "blocked 等待授权",
                    Some("auth") => "blocked 等待登录",
                    Some("question") => "blocked 等待回答",
                    _ => "blocked 等待交互",
                },
                Some(AgentState::Error) => "error 宿主报错",
                Some(AgentState::Unknown) => "未知报告",
                None if report.reported => "当前无状态",
                None => "程序未报告状态",
            };
            parts.push(state.to_owned());
            if let Some(progress) = report.progress {
                parts.push(format!("{progress}%"));
            }
            if let Some(turn) = report.turn.filter(|_| report.reported) {
                parts.push(format!("turn {turn}"));
            }
            if let Some(ms) = report.status_ms.filter(|_| report.status.is_some())
                && let Ok(now) = SystemTime::now().duration_since(UNIX_EPOCH)
            {
                parts.push(format!("持续 {}s", now.as_secs().saturating_sub(ms / 1000)));
            }
            for label in [&report.foreground, &report.title, &report.msg]
                .into_iter()
                .flatten()
            {
                parts.push(
                    label
                        .chars()
                        .filter(|c| !c.is_control())
                        .take(120)
                        .collect(),
                );
            }
        }
    }
    if let Some(parent) = &report.parent {
        parts.push(format!("父终端 {parent}"));
    }
    parts.join(" · ")
}

pub fn watch(store: &mut Store, actor: Option<&Actor>) -> Result<()> {
    use std::{thread, time::Duration};
    let mut delay = 1;
    let mut initial = true;
    loop {
        let result = watch_connection(store, &mut delay, initial, actor);
        initial = false;
        if let Err(error) = result {
            eprintln!("订阅中断：{error:#}，{delay} 秒后重新订阅");
            thread::sleep(Duration::from_secs(delay));
            delay = (delay * 2).min(8);
        }
    }
}

fn watch_connection(
    store: &mut Store,
    delay: &mut u64,
    start: bool,
    actor: Option<&Actor>,
) -> Result<()> {
    let rpc = rpc::Rpc::connect(start)?;
    let core = rpc.core.clone();
    let (mut stream, initial) = rpc.subscribe()?;
    let mut snapshot = herdr::Snapshot::from_list(core.clone(), initial)?;
    println!("已订阅 herdr-core · {core}");
    let view = query::View::load(store, actor)?;
    tree(&view, 0, "", Some(&snapshot));
    io::stdout().flush()?;
    *delay = 1;
    loop {
        let event = stream.next()?;
        let Some(address) = event["terminal"].as_str() else {
            continue;
        };
        snapshot.apply_event(address, &event)?;
        let view = query::View::load(store, actor)?;
        for &id in view.goals.keys() {
            if view.matches_terminal(id, &core, address) {
                let description = describe(&view, id, &snapshot);
                println!(
                    "#{} G{id} · {address} · {} · {description}",
                    event["seq"],
                    event["type"].as_str().unwrap_or("event")
                );
                io::stdout().flush()?;
            }
        }
    }
}
