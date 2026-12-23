pub mod dispatcher;
use crate::herdr::{AgentState, State};
use crate::{herdr::rpc::Rpc, platform, store::Store, work::*};
use anyhow::{Context, Result, ensure};
use std::{
    env,
    path::Path,
    process::{Command, Stdio},
    thread,
};

pub fn send(
    store: &mut Store,
    actor: &Actor,
    from: Option<Id>,
    to: &str,
    text: &str,
) -> Result<Id> {
    send_once(store, actor, from, to, text, None)
}

pub fn send_once(
    store: &mut Store,
    actor: &Actor,
    from: Option<Id>,
    to: &str,
    text: &str,
    operation_id: Option<&str>,
) -> Result<Id> {
    ensure!(!text.trim().is_empty(), "内容不能为空");
    ensure!(
        !text.chars().any(|ch| ch.is_control() && ch != '\n'),
        "消息包含控制字符"
    );
    let child = match to {
        "parent" => None,
        _ => Some(to.parse::<Id>().context("请指定 parent 或直属子目标编号")?),
    };
    let target = store.write(|db, goals| {
        crate::store::once(db, actor, operation_id, &("send", from, to, text), || {
            let mut sources = goals.iter().filter(|(id, source)| {
                source.running_allowed()
                    && source.session.is_some()
                    && from.is_none_or(|chosen| chosen == **id)
                    && actor.authorize(&source.owner, Some(source)).is_ok()
                    && match child {
                        Some(dest) => goals.get(&dest).is_some_and(|goal| goal.parent == **id),
                        None => source.parent != 0,
                    }
            });
            let (&id, source) = sources
                .next()
                .context("仅可从已认领目标联系直属上级或下级")?;
            ensure!(sources.next().is_none(), "请用 --from 指定来源目标编号");
            let target = child.unwrap_or(source.parent);
            let recipient = goal(goals, target)?;
            recipient.ensure_open()?;
            let message = format!("[G{id} · {} → G{target}] {text}", source.owner);
            crate::store::enqueue(db, target, Some(&message), None)?;
            Ok(target)
        })
    })?;
    kick(store, target);
    Ok(target)
}

pub fn notify(
    store: &mut Store,
    actor: &Actor,
    target: Id,
    operation_id: Option<&str>,
) -> Result<()> {
    store.write(|db, goals| {
        crate::store::once(db, actor, operation_id, &("notify", target), || {
            let recipient = goal(goals, target)?;
            actor.manage(goals, recipient)?;
            recipient.ensure_open()?;
            crate::store::enqueue(db, target, None, None)
        })
    })?;
    kick(store, target);
    Ok(())
}

pub fn kick(store: &mut Store, target: Id) {
    if let Err(error) = spawn(store, target) {
        eprintln!("消息已暂存，启动投递失败：{error}");
    }
}

fn spawn(store: &mut Store, target: Id) -> Result<()> {
    let g = store.goal(target)?;
    if !g.running_allowed() || !store.pending_messages(target)? {
        return Ok(());
    }
    let Some(binding) = &g.binding else {
        return Ok(());
    };
    let core = &binding.core;
    let path = store.path()?;
    // Avoid spawning a contender on every enqueue. The winner rechecks the
    // queue after unlocking, closing the race with a concurrent last enqueue.
    let Some(lock) = dispatcher::try_lock(path, core)? else {
        return Ok(());
    };
    drop(lock);
    let mut command = Command::new(env::current_exe()?);
    command
        .args(store.scope()?.args(Path::new(path))?)
        .args(["dispatcher", core])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut child = platform::background(&mut command)?;
    thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

fn deliver(store: &mut Store, target: Id, binding: &Binding) -> Result<bool> {
    // Use the original per-goal lock during upgrades, alongside the Core lock.
    let lock = store.operation_lock(&format!("G{target}"))?;
    lock.try_lock()?;
    let mut rpc = Rpc::connect(false)?;
    let policy = crate::host::delivery(&binding.host);
    let info = rpc.observe(binding)?;
    if info.state != State::Live
        || (policy.requires_idle() && info.status != Some(AgentState::Idle))
    {
        return Ok(false);
    }
    // Never hold this guard while waiting for idle. A pause can interrupt that wait.
    let guard = store.operation_lock(&format!("G{target}.send"))?;
    guard.lock_shared()?;
    let Some(batch) = store.batch(target, binding)? else {
        return Ok(false);
    };
    if batch.last == 0 {
        return Ok(false);
    }
    let mut lines = batch.lines;
    if batch.resume {
        lines.insert(0, format!("G{target} 已恢复。先核对当前目标、现场修改、下级状态和暂停期间的反馈，再继续有效工作。"));
    }
    if batch.remind {
        lines.push(format!("请查看 G{target} 的工作记录，处理反馈和直属送审。"));
    }
    if !lines.is_empty() {
        rpc.send_input(binding, policy.render(&lines), policy.requires_idle())?;
    }
    store.delivered(target, batch.last)?;
    Ok(true)
}
