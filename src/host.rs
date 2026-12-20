//! Host-specific configuration is rendered into a plan, never executed by an adapter.
mod claude;
mod codex;
mod console;

use crate::{context::AgentSpec, workspace::Layout};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    env,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

#[derive(clap::Subcommand)]
pub enum Action {
    List,
    Inspect { host: String },
}

#[derive(Debug, Default, Deserialize, Serialize, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "kebab-case")]
pub enum Mode {
    #[default]
    Project,
    Workspace,
}

#[derive(Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub host: Option<String>,
    pub model: Option<String>,
    pub reasoning_effort: Option<String>,
    #[serde(default)]
    pub mode: Mode,
    pub access: Option<String>,
}

impl Profile {
    pub fn resolve(
        mut layers: crate::config::Layers,
        requested: Option<String>,
        name: Option<String>,
    ) -> Result<(String, Option<String>, Self)> {
        let defaults = layers.defaults();
        let name = name.or_else(|| {
            defaults.profile.filter(|key| {
                let profile = layers
                    .project
                    .profiles
                    .get(key)
                    .or_else(|| layers.user.profiles.get(key));
                let project_host = layers
                    .project
                    .defaults
                    .host
                    .as_ref()
                    .filter(|_| layers.project.defaults.profile.is_none());
                requested.as_ref().or(project_host).is_none_or(|host| {
                    host != "console"
                        && profile
                            .and_then(|p| p.host.as_ref())
                            .is_none_or(|h| h == host)
                })
            })
        });
        let profile = match name.as_ref() {
            None => Self::default(),
            Some(key) => layers
                .project
                .profiles
                .remove(key)
                .or_else(|| layers.user.profiles.remove(key))
                .with_context(|| format!("未知运行配置 {key}"))?,
        };
        let host = requested
            .or_else(|| profile.host.clone())
            .or(defaults.host)
            .context("请指定宿主或 defaults.host")?;
        let adapter = adapter(&host)?;
        ensure!(
            profile.host.as_deref().is_none_or(|h| h == adapter.id()),
            "运行配置与宿主不匹配"
        );
        let caps = adapter.capabilities();
        for value in [&profile.model, &profile.reasoning_effort]
            .into_iter()
            .flatten()
        {
            ensure!(
                !value.trim().is_empty()
                    && !value.starts_with('-')
                    && !value.chars().any(char::is_control),
                "运行参数无效"
            );
        }
        ensure!(caps.model || profile.model.is_none(), "宿主不支持指定模型");
        ensure!(
            caps.effort || profile.reasoning_effort.is_none(),
            "宿主不支持推理强度"
        );
        ensure!(
            caps.workspace || profile.mode == Mode::Project,
            "宿主不支持专属目录"
        );
        if let Some(access) = &profile.access {
            ensure!(
                caps.access.contains(&access.as_str()),
                "宿主不支持所需权限 {access}"
            );
        }
        Ok((host, name, profile))
    }
}

#[derive(Serialize, Deserialize)]
pub struct LaunchPlan {
    pub cwd: PathBuf,
    pub args: Vec<String>,
    pub files: BTreeMap<PathBuf, String>,
    pub links: BTreeMap<PathBuf, PathBuf>,
}

impl LaunchPlan {
    pub fn new(spec: &AgentSpec, layout: &Layout) -> Self {
        let cwd = match spec.profile.mode {
            Mode::Project => layout.project.clone(),
            Mode::Workspace => layout.run.clone(),
        };
        Self {
            cwd,
            args: vec![],
            files: BTreeMap::new(),
            links: BTreeMap::new(),
        }
    }

    pub fn add_skills(&mut self, folder: &str, spec: &AgentSpec) {
        for (name, source) in &spec.skills {
            self.links
                .insert(Path::new(folder).join("skills").join(name), source.clone());
        }
    }
}

#[derive(Default, Serialize)]
pub struct Capabilities {
    model: bool,
    effort: bool,
    workspace: bool,
    access: &'static [&'static str],
}

/// Delivery strategies describe terminal input. The transport owns retries and acknowledgements.
pub trait DeliveryPolicy: Sync {
    fn requires_idle(&self) -> bool;
    fn render(&self, lines: &[String]) -> String;
}

