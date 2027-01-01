//! A receipt and its side effects must commit in the same SQLite transaction.
use super::*;
use crate::fault::Fault;
use serde::{Serialize, de::DeserializeOwned};

fn caller_id(actor: &Actor) -> Result<String> {
    Ok(crate::fingerprint(&serde_json::to_string(&(
        &actor.name,
        &actor.ticket,
    ))?))
}

/// Complete a receipt whose first transaction durably allocated a child before
/// crossing the Herdr process boundary. Competing retries only read the receipt.
pub(crate) fn finish_launch(
    db: &Connection,
    actor: &Actor,
    id: &str,
    pending: &serde_json::Value,
    result: &serde_json::Value,
) -> Result<()> {
    ensure!(db.execute(
        "UPDATE operation_receipts SET result=? WHERE project_id=? AND caller=? AND operation_id=? AND result=?",
        params![serde_json::to_string(result)?,scope(db)?.id,caller_id(actor)?,id,serde_json::to_string(pending)?]
    )? == 1,"委托回执已变化，请核对原子目标");
    Ok(())
}

pub(crate) fn once<T: Serialize + DeserializeOwned>(
    db: &Connection,
    actor: &Actor,
    id: Option<&str>,
    request: &impl Serialize,
    apply: impl FnOnce() -> Result<T>,
) -> Result<T> {
    let Some(id) = id else { return apply() };
    ensure!(
        !id.trim().is_empty() && id.len() <= 128 && !id.chars().any(char::is_control),
        Fault::new(
            "INVALID_OPERATION_ID",
            "operation_id 需要 1 到 128 字节的非空标识"
        )
    );
    ensure!(!db.is_autocommit(), "操作回执需要写事务");
    let project = scope(db)?.id;
    // A later managed run with the same owner must not inherit the old run's replies.
    let caller = caller_id(actor)?;
    let fingerprint = crate::fingerprint(&serde_json::to_string(request)?);
    let prior: Option<(String, String)> = db
        .query_row(
            "SELECT request_hash,result FROM operation_receipts
         WHERE project_id=? AND caller=? AND operation_id=?",
            params![project, caller, id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    if let Some((hash, result)) = prior {
        ensure!(
            hash == fingerprint,
            Fault::new(
                "OPERATION_CONFLICT",
                "operation_id 已用于其他请求，请核对原请求内容"
            )
        );
        return Ok(serde_json::from_str(&result)?);
    }
    let result = apply()?;
    db.execute(
        "INSERT INTO operation_receipts(project_id,caller,operation_id,request_hash,result)
         VALUES(?,?,?,?,?)",
        params![
            project,
            caller,
            id,
            fingerprint,
            serde_json::to_string(&result)?
        ],
    )?;
    Ok(result)
}
