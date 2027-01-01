//! Reserve in SQLite, cross the process boundary, then confirm by ticket.
use crate::{
    herdr,
    host::ModelOverrides,
    pack::{CatalogReader, Kind},
    store::{self, Launch, Store},
    work::*,
};
use anyhow::{Context, Result, bail, ensure};

use std::{env, path::Path, thread, time::Duration};

fn check(actor: &Actor, g: &Goal, goals: &Goals) -> Result<()> {
    actor.manage(goals, g)?;
    g.ensure_running()?;
    if g.session.is_some() && g.binding.is_none() {
        ensure!(
            actor.name == "user" || actor.name == g.owner,
            "手动会话请由用户或本人重新关联"
        );
    }
    Ok(())
}

pub fn bind(
    store: &mut Store,
    actor: &Actor,
    id: Id,
    address: &str,
    role: Option<String>,
    expected_resume: Option<bool>,
) -> Result<()> {
    let before = store.snapshot()?;
    let g = goal(&before, id)?;
    actor.authorize(&g.owner, Some(g))?;
    g.ensure_running()?;
    ensure!(
        expected_resume.is_none_or(|resume| g.session.is_some() == resume),
        "目标认领状态已变化"
    );
    ensure!(actor.ticket.is_none(), "托管会话不能自行改绑");
    let mut rpc = herdr::rpc::Rpc::connect(true)?;
    rpc.available(g)?;
    let info = rpc.local_terminal(address)?;
    let mut binding = herdr::binding(&info, &rpc.core, None)?;
    binding.role = g.binding.as_ref().and_then(|b| b.role.clone());
    store.write(|db, goals| {
        let current = goal(goals, id)?;
        check(actor, current, goals)?;
        ensure!(
            current.binding == g.binding
                && current.session == g.session
                && store::pending(db, id)?.is_none(),
            "绑定已变化"
        );
        for other in goals
            .values()
            .filter(|other| !other.done() && !other.closed && other.owner != g.owner)
        {
            if let Some(b) = &other.binding {
                ensure!(b.identity() != binding.identity(), "终端已关联其他承担者");
            }
        }
        if let Some(space) = herdr::layout_label(&info, "herdr.space") {
            store::placement(
                db,
                &g.owner,
                Some(space),
                herdr::layout_label(&info, "herdr.tab"),
            )?;
        }
        let snapshot = if let Some(role) = role {
            ensure!(current.session.is_none(), "恢复需沿用原角色");
            let snapshot = CatalogReader::new(db).resolve(Kind::Role.reference(&role))?;
            binding.role = Some(role);
            Some(snapshot)
        } else {
            None
        };
        let cwd = info["foreground"]["cwd"]
            .as_str()
            .or_else(|| info["cwd"].as_str());
        store::workspace::record_external(db, id, &binding.address, cwd)?;
        crate::workflow::bind_session(db, id, current, actor, binding, snapshot)?;
        Ok(())
    })
}

pub fn launch(
    store: &mut Store,
    actor: &Actor,
    id: Id,
    host: Option<String>,
    role: Option<String>,
    profile: Option<String>,
    model_overrides: ModelOverrides,
) -> Result<String> {
    ensure!(
        role.as_deref().is_none_or(|name| !name.trim().is_empty()),
        "角色不能为空"
    );
    start(
        store,
        actor,
        id,
        Start::Requested {
            host,
            role,
            profile,
            model_overrides,
        },
    )
}

enum Start<'a> {
    Requested {
        host: Option<String>,
        role: Option<String>,
        profile: Option<String>,
        model_overrides: ModelOverrides,
    },
    Restart(&'a Binding),
}

pub fn restart(store: &mut Store, actor: &Actor, id: Id, binding: &Binding) -> Result<String> {
    start(store, actor, id, Start::Restart(binding))
}

