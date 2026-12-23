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
                        "owner": goal.owner, "status": goal.status(),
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
        description = "读取目标、交付、反馈、消息及直属下级进展。",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    fn get_goal(&self, Parameters(args): Parameters<Target>) -> CallToolResult {
        self.query(|store| {
            let id = self.target(args.target)?;
            let view = View::for_target(store, self.reader(args.as_user)?,id,true)?;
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
            let participation_id = if view.full(id) {store.participation_id(id)?} else {None};
            let messages = if view.full(id) {
                store.messages(id)?
            } else {
                vec![]
            };
            Ok(json!({
                "participation_id": participation_id,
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
    fn get_history(&self, Parameters(args): Parameters<History>) -> CallToolResult {
        self.query(|store| {
            let id = self.target(args.target)?;
            View::for_target(store, self.reader(args.as_user)?, id, false)?.private(id)?;
            let (history, next_after) = store.history_page(id, args.after, args.limit)?;
            Ok(json!({"target":id,"history":history,"next_after":next_after}))
        })
    }

    #[tool(
        description = "读取目标实际选用的角色和方法快照，适合中断后恢复。",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    fn get_goal_resources(&self, Parameters(args): Parameters<Target>) -> CallToolResult {
        self.query(|store| {
            let id = self.target(args.target)?;
            let view = View::for_target(store,self.reader(args.as_user)?,id,false)?;
            let current = view.private(id)?;
            Ok(json!({"role":current.role_snapshot,"playbook":current.method,"playbooks":current.methods().collect::<Vec<_>>()}))
        })
    }
}
