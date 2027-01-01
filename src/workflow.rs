use crate::{
    delivery, pack,
    store::{self, Store},
    work::*,
};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Serialize, Deserialize)]
pub struct Creation {
    // Only a newly committed claim changes the current MCP session.
    #[serde(skip)]
    pub enroll: bool,
    pub receipt: Receipt,
    pub claim_event: Option<Id>,
    #[serde(default)]
    pub strategy: Option<Strategy>,
    pub context: crate::context::ProjectContext,
}

/// Create the project, goal and optional first participation as one operation.
pub fn create_goal(
    store: &mut Store,
    user: &Actor,
    cwd: Option<&Path>,
    root: Fact,
    claim: Option<(String, Option<String>)>,
    operation_id: Option<&str>,
) -> Result<Creation> {
    user.authorize("user", None)?;
    let Fact::New { owner, .. } = &root else {
        anyhow::bail!("需要根目标")
    };
    ensure!(owner != "user", "user 保留给用户");
    root.validate_content()?;
    let owner = Actor {
        name: owner.clone(),
        ticket: None,
        address: None,
    };
    let payload = operation_id
        .map(|_| serde_json::to_value((&root, &claim)))
        .transpose()?;
    store.project_write(cwd, |tx| {
        store::once(tx, user, operation_id, &("create", payload), || {
            let catalog = pack::CatalogReader::new(tx);
            let context = catalog.context(None)?.rules;
            let receipt = store::apply_change(
                tx,
                user,
                Change {
                    target: 0,
                    fact: root,
                    notify: false,
                },
            )?;
            let claim_event = if let Some((session, role)) = claim {
                let fact = participation_in(catalog, session, role, false)?;
                let claimed = store::apply_change(
                    tx,
                    &owner,
                    Change {
                        target: receipt.target,
                        fact,
                        notify: false,
                    },
                )?;
                Some(claimed.event)
            } else {
                None
            };
            Ok(Creation {
                enroll: claim_event.is_some(),
                strategy: tx.read_goal(receipt.target)?.strategy,
                receipt,
                claim_event,
                context,
            })
        })
    })
}

pub fn record(store: &mut Store, actor: &Actor, change: Change) -> Result<Receipt> {
    record_once(store, actor, change, None)
}

pub fn record_once(
    store: &mut Store,
    actor: &Actor,
    change: Change,
    operation_id: Option<&str>,
) -> Result<Receipt> {
    let mut receipt = store.commit_work(actor, change, operation_id)?;
    // Keep the public tool receipt compatible with single-playbook clients.
    if receipt.action == "select" {
        receipt.action = "use".into();
    }
    if let Some(dest) = receipt.recipient.filter(|dest| *dest != 0) {
        delivery::kick(store, dest);
    }
    Ok(receipt)
}

pub fn participation(
    store: &Store,
    session: String,
    role: Option<String>,
    resume: bool,
) -> Result<Fact> {
    participation_in(store.catalog(), session, role, resume)
}

fn participation_in(
    catalog: pack::CatalogReader<'_>,
    session: String,
    role: Option<String>,
    resume: bool,
) -> Result<Fact> {
    ensure!(!resume || role.is_none(), "恢复需沿用原角色");
    let participant = Session {
        session,
        role_snapshot: role
            .map(|id| catalog.resolve(pack::Kind::Role.reference(&id)))
            .transpose()?,
        terminal: None,
    };
    Ok(if resume {
        Fact::Resume(participant)
    } else {
        Fact::Claim(participant)
    })
}

/// Fingerprint the user's selection before resolving mutable pack files.
/// A retry after a pack edit still refers to the original committed snapshot.
pub fn select_resource(
    store: &mut Store,
    actor: &Actor,
    target: Id,
    reference: pack::ResourceRef<'_>,
    reason: &str,
    operation_id: Option<&str>,
) -> Result<Receipt> {
    let action = match reference.kind {
        pack::Kind::Strategy => "strategy",
        pack::Kind::Playbook => "select",
        _ => anyhow::bail!("只能选用策略或方法"),
    };
    store.project_write(None, |tx| {
        store::once(
            tx,
            actor,
            operation_id,
            &(action, target, reference.id, reason),
            || {
                let resource = pack::CatalogReader::new(tx).resolve(reference)?;
                apply_selection(tx, actor, target, reference.kind, resource, reason)
            },
        )
    })
}

pub fn apply_selection(
    tx: &rusqlite::Transaction<'_>,
    actor: &Actor,
    target: Id,
    kind: pack::Kind,
    resource: pack::Resource,
    reason: &str,
) -> Result<Receipt> {
    let fact = if kind == pack::Kind::Strategy {
        Fact::Strategy(Strategy {
            resource,
            reason: reason.to_owned(),
        })
    } else {
        Fact::Select(Method::selected(resource, reason.to_owned()))
    };
    let mut receipt = store::apply_change(
        tx,
        actor,
        Change {
            target,
            fact,
            notify: false,
        },
    )?;
    if kind == pack::Kind::Playbook {
        receipt.action = "use".into();
    }
    Ok(receipt)
}

/// Only called after the runtime verified the live terminal and its pending launch.
pub fn bind_session(
    db: &rusqlite::Connection,
    id: Id,
    g: &Goal,
    actor: &Actor,
    binding: Binding,
    role_snapshot: Option<Resource>,
) -> Result<()> {
    let resume = g.session.is_some();
    validate_participation(g, actor, resume)?;
    ensure!(!resume || role_snapshot.is_none(), "恢复需沿用原角色");
    let participant = Session {
        session: format!("{} {}", binding.host, binding.address),
        terminal: Some(binding),
        role_snapshot,
    };
    let fact = if resume {
        Fact::Resume(participant)
    } else {
        Fact::Claim(participant)
    };
    let ticket = match &fact {
        Fact::Claim(session) => session.terminal.as_ref().and_then(|b| b.ticket.clone()),
        _ => None,
    };
    let event = store::append(db, &g.owner, id, fact)?;
    if let Some(ticket) = ticket {
        store::workspace::attach_claim(db, &ticket, event)?;
    }
    Ok(())
}
