//! One immutable hc environment per orch process. Each checkout owns the
//! entire request/response stream. Subscriptions never enter this pool.
use super::rpc::Rpc;
use anyhow::{Result, ensure};
use std::{
    ops::{Deref, DerefMut},
    sync::{Condvar, Mutex},
    time::{Duration, Instant},
};

pub const LIMIT: usize = 4;
pub const IDLE: Duration = Duration::from_secs(60);

struct Pool {
    idle: Vec<(Instant, Rpc)>,
    leased: usize,
    core: Option<String>,
    reaping: bool,
}

static POOL: Mutex<Pool> = Mutex::new(Pool {
    idle: Vec::new(),
    leased: 0,
    core: None,
    reaping: false,
});
static AVAILABLE: Condvar = Condvar::new();

pub struct Lease(Option<Rpc>);

impl Deref for Lease {
    type Target = Rpc;
    fn deref(&self) -> &Rpc {
        self.0.as_ref().unwrap()
    }
}
impl DerefMut for Lease {
    fn deref_mut(&mut self) -> &mut Rpc {
        self.0.as_mut().unwrap()
    }
}

pub fn acquire() -> Result<Lease> {
    let (mut pool, _) = AVAILABLE
        .wait_timeout_while(POOL.lock().unwrap(), Duration::from_secs(12), |p| {
            p.leased >= LIMIT
        })
        .unwrap();
    ensure!(pool.leased < LIMIT, "等待 Herdr 连接超时");
    pool.leased += 1;
    let mut lease = Lease(None);
    while let Some((since, mut rpc)) = pool.idle.pop() {
        if since.elapsed() < IDLE && rpc.healthy() {
            lease.0 = Some(rpc);
            return Ok(lease);
        }
    }
    drop(pool);
    let rpc = Rpc::open()?;
    let mut pool = POOL.lock().unwrap();
    if pool.core.as_ref() != Some(&rpc.core) {
        pool.idle.clear();
        pool.core = Some(rpc.core.clone());
    }
    lease.0 = Some(rpc);
    Ok(lease)
}

impl Drop for Lease {
    fn drop(&mut self) {
        let mut pool = POOL.lock().unwrap();
        pool.leased -= 1;
        if let Some(mut rpc) = self.0.take()
            && rpc.healthy()
            && pool.core.as_ref() == Some(&rpc.core)
        {
            pool.idle.push((Instant::now(), rpc));
            if !pool.reaping {
                pool.reaping = std::thread::Builder::new()
                    .name("hc-idle".into())
                    .spawn(reap)
                    .is_ok();
            }
        }
        AVAILABLE.notify_one();
    }
}

fn reap() {
    loop {
        let delay = {
            let mut pool = POOL.lock().unwrap();
            pool.idle.retain(|(since, _)| since.elapsed() < IDLE);
            let Some((first, _)) = pool.idle.first() else {
                pool.reaping = false;
                return;
            };
            IDLE.saturating_sub(first.elapsed())
        };
        std::thread::sleep(delay);
    }
}

pub fn close_idle() {
    POOL.lock().unwrap().idle.clear();
}
