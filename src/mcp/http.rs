//! One loopback HTTP endpoint per work library. The transport is stateless.
//! Only an interactive caller's project and participation survive a tool call.
mod access;
use super::*;
use crate::project;
pub(crate) use access::{headers, helper, secret, url};
use axum::{
    Router,
    extract::{Request, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::any,
};
use rmcp::{
    ErrorData, RoleServer,
    model::{CallToolRequestParams, CallToolResponse},
    service::RequestContext,
    transport::streamable_http_server::{
        StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
    },
};
use std::{collections::HashMap, sync::Arc, time::Instant};

const MAX_WORKERS: usize = 16;

type Routes = Arc<ToolRouter<Server>>;

fn routes(interactive: bool) -> Routes {
    let actor = if interactive {
        user()
    } else {
        Actor {
            name: String::new(),
            ticket: Some(String::new()),
            address: None,
        }
    };
    let mut routes = Server::routes_for(Some(&actor), interactive);
    for route in routes.map.values_mut() {
        let schema = Arc::make_mut(&mut route.attr.input_schema);
        let properties = schema.entry("properties").or_insert(json!({}));
        properties["project"] = json!({"type":"integer","minimum":1,"description":"get_session 返回的项目编号。托管调用可省略。"});
        if interactive
            && matches!(
                route.attr.name.as_ref(),
                "get_session" | "create_goal" | "start_goal"
            )
        {
            properties["cwd"] = json!({"type":"string","description":"当前工作目录的绝对路径。未登记项目首次建目标时传入项目根目录。"});
        }
    }
    Arc::new(routes)
}

fn user() -> Actor {
    Actor {
        name: "user".into(),
        ticket: None,
        address: None,
    }
}

#[derive(Default)]
struct Participation {
    project: Option<Id>,
    cwd: Option<PathBuf>,
    owner: OnceLock<Actor>,
    target: Id,
}

type Caller = Arc<tokio::sync::Mutex<Participation>>;

// SQLite temp views bake in one project ID. Reuse a connection only for
// that exact project, and never share mutable state across concurrent calls.
struct IdleStore {
    project: Id,
    store: Store,
    index: Index,
}

struct Endpoint {
    home: PathBuf,
    token: String,
    interactive: Routes,
    managed: Routes,
    idle: Mutex<Vec<IdleStore>>,
    clients: Mutex<HashMap<String, (Instant, Caller)>>,
    permits: Arc<tokio::sync::Semaphore>,
}

impl Endpoint {
    fn checkout(
        &self,
        project: Option<Id>,
        cwd: Option<&std::path::Path>,
    ) -> Result<(Store, Index)> {
        // Explicit directory lookups must re-evaluate nested project roots.
        if cwd.is_none()
            && let Some(id) = project
        {
            let mut idle = self.idle.lock().unwrap();
            if let Some(pos) = idle.iter().rposition(|item| item.project == id) {
                let item = idle.swap_remove(pos);
                return Ok((item.store, item.index));
            }
        }
        Ok((
            project::open_http(&self.home, project, cwd)?,
            Index::default(),
        ))
    }

    fn recycle(&self, item: IdleStore) {
        let mut idle = self.idle.lock().unwrap();
        if idle.len() >= MAX_WORKERS {
            idle.remove(0);
        }
        idle.push(item);
    }

    // Header helpers create a fresh client id for each interactive host. Never
    // evict an in-flight caller, or store a database connection in this map.
    fn client(&self, id: &str) -> Result<Caller> {
        ensure!(
            id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()),
            "缺少客户端标识"
        );
        let mut clients = self
            .clients
            .lock()
            .map_err(|_| anyhow::anyhow!("调用上下文不可用"))?;
        if clients.len() >= 1024 && !clients.contains_key(id) {
            let oldest = clients
                .iter()
                .filter(|(_, (_, v))| Arc::strong_count(v) == 1)
                .min_by_key(|(_, (last, _))| *last)
                .map(|(k, _)| k.clone())
                .context("并发连接过多")?;
            clients.remove(&oldest);
        }
        let entry = clients
            .entry(id.into())
            .or_insert_with(|| (Instant::now(), Caller::default()));
        entry.0 = Instant::now();
        Ok(entry.1.clone())
    }
}

#[derive(Clone)]
struct HttpTools {
    routes: Routes,
    endpoint: Arc<Endpoint>,
    client: Option<Caller>,
    actor: Actor,
    terminal: Option<String>,
    managed_target: Option<(Id, Id)>,
}

