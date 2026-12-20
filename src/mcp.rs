mod packs;
mod session;
use crate::{
    control, delivery,
    pack::service::Index,
    query::View,
    runtime,
    store::Store,
    work::{Actor, Change, Fact, Id, Receipt, control::Control},
    workflow,
    workflow::record,
};
use anyhow::{Context, Result, ensure};
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::{
    ServerHandler, ServiceExt,
    handler::server::wrapper::Parameters,
    model::{CallToolResult, ContentBlock},
    schemars, tool, tool_handler, tool_router,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::{
    OnceLock,
    atomic::{AtomicI64, Ordering},
};
use std::{path::PathBuf, sync::Mutex};

struct Server {
    routes: ToolRouter<Self>,
    interactive: bool,
    participant: OnceLock<Actor>,
    active: AtomicI64,
    store: Mutex<Store>,
    index: Mutex<Index>,
    actor: Option<Actor>,
    target: Option<Id>,
}

#[derive(Deserialize, schemars::JsonSchema, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Role,
    Playbook,
    Policy,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Self::Role => "role",
            Self::Playbook => "playbook",
            Self::Policy => "policy",
        }
    }
}

impl Server {
    fn actor(&self) -> Result<&Actor> {
        self.actor
            .as_ref()
            .context("请通过 ORCH_ACTOR 或 orch --as 指定当前身份")
    }

    fn target(&self, requested: Option<Id>) -> Result<Id> {
        requested
            .or(self.default_target())
            .context("请指定目标编号 target")
    }

    fn query(&self, operation: impl FnOnce(&mut Store) -> Result<Value>) -> CallToolResult {
        self.with_store(|store| {
            ensure!(
                !store.scope()?.user(),
                "当前项目未登记，请先调用 register_project 或 create_goal"
            );
            operation(store)
        })
    }

    fn with_store(&self, operation: impl FnOnce(&mut Store) -> Result<Value>) -> CallToolResult {
        match self
            .store
            .lock()
            .map_err(|_| anyhow::anyhow!("工作库不可用"))
            .and_then(|mut store| {
                self.verify(&store)?;
                operation(&mut store)
            }) {
            Ok(value) => CallToolResult::structured(value),
            Err(error) => failure(error),
        }
    }

    fn control(&self, target: Id, action: Control) -> CallToolResult {
        self.query(|store| {
            let report = control::apply(store, self.actor()?, target, action)?;
            Ok(serde_json::to_value(report)?)
        })
    }

