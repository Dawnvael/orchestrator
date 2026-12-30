use super::*;
use crate::pack::Kind;

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Use {
    /// 同一次写入重试时复用，新的操作使用新编号。
    operation_id: Option<String>,
    /// 已认领的目标编号，默认当前目标。
    target: Option<Id>,
    /// list_resources 返回的资源 ID，例如 basic/balanced 或 basic/bug-fix。
    id: String,
    /// 结合本目标说明选用、切换或停用的依据。
    reason: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct AnalyzeWork {
    /// 同一次分析重试时复用，范围变化后重新分析用新编号。
    operation_id: Option<String>,
    /// 已认领的目标编号，默认当前目标。
    target: Option<Id>,
    /// 对照验收要求和初步探索，说明实际范围及新发现的工作。
    scope: String,
    /// 按可检查的结果列出工作，可涵盖调查、实现和验证。各项只是分析记录。
    #[schemars(length(min = 1))]
    work_items: Vec<crate::work::WorkItem>,
    /// 前置结果、共享资源或可能冲突的写入范围。
    dependencies: Option<String>,
    /// 尚需调查的问题或待验证的假设。
    uncertainties: Option<String>,
    /// 哪些内容可以独立开展、并行准备或交叉复查，以及预期收益。
    opportunities: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct TargetText {
    /// 同一次写入重试时复用，新的操作使用新编号。
    operation_id: Option<String>,
    /// 要写入的目标编号，省略时使用当前目标。
    target: Option<Id>,
    /// 本次要记录的完整内容。
    text: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Message {
    /// 同一次写入重试时复用，新的操作使用新编号。
    operation_id: Option<String>,
    /// 同时负责多个目标时指定发送方目标编号。
    from: Option<Id>,
    /// 直属上级用 parent，直属下级用子目标编号字符串，例如 12。
    to: String,
    /// 对方需要的背景、材料位置或待协调的问题。
    text: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Submit {
    /// 同一次写入重试时复用，新的操作使用新编号。
    operation_id: Option<String>,
    /// 本人负责并准备送审的目标编号，默认当前目标。
    target: Option<Id>,
    /// 交付结论及成果所在位置。
    result: String,
    /// 复查所需的受测版本、操作、实际结果和未覆盖范围。
    evidence: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Review {
    /// 同一次写入重试时复用，新的操作使用新编号。
    operation_id: Option<String>,
    /// 本次复查的目标编号。
    target: Id,
    /// get_goal 返回的当前送审事件编号 request。
    request: Id,
    /// 通过的复查依据，或退回时需要修正的具体问题。
    reason: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Reply {
    /// 同一次写入重试时复用，新的操作使用新编号。
    operation_id: Option<String>,
    /// 收到反馈的目标编号，默认当前目标。
    target: Option<Id>,
    /// get_goal 的 feedback 中对应的待答事件编号。
    feedback: Id,
    /// 针对该条意见的处理结果及核实依据。
    text: String,
}

#[tool_router(router = collaboration_tools, vis="pub(super)")]
impl Server {
    #[tool(
        description = "Owner 在已认领目标中按需记录工作分析，返回该目标采用的策略。简短需求可能涉及多个模块、阶段、环境或调查方向时，可在初步探索后、决定如何分工前使用。范围扩大、出现阻塞或发现独立验证机会时可重新分析。日常讨论、答疑、进度查询、明确的小改动或沿用清晰计划时通常跳过。是否拆分由 Owner 依用户策略决定。",
        annotations(read_only_hint = false, open_world_hint = false)
    )]
    fn analyze_work(&self, Parameters(args): Parameters<AnalyzeWork>) -> CallToolResult {
        self.change(args.target, args.operation_id, |_| Fact::Analysis {
            scope: args.scope,
            work_items: args.work_items,
            dependencies: args.dependencies,
            uncertainties: args.uncertainties,
            opportunities: args.opportunities,
        })
    }

    #[tool(
        description = "Owner 决定采用某个工作方法时，保存选用理由和当时的原文快照。可组合多项方法，重复选用同一 ID 会更新该项。仅查看正文用 read_resource。",
        annotations(read_only_hint = false, open_world_hint = false)
    )]
    fn use_playbook(&self, Parameters(args): Parameters<Use>) -> CallToolResult {
        self.select_resource(args, Kind::Playbook)
    }

    #[tool(
        description = "用户希望调整当前目标的协作取舍时，Owner 记录新策略快照和理由。此后委托的子目标继承该策略。执行权限仍按实际授权核对。",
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
        description = "Owner 决定停用某项已选方法时，按 get_goal_resources 中的 ID 记录停用原因，保留历史和其他方法。",
        annotations(read_only_hint = false, open_world_hint = false)
    )]
    fn stop_playbook(&self, Parameters(args): Parameters<Use>) -> CallToolResult {
        self.change(args.target, args.operation_id, |_| Fact::Stop {
            path: args.id,
            reason: args.reason,
        })
    }

    #[tool(
        description = "首次确定方案或调整安排时，Owner 用完整文本更新当前计划，说明分工依据和整合方式。范围扩大或依赖尚不清楚时可先用 analyze_work 梳理。",
        annotations(read_only_hint = false, open_world_hint = false)
    )]
    fn update_plan(&self, Parameters(args): Parameters<TargetText>) -> CallToolResult {
        self.change(args.target, args.operation_id, |_| Fact::Plan {
            text: args.text,
        })
    }

    #[tool(
        description = "需要向直属上级或下级询问问题、协调接口或传递材料时，发送消息并等待接收方空闲投递。正式交付用 submit。",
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
        description = "Owner 完成整合验证、仍需交付的子目标均已通过后，提交结果和可复查证据，进入待验收并提醒直属上级。仅报告进展可用 send_message。",
        annotations(read_only_hint = false, open_world_hint = false)
    )]
    fn submit(&self, Parameters(args): Parameters<Submit>) -> CallToolResult {
        self.change(args.target, args.operation_id, |_| Fact::Submit {
            result: args.result,
            evidence: args.evidence,
        })
    }

    #[tool(
        description = "直属上级独立复查通过或用户明确验收根目标后，按 get_goal 的当前 request 确认完成。先核对 pending_feedback_count，验收会关闭剩余待答反馈。",
        annotations(read_only_hint = false, open_world_hint = false)
    )]
    fn accept(&self, Parameters(args): Parameters<Review>) -> CallToolResult {
        self.change(Some(args.target), args.operation_id, |_| Fact::Accept {
            request: args.request,
            reason: args.reason,
        })
    }

    #[tool(
        description = "直属上级复查要求返工或用户明确退回根目标时，按当前 request 说明未满足的条件，通知负责人修改后重提。普通意见用 feedback。",
        annotations(read_only_hint = false, open_world_hint = false)
    )]
    fn reject(&self, Parameters(args): Parameters<Review>) -> CallToolResult {
        self.change(Some(args.target), args.operation_id, |_| Fact::Reject {
            request: args.request,
            reason: args.reason,
        })
    }

    #[tool(
        description = "用户对已有目标提出意见或问题时，记录原意并提醒负责人，暂停期间也可记录。明确要求退回当前送审时用 reject。",
        annotations(read_only_hint = false, open_world_hint = false)
    )]
    fn feedback(&self, Parameters(args): Parameters<TargetText>) -> CallToolResult {
        self.change(args.target, args.operation_id, |_| Fact::Feedback {
            text: args.text,
        })
    }

    #[tool(
        description = "Owner 处理用户反馈后，按 get_goal 中待答反馈的事件编号说明处理结果和依据，关闭该条待答项。多条反馈分别答复。",
        annotations(read_only_hint = false, open_world_hint = false)
    )]
    fn reply(&self, Parameters(args): Parameters<Reply>) -> CallToolResult {
        self.change(args.target, args.operation_id, |_| Fact::Reply {
            feedback: args.feedback,
            text: args.text,
        })
    }
}
