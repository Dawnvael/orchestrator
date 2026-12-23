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
    model::{CallToolResult, ContentBlock},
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
    json!({"target":receipt.target, "event":receipt.event, "action":receipt.action})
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

#[tool_handler(
    router = self.routes,
    name = "orch",
    instructions = "先用 get_session 核对项目、身份和权限，再用 get_context 查询规则。接续工作时优先 get_goal，按需 include runtime、history、workspace、resources。多个候选用 get_tree 区分。普通交互会话仅按用户明确决定代办用户操作，认领后以 Owner 身份交付。支持 operation_id 的写入应传唯一编号，重试复用同一编号。按需比较角色和工作方法。list_resources 发现候选，inspect_resources 批量比较，read_resource 阅读正文或章节。托管会话可省略自己的 target。用 get_runtime 观察自己和直属下级的运行状态。由负责人推进目标、复查直属交付并向上级送审。"
)]
impl ServerHandler for Server {}
