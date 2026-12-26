//! Values shared with Orchestrator. Resolution, file layout and scope precedence
//! stay inside Pack. Persisted snapshots keep the original event wire format.
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Role,
    Playbook,
    Strategy,
    Policy,
    Lint,
    Skill,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Role => "role",
            Self::Playbook => "playbook",
            Self::Strategy => "strategy",
            Self::Policy => "policy",
            Self::Lint => "lint",
            Self::Skill => "skill",
        }
    }

    pub fn reference(self, id: &str) -> ResourceRef<'_> {
        ResourceRef { kind: self, id }
    }
}

#[derive(Clone, Copy)]
pub struct ResourceRef<'a> {
    pub kind: Kind,
    pub id: &'a str,
}

#[derive(Serialize)]
pub struct Summary {
    pub kind: Kind,
    pub id: String,
    pub source: String,
    pub title: String,
    pub description: String,
    pub pack_version: String,
}

#[derive(Serialize)]
pub struct Inspection {
    #[serde(flatten)]
    pub summary: Summary,
    pub sections: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Resource {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    pub reference: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    pub pack_version: String,
    pub version: String,
    pub content: String,
}

#[derive(Serialize, Deserialize)]
pub struct ActiveLint {
    pub root: PathBuf,
    #[serde(flatten)]
    pub rule: Resource,
}

#[derive(Default, Serialize, Deserialize)]
pub struct ProjectContext {
    pub policies: Vec<Resource>,
    pub lints: Vec<ActiveLint>,
}

/// The host-specific bindings are launch inputs, separate from stored rule snapshots.
#[derive(Default)]
pub struct ResourceContext {
    pub rules: ProjectContext,
    pub initialized: bool,
    pub skills: BTreeMap<String, PathBuf>,
}
