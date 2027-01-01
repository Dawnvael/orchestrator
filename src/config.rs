//! Files contain user preferences and project overrides. Named profiles replace whole entries.
use crate::{host::Profile, project::Scope};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::{collections::BTreeMap, path::Path};

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Defaults {
    pub host: Option<String>,
    pub profile: Option<String>,
}
#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Selection {
    pub enabled: Vec<String>,
    pub disabled: Vec<String>,
}
#[derive(Default, Deserialize)]
#[serde(default)]
pub struct StrategyConfig {
    pub enabled: Option<bool>,
    pub default: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Config {
    pub strategy: StrategyConfig,
    pub defaults: Defaults,
    pub profiles: BTreeMap<String, Profile>,
    pub packs: Selection,
    pub policies: Selection,
    pub lints: Selection,
}
impl Config {
    pub fn read(path: &Path) -> Result<Self> {
        if !path.try_exists()? {
            return Ok(Self::default());
        }
        ensure!(
            path.symlink_metadata()?.is_file() && crate::platform::real_path(path)?,
            "配置路径含链接 {}",
            path.display()
        );
        toml::from_str(&std::fs::read_to_string(path)?).with_context(|| path.display().to_string())
    }
}

#[derive(Default)]
pub struct Layers {
    pub user: Config,
    pub project: Config,
}
impl Layers {
    pub fn load(scope: &Scope) -> Result<Self> {
        let mut layers = Self::default();
        if let Some(home) = &scope.home {
            layers.user = Config::read(&home.join("config.toml"))?;
        }
        if let Some(root) = &scope.root {
            layers.project = Config::read(&root.join(".orchestrator/project.toml"))?;
        }
        Ok(layers)
    }

    pub fn default_strategy(&self) -> Option<&str> {
        let project = &self.project.strategy;
        let user = &self.user.strategy;
        if project.enabled == Some(false) {
            return None;
        }
        project.default.as_deref().or_else(|| {
            user.default
                .as_deref()
                .filter(|_| user.enabled != Some(false))
        })
    }

    pub fn defaults(&self) -> Defaults {
        Defaults {
            host: self
                .project
                .defaults
                .host
                .clone()
                .or_else(|| self.user.defaults.host.clone()),
            profile: self
                .project
                .defaults
                .profile
                .clone()
                .or_else(|| self.user.defaults.profile.clone()),
        }
    }
}
