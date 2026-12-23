//! Discovery and lifecycle for the local backend. Only the process holding
//! serve.lock publishes endpoints. start.lock serializes background launches.
use super::random;
use crate::{mcp::http, platform};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    env, fs,
    io::{Read, Write},
    net::TcpStream,
    path::Path,
    process::{Command, Stdio},
    time::Duration,
};

pub fn port() -> Result<u16> {
    let port = match env::var("ORCH_PORT") {
        Ok(raw) => raw.parse().context("ORCH_PORT 无效")?,
        Err(env::VarError::NotPresent) => 18765,
        Err(e) => return Err(e.into()),
    };
    ensure!(port > 0, "需要固定的本机端口");
    Ok(port)
}

#[derive(Serialize, Deserialize)]
pub(super) struct Instance {
    pid: u32,
    mcp_port: u16,
    pub web_port: u16,
    pub web_key: String,
    pub stop_key: String,
}

impl Instance {
    pub fn new(mcp_port: u16, web_port: u16) -> Result<Self> {
        Ok(Self {
            pid: std::process::id(),
            mcp_port,
            web_port,
            web_key: random()?,
            stop_key: random()?,
        })
    }

    pub fn clear(home: &Path) -> Result<()> {
        for name in ["http/port", "http/service.json"] {
            let path = home.join(name);
            if path.try_exists()? {
                fs::remove_file(path)?;
            }
        }
        Ok(())
    }

    pub fn publish(&self, home: &Path) -> Result<()> {
        let file = platform::create_private_file(&home.join("http/service.json"))?;
        serde_json::to_writer(file, self)?;
        // Keep the original port file as the last readiness marker for older hosts.
        write!(
            platform::create_private_file(&home.join("http/port"))?,
            "{}",
            self.mcp_port
        )?;
        Ok(())
    }

    pub fn read(home: &Path, port: u16) -> Result<Self> {
        let path = home.join("http/service.json");
        ensure!(
            path.is_file() && !path.is_symlink(),
            "当前后端缺少 Web 信息，请结束旧版 orch serve 后重试"
        );
        let instance: Self = serde_json::from_slice(&fs::read(path)?)?;
        ensure!(
            instance.mcp_port == port
                && instance.web_port != 0
                && [&instance.web_key, &instance.stop_key]
                    .iter()
                    .all(|key| key.len() == 32 && key.bytes().all(|b| b.is_ascii_hexdigit())),
            "后端运行信息无效"
        );
        Ok(instance)
    }

    pub fn web_url(&self) -> String {
        format!("http://127.0.0.1:{}/{}/", self.web_port, self.web_key)
    }

    fn shutdown(&self, home: &Path) -> Result<()> {
        let mut socket = connect(self.mcp_port)?;
        socket.set_read_timeout(Some(Duration::from_secs(2)))?;
        write!(
            socket,
            "POST /_orch/stop HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nX-Orch-Control: {}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            self.mcp_port, self.stop_key
        )?;
        let mut status = [0; 12];
        socket.read_exact(&mut status)?;
        ensure!(&status == b"HTTP/1.1 204", "后端拒绝停止请求");
        for _ in 0..250 {
            if !locked(home) {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(40));
        }
        bail!("后端仍在等待请求结束，请稍后查看 orch serve status")
    }
}

fn locked(home: &Path) -> bool {
    fs::File::open(home.join("serve.lock"))
        .is_ok_and(|file| matches!(file.try_lock_shared(), Err(fs::TryLockError::WouldBlock)))
}

pub(crate) fn active_port(home: &Path) -> Option<u16> {
    if !locked(home) {
        return None;
    }
    fs::read_to_string(home.join("http/port"))
        .ok()?
        .parse()
        .ok()
}

fn connect(port: u16) -> std::io::Result<TcpStream> {
    TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_millis(300))
}

pub fn diagnose(home: &Path) -> Result<()> {
    let Some(active) = active_port(home) else {
        println!(
            "HTTP MCP · {} · 离线，首次连接时按需启动",
            http::url(port()?)
        );
        return Ok(());
    };
    connect(active).context("MCP 端口未就绪")?;
    println!("HTTP MCP · {} · 在线", http::url(active));
    let instance = Instance::read(home, active)?;
    connect(instance.web_port).context("Web 端口未就绪")?;
    println!(
        "Web · 127.0.0.1:{} · 在线 · PID {} · orch track 打开",
        instance.web_port, instance.pid
    );
    Ok(())
}

fn start_lock(home: &Path) -> Result<fs::File> {
    fs::create_dir_all(home)?;
    let file = platform::lock_file(home.join("start.lock"))?;
    file.lock()?;
    Ok(file)
}

pub fn stop(home: &Path) -> Result<()> {
    let _lock = start_lock(home)?;
    if let Some(port) = active_port(home) {
        Instance::read(home, port)?.shutdown(home)?;
        println!("后端已停止");
    } else {
        println!("后端未运行");
    }
    Ok(())
}

pub fn restart(home: &Path, web_port: Option<u16>) -> Result<()> {
    let _lock = start_lock(home)?;
    let current = active_port(home)
        .map(|p| Instance::read(home, p))
        .transpose()?;
    let port = current.as_ref().map(|i| i.mcp_port).map_or_else(port, Ok)?;
    let previous_web = current.as_ref().map_or(0, |i| i.web_port);
    let web_port = web_port.unwrap_or(previous_web);
    // Reject an unavailable replacement before asking a healthy server to drain.
    if web_port != 0 && web_port != previous_web {
        ensure!(port != web_port, "MCP 需要独立的固定端口");
        std::net::TcpListener::bind(("127.0.0.1", web_port)).context("无法监听本机追踪端口")?;
    }
    if let Some(instance) = current {
        instance.shutdown(home)?;
    }
    launch(home, port, web_port)?;
    diagnose(home)
}

pub(crate) fn ensure_running(home: &Path, requested: Option<u16>, web_port: u16) -> Result<u16> {
    let _lock = start_lock(home)?;
    if let Some(active) = active_port(home) {
        ensure!(
            requested.is_none_or(|p| p == active),
            "工作库已在 MCP 端口 {active} 运行，请核对 ORCH_PORT"
        );
        connect(active).context("已有服务未就绪，请查看 orch serve status")?;
        if web_port != 0 {
            let current = Instance::read(home, active)?.web_port;
            ensure!(
                current == web_port,
                "Web 正在使用端口 {current}，如需切换请执行 orch serve restart --web-port {web_port}"
            );
        }
        return Ok(active);
    }
    let port = requested.map_or_else(port, Ok)?;
    launch(home, port, web_port)?;
    Ok(port)
}

fn launch(home: &Path, port: u16, web_port: u16) -> Result<()> {
    ensure!(port > 0 && port != web_port, "MCP 需要独立的固定端口");
    let mut cmd = Command::new(env::current_exe()?);
    cmd.args(["serve", "--web-port", &web_port.to_string()])
        .env("ORCH_HOME", home)
        .env("ORCH_PORT", port.to_string())
        .env_remove("HC_TERMINAL_ID")
        .env_remove("ORCH_PROJECT_ID")
        .env_remove("ORCH_DB")
        .current_dir(home)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut child = platform::background(&mut cmd)?;
    for _ in 0..150 {
        // A crash can leave endpoint files behind until the new owner clears them.
        if active_port(home) == Some(port)
            && Instance::read(home, port).is_ok_and(|instance| instance.pid == child.id())
            && connect(port).is_ok()
        {
            return Ok(());
        }
        if child.try_wait()?.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    bail!("后端启动失败，请检查端口或运行 orch serve --web-port {web_port}")
}
