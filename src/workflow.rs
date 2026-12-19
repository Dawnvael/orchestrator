use crate::{
    delivery, pack,
    store::{self, Store},
    work::*,
};
use anyhow::{Result, ensure};

pub fn record(store: &mut Store, actor: &Actor, change: Change) -> Result<Receipt> {
    let mut receipt = store.commit_work(actor, change)?;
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
    ensure!(!resume || role.is_none(), "恢复需沿用原角色");
    let participant = Session {
        session,
        role_snapshot: role
            .map(|id| store.catalog().resolve("role", &id))
            .transpose()?,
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
    selected_method(store, &method_id(path), reason)
}

pub fn method_id(path: String) -> String {
    match path.as_str() {
        "bug-fix" | "investigation" => format!("basic/{path}"),
        _ => path,
    }
}

pub fn selected_method(store: &Store, id: &str, reason: String) -> Result<Method> {
    let resource = store.catalog().resolve("playbook", id)?;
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
