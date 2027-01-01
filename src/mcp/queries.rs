use super::*;

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Tree {
    /// 可信交互会话中，用户明确要求查看项目全貌时设为 true。
    #[serde(default)]
    as_user: bool,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct History {
    /// 目标编号，省略时使用当前参与的目标。
    target: Option<Id>,
    /// 仅按用户明确要求以用户身份查询。
    #[serde(default)]
    as_user: bool,
    /// 从该事件编号之后读取。
    #[serde(default)]
    after: Id,
    /// 每页 1 至 500 条，省略时返回全部剩余事件。
    limit: Option<u32>,
}

#[derive(Deserialize, schemars::JsonSchema, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Include {
    Runtime,
    Resources,
    Workspace,
    History,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct GoalQuery {
    /// 仅按用户明确要求以用户身份查询。
    #[serde(default)]
    as_user: bool,
    /// 省略时优先使用当前目标、已核实的终端绑定或唯一未结束的本人目标。
    target: Option<Id>,
    /// runtime 为终端现场，resources 为选用快照，workspace 为运行目录，history 为最近 30 条事件摘要。
    #[serde(default)]
    include: Vec<Include>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct OpenGoal {
    /// 要接续的目标。省略时沿用当前参与或匹配唯一可接续目标。
    target: Option<Id>,
    /// 已知原参与编号时传入，过期则拒绝接续。
    participation_id: Option<Id>,
}

fn resources(goal: &crate::work::Goal) -> Value {
    json!({"strategy":goal.strategy,"role":goal.role_snapshot,"playbook":goal.method,"playbooks":goal.methods().collect::<Vec<_>>()})
}

#[tool_router(router = query_tools, vis="pub(super)")]
impl Server {
    #[tool(
        description = "查进展、寻找已有工作或有多个候选目标时，查看可见目标的层级、负责人、暂停来源和待答反馈数。选定编号后用 get_goal 查看详情。",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    fn get_tree(&self, Parameters(args): Parameters<Tree>) -> CallToolResult {
        self.with_store(|store| {
            let reader = self.reader(args.as_user)?;
            let view = View::load(store, reader)?;
            let items = view
                .goals
                .iter()
                .map(|(id, goal)| {
                    json!({
                        "id": id, "parent": goal.parent, "title": goal.title,
                        "owner": goal.owner, "status": goal.status(), "phase":goal.phase_key(),
                        "paused_by": goal.paused_by, "closed": goal.closed,
                        "replacement": goal.replacement, "predecessor": goal.predecessor,
                        "pending_feedback_count": view.pending_feedback_count(*id)
                    })
                })
                .collect::<Vec<_>>();
            Ok(json!({
                "actor": self.participant.get().or(self.actor.as_ref().filter(|_|!self.interactive)).map(|actor| &actor.name),
                "read_as":reader.map_or("local_read_only", |a|a.name.as_str()),
                "target": self.default_target(), "goals": items
            }))
        })
    }

    #[tool(
        description = "接手、继续或复查时，核对交付要求、计划、证据、有效请求和接续建议。继续时 include 加 runtime 核实现场，按需附加资源、工作区或最近历史。",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    fn get_goal(&self, Parameters(args): Parameters<GoalQuery>) -> CallToolResult {
        self.query_at(args.target, |store| self.goal_detail(store, &args, false))
    }

    #[tool(
        description = "继续已有工作，返回目标、计划、反馈、子目标、所选资源和现场。可信交互会话会尝试重连同一手动参与。ready 可推进，其他状态先核对 blockers、decision 和 next_actions。只查进展用 get_goal。暂停、启动及验收仍按授权单独办理。",
        annotations(read_only_hint = false, open_world_hint = false)
    )]
    fn open_goal(&self, Parameters(args): Parameters<OpenGoal>) -> CallToolResult {
        self.query_at(args.target, |store| {
            let mut query = GoalQuery {
                target: args.target,
                as_user: false,
                include: vec![Include::Runtime],
            };
            let mut goal = self.goal_detail(store, &query, true)?;
            let id = goal["id"].as_i64().context("目标编号缺失")?;
            let participation = goal["participation_id"].as_i64();
            if let Some(expected) = args.participation_id {
                ensure!(
                    participation == Some(expected),
                    Fault::new(
                        "PARTICIPATION_STALE",
                        "原参与记录已变化，先核对目标和当前负责人"
                    )
                );
            }
            let mut restored = false;
            if goal["continuation"]["action"] == "restore_participation" {
                self.restore(store, id, participation.context("原参与记录缺失")?)?;
                query.target = Some(id);
                goal = self.goal_detail(store, &query, true)?;
                restored = true;
            }
            let hint = &goal["continuation"];
            let mut decision = Value::Null;
            let status = if goal["closed"] == true || goal["phase"] == "done" {
                "ended"
            } else if goal["paused_by"]
                .as_array()
                .is_some_and(|sources| !sources.is_empty())
            {
                decision = json!({"type":"continue","target":id,"sources":goal["paused_by"]});
                "decision_required"
            } else if !goal["request"].is_null() {
                if goal["parent"] == 0 {
                    decision = json!({"type":"review","target":id,"request":goal["request"]});
                    "decision_required"
                } else {
                    "in_review"
                }
            } else if hint["ready"] == true {
                "ready"
            } else if !hint["action"].is_null() {
                "action_required"
            } else {
                "blocked"
            };
            if status == "ready" && self.interactive {
                self.active.store(id, Ordering::Relaxed);
            }
            let mut output = json!({"status":status,"target":id,"restored":restored,
                "participation_id":participation,"reason":hint["reason"]});
            if !decision.is_null() {
                output["decision"] = decision;
            }
            if status == "blocked" || status == "decision_required" {
                output["blockers"] = json!([{"message":hint["reason"]}]);
            }
            let fields = goal.as_object_mut().context("缺少目标详情")?;
            for key in [
                "plan",
                "feedback",
                "children",
                "runtime",
                "resources",
                "next_actions",
                "continuation",
            ] {
                if let Some(value) = fields.remove(key) {
                    output[key] = value;
                }
            }
            output["goal"] = goal;
            Ok(output)
        })
    }

    fn goal_detail(&self, store: &mut Store, args: &GoalQuery, opening: bool) -> Result<Value> {
        let reader = self.reader(args.as_user)?;
        let id = match args.target.or(self.default_target()) {
            Some(id) => id,
            None => View::load(store, reader)?.candidate(self.terminal.as_deref())?,
        };
        let view = View::for_target(store, reader, id, true)?;
        let goal = view.get(id)?;
        let mut detail = view.detail(id)?;
        if self.interactive
            && view.full(id)
            && let Some(link) = crate::service::goal_url(&store.scope()?, id)
        {
            detail["tracking_url"] = json!(link);
        }
        if view.full(id) {
            detail["messages"] = json!(store.messages(id)?);
            detail["participation_id"] = json!(store.participation_id(id)?);
        } else {
            detail["messages"] = json!([]);
            detail["participation_id"] = Value::Null;
        }
        if args.include.iter().any(|item| *item != Include::Runtime) {
            view.private(id)?;
        }
        let runtime = args
            .include
            .contains(&Include::Runtime)
            .then(|| view.runtime(id))
            .transpose()?;
        detail["continuation"] = view.continuation(
            id,
            crate::query::Participation {
                actor: reader,
                interactive: self.interactive,
                enrolled: self.participant.get().is_some(),
                terminal: self.terminal.as_deref(),
            },
            store.pending_launch(id)?.is_some(),
            runtime.as_ref().map(|rows| &rows[0].telemetry),
        )?;
        if let Some(entries) = runtime {
            detail["runtime"] = json!({"target":id,"goals":entries});
        }
        if args.include.contains(&Include::Resources) || (opening && view.full(id)) {
            detail["resources"] = resources(goal);
        }
        if args.include.contains(&Include::Workspace) {
            detail["workspace"] = crate::workspace::details(store, id)?;
        }
        if args.include.contains(&Include::History) {
            detail["history"] = store.recent_history(id)?;
        }

        let participation_id = detail["participation_id"].clone();
        let hint = &mut detail["continuation"];
        let mut actions = Vec::new();
        if let Some(tool) = hint["action"].as_str().map(str::to_owned) {
            let mut arguments = json!({"target":id});
            if hint["restart"] == true {
                arguments["restart"] = json!(true);
            }
            if tool == "restore_participation" {
                arguments["participation_id"] = participation_id;
            }
            if args.as_user
                && matches!(
                    tool.as_str(),
                    "launch_agent" | "notify_agent" | "recover_launch" | "get_runtime"
                )
            {
                arguments["as_user"] = json!(true);
            }
            let auth = matches!(
                tool.as_str(),
                "launch_agent" | "continue_goal" | "bind_terminal"
            );
            hint["arguments"] = arguments.clone();
            hint["requires_authorization"] = json!(auth);
            let mut next = next_action(
                &tool,
                arguments,
                hint["reason"].as_str().unwrap_or_default(),
                auth,
            );
            match tool.as_str() {
                "claim_goal" | "resume" => next["required"] = json!(["session"]),
                "bind_terminal" => next["required"] = json!(["address"]),
                _ => {}
            }
            actions.push(next);
        } else if !goal.paused()
            && let Some(request) = goal.request()
        {
            let root = goal.parent == 0;
            let can_review = if root {
                self.user().is_ok()
            } else {
                self.owner().is_ok_and(|actor| {
                    view.get(goal.parent)
                        .is_ok_and(|parent| actor.authorize(&parent.owner, Some(parent)).is_ok())
                })
            };
            if can_review {
                let mut review = next_action(
                    "review_goal",
                    json!({"target":id,"request":request}),
                    if root {
                        "根据用户对当前送审请求的明确决定验收或退回。"
                    } else {
                        "独立复查本次送审的成果和证据。"
                    },
                    root,
                );
                review["required"] = json!(["decision", "reason"]);
                actions.push(review);
            }
        }
        detail["next_actions"] = json!(actions);
        Ok(detail)
    }

    #[tool(
        description = "追溯某个目标的工作分析、分工、反馈、退回原因或验收依据时，按事件顺序读取完整历史。支持 after 和 limit 分页，需完整访问权。",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    fn get_history(&self, Parameters(args): Parameters<History>) -> CallToolResult {
        self.query(|store| {
            let id = self.target(args.target)?;
            View::for_target(store, self.reader(args.as_user)?, id, false)?.private(id)?;
            let (history, next_after) = store.history_page(id, args.after, args.limit)?;
            Ok(json!({"target":id,"history":history,"next_after":next_after}))
        })
    }

    #[tool(
        description = "恢复工作或发现 Pack 已变更时，读取该目标实际选用的策略、角色和方法原文快照。查询新目标的默认策略用 get_context。",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    fn get_goal_resources(&self, Parameters(args): Parameters<Target>) -> CallToolResult {
        self.query(|store| {
            let id = self.target(args.target)?;
            let view = View::for_target(store, self.reader(args.as_user)?, id, false)?;
            let current = view.private(id)?;
            Ok(resources(current))
        })
    }
}
