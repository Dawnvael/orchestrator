//! One backend per user library. Both listeners share a lifetime, but each
//! transport owns its credentials, request limits and project selection.
mod instance;

use crate::{mcp::http, platform, project, track};
use anyhow::{Context, Result, ensure};
use axum::{
    http::{HeaderMap, StatusCode},
    routing::{MethodRouter, post},
    serve::ListenerExt,
};
use instance::Instance;
pub(crate) use instance::{active_port, diagnose, ensure_running, port};
use std::{env, fs, path::Path};
use tokio::{net::TcpListener, sync::watch};

#[derive(clap::Subcommand)]
pub enum Action {
    /// 查看后端进程和两个监听端口
    Status,
    /// 等待当前请求结束后停止后端
    Stop,
    /// 重启后台服务，重新生成追踪地址
    Restart,
}

pub(crate) fn random() -> Result<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|e| anyhow::anyhow!("无法生成随机标识: {e}"))?;
    Ok(format!("{:032x}", u128::from_be_bytes(bytes)))
}

pub(crate) fn require_local_user() -> Result<()> {
    ensure!(
        ["ORCH_TICKET", "ORCH_MANAGED", "ORCH_RUN", "ORCH_ACTOR"]
            .iter()
            .all(|k| env::var_os(k).is_none()),
        "托管进程不能使用用户入口"
    );
    Ok(())
}

pub fn run(action: Option<Action>, web_port: Option<u16>) -> Result<()> {
    require_local_user()?;
    let home = project::home()?;
    ensure!(
        web_port.is_none() || matches!(action, None | Some(Action::Restart)),
        "--web-port 仅用于启动或重启"
    );
    match action {
        Some(Action::Status) => diagnose(&home),
        Some(Action::Stop) => instance::stop(&home),
        Some(Action::Restart) => instance::restart(&home, web_port),
        None => serve(&home, web_port.unwrap_or(0)),
    }
}

pub fn track(
    db: Option<&Path>,
    project: Option<String>,
    web_port: u16,
    no_open: bool,
) -> Result<()> {
    require_local_user()?;
    let path = project::database_path(db)?;
    let home = path.parent().context("缺少用户目录")?;
    let port = ensure_running(home, None, web_port)?;
    let instance = Instance::read(home, port)?;
    let selector = project.or_else(|| env::var("ORCH_PROJECT_ID").ok());
    let mut url = instance.web_url();
    if let Some(id) = track::initial_project(&path, selector.as_deref())? {
        url.push_str(&format!("?project={id}"));
    }
    println!("{url}");
    if !no_open && let Err(e) = platform::open(&url) {
        eprintln!("无法打开浏览器，请手动打开上方地址 · {e}");
    }
    Ok(())
}

fn serve(home: &Path, web_port: u16) -> Result<()> {
    fs::create_dir_all(home)?;
    let home = home.canonicalize()?;
    let lock = platform::lock_file(home.join("serve.lock"))?;
    lock.try_lock().context("当前工作库已有 orch serve")?;
    let port = port()?;
    let dir = home.join("http");
    if !dir.exists() {
        platform::create_private_dir(&dir)?;
    }
    ensure!(dir.symlink_metadata()?.is_dir(), "无效的服务目录");
    Instance::clear(&home)?;
    let token = http::secret(&home)?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let mcp = TcpListener::bind(("127.0.0.1", port))
            .await
            .context("无法监听本机 MCP 端口")?;
        let web = TcpListener::bind(("127.0.0.1", web_port))
            .await
            .context("无法监听本机追踪端口")?;
        project::open_http(&home, None, None)?;
        let instance = Instance::new(port, web.local_addr()?.port())?;
        let web_app = track::router(
            home.join("orchestrator.sqlite3"),
            web.local_addr()?,
            &instance.web_key,
        );
        let (shutdown, mut mcp_stop) = watch::channel(());
        let mut web_stop = mcp_stop.clone();
        let mcp_app = http::router(home.clone(), token).route(
            "/_orch/stop",
            stop_route(instance.stop_key.clone(), shutdown),
        );
        instance.publish(&home)?;
        eprintln!(
            "Orchestrator · {} · Web 127.0.0.1:{}",
            http::url(port),
            instance.web_port
        );
        let mcp = mcp.tap_io(|socket| {
            let _ = socket.set_nodelay(true);
        });
        let mcp_server = axum::serve(mcp, mcp_app).with_graceful_shutdown(async move {
            let _ = mcp_stop.changed().await;
        });
        let web_server = axum::serve(web, web_app).with_graceful_shutdown(async move {
            let _ = web_stop.changed().await;
        });
        let result = tokio::try_join!(mcp_server, web_server);
        Instance::clear(&home)?;
        result?;
        Ok(())
    })
}

// A separate per-launch capability keeps both MCP identities and Web links
// out of service administration. Draining waits for both listeners.
fn stop_route(key: String, shutdown: watch::Sender<()>) -> MethodRouter {
    post(move |headers: HeaderMap| async move {
        if headers
            .get("x-orch-control")
            .is_none_or(|value| value != key.as_str())
        {
            return StatusCode::FORBIDDEN;
        }
        shutdown.send_replace(());
        StatusCode::NO_CONTENT
    })
}