impl HttpTools {
    fn invoke(
        &self,
        mut request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
        state: &mut Participation,
    ) -> Result<CallToolResponse> {
        let args = request.arguments.get_or_insert_with(Default::default);
        let project = args
            .remove("project")
            .map(serde_json::from_value::<Id>)
            .transpose()?;
        let fixed = self.managed_target.map(|p| p.0).or(state.project);
        ensure!(
            project
                .zip(fixed)
                .is_none_or(|(id, expected)| id == expected),
            Fault::new("PROJECT_MISMATCH", "当前参与不能切换项目")
        );
        let mut cwd = state.cwd.clone();
        let mut check_directory = fixed.is_none();
        if self.client.is_some()
            && matches!(
                request.name.as_ref(),
                "get_session" | "create_goal" | "start_goal"
            )
            && let Some(value) = args.remove("cwd")
        {
            let path: PathBuf = serde_json::from_value(value)?;
            ensure!(
                path.is_absolute() && path.is_dir(),
                "cwd 必须是有效的绝对目录"
            );
            cwd = Some(path.canonicalize()?);
            check_directory = true;
        }
        let directory = if check_directory {
            cwd.as_deref()
        } else {
            None
        };
        let (mut store, index) = self.endpoint.checkout(project.or(fixed), directory)?;
        if let Some((_, id)) = self.managed_target {
            let goal = store.goal(id)?;
            self.actor.authorize(&goal.owner, Some(&goal))?;
            cwd = store.scope()?.root;
        }
        let server = Server {
            routes: self.routes.clone(),
            interactive: self.client.is_some(),
            participant: state.owner.clone(),
            active: AtomicI64::new(state.target),
            store: Mutex::new(store),
            index: Mutex::new(index),
            actor: Some(self.actor.clone()),
            terminal: self.terminal.clone(),
            target: self.managed_target.map(|p| p.1),
            cwd: cwd.clone(),
        };
        let response =
            tokio::runtime::Handle::current().block_on(server.call_tool(request, context))?;
        // Failed calls must not latch an attempted project or caller identity.
        if matches!(&response, CallToolResponse::Complete(result) if result.is_error == Some(true))
        {
            return Ok(response);
        }
        let store = server
            .store
            .into_inner()
            .map_err(|_| anyhow::anyhow!("工作库不可用"))?;
        let scope = store.scope()?;
        state.project = (scope.id > 0).then_some(scope.id);
        if scope.id > 0 {
            if cwd
                .as_ref()
                .zip(scope.root.as_ref())
                .is_some_and(|(dir, root)| !dir.starts_with(root))
            {
                cwd = scope.root;
            }
            let index = server
                .index
                .into_inner()
                .map_err(|_| anyhow::anyhow!("索引不可用"))?;
            self.endpoint.recycle(IdleStore {
                project: scope.id,
                store,
                index,
            });
        }
        state.owner = server.participant;
        state.target = server.active.into_inner();
        state.cwd = cwd;
        Ok(response)
    }
}

#[tool_handler(router=self.routes, name="orch",
    instructions="交互入口先用 get_session({cwd: 当前绝对工作目录}) 核对项目，已绑定的项目和本人当前目标可省略编号。继续工作时用 get_goal 的 include=[\"runtime\"] 查看 continuation，有多个候选时用 get_tree 核对。托管 Agent 用 get_session({}) 核对身份，可省略 project 和本人的 target。仅按用户明确决定代办用户操作。支持 operation_id 的写入应传唯一编号，重试复用同一编号。")]
impl ServerHandler for HttpTools {
    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        // Queue behind the same caller before taking a shared worker slot.
        let tools = self.clone();
        let mut guard = match &tools.client {
            Some(client) => Some(client.clone().lock_owned().await),
            None => None,
        };
        let permit = tools
            .endpoint
            .permits
            .clone()
            .acquire_owned()
            .await
            .unwrap();
        let result = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let mut temporary = Participation::default();
            tools.invoke(
                request,
                context,
                guard.as_deref_mut().unwrap_or(&mut temporary),
            )
        })
        .await
        .map_err(|_| ErrorData::internal_error("工作执行中断", None))?;
        Ok(result.unwrap_or_else(|e| failure(e).into()))
    }
}

async fn mcp(State(endpoint): State<Arc<Endpoint>>, mut request: Request) -> Response {
    let Some(token) = request.headers_mut().remove(header::AUTHORIZATION) else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let Some(token) = token.to_str().ok().and_then(|v| v.strip_prefix("Bearer ")) else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let terminal = request
        .headers()
        .get("x-orch-terminal")
        .and_then(|h| h.to_str().ok())
        .map(str::to_owned);
    let tools = if let Some(client) = token
        .strip_prefix(&endpoint.token)
        .and_then(|s| s.strip_prefix('.'))
    {
        if terminal.is_some()
            && request
                .headers()
                .get("x-orch-herdr")
                .and_then(|v| v.to_str().ok())
                != Some(access::herdr_endpoint().as_str())
        {
            return (
                StatusCode::CONFLICT,
                "Herdr 实例与 orch serve 不匹配，请核对 HC_SOCKET 和 HC_SESSION",
            )
                .into_response();
        }
        let Ok(client) = endpoint.client(client) else {
            return StatusCode::UNAUTHORIZED.into_response();
        };
        HttpTools {
            routes: endpoint.interactive.clone(),
            client: Some(client),
            endpoint,
            actor: Actor {
                address: terminal.clone(),
                ..user()
            },
            terminal,
            managed_target: None,
        }
    } else {
        let Ok(permit) = endpoint.permits.clone().acquire_owned().await else {
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        };
        let raw = token.to_owned();
        let home = endpoint.home.clone();
        let Ok(Ok((project, target, actor))) = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            access::managed(&home, &raw)
        })
        .await
        else {
            return StatusCode::UNAUTHORIZED.into_response();
        };
        HttpTools {
            routes: endpoint.managed.clone(),
            client: None,
            endpoint,
            terminal: actor.address.clone(),
            actor,
            managed_target: Some((project, target)),
        }
    };
    let service = StreamableHttpService::new(
        move || Ok(tools.clone()),
        Arc::new(LocalSessionManager::default()),
        StreamableHttpServerConfig::default()
            .with_legacy_session_mode(false)
            .with_json_response(true)
            .enforce_origin_validation(),
    );
    service.handle(request).await.into_response()
}

pub(crate) fn router(home: PathBuf, token: String) -> Router {
    let endpoint = Arc::new(Endpoint {
        home,
        token,
        interactive: routes(true),
        managed: routes(false),
        idle: Mutex::default(),
        clients: Mutex::default(),
        permits: Arc::new(tokio::sync::Semaphore::new(MAX_WORKERS)),
    });
    Router::new().route("/mcp", any(mcp)).with_state(endpoint)
}
