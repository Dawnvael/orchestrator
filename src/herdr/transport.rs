//! A single plain JSON-lines channel. Blocking pipe I/O stays off the caller's
//! thread so a stalled proxy cannot hold a queue lock indefinitely.
use anyhow::{Context, Result, ensure};
use std::{
    io::{BufRead, BufReader, Read, Write},
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender},
    thread,
    time::Duration,
};

type WriteRequest = (Vec<u8>, SyncSender<std::io::Result<()>>);

pub struct Transport {
    child: Child,
    writer: SyncSender<WriteRequest>,
    reader: Receiver<Result<Vec<u8>>>,
}

impl Transport {
    pub fn open() -> Result<Self> {
        let mut child = Command::new(super::executable()?)
            .arg("connect")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .context("无法启动 hc connect")?;
        let mut input = child.stdin.take().unwrap();
        let mut output = BufReader::new(child.stdout.take().unwrap());
        let (writer, requests) = mpsc::sync_channel::<WriteRequest>(1);
        let (responses, reader) = mpsc::sync_channel(2);
        let transport = Self {
            child,
            writer,
            reader,
        };
        thread::Builder::new().name("hc-in".into()).spawn(move || {
            for (bytes, ack) in requests {
                if ack.send(input.write_all(&bytes)).is_err() {
                    break;
                }
            }
        })?;
        thread::Builder::new()
            .name("hc-out".into())
            .spawn(move || {
                loop {
                    let message = read_line(&mut output);
                    let failed = message.is_err();
                    if responses.send(message).is_err() || failed {
                        break;
                    }
                }
            })?;
        Ok(transport)
    }

    pub fn running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    pub fn write(&self, bytes: Vec<u8>) -> Result<()> {
        let (tx, rx) = mpsc::sync_channel(1);
        self.writer
            .try_send((bytes, tx))
            .map_err(|_| anyhow::anyhow!("hc 输入流不可用"))?;
        rx.recv_timeout(Duration::from_secs(12))
            .context("hc 写入超时或已退出")??;
        Ok(())
    }

    pub fn read(&self, wait: Duration) -> Result<Option<Vec<u8>>> {
        match self.reader.recv_timeout(wait) {
            Ok(message) => message.map(Some),
            Err(RecvTimeoutError::Timeout) => Ok(None),
            Err(RecvTimeoutError::Disconnected) => anyhow::bail!("hc connect 已退出"),
        }
    }
}

fn read_line(reader: &mut impl BufRead) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader
        .take(32 * 1024 * 1024)
        .read_until(b'\n', &mut bytes)?;
    ensure!(
        bytes.last() == Some(&b'\n'),
        "Herdr 连接中断或消息超过 32 MiB"
    );
    Ok(bytes)
}

impl Drop for Transport {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
