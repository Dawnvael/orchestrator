//! One login job for the default library. Receipts identify our exact job,
//! including local edits. A custom library stays on demand unless externally managed.
use super::instance;
use crate::{changes::Changes, platform};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    env,
    path::{Path, PathBuf},
};

#[cfg(unix)]
#[path = "manager/unix.rs"]
mod native;
#[cfg(windows)]
#[path = "manager/windows.rs"]
mod native;

#[derive(Clone, Copy, clap::ValueEnum, PartialEq)]
pub enum Mode {
    Auto,
    External,
}

#[derive(Serialize, Deserialize, PartialEq)]
struct Launch {
    exe: PathBuf,
    port: u16,
    dirs: Vec<PathBuf>,
    hc: Option<PathBuf>,
}

impl Launch {
    fn current() -> Result<Self> {
        let mut dirs = vec![];
        for name in ["hc", "herdr-app", "codex", "claude", "node", "xdg-open"] {
            if let Ok(bin) = platform::executable(name)
                && let Some(dir) = bin.parent()
                && !dirs.iter().any(|p| p == dir)
            {
                dirs.push(dir.to_owned());
            }
        }
        Ok(Self {
            exe: env::current_exe()?,
            port: super::port()?,
            dirs,
            hc: env::var_os("ORCH_HC")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute()),
        })
    }
}

#[derive(Serialize, Deserialize)]
enum Registration {
    External,
    Login {
        signature: String,
        launch: Launch,
    },
    // Older macOS installations recorded a map of plist paths to fingerprints.
    #[cfg(unix)]
    #[serde(untagged)]
    Legacy(std::collections::BTreeMap<PathBuf, String>),
}

fn receipt(home: &Path) -> PathBuf {
    home.join(".desktop.json")
}

fn read(home: &Path) -> Result<Option<Registration>> {
    Ok(crate::changes::read_config(&receipt(home))?
        .map(|text| serde_json::from_str(&text))
        .transpose()?)
}

fn signature(registration: &Registration, _home: &Path) -> Option<String> {
    match registration {
        Registration::Login { signature, .. } => Some(signature.clone()),
        Registration::External => None,
        #[cfg(unix)]
        Registration::Legacy(map) => map.get(&native::job_path(_home)).cloned(),
    }
}

pub(super) fn configured_port(home: &Path) -> Result<Option<u16>> {
    Ok(match read(home)? {
        Some(Registration::Login { launch, .. }) => Some(launch.port),
        _ => None,
    })
}

pub(crate) fn external(home: &Path) -> Result<bool> {
    Ok(matches!(read(home)?, Some(Registration::External)))
}

fn default_home(home: &Path) -> bool {
    platform::home_dir().is_ok_and(|p| platform::same_path(home, &p.join(".orchestrator")))
}

pub(super) fn describe(home: &Path) -> Result<()> {
    let label = match read(home)? {
        Some(Registration::External) => "外部托管",
        Some(reg) if default_home(home) && signature(&reg, home).is_some() => native::NAME,
        _ => "按需启动",
    };
    println!("服务管理 · {label}");
    Ok(())
}

