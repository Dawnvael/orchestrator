//! A single dispatcher owns the subscription for a database/Core pair.
//! SQLite stays authoritative. The snapshot only selects candidates for a
//! fresh identity, idle and queue check in the sender.
use crate::{
    herdr::{
        AgentState, Snapshot, State, pool,
        rpc::{Rpc, Subscription},
    },
    platform,
    project::Scope,
    store::Store,
    work::{Binding, Id},
};
use anyhow::{Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque, btree_map::Entry},
    fs::{File, TryLockError},
    path::Path,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const SCAN: Duration = Duration::from_millis(500);
const SENDING: Duration = Duration::from_millis(10);

pub(super) fn try_lock(path: &str, core: &str) -> Result<Option<File>> {
    let digest = Sha256::digest(core.as_bytes());
    let file = platform::lock_file(format!("{path}.dispatcher.{digest:x}.lock"))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(e)) => Err(e.into()),
    }
}

type Key = (i64, Id);

struct Task {
    scope: Scope,
    binding: Binding,
    retry: Instant,
    failures: u32,
}

#[derive(Default)]
struct Queue {
    projects: BTreeMap<i64, Store>,
    tasks: BTreeMap<Key, Task>,
    order: VecDeque<Key>,
    routes: BTreeMap<String, Vec<Key>>,
    live: BTreeSet<Key>,
    ready: BTreeSet<Key>,
    running: BTreeMap<Key, (String, JoinHandle<Result<bool>>)>,
}

impl Queue {
    fn scan(&mut self, db: &Store, core: &str) -> Result<()> {
        let scopes = db.pending_scopes()?;
        self.projects
            .retain(|id, _| scopes.iter().any(|s| s.id == *id));
        let mut next = BTreeMap::new();
        self.routes.clear();
        self.live.clear();
        self.ready.clear();
        for scope in scopes {
            let project = match self.projects.entry(scope.id) {
                Entry::Occupied(e) => e.into_mut(),
                Entry::Vacant(e) => e.insert(Store::open_existing(Path::new(db.path()?), &scope)?),
            };
            for (target, binding) in project.pending_bindings(core)? {
                let key = (scope.id, target);
                let task = self
                    .tasks
                    .remove(&key)
                    .filter(|task| task.binding == binding)
                    .unwrap_or_else(|| Task {
                        scope: scope.clone(),
                        binding,
                        retry: Instant::now(),
                        failures: 0,
                    });
                self.routes
                    .entry(task.binding.address.clone())
                    .or_default()
                    .push(key);
                next.insert(key, task);
            }
        }
        self.order.retain(|key| next.contains_key(key));
        let existing: BTreeSet<_> = self.order.iter().copied().collect();
        self.order
            .extend(next.keys().filter(|key| !existing.contains(key)));
        self.tasks = next;
        Ok(())
    }

    fn refresh(&mut self, snapshot: &Snapshot, address: Option<&str>) {
        let keys = match address {
            Some(addr) => self.routes.get(addr).cloned().unwrap_or_default(),
            None => self.order.iter().copied().collect(),
        };
        for key in keys {
            self.live.remove(&key);
            self.ready.remove(&key);
            let binding = &self.tasks[&key].binding;
            let Ok(info) = snapshot.observe(binding) else {
                continue;
            };
            if info.state == State::Live {
                self.live.insert(key);
                if !crate::host::delivery(&binding.host).requires_idle()
                    || info.status == Some(AgentState::Idle)
                {
                    self.ready.insert(key);
                }
            }
        }
    }

    fn collect(&mut self) {
        let finished: Vec<_> = self
            .running
            .iter()
            .filter(|(_, (_, job))| job.is_finished())
            .map(|(key, _)| *key)
            .collect();
        for key in finished {
            let (_, job) = self.running.remove(&key).unwrap();
            let sent = matches!(job.join(), Ok(Ok(true)));

            if let Some(task) = self.tasks.get_mut(&key) {
                if sent {
                    // A later queue scan picks up any remainder or concurrently enqueued rows.
                    self.ready.remove(&key);
                    task.retry = Instant::now() + SCAN;
                    task.failures = 0;
                } else {
                    task.retry = Instant::now() + Duration::from_secs(1 << task.failures.min(3));
                    task.failures = task.failures.saturating_add(1);
                }
            }
        }
    }

