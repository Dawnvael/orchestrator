use crate::{rpc::Rpc, store::Store, work::*};
use anyhow::{Context, Result, ensure};
use serde_json::json;
use std::{
    env,
    fs::File,
    os::unix::process::CommandExt,
    path::Path,
    process::{Command, Stdio},
    thread,
    time::Duration,
};

pub fn send(
    store: &mut Store,
    actor: &Actor,
    from: Option<Id>,
    to: &str,
    text: &str,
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
        let mut sources = goals.iter().filter(|(id, source)| {
            !source.done()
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
        ensure!(!goal(goals, target)?.done(), "目标已完成");
        let message = format!("[G{id} · {} → G{target}] {text}", source.owner);
        crate::store::enqueue(db, target, Some(&message), None)?;
        Ok(target)
    })?;
    kick(store, target);
    Ok(target)
}

pub fn notify(store: &mut Store, actor: &Actor, target: Id) -> Result<()> {
    store.write(|db, goals| {
        let recipient = goal(goals, target)?;
        actor.manage(goals, recipient)?;
        ensure!(!recipient.done(), "目标已完成");
        crate::store::enqueue(db, target, None, None)?;
        Ok(())
    })?;
    println!("G{target} 提醒已保存");
    kick(store, target);
    Ok(())
}

pub fn kick(store: &mut Store, target: Id) {
    if let Err(error) = spawn(store, target) {
        eprintln!("消息已暂存，启动投递失败：{error}");
    }
}

fn spawn(store: &mut Store, target: Id) -> Result<()> {
    if !store.pending_messages(target)? || store.goal(target)?.binding.is_none() {
        return Ok(());
    }
    let path = store.path()?;
    let mut child = Command::new(env::current_exe()?)
        .args(store.scope()?.args(Path::new(path))?)
        .args(["deliver", &target.to_string()])
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

pub fn run(store: &mut Store, target: Id) -> Result<()> {
    let path = store.path()?.to_owned();
    let lock = File::options()
        .create(true)
        .append(true)
        .open(format!("{path}.P{}.G{target}.lock", store.scope()?.id))?;
    if let Err(error) = lock.try_lock() {
        return match error {
            std::fs::TryLockError::WouldBlock => Ok(()),
            std::fs::TryLockError::Error(error) => Err(error.into()),
        };
    }
    let mut delay = 1;
    while Path::new(&path).exists() {
        let recipient = store.goal(target)?;
        if recipient.done() {
            store.finish_notifications(target)?;
            return Ok(());
        }
        let Some(binding) = &recipient.binding else {
            return Ok(());
        };
        if !store.pending_messages(target)? {
            drop(lock);
            kick(store, target);
            return Ok(());
        }
        match deliver(store, target, binding) {
            Ok(true) => delay = 1,
            Ok(false) => {
                drop(lock);
                if store.goal(target)?.binding != recipient.binding {
                    kick(store, target);
                }
                return Ok(());
            }
            Err(_) => {
                thread::sleep(Duration::from_secs(delay));
                delay = (delay * 2).min(8);
            }
        }
    }
    Ok(())
}

fn deliver(store: &mut Store, target: Id, binding: &Binding) -> Result<bool> {
    let mut rpc = Rpc::connect(false)?;
    if rpc.core != binding.core {
        return Ok(false);
    }
    let info = rpc.inspect(binding)?;
    if info["state"] != "live" {
        return Ok(false);
    }
    let policy = crate::host::delivery(&binding.host);
    if policy.requires_idle() && crate::herdr::status(&info) != Some("idle") {
        let (mut stream, _) = Rpc::connect(false)?.subscribe()?;
        let current = rpc.inspect(binding)?;
        if current["state"] == "live" && crate::herdr::status(&current) != Some("idle") {
            loop {
                let event = stream.next()?;
                if event.is_null() || event["terminal"] == binding.address {
                    break;
                }
            }
        }
        return Ok(true);
    }
    let Some(batch) = store.batch(target, binding)? else {
        return Ok(true);
    };
    let mut lines = batch.lines;
    if batch.remind {
        lines.push(format!("请查看 G{target} 的工作记录，处理反馈和直属送审。"));
    }
    if !lines.is_empty() {
        let mut params = json!({"terminal":binding.address,"text":policy.render(&lines)});
        if policy.requires_idle() {
            params["if"] = json!("idle");
        }
        rpc.call("terminal.send", params)?;
    }
    store.delivered(target, batch.last)?;
    Ok(true)
}