// A recovery must never release a reservation while terminal.run is still in flight.
fn launch_lock(store: &Store, id: Id) -> Result<std::fs::File> {
    let file = store.operation_lock(&format!("G{id}.launch"))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(std::fs::TryLockError::WouldBlock) => Err(crate::fault::Fault::new(
            "LAUNCH_IN_PROGRESS",
            "其他会话正在核实或启动终端，请先检查现场",
        )
        .into()),
        Err(std::fs::TryLockError::Error(err)) => Err(err.into()),
    }
}

fn start(store: &mut Store, actor: &Actor, id: Id, start: Start<'_>) -> Result<String> {
    let before = store.snapshot()?;
    let g = goal(&before, id)?;
    check(actor, g, &before)?;
    let _guard = launch_lock(store, id)?;
    let (host, role, profile, model_overrides, prior) = match start {
        Start::Requested {
            host,
            role,
            profile,
            model_overrides,
        } => (host, role, profile, model_overrides, None),
        Start::Restart(binding) => {
            let ticket = binding.ticket.as_deref().context("托管终端已变化")?;
            ensure!(g.binding.as_ref() == Some(binding), "托管终端已变化");
            ensure!(g.request().is_none(), "已送审，等待复查");
            let run = store
                .workspaces(Some(id))?
                .into_iter()
                .flat_map(|workspace| workspace.runs)
                .find(|run| run.binding.as_ref() == Some(binding))
                .context("缺少原运行配置，请手动 launch")?;
            let overrides = store.prepared(ticket)?.model_overrides;
            (
                Some(run.host),
                None,
                run.profile,
                overrides,
                Some(run.config),
            )
        }
    };
    let scope = store.scope()?;
    let layers = crate::config::Layers::load(&scope)?;
    let (host, profile, config) =
        crate::host::Profile::resolve(layers, host, profile, &model_overrides)?;
    if let Some(prior) = &prior {
        ensure!(prior == &config, "运行配置已变化，请核对后手动 launch");
    }
    let adapter = crate::host::adapter(&host)?;
    let program = adapter.executable().with_context(|| {
        crate::fault::Fault::new("HOST_UNAVAILABLE", format!("无法启动宿主 {host}"))
    })?;
    let context = store.launch_context(adapter.id())?;
    let path = Path::new(store.path()?).canonicalize()?;

    if !adapter.builtin() {
        crate::lint::command(&context.resources.rules, program.as_ref())?;
    }
    let previous = g
        .role_snapshot
        .as_ref()
        .map(|r| r.reference.clone())
        .or_else(|| g.binding.as_ref().and_then(|b| b.role.clone()));
    if let (Some(old), Some(new)) = (&previous, &role) {
        ensure!(old == new, "恢复需沿用原角色")
    }
    let role = previous.or(role).unwrap_or_else(|| "工程师".into());
    let mut rpc = herdr::rpc::Rpc::connect(true)?;
    rpc.available(g)?;
    // The launcher's terminal may belong to the user or to a different goal.
    let parent_binding = before
        .get(&g.parent)
        .and_then(|parent| parent.binding.as_ref());
    let parent = match parent_binding {
        Some(binding) if binding.core == rpc.core && rpc.inspect(binding)?["state"] == "live" => {
            Some(binding.address.as_str())
        }
        _ => None,
    };
    let caller = actor
        .address
        .as_deref()
        .and_then(|address| rpc.local_terminal(address).ok());
    let inherited = caller
        .as_ref()
        .and_then(|info| herdr::layout_label(info, "herdr.space"));
    let (op, placement, publication) = store.write(|db, goals| {
        let current = goal(goals, id)?;
        check(actor, current, goals)?;
        if prior.is_some() {
            ensure!(current.request().is_none(), "已送审，等待复查");
        }
        ensure!(
            goals.get(&current.parent).and_then(|p| p.binding.as_ref()) == parent_binding,
            "上级终端绑定已变化，请重新启动"
        );
        ensure!(
            current.binding == g.binding && current.session == g.session,
            "会话已变化，请刷新"
        );
        ensure!(
            store::pending(db, id)?.is_none(),
            crate::fault::Fault::new("LAUNCH_PENDING", "启动待确认，请使用 recover 核对目标")
        );
        let snapshot = if let Some(snapshot) = &current.role_snapshot {
            Some(snapshot.clone())
        } else {
            CatalogReader::new(db).launch_role(&role)?
        };
        let mut op = store::reserve(db, id, rpc.core.clone(), host, role, &actor.name)?;
        if let Some(snapshot) = snapshot {
            store::pin_role(db, &mut op, snapshot)?;
        }
        let placement = store::placement(db, &current.owner, inherited, None)?;
        let (manifest, sequence, first) =
            store::workspace::allocate(db, id, current, &op, &context.project)?;
        let layout = manifest.layout(sequence, adapter.id());
        let (mut spec, rules) = context.resolve(id, current, &op, &layout, config)?;
        spec.http_port = scope.home.as_deref().and_then(crate::service::active_port);
        let plan = adapter.prepare(&spec, &layout)?;
        let run = crate::workspace::PreparedRun {
            layout,
            plan,
            rules,
            model_overrides,
        };
        store::workspace::save_run(
            db,
            manifest.id,
            sequence,
            &op,
            profile.as_deref(),
            &spec.profile,
            &run,
        )?;
        let publication = crate::workspace::Publication::create(&manifest, &run, first)?;
        Ok((op, placement, publication))
    })?;
    publication.commit();
    let binding = rpc
        .start(&op, id, (&scope, &path), &program, placement, parent)
        .with_context(|| {
            crate::fault::Fault::new(
                "LAUNCH_PENDING",
                format!("启动回执未确认，请先用 recover_launch 核对 G{id}（CLI 为 recover {id}）"),
            )
        })?;
    let address = binding.address.clone();
    confirm(store, id, &op, binding).context(crate::fault::Fault::new(
        "LAUNCH_PENDING",
        "终端已返回地址，绑定待确认，请核对现场",
    ))?;
    Ok(address)
}

