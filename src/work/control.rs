//! User decisions over a subtree. No storage, transport or terminal effects here.
use super::*;

pub enum Control {
    Pause {
        reason: Option<String>,
    },
    Continue {
        owner_only: bool,
    },
    Close {
        reason: String,
    },
    Replace {
        owner: String,
        title: String,
        check: String,
        reason: String,
    },
}

#[derive(Default)]
pub struct Plan {
    pub changes: Vec<(Id, Fact)>,
    pub interrupt: Vec<Id>,
    pub resume: BTreeSet<Id>,
    pub successor: Option<Id>,
    pub strategy_warning: Option<String>,
}

impl Control {
    pub fn decide(self, goals: &Goals, target: Id) -> Result<Plan> {
        let root = goal(goals, target)?;
        root.ensure_open()?;
        let mut plan = Plan::default();
        // Goal numbers increase on creation, so parents precede their children.
        let mut scope = BTreeMap::from([(target, target)]);
        for (&id, g) in goals.range(target..) {
            if let Some(&branch) = scope.get(&g.parent)
                && !g.done()
                && !g.closed
            {
                scope.insert(id, if g.parent == target { id } else { branch });
            }
        }
        match self {
            Self::Pause { reason } => {
                for id in scope.into_keys() {
                    if !goals[&id].paused_by.contains(&target) {
                        plan.changes.push((
                            id,
                            Fact::Pause {
                                source: target,
                                reason: if id == target { reason.clone() } else { None },
                            },
                        ));
                    }
                    // Repeating pause retries any unconfirmed interrupts.
                    plan.interrupt.push(id);
                }
            }
            Self::Continue { owner_only } => {
                ensure!(root.paused_by.contains(&target), "请从设置暂停的目标继续");
                for (id, branch) in scope {
                    let sources = &goals[&id].paused_by;
                    if !sources.contains(&target) {
                        continue;
                    }
                    plan.changes.push((id, Fact::Continue { source: target }));
                    if owner_only && id != target {
                        // Leave each direct branch independently resumable.
                        if !sources.contains(&branch) {
                            plan.changes.push((
                                id,
                                Fact::Pause {
                                    source: branch,
                                    reason: None,
                                },
                            ));
                        }
                    } else if sources.len() == 1 {
                        plan.resume.insert(id);
                    }
                }
            }
            Self::Close { reason } => plan.close(scope, target, reason)?,
            Self::Replace {
                owner,
                title,
                check,
                reason,
            } => {
                ensure!(root.parent == 0, "仅可替代根目标");
                ensure!(owner != "user", "user 保留给用户");
                let new = Fact::New {
                    strategy: None,
                    owner,
                    title,
                    check,
                    slug: None,
                };
                new.validate_content()?;
                let id = goals
                    .keys()
                    .next_back()
                    .context("缺少原目标")?
                    .checked_add(1)
                    .context("目标编号耗尽")?;
                plan.successor = Some(id);
                plan.changes.push((id, new));
                plan.changes.push((
                    id,
                    Fact::Inherit {
                        predecessor: target,
                    },
                ));
                plan.close(scope, target, reason)?;
            }
        }
        Ok(plan)
    }
}

impl Plan {
    fn close(&mut self, scope: BTreeMap<Id, Id>, target: Id, reason: String) -> Result<()> {
        ensure!(!reason.trim().is_empty(), "关闭原因不能为空");
        for id in scope.into_keys().rev() {
            let (reason, replacement) = if id == target {
                (reason.clone(), self.successor)
            } else {
                (format!("上级 G{target} 已关闭"), None)
            };
            self.changes.push((
                id,
                Fact::Close {
                    reason,
                    replacement,
                },
            ));
            self.interrupt.push(id);
        }
        Ok(())
    }
}
