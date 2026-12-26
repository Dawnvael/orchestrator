use super::*;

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
    /// 同一次写入重试时复用，新的操作使用新编号。
    operation_id: Option<String>,
    owner: String,
    title: String,
    slug: Option<String>,
    check: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct GoalInput {
    owner: String,
    title: String,
    slug: Option<String>,
    check: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct StartGoal {
    /// 同一次写入重试时复用，新的操作使用新编号。
    operation_id: Option<String>,
    goal: GoalInput,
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
    /// 同一次写入重试时复用，新的操作使用新编号。
    operation_id: Option<String>,
    /// 本人负责的父目标编号，默认当前目标。
    target: Option<Id>,
    /// 子 Agent 的承担者名称，须区别于 user、本人和上级。
    owner: String,
    /// 子 Agent 需要独立完成的任务。
    title: String,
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
        description = "按用户明确决定创建根目标。首次使用前核实 get_session 的工作目录，成功后返回项目规则。"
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
        description = "交互会话按用户决定创建并认领根目标。hc 终端内分步用 create_goal、claim_goal。需要其他 Agent 时用 delegate 创建子目标，再用 launch_agent 启动。"
    )]
    fn start_goal(&self, Parameters(args): Parameters<StartGoal>) -> CallToolResult {
        self.create(
            args.goal,
            args.operation_id,
            Some((args.session, args.role)),
        )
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
        description = "多 Agent 协作或并行分工时，Owner 为每位下级创建直属子目标，返回的 target 是子目标编号。此步只记录委托，获准后用 launch_agent 传该编号启动托管 Agent。",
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
