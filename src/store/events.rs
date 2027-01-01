//! Event log and its rebuildable, project-scoped projection.
use super::*;
use serde_json::{Value, json};

fn decode(state: &str) -> Result<Goal> {
    let mut goal: Goal = serde_json::from_str(state)?;
    // Older projections retained unanswered feedback after acceptance.
    if goal.done() {
        goal.pending.clear();
    }
    Ok(goal)
}

fn find(db: &Connection, id: Id) -> Result<Option<Goal>> {
    let state: Option<String> = db
        .query_row(
            "SELECT state FROM goal_view_v1 WHERE target=?",
            [id],
            |row| row.get(0),
        )
        .optional()?;
    state.as_deref().map(decode).transpose()
}

impl GoalReader for rusqlite::Transaction<'_> {
    fn next_goal_id(&self) -> Result<Id> {
        Ok(self.query_row(
            "SELECT coalesce(max(target),0)+1 FROM goal_view_v1",
            [],
            |row| row.get(0),
        )?)
    }

    fn read_goal(&self, id: Id) -> Result<Goal> {
        find(self, id)?.with_context(|| {
            crate::fault::Fault::new("GOAL_NOT_FOUND", format!("找不到目标 G{id}"))
        })
    }

    fn has_open_children(&self, parent: Id) -> Result<bool> {
        Ok(self.query_row(
            "SELECT EXISTS(SELECT 1 FROM goal_view_v1
             WHERE json_extract(state,'$.parent')=? AND json_extract(state,'$.done')=0
             AND coalesce(json_extract(state,'$.closed'),0)=0)",
            [parent],
            |row| row.get(0),
        )?)
    }
}

pub(crate) fn read_one(db: &Connection, target: Id) -> Result<Goal> {
    let mut goal = find(db, target)?;
    let last = db.query_row(
        "SELECT coalesce((SELECT last_id FROM goal_view_v1 WHERE target=?1),0)",
        [target],
        |row| row.get::<_, Id>(0),
    )?;
    let mut stmt =
        db.prepare("SELECT id,action,body FROM events WHERE target=? AND id>? ORDER BY id")?;
    let mut rows = stmt.query((target, last))?;
    while let Some(row) = rows.next()? {
        let action: String = row.get(1)?;
        let body: Value = serde_json::from_str(row.get_ref(2)?.as_str()?)?;
        let fact = serde_json::from_value(json!({(action):body}))?;
        goal.get_or_insert_with(Goal::default)
            .apply(row.get(0)?, fact);
    }
    goal.context("找不到目标")
}

fn project(db: &Connection, id: Id, number: Id, mut goal: Goal, fact: Fact) -> Result<()> {
    goal.apply(number, fact);
    db.execute(
        "INSERT OR REPLACE INTO goal_view_v1 VALUES(?,?,?)",
        params![id, number, serde_json::to_string(&goal)?],
    )?;
    Ok(())
}