    fn schedule(&mut self, path: &Path) -> Result<()> {
        if self.ready.is_empty() {
            return Ok(());
        }
        for _ in 0..self.order.len() {
            if self.running.len() == pool::LIMIT {
                break;
            }
            let key = self.order.pop_front().unwrap();
            self.order.push_back(key);
            let task = &self.tasks[&key];
            let binding = &task.binding;
            if !self.ready.contains(&key)
                || task.retry > Instant::now()
                || self.running.contains_key(&key)
                || self
                    .running
                    .values()
                    .any(|(address, _)| address == &binding.address)
            {
                continue;
            }
            let path = path.to_owned();
            let scope = task.scope.clone();
            let recipient = binding.clone();
            let job = thread::Builder::new()
                .name("orch-send".into())
                .spawn(move || {
                    let mut db = Store::open_existing(&path, &scope)?;
                    super::deliver(&mut db, key.1, &recipient)
                })?;
            self.running.insert(key, (binding.address.clone(), job));
        }
        Ok(())
    }
}

impl Drop for Queue {
    fn drop(&mut self) {
        for (_, job) in std::mem::take(&mut self.running).into_values() {
            let _ = job.join();
        }
    }
}

struct Watch {
    events: Subscription,
    snapshot: Snapshot,
}

impl Watch {
    fn open(core: &str) -> Result<Self> {
        let (events, initial) = Rpc::subscribe(false)?;
        ensure!(events.core() == core, "hc 实例已变化");
        Ok(Self {
            events,
            snapshot: Snapshot::from_list(core.to_owned(), initial)?,
        })
    }

    fn update(&mut self, queue: &mut Queue) -> Result<()> {
        let wait = if queue.running.is_empty() {
            SCAN
        } else {
            SENDING
        };
        if let Some(event) = self.events.poll(wait)?
            && let Some(address) = event["terminal"].as_str()
        {
            self.snapshot.apply_event(address, &event)?;
            queue.refresh(&self.snapshot, Some(address));
        }
        Ok(())
    }
}

fn busy(error: &anyhow::Error) -> bool {
    matches!(error.downcast_ref::<rusqlite::Error>(),
        Some(rusqlite::Error::SqliteFailure(err, _))
        if matches!(err.code,rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked))
}

fn dispatch(db: &Store, core: &str, queue: &mut Queue) -> Result<()> {
    let path = Path::new(db.path()?);
    let mut watch: Option<Watch> = None;
    let mut last_active = Instant::now();
    let mut scan = Instant::now();
    let mut backoff = 1;
    while path.exists() {
        queue.collect();
        if Instant::now() >= scan {
            match queue.scan(db, core) {
                Err(error) if busy(&error) => {
                    thread::sleep(SCAN);
                    continue;
                }
                result => result?,
            }
            if let Some(current) = &watch {
                queue.refresh(&current.snapshot, None);
            }
            scan = Instant::now() + SCAN;
        }
        if queue.tasks.is_empty() && queue.running.is_empty() {
            watch = None;
            if last_active.elapsed() >= pool::IDLE {
                break;
            }
            thread::sleep(SCAN);
            continue;
        }
        let connected = match watch.take() {
            Some(current) => Ok(current),
            None => Watch::open(core).inspect(|current| queue.refresh(&current.snapshot, None)),
        };
        if let Ok(mut current) = connected {
            queue.schedule(path)?;
            if !queue.live.is_empty() || !queue.running.is_empty() {
                last_active = Instant::now();
            } else if last_active.elapsed() >= pool::IDLE {
                break;
            }
            if current.update(queue).is_ok() {
                watch = Some(current);
                backoff = 1;
                continue;
            }
        }
        if queue.running.is_empty() && last_active.elapsed() >= pool::IDLE {
            break;
        }
        thread::sleep(Duration::from_secs(backoff));
        backoff = (backoff * 2).min(8);
    }
    Ok(())
}

pub fn run(db: Store, core: &str) -> Result<()> {
    let path = Path::new(db.path()?);
    while let Some(lock) = try_lock(db.path()?, core)? {
        let mut queue = Queue::default();
        dispatch(&db, core, &mut queue)?;
        drop(lock);
        if !path.exists() {
            break;
        }
        // A concurrent enqueue might have observed our lock after the final scan.
        let old = std::mem::take(&mut queue.tasks);
        queue.scan(&db, core)?;
        if queue.tasks.iter().all(|(key, task)| {
            old.get(key)
                .is_some_and(|prior| prior.binding == task.binding)
        }) {
            break;
        }
    }
    Ok(())
}
