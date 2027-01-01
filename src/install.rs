//! User-scoped skills, host guides and MCP registration.
pub(crate) mod registration;
use crate::{
    Command,
    changes::{Changes, read_config as read},
    host, pack, project,
};
use anyhow::{Context, Result, bail, ensure};
use clap::Args;
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

#[derive(Args)]
pub struct Hosts {
    /// 默认检测 PATH 上的宿主
    #[arg(long, value_delimiter=',', value_parser=["codex","claude"])]
    host: Vec<String>,
}

#[derive(Args)]
pub struct Options {
    #[command(flatten)]
    hosts: Hosts,
    /// 仅检查并预览变更
    #[arg(long)]
    dry_run: bool,
    /// 跳过用户级 basic 模板
    #[arg(long)]
    without_basic: bool,
    /// 只修复系统入口，保留 Pack 现状
    #[arg(long)]
    repair: bool,
    /// 自动管理用户登录服务，或由外部管理器托管 orch serve
    #[arg(long, value_enum)]
    service: Option<crate::service::manager::Mode>,
}

macro_rules! bundle {
    ($base:literal, $($file:literal),+ $(,)?) => {
        &[$(($file, include_str!(concat!("../", $base, "/", $file)))),+]
    }
}
const SKILLS: &[(&str, &str)] = bundle!(
    "skills",
    "orchestrator/SKILL.md",
    "orchestrator/references/commands.md",
    "orchestrator/references/exceptions.md",
    "orchestrator-pack/SKILL.md",
    "orchestrator-pack/references/resources.md",
);
const BASIC: &[(&str, &str)] = bundle!(
    "orchestrator-packs/basic",
    "pack.toml",
    "roles/engineer.md",
    "strategies/balanced.md",
    "roles/researcher.md",
    "playbooks/feature.md",
    "playbooks/bug-fix.md",
    "playbooks/investigation.md",
    "playbooks/goal-planning.md",
    "playbooks/delivery.md",
    "playbooks/improvement.md",
    "playbooks/collaboration.md",
    "playbooks/recovery.md",
    "policies/decision.md",
    "policies/delegation.md",
    "policies/execution.md",
    "policies/interaction.md",
    "policies/verification.md",
    "lints/fixtures.toml",
);

const BEGIN: &str = "<!-- orchestrator:begin -->";
const END: &str = "<!-- orchestrator:end -->";

fn check_directory(path: &Path) -> Result<()> {
    match path.symlink_metadata() {
        Ok(meta) => ensure!(meta.is_dir(), "需要普通目录 {}", path.display()),
        Err(err) if err.kind() == ErrorKind::NotFound => {}
        Err(err) => return Err(err.into()),
    }
    Ok(())
}

fn guide(old: &str, remove: bool) -> Result<String> {
    let block = format!("{BEGIN}\n{}{END}", include_str!("../skills/guide.md"));
    match (old.find(BEGIN), old.find(END)) {
        (None, None) if remove => Ok(old.to_owned()),
        (None, None) => {
            let separator = if old.is_empty() || old.ends_with('\n') {
                ""
            } else {
                "\n"
            };
            Ok(format!("{old}{separator}{block}\n"))
        }
        (Some(start), Some(end))
            if start < end && old.matches(BEGIN).count() == 1 && old.matches(END).count() == 1 =>
        {
            let tail = &old[end + END.len()..];
            if remove {
                Ok(format!(
                    "{}{}",
                    &old[..start],
                    tail.strip_prefix('\n').unwrap_or(tail)
                ))
            } else {
                Ok(format!("{}{block}{tail}", &old[..start]))
            }
        }
        _ => bail!("全局指引的 orchestrator 标记冲突"),
    }
}

struct Plan {
    changes: Changes,
    preview: bool,
    pending: bool,
}

impl Plan {
    fn write(&mut self, path: &Path, old: Option<String>, new: &str) -> Result<()> {
        if old.as_deref().unwrap_or_default() == new {
            return Ok(());
        }
        println!("更新 {}", path.display());
        self.pending = true;
        if !self.preview {
            fs::create_dir_all(path.parent().context("缺少目录")?)?;
            self.changes.config(
                path.to_owned(),
                new.as_bytes().to_vec(),
                old.map(String::into_bytes),
            )?;
        }
        Ok(())
    }

