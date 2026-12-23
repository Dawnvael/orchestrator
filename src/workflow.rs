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
            let context = store::project_context(tx)?;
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
                let fact = participation_in(pack::CatalogReader::new(tx), session, role, false)?;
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
        role_snapshot: role.map(|id| catalog.resolve("role", &id)).transpose()?,
        terminal: None,
    };
    Ok(if resume {
        Fact::Resume(participant)
    } else {
        Fact::Claim(participant)
    })
}

pub fn method(store: &Store, path: String, reason: String) -> Result<Method> {
    if path.ends_with(".md") {
        let absolute = std::path::Path::new(&path).canonicalize()?;
        if let Some(dir) = absolute.parent().filter(|d| d.ends_with("playbooks"))
            && let Some(root) = dir.parent()
            && let Some(reference) = store.catalog().file_reference(root, &absolute)?
        {
            return method(store, reference, reason);
        }
        let content = std::fs::read_to_string(&path)?;
        ensure!(!content.trim().is_empty(), "方法正文为空");
        return Ok(Method {
            revision: None,
            path,
            source: None,
            version: pack::hash(&content),
            content,
            reason,
            pack_version: None,
        });
    }
    selected_method(store.catalog(), &method_id(path), reason)
}

pub fn method_id(path: String) -> String {
    match path.as_str() {
        "bug-fix" | "investigation" => format!("basic/{path}"),
        _ => path,
    }
}

/// Fingerprint the user's selection before resolving mutable pack files.
/// A retry after a pack edit still refers to the original committed snapshot.
pub fn select_playbook(
    store: &mut Store,
    actor: &Actor,
    target: Id,
    id: &str,
    reason: &str,
    operation_id: Option<&str>,
) -> Result<Receipt> {
    store.project_write(None, |tx| {
        store::once(
            tx,
            actor,
            operation_id,
            &("select", target, id, reason),
            || {
                let method = selected_method(pack::CatalogReader::new(tx), id, reason.to_owned())?;
                let mut receipt = store::apply_change(
                    tx,
                    actor,
                    Change {
                        target,
                        fact: Fact::Select(method),
                        notify: false,
                    },
                )?;
                receipt.action = "use".into();
                Ok(receipt)
            },
        )
    })
}

fn selected_method(catalog: pack::CatalogReader<'_>, id: &str, reason: String) -> Result<Method> {
    let resource = catalog.resolve("playbook", id)?;
    Ok(Method {
        path: resource.reference,
        source: resource.source,
        reason,
        revision: resource.revision,
        version: resource.version,
        pack_version: Some(resource.pack_version),
        content: resource.content,
    })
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