// The install lock protects the receipt. The start lock also excludes helpers
// during registration, so no on-demand process races the first login launch.
pub(crate) fn configure(
    home: &Path,
    mode: Option<Mode>,
    remove: bool,
    preview: bool,
) -> Result<bool> {
    let _lock = if preview || !home.exists() {
        None
    } else {
        Some(instance::start_lock(home)?)
    };
    let previous = crate::changes::read_config(&receipt(home))?;
    let old: Option<Registration> = previous.as_deref().map(serde_json::from_str).transpose()?;
    let external = !remove
        && match mode {
            Some(choice) => choice == Mode::External,
            None => matches!(old, Some(Registration::External)),
        };
    let owned = old.as_ref().and_then(|reg| signature(reg, home));
    let login = default_home(home) && !external && !remove;
    if !login && owned.is_none() && !external && old.is_none() {
        return Ok(false);
    }

    if login && owned.is_none() && mode.is_none() && instance::foreground(home)? {
        println!("已有前台或外部服务，跳过注册");
        return Ok(false);
    }
    let mut changes = Changes::default();
    let mut reload = false;
    let mut next = external.then_some(Registration::External);
    if login || owned.is_some() {
        ensure!(default_home(home), "登录服务只属于默认用户目录");
        if !native::available() {
            ensure!(owned.is_none(), "{} 暂不可用，保留原有注册", native::NAME);
            println!("登录服务 · 当前环境不可用，按需启动");
        } else {
            let actual = native::signature(home)?;
            ensure!(
                actual.is_none() || actual == owned,
                "保留同名或已编辑的 {} 配置",
                native::NAME
            );
            #[cfg(unix)]
            if owned.is_none() && actual.is_none() {
                ensure!(!native::enabled(home)?, "已有同名服务，保留用户注册");
            }
            if login {
                let launch = Launch::current()?;
                let unchanged = matches!(&old, Some(Registration::Login {launch: prior,..}) if prior == &launch);
                reload = !unchanged || actual.is_none() || !native::enabled(home)?;
                if reload {
                    println!("注册用户服务 · {}", native::NAME);
                    if preview {
                        return Ok(true);
                    }
                }
                let signature = if reload {
                    native::register(home, &launch, actual.as_deref(), &mut changes)?
                } else {
                    actual.context("缺少登录配置")?
                };
                next = Some(Registration::Login { signature, launch });
            } else if let Some(hash) = actual {
                println!("解除用户服务 · {}", native::NAME);
                if preview {
                    return Ok(true);
                }
                instance::stop_login(home)?;
                native::remove(home, &hash, &mut changes)?;
            }
        }
    }
    let updated = next.as_ref().map(serde_json::to_string).transpose()?;
    let changed = updated != previous;
    if preview {
        if changed {
            println!("更新服务管理方式");
        }
        return Ok(changed);
    }
    if changed {
        match updated {
            Some(body) => changes.config(
                receipt(home),
                body.into_bytes(),
                previous.map(String::into_bytes),
            )?,
            None => changes.remove_config(
                receipt(home),
                previous.context("缺少安装记录")?.into_bytes(),
            )?,
        }
    }
    if external && changed {
        instance::stop_owned(home)?;
    }
    changes.commit();

    if matches!(next, Some(Registration::Login { .. })) {
        let activate = || -> Result<()> {
            if reload {
                instance::stop_login(home)?;
                native::enable(home)?;
            }
            instance::handoff(home)
        };
        if let Err(error) = activate() {
            eprintln!("登录服务已登记，启动失败 · {error:#}，请运行 orch doctor");
        }
    }
    Ok(false)
}

pub(super) struct Job(String);

impl Job {
    pub(super) fn start(&self, home: &Path) -> Result<()> {
        native::start(home, &self.0)
    }
}

/// Check ownership before draining a running backend.
pub(super) fn login_job(home: &Path, port: u16) -> Result<Option<Job>> {
    let Some(reg) = read(home)? else {
        return Ok(None);
    };
    if matches!(reg, Registration::External) {
        bail!("请通过外部服务管理器启动 orch serve");
    }
    if !default_home(home) || !native::available() {
        return Ok(None);
    }
    let Some(hash) = signature(&reg, home) else {
        return Ok(None);
    };
    if let Registration::Login { launch, .. } = reg {
        ensure!(
            launch.port == port,
            "登录服务使用 MCP 端口 {}，请核对 ORCH_PORT 或修复安装",
            launch.port
        );
    }
    let Some(actual) = native::signature(home)? else {
        return Ok(None);
    };
    ensure!(actual == hash, "登录服务已被修改，请核对服务配置");
    if !native::enabled(home)? {
        return Ok(None);
    }
    Ok(Some(Job(hash)))
}

// Rebuild only the required environment. The manager invokes the binary
// directly, so paths never undergo shell or PowerShell interpolation.
pub(crate) fn login() -> Result<()> {
    super::require_local_user()?;
    let home = platform::home_dir()?.join(".orchestrator");
    let Some(Registration::Login { launch, .. }) = read(&home)? else {
        bail!("缺少用户登录服务记录")
    };
    let mut dirs = launch.dirs;
    dirs.extend(
        env::split_paths(&env::var_os("PATH").unwrap_or_default()).filter(|dir| dir.is_absolute()),
    );
    let mut vars = vec![
        ("PATH", env::join_paths(dirs)?),
        ("ORCH_HOME", home.as_os_str().to_owned()),
        ("ORCH_PORT", launch.port.to_string().into()),
        ("ORCH_LOGIN_SERVICE", "1".into()),
    ];
    if let Some(hc) = launch.hc {
        vars.push(("ORCH_HC", hc.into_os_string()));
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        Err(std::process::Command::new(env::current_exe()?)
            .arg("serve")
            .envs(vars)
            .current_dir(home)
            .exec()
            .into())
    }
    #[cfg(windows)]
    {
        for (key, value) in vars {
            // SAFETY: Rust permits process environment updates on Windows.
            unsafe {
                env::set_var(key, value);
            }
        }
        super::serve(&home, 0)
    }
}