    fn resource(
        &self,
        operation: impl FnOnce(&mut Index, crate::pack::CatalogReader<'_>) -> Result<String>,
    ) -> CallToolResult {
        let result = (|| {
            let store = self
                .store
                .lock()
                .map_err(|_| anyhow::anyhow!("工作库不可用"))?;
            self.verify(&store)?;
            let mut index = self
                .index
                .lock()
                .map_err(|_| anyhow::anyhow!("索引不可用"))?;
            operation(&mut index, store.catalog())
        })();
        match result {
            Ok(text) => CallToolResult::success(vec![ContentBlock::text(text)]),
            Err(error) => failure(error),
        }
    }

    fn participate(
        &self,
        requested: Option<Id>,
        session: String,
        role: Option<String>,
        resume: bool,
    ) -> CallToolResult {
        self.query(|store| {
            let id = self.target(requested)?;
            let actor = self.participant_for(store, id)?;
            let context = store.context()?;
            let response = if let Some(address) = &actor.address {
                runtime::bind(store, &actor, id, address, role, Some(resume))?;
                delivery::kick(store, id);
                json!({"target":id,"terminal":address,"context":context})
            } else {
                let fact = workflow::participation(store, session, role, resume)?;
                let receipt = record(
                    store,
                    &actor,
                    Change {
                        target: id,
                        fact,
                        notify: true,
                    },
                )?;
                json!({"target":id,"event":receipt.event,"action":receipt.action,"context":context})
            };
            self.enroll(actor, id);
            Ok(response)
        })
    }

    fn create(&self, args: NewGoal, claim: Option<(String, Option<String>)>) -> CallToolResult {
        self.with_store(|store| {
            let user = self.user()?;
            ensure!(args.owner != "user", "user 保留给用户");
            if let Some((session, _)) = &claim {
                ensure!(
                    self.interactive && !session.trim().is_empty(),
                    "需要交互会话说明"
                );
                ensure!(
                    std::env::var_os("HC_TERMINAL_ID").is_none(),
                    "hc 终端请分步创建和认领"
                );
                ensure!(
                    self.participant.get().is_none_or(|a| a.name == args.owner),
                    "会话已绑定其他承担者"
                );
            }
            let root = Fact::New {
                owner: args.owner.clone(),
                title: args.title,
                slug: args.slug,
                check: args.check,
            };
            root.validate_content()?;
            if store.scope()?.user() {
                crate::project::bind_project(store, None)?;
            }
            let context = store.context()?;
            if let Some((session, role)) = claim {
                let owner = Actor {
                    name: args.owner,
                    ticket: None,
                    address: None,
                };
                let fact = workflow::participation(store, session, role, false)?;
                let (created, claimed) = store.create_and_claim(user, &owner, root, fact)?;
                self.enroll(owner, created.target);
                return Ok(json!({
                    "target": created.target, "event": created.event,
                    "claim_event": claimed.event, "claimed": true, "context": context
                }));
            }
            let receipt = record(
                store,
                user,
                Change {
                    target: 0,
                    fact: root,
                    notify: true,
                },
            )?;
            Ok(json!({
                "target": receipt.target, "event": receipt.event,
                "action": receipt.action, "context": context
            }))
        })
    }

    fn change(
        &self,
        requested: Option<Id>,
        make: impl FnOnce(&Store) -> Result<Fact>,
    ) -> CallToolResult {
        self.query(|store| {
            let id = self.target(requested)?;
            let fact = make(store)?;
            let actor = self.for_change(store, id, &fact)?;
            let Receipt {
                target,
                event,
                action,
                ..
            } = record(
                store,
                actor,
                Change {
                    target: id,
                    fact,
                    notify: true,
                },
            )?;
            Ok(json!({"target":target,"event":event,"action":action}))
        })
    }
}

fn failure(error: anyhow::Error) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(format!("{error:#}"))])
}