fn pending_events(db: &Connection) -> Result<Vec<(Id, Id, Fact)>> {
    let mut updates = db.prepare(
        "SELECT id,target,action,body FROM events
        WHERE id > (SELECT coalesce(max(last_id),0) FROM goal_view_v1)
        UNION ALL
        SELECT id,target,action,body FROM events
        WHERE target IN (
            SELECT target FROM events WHERE action IN ('new','delegate')
            EXCEPT SELECT target FROM goal_view_v1
        ) AND id <= (SELECT coalesce(max(last_id),0) FROM goal_view_v1)
        ORDER BY id",
    )?;
    let pending = updates
        .query_map([], |r| {
            Ok((
                r.get::<_, Id>(0)?,
                r.get::<_, Id>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    pending
        .into_iter()
        .map(|(number, id, action, body)| {
            let body: Value = serde_json::from_str(&body)?;
            let fact = serde_json::from_value(json!({(action):body}))
                .with_context(|| format!("无法读取事件 #{number}"))?;
            Ok((number, id, fact))
        })
        .collect()
}

pub(super) fn synchronize(db: &Connection) -> Result<()> {
    for (number, id, fact) in pending_events(db)? {
        let current = find(db, id)?.unwrap_or_default();
        project(db, id, number, current, fact)?;
    }
    Ok(())
}

pub(super) fn load(db: &Connection) -> Result<Goals> {
    synchronize(db)?;
    projection(db)
}

/// Read-only clients can rebuild missing projections without writing back to the library.
pub(crate) fn read_snapshot(db: &Connection) -> Result<Goals> {
    let mut goals = projection(db)?;
    for (number, id, fact) in pending_events(db)? {
        goals.entry(id).or_default().apply(number, fact);
    }
    Ok(goals)
}

fn projection(db: &Connection) -> Result<Goals> {
    let mut stmt = db.prepare("SELECT target,state FROM goal_view_v1")?;
    let mut rows = stmt.query([])?;
    let mut goals = Goals::new();
    while let Some(row) = rows.next()? {
        goals.insert(row.get(0)?, decode(&row.get::<_, String>(1)?)?);
    }
    Ok(goals)
}

// Serde's external enum tag is the historical events.action column.
pub(super) fn append_to(
    db: &Connection,
    actor: &str,
    id: Id,
    current: Goal,
    mut fact: Fact,
) -> Result<(Id, String, Option<String>)> {
    let mut strategy_warning = None;
    // Pin the decision in the creation event so replay never consults live Pack files.
    match &mut fact {
        Fact::New { strategy, .. } => {
            let default = crate::pack::CatalogReader::new(db).default_strategy()?;
            strategy_warning = default.warning;
            *strategy = default.resource.map(|resource| Strategy {
                resource,
                reason: "创建目标时的默认策略".into(),
            });
        }
        Fact::Delegate {
            parent, strategy, ..
        } => {
            let owner = find(db, *parent)?.context("找不到父目标")?;
            *strategy = owner.strategy.map(|snapshot| Strategy {
                resource: snapshot.resource,
                reason: format!("继承 G{parent} 委托时的策略"),
            });
        }
        _ => {}
    }

    let Value::Object(tagged) = serde_json::to_value(&fact)? else {
        anyhow::bail!("事件格式无效");
    };
    let (action, body) = tagged.into_iter().next().context("事件缺少类型")?;
    db.execute(
        "INSERT INTO events(actor,action,target,body) VALUES(?,?,?,?)",
        params![actor, action, id, body.to_string()],
    )?;
    let event = db.query_row("SELECT max(id) FROM events", [], |row| row.get(0))?;
    project(db, id, event, current, fact)?;
    Ok((event, action, strategy_warning))
}

pub(crate) fn append(db: &Connection, actor: &str, id: Id, fact: Fact) -> Result<Id> {
    let current = find(db, id)?.with_context(|| format!("找不到目标 G{id}"))?;
    Ok(append_to(db, actor, id, current, fact)?.0)
}

fn check_resources(db: &Connection, id: Id, fact: &Fact) -> Result<()> {
    use crate::pack::{CatalogReader, Kind};
    let catalog = CatalogReader::new(db);
    // A refresh or disable between CLI resolution and commit must not silently change selection.
    match fact {
        Fact::Use(m) | Fact::Select(m) if m.pack_version.is_some() => {
            let current = catalog.resolve(Kind::Playbook.reference(&m.path))?;
            ensure!(
                current.source == m.source
                    && current.version == m.version
                    && current.revision == m.revision
                    && Some(current.pack_version) == m.pack_version,
                "方法版本已变化，请重新选用"
            );
        }
        Fact::Claim(Session {
            role_snapshot: Some(role),
            ..
        }) => {
            ensure!(
                catalog.resolve(Kind::Role.reference(&role.reference))? == *role,
                "角色版本已变化，请重新认领"
            );
        }
        _ => {}
    }
    if fact.participates() {
        ensure!(pending(db, id)?.is_none(), "正在启动终端");
    }
    Ok(())
}

impl Store {
    pub fn goal(&mut self, target: Id) -> Result<Goal> {
        let tx = self.0.transaction()?;
        synchronize(&tx)?;
        let goal = tx.read_goal(target)?;
        tx.commit()?;
        Ok(goal)
    }

    /// Resolve visibility from the target and its parent; only detail/runtime
    /// responses also need the immediate children.
    pub fn neighborhood(&mut self, target: Id, children: bool) -> Result<Goals> {
        let tx = self.0.transaction()?;
        synchronize(&tx)?;
        let mut goals = Goals::new();
        let current = tx.read_goal(target)?;
        if current.parent != 0 {
            goals.insert(current.parent, tx.read_goal(current.parent)?);
        }
        goals.insert(target, current);
        if children {
            let mut stmt = tx.prepare(
                "SELECT target,state FROM goal_view_v1 WHERE json_extract(state,'$.parent')=?",
            )?;
            let mut rows = stmt.query([target])?;
            while let Some(row) = rows.next()? {
                goals.insert(row.get(0)?, decode(row.get_ref(1)?.as_str()?)?);
            }
        }
        tx.commit()?;
        Ok(goals)
    }

    pub fn commit_work(
        &mut self,
        actor: &Actor,
        change: Change,
        operation_id: Option<&str>,
    ) -> Result<Receipt> {
        self.project_write(None, |tx| {
            let payload = operation_id
                .map(|_| serde_json::to_value(&change.fact))
                .transpose()?;
            once(
                tx,
                actor,
                operation_id,
                &("change", change.target, payload),
                || apply_change(tx, actor, change),
            )
        })
    }
}

pub(crate) fn apply_change(
    tx: &rusqlite::Transaction<'_>,
    actor: &Actor,
    change: Change,
) -> Result<Receipt> {
    let Decision {
        target,
        current,
        fact,
        recipient,
    } = change.decide(tx, actor)?;
    check_resources(tx, target, &fact)?;
    // Include the target's strategy in the original receipt, even on retry after a switch.
    let strategy = if matches!(fact, Fact::Analysis { .. }) {
        current.strategy.clone()
    } else {
        None
    };
    let reviewer = if matches!(fact, Fact::Submit { .. }) {
        Some(if current.parent == 0 {
            "user".to_owned()
        } else {
            tx.read_goal(current.parent)?.owner
        })
    } else {
        None
    };
    let (event, action, strategy_warning) = append_to(tx, &actor.name, target, current, fact)?;
    if let Some(dest) = recipient.filter(|id| *id != 0) {
        enqueue(tx, dest, None, Some(event))?;
    }
    Ok(Receipt {
        target,
        event,
        action,
        recipient,
        reviewer,
        strategy,
        strategy_warning,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_strategies_replay_without_live_resources() -> Result<()> {
        let mut store = Store::in_memory()?;
        store.0.execute_batch(
            r#"
            INSERT INTO events(actor,action,target,body) VALUES
            ('user','new',1,'{"owner":"A","title":"root","check":"proof"}'),
            ('user','new',2,'{"owner":"B","title":"saved","check":"proof","strategy":{
                "source":"builtin","reference":"basic/balanced","pack_version":"0.1",
                "version":"old","content":"original guidance","reason":"original default"}}');
            "#,
        )?;
        assert!(store.goal(1)?.strategy.is_none());
        let saved = store.goal(2)?.strategy.unwrap();
        assert_eq!(saved.resource.content, "original guidance");
        assert_eq!(saved.resource.source.as_deref(), Some("builtin"));
        Ok(())
    }

    #[test]
    fn acceptance_closes_feedback_in_old_projections_and_replays() -> Result<()> {
        let mut store = Store::in_memory()?;
        store.0.execute_batch(
            r#"
            INSERT INTO events(actor,action,target,body) VALUES
            ('user','new',1,'{"owner":"A","title":"root","check":"proof"}'),
            ('A','claim',1,'{"session":"main"}'),
            ('A','submit',1,'{"result":"done","evidence":"proof"}'),
            ('user','feedback',1,'{"text":"follow up"}'),
            ('user','accept',1,'{"request":3,"reason":"verified"}');
        "#,
        )?;
        let replayed = store.goal(1)?;
        assert!(replayed.done());
        assert!(replayed.pending.is_empty());

        store.0.execute(
            r#"UPDATE goal_view_v1 SET state=json_set(state,'$.pending',json('{"4":"follow up"}'))"#,
            [],
        )?;
        let cached = store.snapshot()?.remove(&1).unwrap();
        assert_eq!(
            serde_json::to_value(cached)?,
            serde_json::to_value(replayed)?
        );
        assert!(store.history(1)?[3].contains("follow up"));
        Ok(())
    }
}
