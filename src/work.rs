//! Work rules and facts. No terminal processes or database handles.
pub mod control;
mod fact;
mod rules;

pub use fact::{Fact, WorkItem};
pub use rules::{Actor, Change, Decision, GoalReader, validate_participation};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub type Id = i64;
pub type Goals = BTreeMap<Id, Goal>;

#[derive(Serialize, Deserialize)]
pub struct Receipt {
    pub target: Id,
    pub event: Id,
    pub action: String,
    pub recipient: Option<Id>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strategy: Option<Strategy>,
}

pub(crate) use crate::pack::Resource;

pub use crate::binding::Binding;

/// Session identity is independent of review. Resuming must keep the outstanding request.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
#[serde(from = "ReviewV1", into = "ReviewV1")]
enum Review {
    #[default]
    Open,
    Pending(Id),
    Accepted,
}

// Keep existing databases readable by both old and new clients.
#[derive(Serialize, Deserialize)]
struct ReviewV1 {
    done: bool,
    request: Option<Id>,
}

impl From<ReviewV1> for Review {
    fn from(row: ReviewV1) -> Self {
        if row.done {
            Self::Accepted
        } else {
            row.request.map_or(Self::Open, Self::Pending)
        }
    }
}

impl From<Review> for ReviewV1 {
    fn from(review: Review) -> Self {
        Self {
            done: matches!(review, Review::Accepted),
            request: match review {
                Review::Pending(id) => Some(id),
                _ => None,
            },
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Phase {
    Closed,
    Assigned,
    Active,
    InReview(Id),
    Accepted,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Method {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    pub pack_version: Option<String>,
    pub version: String,
    pub reason: String,
    pub content: String,
}

impl Method {
    pub fn selected(resource: Resource, reason: String) -> Self {
        Self {
            path: resource.reference,
            source: resource.source,
            reason,
            revision: resource.revision,
            version: resource.version,
            pack_version: Some(resource.pack_version),
            content: resource.content,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Session {
    pub session: String,
    pub role_snapshot: Option<Resource>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub terminal: Option<Binding>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Strategy {
    #[serde(flatten)]
    pub resource: Resource,
    pub reason: String,
}

#[derive(Default, Debug, Serialize, Deserialize)]
pub struct Goal {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strategy: Option<Strategy>,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slug: Option<String>,
    pub owner: String,
    pub check: String,
    pub parent: Id,
    pub why: String,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub paused_by: BTreeSet<Id>,
    #[serde(default)]
    pub closed: bool,
    #[serde(default)]
    pub replacement: Option<Id>,
    #[serde(default)]
    pub predecessor: Option<Id>,
    #[serde(flatten)]
    review: Review,
    pub session: Option<String>,
    pub binding: Option<Binding>,
    pub method: Option<Method>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    previous: Vec<Method>,
    pub role_snapshot: Option<Resource>,
    pub plan: String,
    pub pending: BTreeMap<Id, String>,
    pub result: String,
    pub evidence: String,
}

pub fn goal(goals: &Goals, id: Id) -> Result<&Goal> {
    goals.get(&id).with_context(|| format!("找不到目标 G{id}"))
}

impl Goal {
    // Goals created before strategy snapshots use the built-in guidance.
    pub fn effective_strategy(&self) -> Strategy {
        self.strategy.clone().unwrap_or_else(|| Strategy {
            resource: Resource::balanced(),
            reason: "旧目标沿用内置策略".into(),
        })
    }

    pub fn summary(g: &Self) -> Self {
        Self {
            title: g.title.clone(),
            slug: g.slug.clone(),
            owner: g.owner.clone(),
            check: g.check.clone(),
            parent: g.parent,
            why: g.why.clone(),
            review: g.review,
            paused_by: g.paused_by.clone(),
            closed: g.closed,
            replacement: g.replacement,
            predecessor: g.predecessor,
            session: g.session.as_ref().map(|_| "已认领".into()),
            result: g.result.clone(),
            evidence: g.evidence.clone(),

            ..Self::default()
        }
    }

    pub fn methods(&self) -> impl Iterator<Item = &Method> {
        self.previous.iter().chain(self.method.iter())
    }

    fn remove_method(&mut self, path: &str) {
        self.previous.retain(|m| m.path != path);
        if self.method.as_ref().is_some_and(|m| m.path == path) {
            self.method = self.previous.pop();
        }
    }

    fn phase(&self) -> Phase {
        if self.closed {
            return Phase::Closed;
        }
        match self.review {
            Review::Accepted => Phase::Accepted,
            Review::Pending(id) => Phase::InReview(id),
            Review::Open if self.session.is_some() => Phase::Active,
            Review::Open => Phase::Assigned,
        }
    }

    pub fn paused(&self) -> bool {
        !self.paused_by.is_empty()
    }

    pub fn running_allowed(&self) -> bool {
        !self.done() && !self.closed && !self.paused()
    }

    pub fn ensure_open(&self) -> Result<()> {
        ensure!(
            !self.closed,
            crate::fault::Fault::new("GOAL_ENDED", "目标已关闭")
        );
        ensure!(
            !self.done(),
            crate::fault::Fault::new("GOAL_ENDED", "目标已完成")
        );
        Ok(())
    }

    pub fn ensure_running(&self) -> Result<()> {
        self.ensure_open()?;
        ensure!(
            !self.paused(),
            crate::fault::Fault::new("GOAL_PAUSED", "目标已暂停")
        );
        Ok(())
    }

    pub fn done(&self) -> bool {
        matches!(self.phase(), Phase::Accepted)
    }

    pub fn request(&self) -> Option<Id> {
        match self.phase() {
            Phase::InReview(request) => Some(request),
            _ => None,
        }
    }

    /// Pausing is orthogonal to the delivery phase, including pending reviews.
    pub fn phase_key(&self) -> &'static str {
        match self.phase() {
            Phase::Closed => "closed",
            Phase::Assigned => "waiting",
            Phase::Active => "active",
            Phase::InReview(_) => "review",
            Phase::Accepted => "done",
        }
    }

    pub fn status(&self) -> String {
        let mut status = match self.phase() {
            Phase::Closed => self
                .replacement
                .map_or_else(|| "已取消".into(), |id| format!("已由 G{id} 替代")),
            Phase::Assigned => "待认领".into(),
            Phase::Active => "进行中".into(),
            Phase::InReview(request) => format!("待验收 #{request}"),
            Phase::Accepted => "完成".into(),
        };
        if self.paused() {
            let sources = self
                .paused_by
                .iter()
                .map(|id| format!("G{id}"))
                .collect::<Vec<_>>();
            status.push_str(&format!(" · 已暂停（{}）", sources.join("、")));
        }
        if let Some(old) = self.predecessor {
            status.push_str(&format!(" · 承接 G{old}"));
        }
        status
    }

    fn parent_goal<T>(&self, read: impl FnOnce(Id) -> Result<T>) -> Result<Option<T>> {
        (self.parent != 0).then(|| read(self.parent)).transpose()
    }

    pub fn apply(&mut self, number: Id, fact: Fact) {
        match fact {
            Fact::New {
                owner,
                title,
                slug,
                check,
                strategy,
            } => {
                self.strategy = strategy;
                self.owner = owner;
                self.title = title;
                self.slug = slug;
                self.check = check;
            }
            Fact::Delegate {
                parent,
                owner,
                title,
                slug,
                why,
                check,
                strategy,
            } => {
                self.strategy = strategy;
                self.parent = parent;
                self.owner = owner;
                self.title = title;
                self.slug = slug;
                self.why = why;
                self.check = check;
            }
            Fact::Pause { source, .. } => {
                self.paused_by.insert(source);
            }
            Fact::Continue { source } => {
                self.paused_by.remove(&source);
            }
            Fact::Close { replacement, .. } => {
                self.closed = true;
                self.replacement = replacement;
                self.review = Review::Open;
                self.paused_by.clear();
                self.pending.clear();
            }
            Fact::Inherit { predecessor } => self.predecessor = Some(predecessor),
            Fact::Launch {
                terminal,
                role_snapshot,
            } => {
                self.binding = Some(terminal);
                if role_snapshot.is_some() {
                    self.role_snapshot = role_snapshot;
                }
            }
            Fact::Claim(s) | Fact::Resume(s) => {
                self.session = Some(s.session);
                self.binding = s.terminal;
                if s.role_snapshot.is_some() {
                    self.role_snapshot = s.role_snapshot;
                }
            }
            Fact::Strategy(strategy) => self.strategy = Some(strategy),
            // Analysis is historical context. Only an explicit plan changes the current plan.
            Fact::Analysis { .. } => {}
            Fact::Plan { text } => self.plan = text,
            Fact::Use(method) => {
                self.previous.clear();
                self.method = Some(method);
            }
            Fact::Select(method) => {
                self.remove_method(&method.path);
                if let Some(prior) = self.method.replace(method) {
                    self.previous.push(prior);
                }
            }
            Fact::Stop { path, .. } => self.remove_method(&path),
            Fact::Feedback { text } => {
                self.pending.insert(number, text);
            }
            Fact::Reply { feedback, .. } => {
                self.pending.remove(&feedback);
            }
            Fact::Submit { result, evidence } => {
                self.result = result;
                self.evidence = evidence;
                self.review = Review::Pending(number);
            }
            Fact::Accept { .. } => {
                self.review = Review::Accepted;
                self.pending.clear();
            }
            Fact::Reject { .. } => self.review = Review::Open,
        }
    }
}

pub fn reminder_valid(
    goals: &impl GoalReader,
    recipient: &Goal,
    action: &str,
    source: Id,
    event: Id,
) -> Result<bool> {
    Ok(match action {
        "submit" => goals.read_goal(source)?.request() == Some(event),
        "feedback" => recipient.pending.contains_key(&event),
        "reject" => recipient.request().is_none(),
        _ => true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resuming_preserves_review_and_rejection_preserves_feedback() {
        let mut goal = Goal::default();
        let session = |name: &str| Session {
            session: name.into(),
            terminal: None,
            role_snapshot: None,
        };
        assert_eq!(goal.phase(), Phase::Assigned);
        goal.apply(1, Fact::Claim(session("initial")));
        assert_eq!(goal.phase(), Phase::Active);
        goal.apply(
            2,
            Fact::Submit {
                result: "done".into(),
                evidence: "proof".into(),
            },
        );
        goal.apply(
            3,
            Fact::Feedback {
                text: "check".into(),
            },
        );
        goal.apply(4, Fact::Resume(session("replacement")));
        assert_eq!(goal.phase(), Phase::InReview(2));
        goal.apply(
            5,
            Fact::Reject {
                request: 2,
                reason: "missing proof".into(),
            },
        );
        assert_eq!(goal.phase(), Phase::Active);
        assert_eq!(goal.pending[&3], "check");
    }
}
