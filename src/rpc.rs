//! Generation 1 JSON lines. A successful subscribe dedicates the stream to notifications.
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    env, fs,
    io::{self, BufRead, BufReader, Read, Write},
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};
use wait_timeout::ChildExt;

fn variable(name: &str) -> Option<PathBuf> {
    env::var_os(name)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
}

fn socket_path() -> Result<PathBuf> {
    if let Some(path) = variable("HC_SOCKET") {
        return Ok(path);
    }
    let home = variable("HOME").context("缺少 HOME，请通过 HC_SOCKET 指定地址")?;
    let config = variable("XDG_CONFIG_HOME")
        .unwrap_or_else(|| home.join(".config"))
        .join("herdr-core/config.toml");
    if config.try_exists()? {
        let settings = fs::read_to_string(config)?.parse::<toml::Table>()?;
        if let Some(path) = settings.get("socket").and_then(toml::Value::as_str) {
            return Ok(path.into());
        }
    }
    let session = env::var("HC_SESSION").unwrap_or_else(|_| "default".into());
    ensure!(
        !session.is_empty()
            && session
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-')),
        "无效 HC_SESSION"
    );
    let dir = match variable("XDG_RUNTIME_DIR") {
        Some(base) => base.join("herdr-core"),
        None => variable("XDG_STATE_HOME")
            .unwrap_or_else(|| home.join(".local/state"))
            .join("herdr-core")
            .join(&session),
    };
    Ok(dir.join(format!("{session}.sock")))
}

fn open(path: &Path, start: bool) -> Result<UnixStream> {
    match UnixStream::connect(path) {
        Ok(stream) => Ok(stream),
        Err(e)
            if start
                && matches!(
                    e.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
                ) =>
        {
            let mut child = Command::new("hc")
                .args(["server", "start"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .spawn()
                .context("请先启动 herdr-core 或检查 HC_SOCKET")?;
            if child.wait_timeout(Duration::from_secs(12))?.is_none() {
                let _ = child.kill();
                child.wait()?;
                bail!("启动 herdr-core 超时");
            }
            // Another orch may have started the same server concurrently.
            Ok(UnixStream::connect(path)?)
        }
        Err(e) => Err(e.into()),
    }
}

pub struct Rpc {
    stream: BufReader<UnixStream>,
    id: u64,
    pub core: String,
    pub path: PathBuf,
}

impl Rpc {
    pub fn connect(start: bool) -> Result<Self> {
        let path = socket_path()?;
        let socket = open(&path, start)
            .with_context(|| format!("连接 {} 失败，请核对 HC_SOCKET", path.display()))?;
        socket.set_read_timeout(Some(Duration::from_secs(12)))?;
        socket.set_write_timeout(Some(Duration::from_secs(12)))?;
        let mut rpc = Self {
            stream: BufReader::new(socket),
            id: 0,
            core: String::new(),
            path,
        };
        let hello = rpc.call("hello", json!({"generation":1,"framed":false}))?;
        ensure!(
            hello["generation"] == 1 && hello["framed"] == false,
            "不兼容的 herdr-core 协议"
        );
        rpc.core = hello["core"]["id"]
            .as_str()
            .context("缺少 core ID")?
            .to_owned();
        Ok(rpc)
    }

    pub fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        if method == "terminal.send" {
            self.stream
                .get_ref()
                .set_read_timeout(Some(Duration::from_secs(90)))?;
        }
        self.id += 1;
        let message = json!({"jsonrpc":"2.0","id":self.id,"method":method,"params":params});
        let mut bytes = serde_json::to_vec(&message)?;
        bytes.push(b'\n');
        self.stream
            .get_mut()
            .write_all(&bytes)
            .with_context(|| format!("发送 {method} 失败"))?;
        let reply = self
            .receive()
            .with_context(|| format!("读取 {method} 回执失败"))?;
        ensure!(reply["id"] == self.id, "{method} 响应编号不匹配");
        if let Some(error) = reply.get("error") {
            let kind = error["data"]["kind"].as_str().unwrap_or("rpc_error");
            if method == "terminal.get" && kind == "not_found" {
                return Ok(Value::Null);
            }
            bail!("{method} [{kind}] {}", error["message"]);
        }
        reply.get("result").cloned().context("缺少 RPC 结果")
    }

    fn receive(&mut self) -> Result<Value> {
        let mut bytes = Vec::new();
        self.stream
            .by_ref()
            .take(32 * 1024 * 1024)
            .read_until(b'\n', &mut bytes)?;
        ensure!(
            bytes.last() == Some(&b'\n'),
            "Herdr 连接中断或消息超过 32 MiB"
        );
        let msg: Value = serde_json::from_slice(&bytes)?;
        ensure!(msg["jsonrpc"] == "2.0", "无效 JSON-RPC 响应");
        Ok(msg)
    }

    pub fn subscribe(mut self) -> Result<(Subscription, Value)> {
        let snapshot = self.call("events.subscribe", json!({}))?;
        self.stream
            .get_ref()
            .set_read_timeout(Some(Duration::from_secs(35)))?;
        let sequence = snapshot["seq"].as_u64().context("缺少订阅序号")?;
        Ok((
            Subscription {
                rpc: self,
                sequence,
            },
            snapshot,
        ))
    }
}

pub struct Subscription {
    rpc: Rpc,
    sequence: u64,
}

impl Subscription {
    pub fn next(&mut self) -> Result<Value> {
        loop {
            let mut msg = self.rpc.receive()?;
            let params = msg["params"].take();
            match msg["method"].as_str() {
                Some("heartbeat") => return Ok(Value::Null),
                Some("missed") => bail!("订阅落后，重新核对快照"),
                Some("event") => {
                    let seq = params["seq"].as_u64().context("事件缺少序号")?;
                    if seq > self.sequence {
                        self.sequence = seq;
                        return Ok(params);
                    }
                }
                _ => bail!("未知 Herdr 通知"),
            }
        }
    }
}
