//! One workspace per participation. Host runs publish their own immutable inputs.
mod cli;
pub(crate) mod files;
mod naming;
use crate::work::Id;
pub use cli::{Action, manage};
pub use files::Publication;
pub use naming::directory;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Serialize, Deserialize)]
pub struct Manifest {
    pub schema: u32,
    pub id: Id,
    pub sequence: Id,
    pub goal: Id,
    pub parent: Id,
    pub title: String,
    pub slug: String,
    pub actor: String,
    pub role: String,
    pub project: PathBuf,
    pub created_at: String,
}

#[derive(Serialize, Deserialize)]
pub struct Layout {
    pub project: PathBuf,
    pub root: PathBuf,
    pub run: PathBuf,
}

impl Layout {
    pub fn scratch(&self) -> PathBuf {
        self.root.join("scratch")
    }
}

#[derive(Serialize)]
pub struct Workspace {
    pub manifest: Manifest,
    pub path: PathBuf,
    pub scratch: PathBuf,
    pub runs: Vec<Run>,
    pub cleaned: bool,
}

#[derive(Serialize)]
pub struct Run {
    pub sequence: Id,
    pub host: String,
    pub path: PathBuf,
    pub profile: Option<String>,
    pub config: crate::host::Profile,
    pub created_at: String,
    pub state: String,
    pub terminal: Option<String>,
    #[serde(skip)]
    pub binding: Option<crate::binding::Binding>,
}

#[derive(Serialize, Deserialize)]
pub struct PreparedRun {
    pub layout: Layout,
    pub plan: crate::host::LaunchPlan,
    pub rules: crate::context::ProjectContext,
    // Replay only explicit choices so changes to inherited settings are still detected.
    #[serde(default)]
    pub model_overrides: crate::host::ModelOverrides,
}

impl Manifest {
    pub fn root(&self) -> PathBuf {
        self.project
            .join(".orchestrator/workspaces")
            .join(directory(self.goal, &self.role, &self.slug, self.sequence))
    }

    pub fn layout(&self, sequence: Id, host: &str) -> Layout {
        let root = self.root();
        let run = root.join("runs").join(format!("r{sequence:02}-{host}"));
        Layout {
            project: self.project.clone(),
            root,
            run,
        }
    }
}

#[derive(Serialize)]
pub struct External {
    pub terminal: String,
    pub cwd: PathBuf,
}

pub fn details(store: &crate::store::Store, id: Id) -> anyhow::Result<serde_json::Value> {
    let mut workspaces = store.workspaces(Some(id))?;
    let snapshot = std::cell::OnceCell::new();
    for run in workspaces.iter_mut().flat_map(|w| w.runs.iter_mut()) {
        if let Some(binding) = &run.binding {
            let current = snapshot.get_or_init(|| crate::herdr::Snapshot::query(false));
            run.state = match current
                .as_ref()
                .ok()
                .and_then(|s| s.observe(binding).ok())
                .map(|o| o.state)
            {
                Some(crate::herdr::State::Live) => "live",
                Some(crate::herdr::State::Finished) => "finished",
                Some(crate::herdr::State::Removed) => "removed",
                _ => "unknown",
            }
            .to_owned();
        }
    }
    Ok(serde_json::json!({
        "target":id, "external":store.external_workspace(id)?, "workspaces":workspaces,
    }))
}
