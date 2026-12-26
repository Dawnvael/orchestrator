use super::*;

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Tree {
    #[serde(default)]
    as_user: bool,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct History {
    target: Option<Id>,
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
    #[serde(default)]
    as_user: bool,
    /// 省略时优先使用当前目标、已核实的终端绑定或唯一未结束的本人目标。
    target: Option<Id>,
    #[serde(default)]
    include: Vec<Include>,
}

fn resources(goal: &crate::work::Goal) -> Value {
    json!({"strategy":goal.effective_strategy(),"role":goal.role_snapshot,"playbook":goal.method,"playbooks":goal.methods().collect::<Vec<_>>()})
}

#[tool_router(router = query_tools, vis="pub(super)")]
impl Server {
    #[tool(
        description = "查看目标树、当前身份和托管目标编号。",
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
        description = "读取目标和接续建议。继续工作时 include 传入 runtime，按需加 resources、workspace、history（最近 30 条）。建议只供判断，执行需核实授权。",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    fn get_goal(&self, Parameters(args): Parameters<GoalQuery>) -> CallToolResult {
        self.query(|store| {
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
            if args.include.contains(&Include::Resources) {
                detail["resources"] = resources(goal);
            }
            if args.include.contains(&Include::Workspace) {
                detail["workspace"] = crate::workspace::details(store, id)?;
            }
            if args.include.contains(&Include::History) {
                detail["history"] = store.recent_history(id)?;
            }
            Ok(detail)
        })
    }

    #[tool(
        description = "查看历史、退回依据与验收结论。",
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
        description = "读取目标实际选用的策略、角色和方法快照，适合中断后恢复。",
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
