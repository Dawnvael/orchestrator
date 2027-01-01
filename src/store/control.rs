//! Commit the whole decision, including wakeups, before any terminal I/O.
use super::*;
use crate::work::control::{Control, Plan};

impl Store {
    pub fn operation_lock(&self, name: &str) -> Result<std::fs::File> {
        let path = format!("{}.P{}.{}.lock", self.path()?, self.scope()?.id, name);
        Ok(crate::platform::lock_file(path)?)
    }

    pub fn control(&mut self, target: Id, action: Control) -> Result<Plan> {
        self.write(|db, goals| {
            let mut plan = action.decide(goals, target)?;
            for &id in &plan.interrupt {
                if let Some(op) = pending(db, id)? {
                    ensure!(release(db, id, &op.ticket)?, "启动操作已变化");
                    workspace::confirm(db, &op.ticket, None)?;
                }
            }
            for (id, fact) in plan.changes.drain(..) {
                if fact.creates_goal() {
                    let (_, _, warning) = events::append_to(db, "user", id, Goal::default(), fact)?;
                    plan.strategy_warning = warning;
                } else {
                    let event = append(db, "user", id, fact)?;
                    if plan.resume.contains(&id) && goals[&id].binding.is_some() {
                        enqueue(db, id, None, Some(event))?;
                    }
                }
            }
            Ok(plan)
        })
    }
}
