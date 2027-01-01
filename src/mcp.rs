mod collaboration;
mod execution;
mod goals;
pub(crate) mod http;
mod packs;
mod queries;
mod resources;
mod session;
mod stdio;
use crate::{
    control, delivery,
    fault::Fault,
    pack::Index,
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
    model::{CallToolResult, ContentBlock, Implementation, ServerCapabilities, ServerConfig},
    schemars, tool, tool_handler, tool_router,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::{
    OnceLock,
    atomic::{AtomicI64, Ordering},
};
use std::{path::PathBuf, sync::Mutex};
pub use stdio::run;

// Keep legacy calls routable for existing clients without advertising a second
// spelling for the same intent. The underlying router still enforces access.
struct ToolCatalog(ToolRouter<Server>);

impl std::ops::Deref for ToolCatalog {
    type Target = ToolRouter<Server>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl ToolCatalog {
    fn list_all(&self) -> Vec<rmcp::model::Tool> {
        let admin = self.has_route("manage_pack");
        self.0
            .list_all()
            .into_iter()
            .filter(|tool| match tool.name.as_ref() {
                "start_goal" | "accept" | "reject" => false,
                "create_goal" | "feedback" | "replace_goal" | "pause_goal" | "continue_goal"
                | "close_goal" => admin,
                _ => true,
            })
            .collect()
    }
}

struct Server {
    routes: std::sync::Arc<ToolCatalog>,
    cwd: Option<PathBuf>,
    terminal: Option<String>,
    interactive: bool,
    participant: OnceLock<Actor>,
    active: AtomicI64,
    store: Mutex<Store>,
    index: Mutex<Index>,
    actor: Option<Actor>,
    target: Option<Id>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Target {
    /// 可信用户明确要求读取全项目或代办时设为 true。
    #[serde(default)]
    as_user: bool,
    /// 目标编号，省略时使用当前参与的目标。
    target: Option<Id>,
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
            .context(Fault::new("TARGET_REQUIRED", "请指定目标编号 target"))
    }

    fn query(&self, operation: impl FnOnce(&mut Store) -> Result<Value>) -> CallToolResult {
        self.query_at(None, operation)
    }

    fn query_at(
        &self,
        target: Option<Id>,
        operation: impl FnOnce(&mut Store) -> Result<Value>,
    ) -> CallToolResult {
        self.with_store_at(target.or(self.default_target()), |store| {
            ensure!(
                !store.scope()?.user(),
                Fault::new(
                    "PROJECT_NOT_BOUND",
                    "当前项目未登记，请先调用 register_project 或 create_goal"
                )
            );
            operation(store)
        })
    }

    fn with_store(&self, operation: impl FnOnce(&mut Store) -> Result<Value>) -> CallToolResult {
        self.with_store_at(None, operation)
    }

    fn with_store_at(
        &self,
        target: Option<Id>,
        operation: impl FnOnce(&mut Store) -> Result<Value>,
    ) -> CallToolResult {
        match self
            .store
            .lock()
            .map_err(|_| anyhow::anyhow!("工作库不可用"))
            .and_then(|mut store| {
                self.verify(&store)?;
                operation(&mut store)
            }) {
            Ok(value) => CallToolResult::structured(value),
            Err(error) => failure_at(error, target),
        }
    }

    fn change(
        &self,
        requested: Option<Id>,
        operation_id: Option<String>,
        make: impl FnOnce(Id) -> Fact,
    ) -> CallToolResult {
        self.query_at(requested, |store| {
            let id = self.target(requested)?;
            let fact = make(id);
            let actor = self.for_change(store, id, &fact)?;
            let submission = match &fact {
                Fact::Submit { result, evidence } => Some((result.clone(), evidence.clone())),
                _ => None,
            };
            let receipt = workflow::record_once(
                store,
                actor,
                Change {
                    target: id,
                    fact,
                    notify: true,
                },
                operation_id.as_deref(),
            )?;
            let mut value = receipt_value(receipt);
            if let Some((result, evidence)) = submission {
                value["result"] = json!(result);
                value["evidence"] = json!(evidence);
            }
            Ok(value)
        })
    }
}

fn next_action(tool: &str, arguments: Value, reason: &str, requires_authorization: bool) -> Value {
    json!({"tool":tool,"arguments":arguments,"reason":reason,"requires_authorization":requires_authorization})
}

fn receipt_value(receipt: Receipt) -> Value {
    let mut value =
        json!({"target":receipt.target, "event":receipt.event, "action":receipt.action});
    value["status"] = json!("success");
    if matches!(receipt.action.as_str(), "analysis" | "clear_strategy") {
        value["strategy"] = json!(receipt.strategy);
    }
    match receipt.action.as_str() {
        "submit" => {
            value["status"] = json!("in_review");
            value["request"] = json!(receipt.event);
            value["reviewer"] = json!(receipt.reviewer);
        }
        "feedback" => value["feedback"] = json!(receipt.event),
        "delegate" => {
            let next = next_action(
                "get_goal",
                json!({"target":receipt.target,"include":["runtime"]}),
                "按需核实子目标当前现场，沿用本次委托编号。",
                false,
            );
            value["next_action"] = next.clone();
            value["next_actions"] = json!([next]);
        }
        _ => {}
    }
    value
}

fn failure(error: anyhow::Error) -> CallToolResult {
    failure_at(error, None)
}

fn failure_at(error: anyhow::Error, target: Option<Id>) -> CallToolResult {
    let details = error_info(&error, target);
    let mut response = CallToolResult::error(vec![ContentBlock::text(format!("{error:#}"))]);
    response.structured_content = Some(details);
    response
}

fn error_info(error: &anyhow::Error, target: Option<Id>) -> Value {
    use rusqlite::ErrorCode;
    let busy = error.downcast_ref::<rusqlite::Error>().is_some_and(|e| {
        matches!(
            e.sqlite_error_code(),
            Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked)
        )
    });
    let code = if busy {
        "DATABASE_BUSY"
    } else {
        error
            .downcast_ref::<Fault>()
            .map_or("OPERATION_FAILED", |e| e.code)
    };
    let recovery = match code {
        "TARGET_AMBIGUOUS" | "GOAL_NOT_FOUND" => Some("get_tree"),
        "GOAL_PAUSED" | "GOAL_ENDED" | "CLAIM_STATE_CONFLICT" => Some("get_goal"),
        "TERMINAL_ACTIVE" | "TERMINAL_CHANGED" => Some("get_runtime"),
        "LAUNCH_PENDING" => Some("recover_launch"),
        "NO_PENDING_LAUNCH" | "LAUNCH_IN_PROGRESS" | "LAUNCH_ABSENT" => Some("get_goal"),
        "HOST_REQUIRED" | "HOST_UNAVAILABLE" | "PROJECT_NOT_BOUND" | "PROJECT_MISMATCH"
        | "TARGET_REQUIRED" => Some("get_session"),
        "PARTICIPATION_REQUIRED" | "PARTICIPATION_STALE" => Some("get_session"),
        "REVIEW_REQUEST_STALE" | "OPEN_CHILDREN" => Some("get_goal"),
        "RESOURCE_NOT_FOUND" => Some("list_resources"),
        _ => None,
    };
    let message = format!("{error:#}");
    let mut actions = vec![];
    if let Some(tool) = recovery {
        let mut arguments = json!({});
        if matches!(tool, "get_goal" | "get_runtime" | "recover_launch")
            && let Some(id) = target
        {
            arguments["target"] = json!(id);
        }
        if tool == "get_goal" {
            arguments["include"] = json!(["runtime"]);
        }
        if matches!(code, "HOST_REQUIRED" | "HOST_UNAVAILABLE") {
            arguments["include"] = json!(["hosts"]);
        }
        let mut action = next_action(tool, arguments, &message, false);
        if tool == "list_resources" {
            action["required"] = json!(["kind"]);
        }
        actions.push(action);
    }
    json!({"status":"blocked","code":code,"message":message,"retryable":busy,"recovery_tool":recovery,
        "blockers":[{"code":code,"message":message}],"next_actions":actions})
}

fn server_info(entry: &str, managed: bool) -> ServerConfig {
    let mut instructions = format!(
        "{entry} 按需读取生效规则和工作方法。仅按用户决定代办用户操作。已有目标用 open_goal 接续，查询用 get_goal。\
         支持 operation_id 的写入传唯一编号，重试沿用原编号。先核对 status、blockers 和 next_actions，操作建议须符合已有授权。{}",
        crate::context::DELEGATION
    );
    // Managed hosts already receive the principles in their launch instructions.
    if !managed {
        instructions.push_str("\n\n");
        instructions.push_str(crate::context::PRINCIPLES.trim());
    }
    ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
        .with_server_info(Implementation::new("orch", env!("CARGO_PKG_VERSION")))
        .with_instructions(instructions)
}

#[tool_handler(router = self.routes)]
impl ServerHandler for Server {
    fn get_info(&self) -> ServerConfig {
        server_info(
            "先用 get_session({}) 核对项目、身份和权限，托管会话可省略自己的 target。",
            self.actor
                .as_ref()
                .is_some_and(|actor| actor.ticket.is_some()),
        )
    }
}
