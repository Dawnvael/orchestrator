use super::*;
use crate::pack::Kind;

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Use {
    /// 同一次写入重试时复用，新的操作使用新编号。
    operation_id: Option<String>,
    /// 已认领的目标编号，默认当前目标。
    target: Option<Id>,
    /// list_resources 返回的资源 ID，例如 basic/bug-fix。
    id: String,
    /// 结合本目标说明选用、切换或停用的依据。
    reason: String,
}

#[derive(Default, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
enum StrategyAction {
    #[default]
    Set,
    Clear,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct UseStrategy {
    /// 同一次写入重试时复用，新的操作使用新编号。
    operation_id: Option<String>,
    /// 已认领的目标编号，默认当前目标。
    target: Option<Id>,
    /// 默认 set 选用策略，clear 清除本目标策略。
    #[serde(default)]
    action: StrategyAction,
    /// set 时填写 list_resources 返回的策略 ID，clear 时省略。
    id: Option<String>,
    /// 用户希望选用、切换或清除策略的理由。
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
#[serde(rename_all = "lowercase")]
enum Decision {
    Accept,
    Reject,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct ReviewGoal {
    /// accept 确认通过，reject 退回原目标返工。
    decision: Decision,
    #[serde(flatten)]
    review: Review,
}

impl Server {
    fn review(&self, args: Review, decision: Decision) -> CallToolResult {
        self.change(Some(args.target), args.operation_id, |_| match decision {
            Decision::Accept => Fact::Accept {
                request: args.request,
                reason: args.reason,
            },
            Decision::Reject => Fact::Reject {
                request: args.request,
                reason: args.reason,
            },
        })
    }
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
        description = "Owner 按需记录已完成的工作分析，返回当前目标策略。分析写入历史，计划用 update_plan 单独更新。",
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
        description = "按用户决定选用或清除本目标的可选策略，记录理由。此后委托的子目标继承当时的选择。执行权限仍按实际授权核对。",
        annotations(read_only_hint = false, open_world_hint = false)
    )]
    fn use_strategy(&self, Parameters(args): Parameters<UseStrategy>) -> CallToolResult {
        let UseStrategy {
            operation_id,
            target,
            action,
            id,
            reason,
        } = args;
        match (action, id) {
            (StrategyAction::Set, Some(id)) => self.select_resource(
                Use {
                    operation_id,
                    target,
                    id,
                    reason,
                },
                Kind::Strategy,
            ),
            (StrategyAction::Clear, None) => {
                self.change(target, operation_id, |_| Fact::ClearStrategy { reason })
            }
            (StrategyAction::Set, None) => failure(anyhow::anyhow!("选用策略需要 id")),
            (StrategyAction::Clear, Some(_)) => failure(anyhow::anyhow!("清除策略时请省略 id")),
        }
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
        description = "直属上级独立复查子目标，根目标按用户明确决定办理。传 submit 或 get_goal 的当前 request，decision 为 accept 通过或 reject 退回，并说明依据。通过会关闭待答反馈，过期请求会被拒绝。",
        annotations(read_only_hint = false, open_world_hint = false)
    )]
    fn review_goal(&self, Parameters(args): Parameters<ReviewGoal>) -> CallToolResult {
        self.review(args.review, args.decision)
    }

    #[tool(
        description = "直属上级独立复查通过或用户明确验收根目标后，按 get_goal 的当前 request 确认完成。先核对 pending_feedback_count，验收会关闭剩余待答反馈。",
        annotations(read_only_hint = false, open_world_hint = false)
    )]
    fn accept(&self, Parameters(args): Parameters<Review>) -> CallToolResult {
        self.review(args, Decision::Accept)
    }

    #[tool(
        description = "直属上级复查要求返工或用户明确退回根目标时，按当前 request 说明未满足的条件，通知负责人修改后重提。普通意见用 feedback。",
        annotations(read_only_hint = false, open_world_hint = false)
    )]
    fn reject(&self, Parameters(args): Parameters<Review>) -> CallToolResult {
        self.review(args, Decision::Reject)
    }

    #[tool(
        description = "记录用户原意并提醒负责人，返回待答反馈编号 feedback。暂停期间也可记录。明确退回送审时用 review_goal。",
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
