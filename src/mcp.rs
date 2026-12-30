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

struct Server {
    routes: std::sync::Arc<ToolRouter<Self>>,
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
        self.with_store(|store| {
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

    fn change(
        &self,
        requested: Option<Id>,
        operation_id: Option<String>,
        make: impl FnOnce(Id) -> Fact,
    ) -> CallToolResult {
        self.query(|store| {
            let id = self.target(requested)?;
            let fact = make(id);
            let actor = self.for_change(store, id, &fact)?;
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
            Ok(receipt_value(receipt))
        })
    }
}

fn receipt_value(receipt: Receipt) -> Value {
    let mut value =
        json!({"target":receipt.target, "event":receipt.event, "action":receipt.action});
    if let Some(strategy) = receipt.strategy {
        value["strategy"] = json!(strategy);
        value["guidance"] = json!(
            "结合本次分析、目标策略和实际授权决定组织方式。可自行推进，用 update_plan 记录安排，或用 delegate 委托独立成果。"
        );
    }
    if receipt.action == "delegate" {
        // Replayed receipts can refer to a child that has since started or finished.
        value["next_action"] = json!({
            "tool":"get_goal", "arguments":{"target":receipt.target,"include":["runtime"]},
            "reason":"delegate 只创建子目标。核对 continuation，需启动时用 launch_agent，target 传此子目标编号。"
        });
    }
    value
}

fn failure(error: anyhow::Error) -> CallToolResult {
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
        "NO_PENDING_LAUNCH" => Some("get_goal"),
        "PROJECT_NOT_BOUND" | "PROJECT_MISMATCH" | "TARGET_REQUIRED" => Some("get_session"),
        "PARTICIPATION_REQUIRED" | "PARTICIPATION_STALE" => Some("get_session"),
        "REVIEW_REQUEST_STALE" | "OPEN_CHILDREN" => Some("get_goal"),
        "RESOURCE_NOT_FOUND" => Some("list_resources"),
        _ => None,
    };
    let message = format!("{error:#}");
    let mut response = CallToolResult::error(vec![ContentBlock::text(message.clone())]);
    response.structured_content = Some(json!({
        "code":code, "message":message, "retryable":busy, "recovery_tool":recovery
    }));
    response
}

fn server_info(entry: &str) -> ServerConfig {
    let instructions = format!(
        "{entry} 用 get_context 查询规则。仅按用户明确决定代办用户操作。\n{}\n\
         继续工作用 get_goal(include=[\"runtime\"]) 核对 continuation，多个候选用 get_tree。\
         支持 operation_id 的写入应传唯一编号，重试复用同一编号。\
         用 list_resources、inspect_resources、read_resource 按需比较策略、方法和角色。用 get_goal_resources 读取目标策略，按用户偏好用 use_strategy 切换。\
         用 send_message 联系直属上下级，submit 送审，直属上级复查子目标，用户验收根目标。",
        crate::context::DELEGATION
    );
    ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
        .with_server_info(Implementation::new("orch", env!("CARGO_PKG_VERSION")))
        .with_instructions(instructions)
}

#[tool_handler(router = self.routes)]
impl ServerHandler for Server {
    fn get_info(&self) -> ServerConfig {
        server_info("先用 get_session({}) 核对项目、身份和权限，托管会话可省略自己的 target。")
    }
}
