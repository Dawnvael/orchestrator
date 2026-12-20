use super::*;
pub struct Batch {
    pub last: Id,
    pub lines: Vec<String>,
    pub remind: bool,
    pub resume: bool,
}

pub(crate) fn enqueue(
    db: &Connection,
    target: Id,
    message: Option<&str>,
    event: Option<Id>,
) -> Result<()> {
    db.execute(
        "INSERT INTO deliveries(target,message,event) VALUES(?,?,?)",
        (target, message, event),
    )?;
    Ok(())
}

impl Store {
    pub fn messages(&self, target: Id) -> Result<Vec<String>> {
        let mut stmt = self.0.prepare(
            "SELECT message FROM deliveries WHERE target=? AND message IS NOT NULL ORDER BY id",
        )?;
        Ok(stmt
            .query_map([target], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn pending_messages(&self, target: Id) -> Result<bool> {
        Ok(self.0.query_row(
            "SELECT EXISTS(SELECT 1 FROM deliveries WHERE target=? AND delivered=0)",
            [target],
            |row| row.get(0),
        )?)
    }

    pub fn finish_notifications(&self, target: Id) -> Result<()> {
        self.0.execute(
            "DELETE FROM deliveries WHERE target=? AND delivered=0 AND message IS NULL",
            [target],
        )?;
        Ok(())
    }

    pub fn batch(&mut self, target: Id, binding: &Binding) -> Result<Option<Batch>> {
        let tx = self.0.transaction()?;
        events::synchronize(&tx)?;
        let recipient = tx.read_goal(target)?;
        if !recipient.running_allowed() || recipient.binding.as_ref() != Some(binding) {
            return Ok(None);
        }
        let mut lines = Vec::new();
        let mut last = 0;
        let mut remind = false;
        let mut resume = false;
        {
            let mut stmt = tx.prepare(
                "SELECT d.id,d.message,e.action,e.target,e.id FROM deliveries d
                 LEFT JOIN events e ON d.event=e.id
                 WHERE d.target=? AND d.delivered=0 ORDER BY d.id LIMIT 32",
            )?;
            let mut rows = stmt.query([target])?;
            while let Some(row) = rows.next()? {
                last = row.get(0)?;
                if let Some(message) = row.get::<_, Option<String>>(1)? {
                    lines.push(message);
                    continue;
                }
                if let Some(action) = row.get::<_, Option<String>>(2)? {
                    if action == "continue" {
                        resume = recipient.session.is_some() && recipient.request().is_none();
                        continue;
                    }
                    remind = remind
                        || reminder_valid(&tx, &recipient, &action, row.get(3)?, row.get(4)?)?;
                } else {
                    remind = true;
                }
            }
        }
        tx.commit()?;
        Ok(Some(Batch {
            last,
            lines,
            remind,
            resume,
        }))
    }

    pub fn delivered(&self, target: Id, last: Id) -> Result<()> {
        self.0.execute(
            "UPDATE deliveries SET delivered=1 WHERE target=? AND id<=? AND delivered=0",
            (target, last),
        )?;
        Ok(())
    }
}
