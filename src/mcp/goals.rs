use super::*;

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Pause {
    /// 暂停范围的起点，包含此目标下尚未结束的分支。
    target: Id,
    /// 用户希望暂停的原因，供恢复时核对。
    reason: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Close {
    /// 用户决定取消的目标编号。
    target: Id,
    /// 撤销该项交付要求的依据。
    reason: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Continue {
    /// 要解除的暂停来源目标编号。
    target: Id,
    /// 仅恢复负责人时设为 true，默认一同解除该来源对下级的暂停。
    #[serde(default)]
    owner_only: bool,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Replace {
    /// 被取代的原根目标编号。
    target: Id,
    /// 新根目标的承担者。
    owner: String,
    /// 用户确认的新交付结果。
    title: String,
    /// 新目标的验收条件。
    check: String,
    /// 原交付要求为何被取代。
    reason: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct NewGoal {
    /// 同一次写入重试时复用，新的操作使用新编号。
    operation_id: Option<String>,
    /// 预定承担者名称，user 保留给用户。
    owner: String,
    /// 用户希望拿到的交付结果。
    title: String,
    /// 工作区短名称，默认从标题生成。
    slug: Option<String>,
    /// 用户如何检查成果，包含需要保留的行为。
    check: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct GoalInput {
    /// 当前会话将认领的承担者名称，user 保留给用户。
    owner: String,
    /// 用户希望拿到的交付结果。
    title: String,
    /// 工作区短名称，默认从标题生成。
    slug: Option<String>,
    /// 用户如何检查成果，包含需要保留的行为。
    check: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct StartGoal {
    /// 同一次写入重试时复用，新的操作使用新编号。
    operation_id: Option<String>,
    /// 用户确认的根目标、承担者与验收约定。
    goal: GoalInput,
    /// 用于日后辨认本次参与的会话说明。
    session: String,
    /// 可选角色 ID，例如 basic/engineer。
    role: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Claim {
    /// 分配给本人的待认领目标编号。
    target: Option<Id>,
    /// 用于日后辨认本次参与的会话说明。
    session: String,
    /// 首次认领时选用的角色 ID，例如 basic/engineer。
    role: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Resume {
    /// 已认领的目标编号，默认当前目标。
    target: Option<Id>,
    /// 接续工作的手动会话说明。
    session: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Delegate {
    /// 同一次写入重试时复用，新的操作使用新编号。
    operation_id: Option<String>,
    /// 本人负责的父目标编号，默认当前目标。
    target: Option<Id>,
    /// 子 Agent 的承担者名称，须区别于 user、本人和上级。
    owner: String,
    /// 子 Agent 需要独立完成的任务。
    title: String,
    /// 子目标工作区短名称，默认从标题生成。
    slug: Option<String>,
    /// 直属上级将复查的交付物、验收条件和范围。
    check: String,
    /// 委托原因及与父目标的关系。
    why: String,
}

impl Server {
    fn control(&self, target: Id, action: Control) -> CallToolResult {
        self.query(|store| {
            let report = control::apply(store, self.actor()?, target, action)?;
            Ok(serde_json::to_value(report)?)
        })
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
            let strategy = store.goal(id)?.effective_strategy();
            let response = if let Some(address) = &actor.address {
                runtime::bind(store, &actor, id, address, role, Some(resume))?;
                delivery::kick(store, id);
                json!({"target":id,"terminal":address,"context":context,"strategy":strategy})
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
                json!({"target":id,"event":receipt.event,"action":receipt.action,"context":context,"strategy":strategy})
            };
            self.enroll(actor, id);
            Ok(response)
        })
    }

    fn create(
        &self,
        args: GoalInput,
        operation_id: Option<String>,
        claim: Option<(String, Option<String>)>,
    ) -> CallToolResult {
        self.with_store(|store| {
            let user = self.user()?;
            if let Some((session, _)) = &claim {
                ensure!(
                    self.interactive && !session.trim().is_empty(),
                    "需要交互会话说明"
                );
                ensure!(self.terminal.is_none(), "hc 终端请分步创建和认领");
                ensure!(
                    self.participant.get().is_none_or(|a| a.name == args.owner),
                    Fault::new("PARTICIPANT_MISMATCH", "会话已绑定其他承担者")
                );
            }
            let owner = Actor {
                name: args.owner.clone(),
                ticket: None,
                address: None,
            };
            let root = Fact::New {
                strategy: None,
                owner: args.owner,
                title: args.title,
                slug: args.slug,
                check: args.check,
            };
            let created = workflow::create_goal(
                store,
                user,
                self.cwd.as_deref(),
                root,
                claim,
                operation_id.as_deref(),
            )?;
            let receipt = created.receipt;
            if let Some(event) = created.claim_event {
                if created.enroll {
                    self.enroll(owner, receipt.target);
                }
                return Ok(json!({
                    "target": receipt.target, "event": receipt.event, "claim_event": event,
                    "claimed": true, "context": created.context, "strategy": created.strategy
                }));
            }
            Ok(json!({
                "target": receipt.target, "event": receipt.event,
                "action": receipt.action, "context": created.context, "strategy": created.strategy
            }))
        })
    }
}

#[tool_router(router = goal_tools, vis="pub(super)")]
impl Server {
    #[tool(
        description = "用户确认新的独立交付后，按约定的负责人和验收条件建立待认领的根目标。首次创建可登记项目。当前对话直接承担可用 start_goal，委托下级用 delegate。"
    )]
    fn create_goal(&self, Parameters(args): Parameters<NewGoal>) -> CallToolResult {
        self.create(
            GoalInput {
                owner: args.owner,
                title: args.title,
                slug: args.slug,
                check: args.check,
            },
            args.operation_id,
            None,
        )
    }

    #[tool(
        description = "用户确认追踪且当前交互会话负责交付时，一次创建并认领根目标，返回规则和策略。范围不明时可在初步探索后用 analyze_work。hc 终端内分步用 create_goal 和 claim_goal。"
    )]
    fn start_goal(&self, Parameters(args): Parameters<StartGoal>) -> CallToolResult {
        self.create(
            args.goal,
            args.operation_id,
            Some((args.session, args.role)),
        )
    }

    #[tool(
        description = "用户要求暂时停工时，暂停目标及未结束的下级，保留成果和送审请求。检查回执中仍在运行或未确认中断的现场。"
    )]
    fn pause_goal(&self, Parameters(args): Parameters<Pause>) -> CallToolResult {
        self.control(
            args.target,
            Control::Pause {
                reason: args.reason,
            },
        )
    }

    #[tool(
        description = "用户确认复工时，解除指定目标发出的暂停。owner_only 可让下级分支继续暂停。核对其他暂停来源与终端恢复结果。"
    )]
    fn continue_goal(&self, Parameters(args): Parameters<Continue>) -> CallToolResult {
        self.control(
            args.target,
            Control::Continue {
                owner_only: args.owner_only,
            },
        )
    }

    #[tool(
        description = "用户决定取消交付时，写明原因，关闭该目标及未完成的下级，保留文件和历史。预计还要继续时用 pause_goal。"
    )]
    fn close_goal(&self, Parameters(args): Parameters<Close>) -> CallToolResult {
        self.control(
            args.target,
            Control::Close {
                reason: args.reason,
            },
        )
    }

    #[tool(
        description = "用户确认新交付取代原根目标时，一次关闭原目标及未完成分支并创建承接目标。核对新编号与旧现场后再认领。局部返工用 reject。"
    )]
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
        description = "首次承担已分配的目标时，登记会话和可选角色，返回目标策略。接手后若有多项独立成果可用 analyze_work 梳理。托管启动已自动认领。",
        annotations(read_only_hint = false, open_world_hint = false)
    )]
    fn claim_goal(&self, Parameters(args): Parameters<Claim>) -> CallToolResult {
        self.participate(args.target, args.session, args.role, false)
    }

    #[tool(
        description = "同一负责人换手动会话继续已有工作时，记录新参与会话并沿用角色和送审请求。原连接重连用 restore_participation，托管终端退出后用 launch_agent 恢复。",
        annotations(read_only_hint = false, open_world_hint = false)
    )]
    fn resume(&self, Parameters(args): Parameters<Resume>) -> CallToolResult {
        self.participate(args.target, args.session, None, true)
    }

    #[tool(
        description = "按目标策略决定分工后，Owner 为一项可独立交付和复查的结果创建直属子目标。返回的 target 是子目标编号。获准启动时核对 get_goal 的 continuation，再用该编号调用 launch_agent。",
        annotations(read_only_hint = false, open_world_hint = false)
    )]
    fn delegate(&self, Parameters(args): Parameters<Delegate>) -> CallToolResult {
        self.change(args.target, args.operation_id, |parent| Fact::Delegate {
            strategy: None,
            parent,
            owner: args.owner,
            title: args.title,
            slug: args.slug,
            check: args.check,
            why: args.why,
        })
    }
}