fn confirm(store: &mut Store, id: Id, op: &Launch, binding: Binding) -> Result<()> {
    store.write(|db, goals| {
        let g = goal(goals, id)?;
        if g.binding.as_ref() == Some(&binding) {
            return Ok(());
        }
        ensure!(store::release(db, id, &op.ticket)?, "启动操作已失效");
        store::workspace::confirm(db, &op.ticket, (!g.done() && !g.closed).then_some(&binding))?;
        if g.done() || g.closed {
            return Ok(());
        }
        store::workspace::record_external(db, id, &binding.address, None)?;
        store::append(
            db,
            &op.actor,
            id,
            Fact::Launch {
                terminal: binding,
                role_snapshot: op.role_snapshot.clone(),
            },
        )?;
        Ok(())
    })?;
    Ok(())
}

pub fn recover(store: &mut Store, actor: &Actor, id: Id) -> Result<Option<(String, String)>> {
    let _guard = launch_lock(store, id)?;
    let op = store.write(|db, goals| {
        actor.manage(goals, goal(goals, id)?)?;
        store::pending(db, id)?.context(crate::fault::Fault::new(
            "NO_PENDING_LAUNCH",
            "没有待确认的启动操作，请用 get_goal 包含 runtime 核对现有绑定（CLI 为 live）",
        ))
    })?;
    let found = herdr::rpc::Rpc::connect(true)
        .and_then(|mut rpc| rpc.lookup(&op))
        .context(crate::fault::Fault::new(
            "LAUNCH_PENDING",
            "原启动仍待确认，请保留目标并核实现场",
        ))?;
    if let Some(binding) = found {
        let address = binding.address.clone();
        confirm(store, id, &op, binding)?;
        return Ok(Some((op.host, address)));
    }
    store.write(|db, _| {
        ensure!(store::release(db, id, &op.ticket)?, "启动已由其他会话处理");
        store::workspace::confirm(db, &op.ticket, None)?;
        Ok(())
    })?;
    Ok(None)
}

