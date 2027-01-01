use super::*;
use crate::herdr;
#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Bind {
    /// 本人要绑定的目标编号。
    target: Id,
    /// 当前 Herdr 实例中的现有终端地址，例如 t3。
    address: String,
    /// 首次认领时可选角色 ID，恢复时沿用原角色。
    role: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Notify {
    /// 接收提醒的目标编号。
    target: Option<Id>,
    /// 仅在用户明确要求代办提醒时设为 true。
    #[serde(default)]
    as_user: bool,
    /// 同一次提醒重试时复用。
    operation_id: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Launch {
    /// 仅用户明确要求代办时使用。Owner 启动直属下级时省略。
    #[serde(default)]
    as_user: bool,
    /// 要启动的目标编号。启动子 Agent 时传 delegate 返回的 target，勿传父目标。
    target: Id,
    /// 确认原托管终端已退出后按原配置恢复，省略所有启动配置参数。
    #[serde(default)]
    restart: bool,
    #[serde(flatten)]
    options: LaunchOptions,
}

#[derive(Default, Deserialize, serde::Serialize, schemars::JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct LaunchOptions {
    /// 宿主为 codex、claude 或练习用 console。缺少默认值时必须指定。
    host: Option<String>,
    /// 可选的本地运行配置名称。
    profile: Option<String>,
    /// 本次使用的宿主模型名。优先于 profile，均省略时使用宿主默认值。
    model: Option<String>,
    /// 本次推理强度，覆盖 profile 中的同名设置。Codex 支持 none、minimal、low、medium、high、xhigh，Claude Code 支持 low、medium、high、xhigh、max。
    reasoning_effort: Option<String>,
    /// 可选的角色名或角色引用，例如 basic/engineer。
    role: Option<String>,
}

impl LaunchOptions {
    pub(super) fn run(
        self,
        store: &mut Store,
        actor: &Actor,
        target: Id,
        restart: bool,
    ) -> Result<Value> {
        if restart {
            ensure!(
                self == Self::default(),
                "恢复原配置时请省略 host、profile、role、model 和 reasoning_effort"
            );
        }
        // A previous launch may have reached Herdr even when the caller lost its reply.
        if store.pending_launch(target)?.is_some() {
            return reconcile(store, actor, target);
        }
        let started = if restart {
            let goal = store.goal(target)?;
            let binding = goal.binding.as_ref().context("目标未绑定终端")?;
            runtime::restart(store, actor, target, binding)
        } else {
            runtime::launch(
                store,
                actor,
                target,
                self.host,
                self.role,
                self.profile,
                crate::host::ModelOverrides {
                    model: self.model,
                    reasoning_effort: self.reasoning_effort,
                },
            )
        };
        match started {
            Ok(address) => {
                let host = store.goal(target)?.binding.map(|b| b.host);
                Ok(json!({"status":"started","host":host,"terminal":address}))
            }
            Err(e)
                if e.downcast_ref::<Fault>()
                    .is_some_and(|f| f.code == "LAUNCH_PENDING") =>
            {
                reconcile(store, actor, target)
            }
            Err(e) => Err(e),
        }
    }
}

fn reconcile(store: &mut Store, actor: &Actor, target: Id) -> Result<Value> {
    let found = runtime::recover(store, actor, target)?;
    let (host, terminal) = found.context(Fault::new(
        "LAUNCH_ABSENT",
        "已核实原启动未建立终端，预留已释放，可按授权重新启动",
    ))?;
    Ok(json!({"status":"recovered","host":host,"terminal":terminal}))
}

pub(super) fn launch_receipt(target: Id, launch: Value, as_user: bool) -> Value {
    let mut arguments = json!({"target":target});
    if as_user {
        arguments["as_user"] = json!(true);
    }
    let check = next_action(
        "get_runtime",
        arguments,
        "按需核对宿主报告。终端在线只表示进程在运行。",
        false,
    );
    json!({"status":"success","target":target,"terminal":launch["terminal"],
        "launch":launch,"next_action":check,"next_actions":[check]})
}

#[tool_router(router = execution_tools, vis="pub(super)")]
impl Server {
    #[tool(
        description = "启动后、等待下级或排查停滞时，查看目标及直属下级的终端和宿主报告。live 表示终端在线，done 表示本轮结束，交付与验收看 get_goal。",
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
        description = "准备启动托管 Agent 时，检查本机已安装的 codex、claude 及其能力，供 launch_agent 选择 host。console 仅供人工练习。",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    fn list_hosts(&self) -> CallToolResult {
        self.with_store(|_| Ok(json!(crate::host::list())))
    }

    #[tool(
        description = "查找临时材料、核对工作目录或追溯重启前的运行配置时，读取有完整访问权的目标工作区和历次运行路径。",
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
        description = "获准后通过 herdr-core 启动托管 Agent。启动下级传 delegate 返回的子目标 target。可直接指定 host、model、reasoning_effort 和 role，模型与推理强度逐项覆盖可选的 profile。原终端退出后用 restart=true 沿用原配置。有待确认启动时只核实原操作。按返回的 next_actions 核对现场。",
        annotations(read_only_hint = false, open_world_hint = true)
    )]
    fn launch_agent(&self, Parameters(args): Parameters<Launch>) -> CallToolResult {
        self.query_at(Some(args.target), |store| {
            let launch = args.options.run(
                store,
                self.operator(args.as_user)?,
                args.target,
                args.restart,
            )?;
            Ok(launch_receipt(args.target, launch, args.as_user))
        })
    }

    #[tool(
        description = "启动回执丢失或出现 LAUNCH_PENDING 时，按启动标识核实终端。找到时补齐绑定，确认未启动时释放预留，再用 get_goal 判断下一步。"
    )]
    fn recover_launch(&self, Parameters(args): Parameters<Target>) -> CallToolResult {
        self.query_at(args.target,|store| {
            let target = self.target(args.target)?;
            let recovered = runtime::recover(store, self.operator(args.as_user)?, target)?;
            Ok(json!({"target":target,"recovered":recovered.is_some(),"terminal":recovered.map(|(_,address)|address)}))
        })
    }

    #[tool(
        description = "已有记录需要负责人关注时，排队提醒其在终端空闲后查看。需要传递新内容用 send_message，记录用户意见用 feedback。"
    )]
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

    #[tool(
        description = "经授权将已有 Herdr 终端关联到本人目标，用于首次认领或重新绑定外部现场。新建托管终端用 launch_agent。"
    )]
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
        description = "终端启动停滞、等待交互或宿主报告不足时，按需读取已绑定终端最近 50 行输出。仅限有完整访问权的目标。",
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
