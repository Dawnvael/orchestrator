use super::*;
use crate::herdr;
#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Bind {
    target: Id,
    address: String,
    role: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Notify {
    target: Option<Id>,
    #[serde(default)]
    as_user: bool,
    /// 同一次提醒重试时复用。
    operation_id: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Launch {
    #[serde(default)]
    as_user: bool,
    target: Id,
    /// 托管终端已退出时按原配置重新启动。
    #[serde(default)]
    restart: bool,
    host: Option<String>,
    profile: Option<String>,
    role: Option<String>,
}

#[tool_router(router = execution_tools, vis="pub(super)")]
impl Server {
    #[tool(
        description = "按需查看目标和直属下级的实时终端、父终端及 Agent 报告。done 只代表当前轮次结束，验收看工作状态。",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    fn get_runtime(&self, Parameters(args): Parameters<Target>) -> CallToolResult {
        self.query(|store| {
            let target = self.target(args.target)?;
            let view = View::for_target(store, self.reader(args.as_user)?, target, true)?;
            let entries = view.runtime(target)?;
            Ok(json!({"target":target,"goals":entries}))
        })
    }

    #[tool(
        description = "列出已注册的宿主、能力和本机安装状态。",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    fn list_hosts(&self) -> CallToolResult {
        self.with_store(|_| Ok(json!(crate::host::list())))
    }

    #[tool(
        description = "查询本人目标的托管工作区、临时目录和历次运行路径。",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    fn get_workspace(&self, Parameters(args): Parameters<Target>) -> CallToolResult {
        self.query(|store| {
            let id = self.target(args.target)?;
            let view = View::for_target(store, self.reader(args.as_user)?, id, false)?;
            view.private(id)?;
            crate::workspace::details(store, id)
        })
    }

    #[tool(
        description = "授权后启动或恢复独立的 Codex、Claude 或练习终端。",
        annotations(read_only_hint = false, open_world_hint = true)
    )]
    fn launch_agent(&self, Parameters(args): Parameters<Launch>) -> CallToolResult {
        self.query(|store| {
            let path = PathBuf::from(store.path()?);
            let address = if args.restart {
                ensure!(
                    args.host.is_none() && args.profile.is_none() && args.role.is_none(),
                    "恢复原配置时请省略 host、profile 和 role"
                );
                let goal = store.goal(args.target)?;
                let binding = goal.binding.as_ref().context("目标未绑定终端")?;
                runtime::restart(store, self.operator(args.as_user)?, args.target, binding)?
            } else {
                runtime::launch(
                    store,
                    &path,
                    self.operator(args.as_user)?,
                    args.target,
                    args.host,
                    args.role,
                    args.profile,
                )?
            };
            Ok(json!({"target":args.target,"terminal":address}))
        })
    }

    #[tool(description = "核实启动回执丢失的目标，恢复对应终端绑定，避免重复启动。")]
    fn recover_launch(&self, Parameters(args): Parameters<Target>) -> CallToolResult {
        self.query(|store| {
            let target = self.target(args.target)?;
            let recovered = runtime::recover(store, self.operator(args.as_user)?, target)?;
            Ok(json!({"target":target,"recovered":recovered.is_some(),"terminal":recovered.map(|(_,address)|address)}))
        })
    }

    #[tool(description = "提醒已有目标的负责人查看工作记录，等待终端空闲时投递。")]
    fn notify_agent(&self, Parameters(args): Parameters<Notify>) -> CallToolResult {
        self.query(|store| {
            let target = self.target(args.target)?;
            delivery::notify(
                store,
                self.operator(args.as_user)?,
                target,
                args.operation_id.as_deref(),
            )?;
            Ok(json!({"target":target,"saved":true}))
        })
    }

    #[tool(description = "经授权将本地现有终端绑定到本人目标。")]
    fn bind_terminal(&self, Parameters(args): Parameters<Bind>) -> CallToolResult {
        self.query(|store| {
            let actor = self.participant_for(store, args.target)?;
            runtime::bind(store, &actor, args.target, &args.address, args.role, None)?;
            self.enroll(actor, args.target);
            delivery::kick(store, args.target);
            Ok(json!({"target":args.target,"terminal":args.address}))
        })
    }

    #[tool(
        description = "仅按需读取有完整访问权的目标最近 50 行终端输出。",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    fn read_terminal(&self, Parameters(args): Parameters<Target>) -> CallToolResult {
        self.query(|store| {
            let target = self.target(args.target)?;
            let view = View::for_target(store, self.reader(args.as_user)?, target, false)?;
            let goal = view.private(target)?;
            let binding = goal.binding.as_ref().context("没有关联终端")?;
            Ok(json!({"target":target,"text":herdr::read_screen(binding)?}))
        })
    }
}