pub fn worker(
    store: &mut Store,
    path: &Path,
    id: Id,
    ticket: String,
    program: String,
) -> Result<()> {
    let address = env::var("HC_TERMINAL_ID")?;
    // hc can run the worker before returning the launch response to its caller.
    for _ in 0..100 {
        let pending = store.pending_launch(id)?;
        match pending {
            None => break,
            Some(op) if op.ticket == ticket => thread::sleep(Duration::from_millis(50)),
            _ => bail!("启动已失效"),
        }
    }
    // If the caller disappeared, reconcile using the label on this very terminal.
    if let Some(op) = store.pending_launch(id)? {
        ensure!(op.ticket == ticket, "启动凭据已失效");
        let mut rpc = herdr::rpc::Rpc::connect(false)?;
        let info = rpc.local_terminal(&address)?;
        let binding = herdr::binding(&info, &rpc.core, Some(&op))?;
        confirm(store, id, &op, binding)?;
    }
    let prepared = store.prepared(&ticket)?;
    crate::workspace::files::verify(&prepared)?;
    let current_rules = store.context()?;
    ensure!(
        serde_json::to_value(&current_rules)? == serde_json::to_value(&prepared.rules)?,
        "启动期间规则变化，请重新启动"
    );
    store.write(|db, goals| {
        let g = goal(goals, id)?;
        let b = g.binding.as_ref().context("绑定已失效")?;
        ensure!(
            !g.done() && b.ticket.as_ref() == Some(&ticket) && b.address == address,
            "终端不匹配"
        );
        let actor = Actor {
            name: g.owner.clone(),
            ticket: Some(ticket.clone()),
            address: Some(address.clone()),
        };
        crate::workflow::bind_session(db, id, g, &actor, b.clone(), None)?;
        Ok(())
    })?;
    crate::delivery::kick(store, id);
    let goals = store.snapshot()?;
    let g = goal(&goals, id)?;
    let b = g.binding.as_ref().context("缺少绑定")?;
    let actor = Actor {
        name: g.owner.clone(),
        ticket: Some(ticket.clone()),
        address: Some(address),
    };
    actor.authorize(&g.owner, Some(g))?;
    g.ensure_running()?;
    if crate::host::is_console(&b.host) {
        return crate::console(store, id, actor);
    }
    let mut cmd = if current_rules.lints.is_empty() {
        crate::platform::host_command(std::path::Path::new(&program))?
    } else {
        crate::lint::command(&current_rules, program.as_ref())?
    };
    let scope = store.scope()?;
    if scope.id > 0 {
        cmd.env("ORCH_PROJECT_ID", scope.id.to_string());
        cmd.env(
            "ORCH_MCP_TOKEN",
            format!("{}.{id}.{ticket}.{}", scope.id, b.address),
        );
    }
    crate::herdr::pool::close_idle();
    crate::platform::foreground(
        cmd.current_dir(crate::platform::external_path(&prepared.plan.cwd))
            .env("ORCH_MANAGED", "1")
            .env("ORCH_TICKET", ticket)
            .env("ORCH_ACTOR", &g.owner)
            .env("ORCH_TARGET", id.to_string())
            .env("ORCH_DB", path)
            .env(
                "ORCH_PROJECT",
                crate::platform::external_path(&prepared.layout.project),
            )
            .env(
                "ORCH_WORKSPACE",
                crate::platform::external_path(&prepared.layout.root),
            )
            .env(
                "ORCH_SCRATCH",
                crate::platform::external_path(&prepared.layout.scratch()),
            )
            .env(
                "ORCH_RUN",
                crate::platform::external_path(&prepared.layout.run),
            )
            .args(prepared.plan.args),
    )
}