    fn host(&mut self, name: &str, user: &Path, home: &Path, remove: bool) -> Result<()> {
        let (dir, guide_name, skills) = match name {
            "codex" => {
                let dir = env::var_os("CODEX_HOME")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| user.join(".codex"));
                if dir.join("AGENTS.override.md").is_file() {
                    eprintln!("注意：AGENTS.override.md 可能遮蔽全局指引");
                }
                (dir, "AGENTS.md", user.join(".agents/skills"))
            }
            "claude" => {
                let dir = env::var_os("CLAUDE_CONFIG_DIR")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| user.join(".claude"));
                let skills = dir.join("skills");
                (dir, "CLAUDE.md", skills)
            }
            _ => bail!("不支持的宿主 {name}"),
        };
        ensure!(dir.is_absolute(), "宿主配置目录必须是绝对路径");
        check_directory(&dir)?;
        check_directory(skills.parent().context("缺少宿主路径")?)?;
        check_directory(&skills)?;
        self.registration(name, user, home, remove)?;
        let file = dir.join(guide_name);
        let old = read(&file)?;
        let updated = guide(old.as_deref().unwrap_or_default(), remove)?;
        self.write(&file, old, &updated)?;
        for skill in ["orchestrator", "orchestrator-pack"] {
            let link = skills.join(skill);
            let source = home.join("skills").join(skill);
            match link.symlink_metadata() {
                Ok(_) if crate::platform::link_matches(&link, &source) && remove => {
                    self.changes.unlink(&link, &source)?;
                    println!("解除 {}", link.display());
                }
                Ok(_) if crate::platform::link_matches(&link, &source) => {}
                Err(e) if e.kind() == ErrorKind::NotFound => {
                    if !remove {
                        println!("链接 {} → {}", link.display(), source.display());
                        self.pending = true;
                        if !self.preview {
                            fs::create_dir_all(&skills)?;
                            self.changes.link(link, source)?;
                        }
                    }
                }
                _ if remove => eprintln!("保留非托管路径 {}", link.display()),
                _ => bail!("Skill 同名冲突 {}", link.display()),
            }
        }
        Ok(())
    }

    fn system_skills(&mut self, home: &Path) -> Result<()> {
        let root = home.join("skills");
        check_directory(&root)?;
        let receipt = root.join(".orch-files.json");
        let previous = read(&receipt)?;
        let owned: BTreeMap<String, String> =
            serde_json::from_str(previous.as_deref().unwrap_or("{}"))?;
        let mut hashes = BTreeMap::new();
        for &(file, body) in SKILLS {
            let file_path = Path::new(file);
            for parent in file_path.ancestors().skip(1) {
                check_directory(&root.join(parent))?;
            }
            let path = root.join(file);
            let old = read(&path)?;
            if let Some(text) = &old {
                ensure!(
                    text == body || owned.get(file) == Some(&crate::fingerprint(text)),
                    "系统 Skill 存在本地改动 {}",
                    path.display()
                );
            }
            self.write(&path, old, body)?;
            hashes.insert(file, crate::fingerprint(body));
        }
        self.write(&receipt, previous, &serde_json::to_string(&hashes)?)
    }

    fn seed(&mut self, home: &Path, skip: bool) -> Result<()> {
        let marker = home.join(".basic-seeded");
        if read(&marker)?.is_some() {
            return Ok(());
        }
        if skip {
            return self.write(&marker, None, "skipped\n");
        }
        let root = home.join("packs/basic");
        check_directory(&home.join("packs"))?;
        check_directory(&root)?;
        if root.try_exists()? || pack::user_pack_exists(home, "basic")? {
            println!("保留已有 basic");
            ensure!(
                root.join("pack.toml").is_file() || !root.exists(),
                "basic 目录已占用，缺少 pack.toml"
            );
        } else {
            println!("创建用户模板 {}", root.display());
            if !self.preview {
                // Stage out of the discovery namespace. Publish only the complete pack.
                let staging = home.join(format!(".basic-{}", std::process::id()));
                fs::create_dir(&staging)?;
                let publish = || -> Result<()> {
                    for &(name, body) in BASIC {
                        let file = staging.join(name);
                        fs::create_dir_all(file.parent().context("缺少模板目录")?)?;
                        fs::write(file, body)?;
                    }
                    fs::create_dir_all(home.join("packs"))?;
                    ensure!(!root.try_exists()?, "basic 目录已出现，请重试");
                    fs::rename(&staging, &root)?;
                    Ok(())
                };
                if let Err(err) = publish() {
                    let _ = fs::remove_dir_all(&staging);
                    return Err(err);
                }
            }
        }
        self.write(&marker, None, "basic\n")
    }
}

