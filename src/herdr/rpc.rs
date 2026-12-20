use super::{pool, transport::Transport};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

pub struct Rpc {
    stream: Transport,
    id: u64,
    pub core: String,
    reusable: bool,
}

impl Rpc {
    pub fn connect(start: bool) -> Result<pool::Lease> {
        super::endpoint::check_endpoint(start)?;
        pool::acquire()
    }

    pub(super) fn healthy(&mut self) -> bool {
        self.reusable && self.stream.running()
    }

    pub(super) fn open() -> Result<Self> {
        let mut rpc = Rpc {
            stream: Transport::open()?,
            id: 0,
            core: String::new(),
            reusable: true,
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
        self.reusable = false;
        let timeout = if method == "terminal.send" { 90 } else { 12 };
        self.id += 1;
        let message = json!({"jsonrpc":"2.0","id":self.id,"method":method,"params":params});
        let mut bytes = serde_json::to_vec(&message)?;
        bytes.push(b'\n');
        self.stream
            .write(bytes)
            .with_context(|| format!("发送 {method} 失败"))?;
        let reply = self
            .receive(Duration::from_secs(timeout))?
            .with_context(|| format!("读取 {method} 回执超时"))?;
        ensure!(reply["id"] == self.id, "{method} 响应编号不匹配");
        ensure!(
            reply.get("error").is_some() ^ reply.get("result").is_some(),
            "无效的 RPC 回执"
        );
        self.reusable = true;
        if let Some(error) = reply.get("error") {
            let kind = error["data"]["kind"].as_str().unwrap_or("rpc_error");
            if method == "terminal.get" && kind == "not_found" {
                return Ok(Value::Null);
            }
            bail!("{method} [{kind}] {}", error["message"]);
        }
        reply.get("result").cloned().context("缺少 RPC 结果")
    }

    fn receive(&self, wait: Duration) -> Result<Option<Value>> {
        let Some(bytes) = self.stream.read(wait)? else {
            return Ok(None);
        };
        let msg: Value = serde_json::from_slice(&bytes)?;
        ensure!(msg["jsonrpc"] == "2.0", "无效 JSON-RPC 响应");
        Ok(Some(msg))
    }

    pub fn subscribe(start: bool) -> Result<(Subscription, Value)> {
        super::endpoint::check_endpoint(start)?;
        let mut rpc = Self::open()?;
        let snapshot = rpc.call("events.subscribe", json!({}))?;
        let sequence = snapshot["seq"].as_u64().context("缺少订阅序号")?;
        Ok((
            Subscription {
                rpc,
                sequence,
                last: Instant::now(),
            },
            snapshot,
        ))
    }
}

pub struct Subscription {
    rpc: Rpc,
    sequence: u64,
    last: Instant,
}

impl Subscription {
    pub fn core(&self) -> &str {
        &self.rpc.core
    }

    pub fn next(&mut self) -> Result<Value> {
        loop {
            if let Some(event) = self.poll(Duration::from_secs(35))? {
                return Ok(event);
            }
        }
    }

    pub fn poll(&mut self, wait: Duration) -> Result<Option<Value>> {
        let remaining = Duration::from_secs(35).saturating_sub(self.last.elapsed());
        let Some(mut msg) = self.rpc.receive(wait.min(remaining))? else {
            ensure!(
                self.last.elapsed() < Duration::from_secs(35),
                "Herdr 订阅超时"
            );
            return Ok(None);
        };
        self.last = Instant::now();
        let params = msg["params"].take();
        match msg["method"].as_str() {
            Some("heartbeat") => Ok(Some(Value::Null)),
            Some("missed") => bail!("订阅落后，重新核对快照"),
            Some("event") => {
                let seq = params["seq"].as_u64().context("事件缺少序号")?;
                if seq <= self.sequence {
                    return Ok(None);
                }
                self.sequence = seq;
                Ok(Some(params))
            }
            _ => bail!("未知 Herdr 通知"),
        }
    }
}