struct IdleText;

impl DeliveryPolicy for IdleText {
    fn requires_idle(&self) -> bool {
        true
    }

    fn render(&self, lines: &[String]) -> String {
        lines.join("\n")
    }
}

pub trait HostAdapter: Sync {
    fn delivery(&self) -> &dyn DeliveryPolicy {
        &IdleText
    }

    fn id(&self) -> &'static str;
    fn capabilities(&self) -> Capabilities;
    fn prepare(&self, spec: &AgentSpec, layout: &Layout) -> Result<LaunchPlan>;
    fn skills_root(&self) -> Option<&'static str> {
        None
    }
    fn config_path(&self) -> Option<&'static str> {
        None
    }
    fn merge_config(
        &self,
        _original: &str,
        _args: &[String],
        _previous: Option<&[String]>,
    ) -> Result<Option<String>> {
        anyhow::bail!("宿主不支持 MCP 配置")
    }
    fn builtin(&self) -> bool {
        false
    }
    fn probe(&self) -> serde_json::Value {
        let executable = self.executable().ok();
        serde_json::json!({
            "host":self.id(),"installed":executable.is_some(),"builtin":self.builtin(),
            "executable":executable.filter(|p|!p.is_empty()),"config":self.config_path(),
            "skills":self.skills_root(),"capabilities":self.capabilities()
        })
    }

    fn version(&self) -> Result<String> {
        use std::{
            process::{Command, Stdio},
            time::Duration,
        };
        use wait_timeout::ChildExt;
        if self.builtin() {
            return Ok(env!("CARGO_PKG_VERSION").into());
        }
        let mut child = Command::new(self.executable()?)
            .arg("--version")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        if child.wait_timeout(Duration::from_secs(3))?.is_none() {
            let _ = child.kill();
            child.wait()?;
            anyhow::bail!("版本查询超时");
        }
        let output = child.wait_with_output()?;
        ensure!(output.status.success(), "版本查询失败");
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    }

    fn executable(&self) -> Result<String> {
        if self.builtin() {
            return Ok(String::new());
        }
        let host = self.id();
        let path = env::var_os("PATH").context("缺少 PATH")?;
        let bin = env::split_paths(&path)
            .map(|d| d.join(host))
            .find(|p| {
                p.metadata()
                    .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
            })
            .with_context(|| format!("未安装 {host}"))?;
        Ok(std::path::absolute(bin)?.display().to_string())
    }
}

static ADAPTERS: &[&dyn HostAdapter] = &[&codex::Codex, &claude::Claude, &console::Console];

pub fn adapter(id: &str) -> Result<&'static dyn HostAdapter> {
    ADAPTERS
        .iter()
        .copied()
        .find(|a| a.id() == id)
        .with_context(|| format!("未知宿主 {id}，请查看 orch host list"))
}

pub fn delivery(id: &str) -> &'static dyn DeliveryPolicy {
    // Externally bound terminals have no launch adapter. Require a reported idle state.
    match adapter(id) {
        Ok(host) => host.delivery(),
        Err(_) => &IdleText,
    }
}

pub fn is_console(id: &str) -> bool {
    adapter(id).is_ok_and(|a| a.builtin())
}

pub fn list() -> Vec<serde_json::Value> {
    ADAPTERS.iter().map(|adapter| adapter.probe()).collect()
}

pub fn show(action: Action) -> Result<()> {
    match action {
        Action::List => println!("{}", serde_json::to_string_pretty(&list())?),
        Action::Inspect { host } => {
            let adapter = adapter(&host)?;
            let mut info = adapter.probe();
            info["version"] = serde_json::json!(adapter.version().ok());
            println!("{}", serde_json::to_string_pretty(&info)?);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_console_receives_a_command_instead_of_message_text() {
        let lines = vec!["one".into(), "two".into()];
        let console = delivery("console");
        assert!(!console.requires_idle());
        assert_eq!(console.render(&lines), "show");
        for id in ["codex", "claude", "existing"] {
            let policy = delivery(id);
            assert!(policy.requires_idle());
            assert_eq!(policy.render(&lines), "one\ntwo");
        }
    }
}