#[tool_handler(
    router = self.routes,
    name = "orch",
    instructions = "先用 get_session 核对项目、身份和权限，再用 get_context 查询规则。普通交互会话仅按用户明确决定代办用户操作，认领后以 Owner 身份交付。按需比较角色和工作方法。list_resources 发现候选，inspect_resources 批量比较，read_resource 阅读正文或章节。托管会话可省略自己的 target。用 get_runtime 观察自己和直属下级的运行状态。由负责人推进目标、复查直属交付并向上级送审。"
)]
impl ServerHandler for Server {}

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
        routes,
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

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct List {
    kind: Kind,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Inspect {
    kind: Kind,
    ids: Vec<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Read {
    kind: Kind,
    id: String,
    section: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Target {
    target: Option<Id>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Pause {
    target: Id,
    reason: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Close {
    target: Id,
    reason: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Continue {
    target: Id,
    #[serde(default)]
    owner_only: bool,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Replace {
    target: Id,
    owner: String,
    title: String,
    check: String,
    reason: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct NewGoal {
    owner: String,
    title: String,
    slug: Option<String>,
    check: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct StartGoal {
    goal: NewGoal,
    session: String,
    role: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Claim {
    target: Option<Id>,
    session: String,
    role: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Resume {
    target: Option<Id>,
    session: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Delegate {
    target: Option<Id>,
    owner: String,
    title: String,
    slug: Option<String>,
    check: String,
    why: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Launch {
    target: Id,
    host: Option<String>,
    profile: Option<String>,
    role: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Use {
    target: Option<Id>,
    id: String,
    reason: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Plan {
    target: Option<Id>,
    text: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Message {
    from: Option<Id>,
    to: String,
    text: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Submit {
    target: Option<Id>,
    result: String,
    evidence: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Review {
    target: Id,
    request: Id,
    reason: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Reply {
    target: Option<Id>,
    feedback: Id,
    text: String,
}

#[tool_router]
impl Server {
    #[tool(
        description = "列出已启用包中的角色、方法或规则候选，每项只含 ID 和适用场景。",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    fn list_resources(&self, Parameters(args): Parameters<List>) -> CallToolResult {
        self.resource(|index, db| {
            let items = index.list(db, args.kind.name())?;
            if items.is_empty() {
                return Ok("暂无可用资源".into());
            }
            Ok(items
                .into_iter()
                .map(|item| {
                    let summary = if item.description.is_empty() {
                        item.title
                    } else {
                        item.description
                    };
                    format!("- {} · {} · {summary}", item.id, item.source)
                })
                .collect::<Vec<_>>()
                .join("\n"))
        })
    }

    #[tool(
        description = "按 ID 顺序批量比较候选的章节目录和摘要。",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    fn inspect_resources(&self, Parameters(args): Parameters<Inspect>) -> CallToolResult {
        self.resource(|index, db| index.inspect(db, args.kind.name(), &args.ids))
    }

    #[tool(
        description = "读取包名/资源名的 Markdown。section 可选标题或从 1 开始的编号字符串。",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    fn read_resource(&self, Parameters(args): Parameters<Read>) -> CallToolResult {
        self.resource(|index, db| {
            index.markdown(db, args.kind.name(), &args.id, args.section.as_deref())
        })
    }

    #[tool(
        description = "读取项目当前的 Policy 和 Lint 配置快照。已运行会话的实际保护范围取决于启动方式和启动时的配置。",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    fn get_context(&self) -> CallToolResult {
        self.with_store(|store| Ok(serde_json::to_value(store.context()?)?))
    }

    #[tool(
        description = "按需查看目标和直属下级的实时终端、父终端及 Agent 报告。done 只代表当前轮次结束，验收看工作状态。",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    fn get_runtime(&self, Parameters(args): Parameters<Target>) -> CallToolResult {
        self.query(|store| {
            let view = View::load(store, self.actor.as_ref())?;
            let target = self.target(args.target)?;
            let entries = view.runtime(target)?;
            Ok(json!({"target":target,"goals":entries}))
        })
    }

    #[tool(
        description = "查看目标树、当前身份和托管目标编号。",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    fn get_tree(&self) -> CallToolResult {
        self.with_store(|store| {
            let view = View::load(store, self.actor.as_ref())?;
            let items = view
                .goals
                .iter()
                .map(|(id, goal)| {
                    json!({
                        "id": id, "parent": goal.parent, "title": goal.title,
                        "owner": goal.owner, "status": goal.status(),
                        "paused_by": goal.paused_by, "closed": goal.closed,
                        "replacement": goal.replacement, "predecessor": goal.predecessor,
                        "pending_feedback_count": view.pending_feedback_count(*id)
                    })
                })
                .collect::<Vec<_>>();
            Ok(json!({
                "actor": self.participant.get().or(self.actor.as_ref().filter(|_|!self.interactive)).map(|actor| &actor.name),
                "target": self.default_target(), "goals": items
            }))
        })
    }

    #[tool(
        description = "读取目标、交付、反馈、消息及直属下级进展。",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    fn get_goal(&self, Parameters(args): Parameters<Target>) -> CallToolResult {
        self.query(|store| {
            let id = self.target(args.target)?;
            let view = View::load(store, self.actor.as_ref())?;
            let current = view.get(id)?;
            let children = view
                .goals
                .iter()
                .filter(|(_, child)| child.parent == id)
                .map(|(number, child)| {
                    json!({
                        "id": number, "title": child.title,
                        "status": child.status(), "request": child.request(),
                        "pending_feedback_count": view.pending_feedback_count(*number)
                    })
                })
                .collect::<Vec<_>>();
            let messages = if view.full(id) {
                store.messages(id)?
            } else {
                vec![]
            };
            Ok(json!({
                "id": id, "parent": current.parent, "owner": current.owner,
                "title": current.title,"slug":current.slug, "check": current.check, "why": current.why,
                "status": current.status(), "plan": current.plan, "feedback": current.pending,
                "paused_by": current.paused_by, "closed": current.closed,
                "replacement": current.replacement, "predecessor": current.predecessor,
                "pending_feedback_count": view.pending_feedback_count(id),
                "result": current.result, "evidence": current.evidence, "request": current.request(),
                "children": children, "messages": messages,
                "role": current.role_snapshot.as_ref().map(|role| &role.reference),
                "playbooks": current.methods().map(|m| &m.path).collect::<Vec<_>>(),
                "playbook": current.method.as_ref().map(|method| &method.path)
            }))
        })
    }

    #[tool(
        description = "查看历史、退回依据与验收结论。",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    fn get_history(&self, Parameters(args): Parameters<Target>) -> CallToolResult {
        self.query(|store| {
            let id = self.target(args.target)?;
            View::load(store, self.actor.as_ref())?.private(id)?;
            Ok(json!({"target":id,"history":store.history(id)?}))
        })
    }

    #[tool(
        description = "读取目标实际选用的角色和方法快照，适合中断后恢复。",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    fn get_goal_resources(&self, Parameters(args): Parameters<Target>) -> CallToolResult {
        self.query(|store| {
            let view = View::load(store,self.actor.as_ref())?;
            let current = view.private(self.target(args.target)?)?;
            Ok(json!({"role":current.role_snapshot,"playbook":current.method,"playbooks":current.methods().collect::<Vec<_>>()}))
        })
    }

    #[tool(
        description = "按用户明确决定创建根目标。首次使用前核实 get_session 的工作目录，成功后返回项目规则。"
    )]
    fn create_goal(&self, Parameters(args): Parameters<NewGoal>) -> CallToolResult {
        self.create(args, None)
    }

    #[tool(
        description = "交互会话按用户决定一次创建并认领根目标。需要自动关联 hc 终端时分步使用 create_goal 和 claim_goal。"
    )]
    fn start_goal(&self, Parameters(args): Parameters<StartGoal>) -> CallToolResult {
        self.create(args.goal, Some((args.session, args.role)))
    }

    #[tool(description = "用户暂停目标及未结束的下级，返回终端打断结果。")]
    fn pause_goal(&self, Parameters(args): Parameters<Pause>) -> CallToolResult {
        self.control(
            args.target,
            Control::Pause {
                reason: args.reason,
            },
        )
    }

    #[tool(description = "用户解除指定来源的暂停。owner_only 只恢复负责人，分支单独继续。")]
    fn continue_goal(&self, Parameters(args): Parameters<Continue>) -> CallToolResult {
        self.control(
            args.target,
            Control::Continue {
                owner_only: args.owner_only,
            },
        )
    }

    #[tool(description = "用户取消目标及未结束的下级，必须给出原因。")]
    fn close_goal(&self, Parameters(args): Parameters<Close>) -> CallToolResult {
        self.control(
            args.target,
            Control::Close {
                reason: args.reason,
            },
        )
    }

    #[tool(description = "用户确认后关闭旧根目标，创建承接目标并返回编号。")]
    fn replace_goal(&self, Parameters(args): Parameters<Replace>) -> CallToolResult {
        self.control(
            args.target,
            Control::Replace {
                owner: args.owner,
                title: args.title,
                check: args.check,
                reason: args.reason,
            },
        )
    }

    #[tool(
        description = "认领已分配的目标，可选择包名/角色名。",
        annotations(read_only_hint = false, open_world_hint = false)
    )]
    fn claim_goal(&self, Parameters(args): Parameters<Claim>) -> CallToolResult {
        self.participate(args.target, args.session, args.role, false)
    }

    #[tool(
        description = "同一承担者在新手动会话恢复目标。托管会话由 launch_agent 恢复。",
        annotations(read_only_hint = false, open_world_hint = false)
    )]
    fn resume(&self, Parameters(args): Parameters<Resume>) -> CallToolResult {
        self.participate(args.target, args.session, None, true)
    }

    #[tool(
        description = "委托独立子目标，返回子目标编号。",
        annotations(read_only_hint = false, open_world_hint = false)
    )]
    fn delegate(&self, Parameters(args): Parameters<Delegate>) -> CallToolResult {
        self.change(args.target, |_| {
            Ok(Fact::Delegate {
                parent: self.target(args.target)?,
                owner: args.owner,
                title: args.title,
                slug: args.slug,
                check: args.check,
                why: args.why,
            })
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
            let view = View::load(store, self.actor.as_ref())?;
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
            let address = runtime::launch(
                store,
                &path,
                self.actor()?,
                args.target,
                args.host,
                args.role,
                args.profile,
            )?;
            Ok(json!({"target":args.target,"terminal":address}))
        })
    }

    #[tool(
        description = "为当前目标选用工作方法，记录理由及原文快照。",
        annotations(read_only_hint = false, open_world_hint = false)
    )]
    fn use_playbook(&self, Parameters(args): Parameters<Use>) -> CallToolResult {
        self.change(args.target, |store| {
            Ok(Fact::Select(workflow::selected_method(
                store,
                &args.id,
                args.reason,
            )?))
        })
    }

    #[tool(
        description = "按选用时的 ID 停用本目标的方法，保留历史。",
        annotations(read_only_hint = false, open_world_hint = false)
    )]
    fn stop_playbook(&self, Parameters(args): Parameters<Use>) -> CallToolResult {
        self.change(args.target, |_| {
            Ok(Fact::Stop {
                path: args.id,
                reason: args.reason,
            })
        })
    }

    #[tool(
        description = "记录当前目标的方案。",
        annotations(read_only_hint = false, open_world_hint = false)
    )]
    fn update_plan(&self, Parameters(args): Parameters<Plan>) -> CallToolResult {
        self.change(args.target, |_| Ok(Fact::Plan { text: args.text }))
    }

    #[tool(
        description = "向 parent 或直属子目标编号字符串发送消息，等待接收方空闲。",
        annotations(read_only_hint = false, open_world_hint = false)
    )]
    fn send_message(&self, Parameters(args): Parameters<Message>) -> CallToolResult {
        self.query(|store| {
            let target = delivery::send(
                store,
                self.owner()?,
                args.from.or(self.default_target()),
                &args.to,
                &args.text,
            )?;
            Ok(json!({"target":target,"saved":true}))
        })
    }

    #[tool(
        description = "提交交付结果和证据，提醒直属上级验收。",
        annotations(read_only_hint = false, open_world_hint = false)
    )]
    fn submit(&self, Parameters(args): Parameters<Submit>) -> CallToolResult {
        self.change(args.target, |_| {
            Ok(Fact::Submit {
                result: args.result,
                evidence: args.evidence,
            })
        })
    }

    #[tool(
        description = "独立复查后通过指定请求。通过会关闭待答反馈，复查时用 get_goal 核对 pending_feedback_count。根目标由用户验收。",
        annotations(read_only_hint = false, open_world_hint = false)
    )]
    fn accept(&self, Parameters(args): Parameters<Review>) -> CallToolResult {
        self.change(Some(args.target), |_| {
            Ok(Fact::Accept {
                request: args.request,
                reason: args.reason,
            })
        })
    }

    #[tool(
        description = "退回指定请求并提醒负责人补充工作。",
        annotations(read_only_hint = false, open_world_hint = false)
    )]
    fn reject(&self, Parameters(args): Parameters<Review>) -> CallToolResult {
        self.change(Some(args.target), |_| {
            Ok(Fact::Reject {
                request: args.request,
                reason: args.reason,
            })
        })
    }

    #[tool(
        description = "用户向目标反馈并提醒负责人。",
        annotations(read_only_hint = false, open_world_hint = false)
    )]
    fn feedback(&self, Parameters(args): Parameters<Plan>) -> CallToolResult {
        self.change(args.target, |_| Ok(Fact::Feedback { text: args.text }))
    }

    #[tool(
        description = "负责人答复指定编号的用户反馈。",
        annotations(read_only_hint = false, open_world_hint = false)
    )]
    fn reply(&self, Parameters(args): Parameters<Reply>) -> CallToolResult {
        self.change(args.target, |_| {
            Ok(Fact::Reply {
                feedback: args.feedback,
                text: args.text,
            })
        })
    }
}
