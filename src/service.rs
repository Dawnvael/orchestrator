//! One backend per user library. Both listeners share a lifetime, but each
//! transport owns its credentials, request limits and project selection.
mod instance;
pub(crate) mod manager;
pub(crate) mod navigation;

use crate::{mcp::http, platform, project, track};
use anyhow::{Context, Result, ensure};
use axum::{
    http::{HeaderMap, StatusCode},
    routing::{MethodRouter, post},
    serve::ListenerExt,
};
use instance::Instance;
pub(crate) use instance::{active_port, diagnose, ensure_running, port};
use std::{env, fs, io::Write, path::Path};
use tokio::{net::TcpListener, sync::watch};

#[derive(clap::Subcommand)]
pub enum Action {
    /// 查看后端进程和两个监听端口
    Status,
    /// 等待当前请求结束后停止后端
    Stop,
    /// 重启后台服务，更新本机授权链接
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

pub(crate) fn goal_url(scope: &project::Scope, target: crate::work::Id) -> Option<String> {
    let home = scope.home.as_deref()?;
    let instance = Instance::read(home, active_port(home)?).ok()?;
    Some(format!(
        "http://127.0.0.1:{}/projects/{}/goals/{target}",
        instance.web_port, scope.id
    ))
}

pub fn track(
    db: Option<&Path>,
    project: Option<String>,
    web_port: u16,
    no_open: bool,
    target: Option<crate::work::Id>,
) -> Result<()> {
    require_local_user()?;
    let path = project::database_path(db)?;
    let home = path.parent().context("缺少用户目录")?;
    let port = ensure_running(home, None, web_port)?;
    let instance = Instance::read(home, port)?;
    let selector = project.or_else(|| env::var("ORCH_PROJECT_ID").ok());
    let mut url = instance.web_url();
    let terminal = env::var("HC_TERMINAL_ID").ok();
    let (project, target) =
        crate::query::tracking::initial(&path, selector.as_deref(), terminal.as_deref(), target)?;
    if let Some(id) = project {
        url.push_str(&format!("?project={id}"));
    }
    if let Some(id) = target {
        url.push_str(&format!("&goal={id}"));
    }
    if no_open || !platform::desktop_available() {
        println!("{url}");
    } else if let Err(error) = platform::open_url(&url) {
        eprintln!("无法启动浏览器 · {error}，请打开以下本机链接");
        println!("{url}");
    }
    Ok(())
}

fn serve(home: &Path, web_port: u16) -> Result<()> {
    fs::create_dir_all(home)?;
    let home = home.canonicalize()?;
    let lock = platform::lock_file(home.join("serve.lock"))?;
    if let Err(error) = lock.try_lock() {
        if matches!(error, fs::TryLockError::WouldBlock)
            && env::var_os("ORCH_LOGIN_SERVICE").is_some()
        {
            return Ok(());
        }
        return Err(error).context("当前工作库已有 orch serve");
    }
    let port = port()?;
    let dir = home.join("http");
    if !dir.exists() {
        platform::create_private_dir(&dir)?;
    }
    ensure!(dir.symlink_metadata()?.is_dir(), "无效的服务目录");
    Instance::clear(&home)?;
    let token = http::secret(&home)?;
    let browser = dir.join("browser");
    if !browser.try_exists()? {
        platform::create_private_file(&browser)?.write_all(random()?.as_bytes())?;
    }
    ensure!(
        browser.symlink_metadata()?.is_file(),
        "无效的浏览器凭据文件"
    );
    let session = fs::read_to_string(browser)?;
    ensure!(
        session.len() == 32 && session.bytes().all(|b| b.is_ascii_hexdigit()),
        "浏览器凭据无效"
    );
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let mcp = TcpListener::bind(("127.0.0.1", port))
            .await
            .context("无法监听本机 MCP 端口")?;
        let saved_port = home.join("http/web-port");
        let preferred = if web_port != 0 {
            web_port
        } else {
            fs::read_to_string(&saved_port)
                .ok()
                .and_then(|s| s.parse::<u16>().ok())
                .unwrap_or(if port == 18765 { 18766 } else { 0 })
        };
        let web = match TcpListener::bind(("127.0.0.1", preferred)).await {
            Err(e) if web_port == 0 && e.kind() == std::io::ErrorKind::AddrInUse => {
                TcpListener::bind(("127.0.0.1", 0)).await?
            }
            result => result.context("无法监听本机追踪端口")?,
        };
        project::open_http(&home, None, None)?;
        let instance = Instance::new(port, web.local_addr()?.port())?;
        let web_app = track::router(
            home.join("orchestrator.sqlite3"),
            web.local_addr()?,
            &instance.web_key,
            &session,
        );
        let (shutdown, mut mcp_stop) = watch::channel(());
        let signal = shutdown.clone();
        #[cfg(unix)]
        let mut terminate =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
        tokio::spawn(async move {
            #[cfg(unix)]
            tokio::select! {
                _ = terminate.recv() => {},
                _ = tokio::signal::ctrl_c() => {},
            }
            #[cfg(windows)]
            if tokio::signal::ctrl_c().await.is_err() {
                return;
            }
            signal.send_replace(());
        });
        let mut web_stop = mcp_stop.clone();
        let mcp_app = http::router(home.clone(), token).route(
            "/_orch/stop",
            stop_route(instance.stop_key.clone(), shutdown),
        );
        if preferred != instance.web_port || web_port != 0 {
            if saved_port.try_exists()? {
                fs::remove_file(&saved_port)?;
            }
            write!(
                platform::create_private_file(&saved_port)?,
                "{}",
                instance.web_port
            )?;
        }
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
