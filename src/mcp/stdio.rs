use super::*;

pub fn run(
    mut store: Store,
    mut actor: Option<Actor>,
    interactive: bool,
    managed: bool,
) -> Result<()> {
    let has_ticket = std::env::var_os("ORCH_TICKET").is_some();
    ensure!(
        !(managed || std::env::var_os("ORCH_MANAGED").is_some()) || has_ticket,
        "托管会话缺少凭据"
    );
    if has_ticket {
        std::env::var("ORCH_TICKET").context("托管凭据无效")?;
    }

    let mut target = std::env::var("ORCH_TARGET")
        .ok()
        .map(|value| value.parse::<Id>())
        .transpose()?;
    if let Ok(ticket) = std::env::var("ORCH_TICKET") {
        let goals = store.snapshot()?;
        let (&id, current) = goals
            .iter()
            .find(|(_, goal)| {
                goal.binding
                    .as_ref()
                    .and_then(|binding| binding.ticket.as_ref())
                    == Some(&ticket)
            })
            .context("托管会话已失效")?;
        ensure!(target.is_none_or(|given| given == id), "托管目标不匹配");
        ensure!(
            actor
                .as_ref()
                .is_none_or(|given| given.name == current.owner),
            "托管身份不匹配"
        );
        if let Ok(address) = std::env::var("HC_TERMINAL_ID") {
            ensure!(
                current
                    .binding
                    .as_ref()
                    .is_some_and(|binding| binding.address == address),
                "托管终端不匹配"
            );
        }
        target = Some(id);
        actor = Some(Actor {
            name: current.owner.clone(),
            ticket: Some(ticket),
            address: std::env::var("HC_TERMINAL_ID").ok(),
        });
    }
    let interactive = interactive && actor.is_none() && !has_ticket;
    if interactive {
        ensure!(
            target.is_none() && std::env::var_os("ORCH_RUN").is_none(),
            "缺少受托身份，不能进入用户会话"
        );
        actor = Some(Actor {
            name: "user".into(),
            ticket: None,
            address: None,
        });
    }
    let routes = Server::routes_for(actor.as_ref(), interactive);
    let server = Server {
        routes: ToolCatalog(routes).into(),
        cwd: Some(std::env::current_dir()?),
        terminal: std::env::var("HC_TERMINAL_ID").ok(),
        interactive,
        participant: OnceLock::new(),
        active: AtomicI64::new(0),
        store: Mutex::new(store),
        index: Mutex::new(Index::default()),
        actor,
        target,
    };
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let running = server.serve(rmcp::transport::stdio()).await?;
            running.waiting().await?;
            Ok(())
        })
}