pub fn run(command: Command) -> Result<()> {
    let doctor = matches!(command, Command::Doctor(_));
    let remove = matches!(command, Command::Uninstall(_));
    let options = match &command {
        Command::Install(options) => &options.hosts,
        Command::Doctor(hosts) | Command::Uninstall(hosts) => hosts,
        _ => unreachable!(),
    };
    if doctor {
        diagnose();
        crate::service::diagnose(&project::home()?)?;
    }
    let preview = doctor || matches!(&command, Command::Install(o) if o.dry_run);
    let mut hosts: BTreeSet<_> = options.host.iter().map(String::as_str).collect();
    if hosts.is_empty() {
        for name in ["codex", "claude"] {
            if host::adapter(name)?.executable().is_ok() {
                hosts.insert(name);
            }
        }
    }
    ensure!(!hosts.is_empty(), "未检测到宿主，请指定 --host");
    let user = crate::platform::home_dir()?;
    ensure!(user.is_absolute(), "HOME 必须为绝对路径");
    let home = project::home()?;
    check_directory(&home)?;
    let _lock = if preview || (remove && !home.exists()) {
        None
    } else {
        fs::create_dir_all(&home)?;
        let lock = crate::platform::lock_file(home.join("install.lock"))?;
        lock.try_lock().context("另一个安装操作正在进行")?;
        Some(lock)
    };
    let mut plan = Plan {
        changes: Changes::default(),
        preview,
        pending: false,
    };
    if !remove {
        plan.system_skills(&home)?;
    }
    for name in hosts {
        plan.host(name, &user, &home, remove)?;
        if doctor {
            registration::diagnose_project(name)?;
        }
        println!("已检查 {name} 全局入口");
    }
    let desktop = crate::platform::same_path(&home, &user.join(".orchestrator"));
    let start_desktop = desktop && matches!(&command,Command::Install(o) if !o.repair);
    let mode = match &command {
        Command::Install(options) => options.service,
        _ => None,
    };
    if let Command::Install(options) = command
        && !options.repair
    {
        plan.seed(&home, options.without_basic)?;
    }
    // The shared service belongs to the installation, not an individual host.
    let mut keep_service = false;
    if remove {
        for host in ["codex", "claude"] {
            if read(&home.join(format!(".{host}-mcp.json")))?.is_some_and(|v| v != "null") {
                keep_service = true;
                break;
            }
        }
    }
    if !keep_service {
        match crate::service::manager::configure(&home, mode, remove, preview) {
            Ok(changed) => plan.pending |= changed,
            Err(error) if mode.is_none() && !remove && !doctor => {
                eprintln!("跳过登录服务 · {error:#}");
            }
            Err(error) => return Err(error),
        }
    }
    ensure!(
        !doctor || !plan.pending,
        "全局入口需要更新，执行 orch install --repair"
    );
    plan.changes.commit();
    if !preview
        && start_desktop
        && !crate::service::manager::external(&home)?
        && let Err(err) = crate::service::track(None, None, 0, false, None)
    {
        eprintln!("追踪页面启动失败 · {err}，请运行 orch doctor");
    }
    Ok(())
}

fn diagnose() {
    println!("运行平台 {} / {}", env::consts::OS, env::consts::ARCH);
    println!(
        "桌面 · {}",
        if crate::platform::desktop_available() {
            "可打开浏览器和目录"
        } else {
            "使用链接和目录路径"
        }
    );
    for name in ["codex", "claude"] {
        match crate::platform::executable(name) {
            Ok(path) => println!("{name} · {}", path.display()),
            Err(err) => println!("{name} · {err}"),
        }
    }
    let hc = crate::herdr::executable().and_then(|path| {
        let version = host::probe_command(&path, &["--version"])?;
        host::probe_command(&path, &["connect", "--help"]).context("hc 缺少 connect 命令")?;
        Ok(format!("{} · {version} · hc connect", path.display()))
    });
    match hc {
        Ok(info) => println!("终端 · {info}"),
        Err(err) => println!("终端不可用 · {err:#}"),
    }
    if crate::sandbox::available() {
        println!("目录写保护 · sandbox-exec");
    } else {
        println!("目录写保护 · 当前环境不支持");
    }
    if let Ok(home) = project::home() {
        let path = home.join("install.lock");
        if path.is_file() {
            match fs::File::open(path).and_then(|lock| lock.try_lock_shared().map_err(Into::into)) {
                Ok(()) => println!("安装锁 · 可用"),
                Err(err) => println!("安装锁 · 占用或不可用 ({err})"),
            }
        } else {
            println!("安装锁 · 尚未创建");
        }
    }
}
