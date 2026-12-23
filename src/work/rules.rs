use super::*;
use crate::fault::Fault;

#[derive(Clone)]
pub struct Actor {
    pub name: String,
    pub ticket: Option<String>,
    pub address: Option<String>,
}

impl Actor {
    pub fn authorize(&self, expected: &str, principal: Option<&Goal>) -> Result<()> {
        ensure!(
            self.name == expected,
            Fault::new("PERMISSION_DENIED", format!("需要 {expected} 操作"))
        );
        let binding = principal.and_then(|g| g.binding.as_ref());
        if let Some(ticket) = &self.ticket {
            ensure!(
                binding.and_then(|b| b.ticket.as_ref()) == Some(ticket),
                Fault::new("PARTICIPATION_STALE", "当前终端不持有有效参与")
            );
        }
        if let (Some(address), Some(binding)) = (&self.address, binding) {
            ensure!(
                address == &binding.address,
                Fault::new("PERMISSION_DENIED", "请从当前绑定终端操作")
            );
        }
        Ok(())
    }
    pub fn manage(&self, goals: &Goals, g: &Goal) -> Result<()> {
        if self.name == "user" {
            return self.authorize("user", None);
        }
        if self.name == g.owner {
            return self.authorize(&g.owner, Some(g));
        }
        let parent = g.parent_goal(|id| goal(goals, id))?;
        self.authorize(reviewer(parent), parent)
    }
}

fn reviewer(parent: Option<&Goal>) -> &str {
    parent.map_or("user", |goal| goal.owner.as_str())
}

pub fn validate_participation(g: &Goal, actor: &Actor, resume: bool) -> Result<()> {
    actor.authorize(&g.owner, Some(g))?;
    g.ensure_running()?;
    ensure!(
        g.session.is_some() == resume,
        Fault::new("CLAIM_STATE_CONFLICT", "请先认领或检查是否已认领")
    );
    Ok(())
}

/// Reads used by a decision must share the snapshot that receives its event.
pub trait GoalReader {
    fn next_goal_id(&self) -> Result<Id>;
    fn read_goal(&self, id: Id) -> Result<Goal>;
    fn has_open_children(&self, parent: Id) -> Result<bool>;
}

/// A command becomes a decision against the current project snapshot.
/// Only committed facts are replayed. Replaying never rechecks today's permissions.
pub struct Change {
    pub target: Id,
    pub fact: Fact,
    pub notify: bool,
}

pub struct Decision {
    pub target: Id,
    pub current: Goal,
    pub fact: Fact,
    pub recipient: Option<Id>,
}

impl Change {
    pub fn decide(self, goals: &impl GoalReader, actor: &Actor) -> Result<Decision> {
        self.fact.validate_content()?;
        let (target, current) = if self.fact.creates_goal() {
            (goals.next_goal_id()?, Goal::default())
        } else {
            (self.target, goals.read_goal(self.target)?)
        };
        validate(goals, actor, target, &current, &self.fact)?;
        let recipient = if self.notify {
            self.fact.recipient(target, &current)
        } else {
            None
        };
        Ok(Decision {
            target,
            current,
            fact: self.fact,
            recipient,
        })
    }
}

fn validate(
    goals: &impl GoalReader,
    actor: &Actor,
    target: Id,
    g: &Goal,
    fact: &Fact,
) -> Result<()> {
    match fact {
        Fact::New { owner, .. } => {
            ensure!(owner != "user", "user 保留给用户");
            return actor.authorize("user", None);
        }
        Fact::Delegate { parent, owner, .. } => {
            let mut upper = goals.read_goal(*parent)?;
            actor.authorize(&upper.owner, Some(&upper))?;
            upper.ensure_running()?;
            ensure!(upper.phase() == Phase::Active, "仅进行中的 Owner 可委托");
            ensure!(owner != "user", "user 保留给用户");
            loop {
                ensure!(&upper.owner != owner, "不能委托给自己或上级");
                if upper.parent == 0 {
                    return Ok(());
                }
                upper = goals.read_goal(upper.parent)?;
            }
        }
        _ => {}
    }
    if matches!(fact, Fact::Feedback { .. }) {
        g.ensure_open()?;
    } else {
        g.ensure_running()?;
    }
    match fact {
        Fact::Feedback { .. } => actor.authorize("user", None)?,
        Fact::Accept { request, .. } | Fact::Reject { request, .. } => {
            let parent = g.parent_goal(|id| goals.read_goal(id))?;
            let reviewer = reviewer(parent.as_ref());
            ensure!(
                actor.name == reviewer,
                Fault::new("PERMISSION_DENIED", format!("应由 {reviewer} 复查"))
            );
            actor.authorize(reviewer, parent.as_ref())?;
            ensure!(
                Some(*request) == g.request(),
                Fault::new("REVIEW_REQUEST_STALE", "请求已失效")
            );
        }
        Fact::Claim(_) | Fact::Resume(_) => {
            validate_participation(g, actor, matches!(fact, Fact::Resume(_)))?;
            ensure!(
                g.binding.is_none(),
                "已关联 herdr-core，请使用 launch 或 bind"
            );
        }
        Fact::Launch { .. } => anyhow::bail!("启动需通过终端协调"),
        _ => {
            actor.authorize(&g.owner, Some(g))?;
            ensure!(g.session.is_some(), "请先认领");
            if let Fact::Reply { feedback, .. } = fact {
                ensure!(g.pending.contains_key(feedback), "反馈不存在或已答复");
            } else {
                ensure!(g.request().is_none(), "已送审，等待复查");
            }
            if let Fact::Stop { path, .. } = fact {
                ensure!(g.methods().any(|m| m.path == *path), "方法未选用");
            }
            if matches!(fact, Fact::Submit { .. }) {
                ensure!(
                    !goals.has_open_children(target)?,
                    Fault::new("OPEN_CHILDREN", "仍有子目标未通过验收")
                );
            }
        }
    }
    Ok(())
}
