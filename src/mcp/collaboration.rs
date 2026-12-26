use super::*;
use crate::pack::Kind;

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Use {
    /// 同一次写入重试时复用，新的操作使用新编号。
    operation_id: Option<String>,
    target: Option<Id>,
    id: String,
    reason: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Plan {
    /// 同一次写入重试时复用，新的操作使用新编号。
    operation_id: Option<String>,
    target: Option<Id>,
    text: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Message {
    /// 同一次写入重试时复用，新的操作使用新编号。
    operation_id: Option<String>,
    from: Option<Id>,
    to: String,
    text: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Submit {
    /// 同一次写入重试时复用，新的操作使用新编号。
    operation_id: Option<String>,
    target: Option<Id>,
    result: String,
    evidence: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Review {
    /// 同一次写入重试时复用，新的操作使用新编号。
    operation_id: Option<String>,
    target: Id,
    request: Id,
    reason: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Reply {
    /// 同一次写入重试时复用，新的操作使用新编号。
    operation_id: Option<String>,
    target: Option<Id>,
    feedback: Id,
    text: String,
}

#[tool_router(router = collaboration_tools, vis="pub(super)")]
impl Server {
    #[tool(
        description = "为当前目标选用工作方法，记录理由及原文快照。",
        annotations(read_only_hint = false, open_world_hint = false)
    )]
    fn use_playbook(&self, Parameters(args): Parameters<Use>) -> CallToolResult {
        self.select_resource(args, Kind::Playbook)
    }

    #[tool(
        description = "为已认领的目标选用一个策略。id 为包名/策略名，记录理由和正文快照，后续委托继承。策略不授予权限。",
        annotations(read_only_hint = false, open_world_hint = false)
    )]
    fn use_strategy(&self, Parameters(args): Parameters<Use>) -> CallToolResult {
        self.select_resource(args, Kind::Strategy)
    }

    fn select_resource(&self, args: Use, kind: Kind) -> CallToolResult {
        self.query(|store| {
            let receipt = workflow::select_resource(
                store,
                self.owner()?,
                self.target(args.target)?,
                kind.reference(&args.id),
                &args.reason,
                args.operation_id.as_deref(),
            )?;
            Ok(receipt_value(receipt))
        })
    }

    #[tool(
        description = "按选用时的 ID 停用本目标的方法，保留历史。",
        annotations(read_only_hint = false, open_world_hint = false)
    )]
    fn stop_playbook(&self, Parameters(args): Parameters<Use>) -> CallToolResult {
        self.change(args.target, args.operation_id, |_| Fact::Stop {
            path: args.id,
            reason: args.reason,
        })
    }

    #[tool(
        description = "记录当前目标的方案，包括分工决定与依据。",
        annotations(read_only_hint = false, open_world_hint = false)
    )]
    fn update_plan(&self, Parameters(args): Parameters<Plan>) -> CallToolResult {
        self.change(args.target, args.operation_id, |_| Fact::Plan {
            text: args.text,
        })
    }

    #[tool(
        description = "向 parent 或直属子目标编号字符串发送消息，等待接收方空闲。",
        annotations(read_only_hint = false, open_world_hint = false)
    )]
    fn send_message(&self, Parameters(args): Parameters<Message>) -> CallToolResult {
        self.query(|store| {
            let target = delivery::send_once(
                store,
                self.owner()?,
                args.from.or(self.default_target()),
                &args.to,
                &args.text,
                args.operation_id.as_deref(),
            )?;
            Ok(json!({"target":target,"saved":true}))
        })
    }

    #[tool(
        description = "提交交付结果和证据，提醒直属上级验收。",
        annotations(read_only_hint = false, open_world_hint = false)
    )]
    fn submit(&self, Parameters(args): Parameters<Submit>) -> CallToolResult {
        self.change(args.target, args.operation_id, |_| Fact::Submit {
            result: args.result,
            evidence: args.evidence,
        })
    }

    #[tool(
        description = "独立复查后通过指定请求。通过会关闭待答反馈，复查时用 get_goal 核对 pending_feedback_count。根目标由用户验收。",
        annotations(read_only_hint = false, open_world_hint = false)
    )]
    fn accept(&self, Parameters(args): Parameters<Review>) -> CallToolResult {
        self.change(Some(args.target), args.operation_id, |_| Fact::Accept {
            request: args.request,
            reason: args.reason,
        })
    }

    #[tool(
        description = "退回指定请求并提醒负责人补充工作。",
        annotations(read_only_hint = false, open_world_hint = false)
    )]
    fn reject(&self, Parameters(args): Parameters<Review>) -> CallToolResult {
        self.change(Some(args.target), args.operation_id, |_| Fact::Reject {
            request: args.request,
            reason: args.reason,
        })
    }

    #[tool(
        description = "用户向目标反馈并提醒负责人。",
        annotations(read_only_hint = false, open_world_hint = false)
    )]
    fn feedback(&self, Parameters(args): Parameters<Plan>) -> CallToolResult {
        self.change(args.target, args.operation_id, |_| Fact::Feedback {
            text: args.text,
        })
    }

    #[tool(
        description = "负责人答复指定编号的用户反馈。",
        annotations(read_only_hint = false, open_world_hint = false)
    )]
    fn reply(&self, Parameters(args): Parameters<Reply>) -> CallToolResult {
        self.change(args.target, args.operation_id, |_| Fact::Reply {
            feedback: args.feedback,
            text: args.text,
        })
    }
}
