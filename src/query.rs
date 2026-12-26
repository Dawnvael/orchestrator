//! Local readers without an identity retain the operator view. Explicit agents
//! see their assignments and only the review fields of direct reports.
mod continuation;
pub mod tracking;
use crate::{
    herdr::{Observation, Snapshot},
    store::Store,
    work::*,
};
use anyhow::{Result, ensure};
pub(crate) use continuation::Participation;
use std::collections::{BTreeMap, BTreeSet};

struct DirectReport {
    binding: Option<Binding>,
    pending_feedback_count: usize,
}

pub struct View {
    pub goals: Goals,
    full: BTreeSet<Id>,
    reports: BTreeMap<Id, DirectReport>,
}

impl View {
    pub fn load(store: &mut Store, actor: Option<&Actor>) -> Result<Self> {
        Self::visible(store.snapshot()?, actor)
    }

    pub fn for_target(
        store: &mut Store,
        actor: Option<&Actor>,
        id: Id,
        children: bool,
    ) -> Result<Self> {
        Self::visible(store.neighborhood(id, children)?, actor)
    }

    pub(crate) fn visible(mut goals: Goals, actor: Option<&Actor>) -> Result<Self> {
        let mut full = BTreeSet::new();
        for (&id, g) in &goals {
            if actor.is_none_or(|a| {
                (a.name == "user" && a.ticket.is_none()) || a.authorize(&g.owner, Some(g)).is_ok()
            }) {
                full.insert(id);
            }
        }
        ensure!(
            !actor.is_some_and(|a| a.ticket.is_some()) || !full.is_empty(),
            "当前终端不持有有效参与"
        );
        let mut reports = BTreeMap::new();
        goals.retain(|id, g| {
            if full.contains(id) {
                return true;
            }
            if !full.contains(&g.parent) {
                return false;
            }
            reports.insert(
                *id,
                DirectReport {
                    binding: g.binding.take(),
                    pending_feedback_count: g.pending.len(),
                },
            );
            *g = Goal::summary(g);
            true
        });
        Ok(Self {
            goals,
            full,
            reports,
        })
    }

    pub fn detail(&self, id: Id) -> Result<serde_json::Value> {
        use serde_json::json;
        let goal = self.get(id)?;
        let children = self
            .goals
            .iter()
            .filter(|(_, child)| child.parent == id)
            .map(|(&number, child)| {
                json!({
                    "id": number, "title":child.title, "phase":child.phase_key(),
                    "status":child.status(), "request":child.request(),"paused_by":child.paused_by,
                    "pending_feedback_count": self.pending_feedback_count(number)
                })
            })
            .collect::<Vec<_>>();
        let strategy = self.full(id).then(|| goal.effective_strategy());
        Ok(json!({
            "id":id, "parent":goal.parent, "owner":goal.owner,
            "title":goal.title,"slug":goal.slug,"check":goal.check,"why":goal.why,
            "status":goal.status(),"phase":goal.phase_key(),"plan":goal.plan,"feedback":goal.pending,
            "paused_by":goal.paused_by,"closed":goal.closed,
            "replacement":goal.replacement,"predecessor":goal.predecessor,
            "pending_feedback_count":self.pending_feedback_count(id),
            "result":goal.result,"evidence":goal.evidence,"request":goal.request(),
            "strategy":strategy.as_ref().map(|s| &s.resource.reference),
            "strategy_reason":strategy.as_ref().map(|s| &s.reason),
            "children":children,"role":goal.role_snapshot.as_ref().map(|role| &role.reference),
            "playbooks":goal.methods().map(|m| &m.path).collect::<Vec<_>>(),
            "playbook":goal.method.as_ref().map(|method| &method.path)
        }))
    }

    pub fn pending_feedback_count(&self, id: Id) -> usize {
        if let Some(report) = self.reports.get(&id) {
            return report.pending_feedback_count;
        }
        self.goals.get(&id).map_or(0, |goal| goal.pending.len())
    }

    // Keep credentials out of summaries, even when the observer can see the terminal status.
    fn binding(&self, id: Id) -> Option<&Binding> {
        self.goals
            .get(&id)?
            .binding
            .as_ref()
            .or_else(|| self.reports.get(&id)?.binding.as_ref())
    }

    pub fn terminal(&self, id: Id) -> Option<(&str, &str)> {
        self.binding(id)
            .map(|b| (b.host.as_str(), b.address.as_str()))
    }

    pub fn matches_terminal(&self, id: Id, core: &str, address: &str) -> bool {
        self.binding(id)
            .is_some_and(|b| b.core == core && b.address == address)
    }

    pub fn observe(&self, id: Id, snapshot: &Snapshot) -> Result<Observation> {
        let binding = self
            .binding(id)
            .ok_or_else(|| anyhow::anyhow!("目标未绑定终端"))?;
        let mut observation = snapshot.observe(binding)?;
        if !self.full(id) {
            observation.restrict_to_summary();
        }
        Ok(observation)
    }

    fn telemetry(&self, id: Id, snapshot: &Result<Snapshot>) -> Telemetry {
        let Ok(core) = snapshot else {
            return Telemetry::Unavailable;
        };
        match self.observe(id, core) {
            Ok(report) => Telemetry::Observed(Box::new(report)),
            Err(_) => Telemetry::Unknown,
        }
    }

    pub fn observed(&self, id: Id, snapshot: &std::cell::OnceCell<Result<Snapshot>>) -> Telemetry {
        if self.binding(id).is_none() {
            return Telemetry::Unbound;
        }
        self.telemetry(id, snapshot.get_or_init(|| Snapshot::query(false)))
    }

    pub fn runtime(&self, target: Id) -> Result<Vec<RuntimeEntry<'_>>> {
        self.get(target)?;
        let mut ids = vec![target];
        if self.full(target) {
            ids.extend(
                self.goals
                    .iter()
                    .filter_map(|(&id, g)| (g.parent == target).then_some(id)),
            );
        }
        // One read-only core query for the entire group. Unbound goals need no core.
        let snapshot = std::cell::OnceCell::new();
        let mut entries = Vec::with_capacity(ids.len());
        for id in ids {
            let g = self.get(id)?;
            let binding = self.binding(id);
            let telemetry = self.observed(id, &snapshot);
            entries.push(RuntimeEntry {
                goal: id,
                owner: &g.owner,
                work_status: g.status(),
                phase: g.phase_key(),
                paused_by: &g.paused_by,
                terminal: binding.map(|b| b.address.as_str()),
                host: binding.map(|b| b.host.as_str()),
                telemetry,
            });
        }
        Ok(entries)
    }

    pub fn full(&self, id: Id) -> bool {
        self.full.contains(&id)
    }

    pub fn get(&self, id: Id) -> Result<&Goal> {
        goal(&self.goals, id)
    }

    pub fn private(&self, id: Id) -> Result<&Goal> {
        ensure!(
            self.full(id),
            crate::fault::Fault::new("PERMISSION_DENIED", "仅本人或用户可读")
        );
        self.get(id)
    }
}

#[derive(serde::Serialize)]
pub struct RuntimeEntry<'a> {
    goal: Id,
    owner: &'a str,
    work_status: String,
    phase: &'static str,
    paused_by: &'a BTreeSet<Id>,
    terminal: Option<&'a str>,
    host: Option<&'a str>,
    #[serde(flatten)]
    pub(crate) telemetry: Telemetry,
}

#[derive(serde::Serialize)]
#[serde(tag = "state", rename_all = "lowercase")]
pub(crate) enum Telemetry {
    Unbound,
    Unknown,
    Unavailable,
    #[serde(untagged)]
    Observed(Box<Observation>),
}
