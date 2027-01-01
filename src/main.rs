mod binding;
mod changes;
mod config;
mod context;
mod control;
mod delivery;
mod herdr;
mod host;
mod install;
mod lint;
mod live;
use live::tree;
mod fault;
mod mcp;
mod pack;
mod platform;
mod project;
mod query;
mod rules_cli;
mod runtime;
mod sandbox;
mod service;
mod store;
mod track;
mod work;
mod workflow;
mod workspace;
use workflow::record;

use anyhow::{Context, Result, bail, ensure};
use clap::{Args, Parser, Subcommand};

use std::{
    env,
    io::{self, Write},
    path::PathBuf,
};
use store::Store;
use work::*;

fn fingerprint(text: &str) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(text))
}

#[derive(Parser)]
#[command(
    version,
    about = "Orchestrator · 单机多 Agent 工作驱动，目标和事件使用纯数字编号"
)]
struct Cli {
    /// 校验当前用户工作库路径，切换用户目录请使用 ORCH_HOME
    #[arg(long)]
    db: Option<PathBuf>,
    /// 选择登记的项目编号、名称或根目录
    #[arg(long)]
    project: Option<String>,
    /// 使用指定身份进行人工操作或启动固定身份 MCP
    #[arg(long="as",value_parser=nonempty)]
    actor: Option<String>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// 安装或更新用户级 Agent 入口，首次可附带 basic
    Install(install::Options),
    /// 核对用户级 MCP、Skill、宿主指引及本机运行能力
    Doctor(install::Hosts),
    /// 解除指定宿主的全局入口，保留用户资产
    Uninstall(install::Hosts),
    /// 列出、登记项目或导入旧库
    Project {
        #[command(subcommand)]
        action: project::Action,
    },
    /// 查看当前项目或全部项目的工作状态
    Status {
        #[arg(long)]
        all: bool,
    },
    /// 打开本机追踪界面，按需启动用户级后端
    Track {
        /// 选择登记的项目编号、名称或根目录
        #[arg(long)]
        project: Option<String>,
        /// 打开指定目标
        #[arg(long)]
        target: Option<Id>,
        /// Web 端口，默认工作库优先使用 18766
        #[arg(long, default_value_t = 0)]
        port: u16,
        /// 仅打印访问地址
        #[arg(long)]
        no_open: bool,
    },
    /// 查看内置宿主、可执行程序和支持的能力
    Host {
        #[command(subcommand)]
        action: host::Action,
    },
    /// 查找与管理参与工作区
    Workspace {
        #[command(subcommand)]
        action: workspace::Action,
    },
    /// 登记项目，按需同步原生 Skill
    Init {
        #[arg(long, value_delimiter = ',')]
        host: Vec<String>,
        /// 已完成用户级安装时，移除本项目匹配的旧版 MCP 入口
        #[arg(long)]
        migrate_mcp: bool,
    },
    /// 前台运行用户级 MCP 和 Web 服务，或管理已有实例
    Serve {
        #[arg(long, hide = true, conflicts_with = "web_port")]
        login: bool,
        /// 前台启动或重启时指定 Web 端口
        #[arg(long, global = true)]
        web_port: Option<u16>,
        #[command(subcommand)]
        action: Option<service::Action>,
    },
    /// 宿主调用的 HTTP 请求头助手
    #[command(hide = true)]
    Headers {
        #[arg(long)]
        home: Option<PathBuf>,
        #[arg(long)]
        port: Option<u16>,
        #[arg(long)]
        managed: bool,
    },
    /// 通过标准输入输出提供 MCP 工作和资源接口
    Mcp {
        /// 可信的本地交互入口，按用户决定代办根目标操作
        #[arg(long, conflicts_with = "managed")]
        interactive: bool,
        /// 托管启动必须验证终端凭据
        #[arg(long, hide = true)]
        managed: bool,
    },
    /// 管理本地资源包
    Pack {
        #[arg(long, global = true, conflicts_with = "local")]
        user: bool,
        #[arg(long = "project", global = true)]
        local: bool,
        #[command(subcommand)]
        action: pack::Action,
    },
    /// 发现已启用的角色
    Role {
        #[command(subcommand)]
        action: pack::Browse,
    },
    /// 发现已启用的工作方法
    Playbook {
        #[command(subcommand)]
        action: pack::PlaybookBrowse,
    },
    /// 查阅包内 Skill 说明
    Skill {
        #[command(subcommand)]
        action: pack::Browse,
    },
    /// 查询并显式启停项目行为规则
    Policy {
        #[command(subcommand)]
        action: rules_cli::RuleAction,
    },
    /// 管理 macOS 托管进程只读目录
    Lint {
        #[command(subcommand)]
        action: rules_cli::LintAction,
    },
    /// 查看项目已启用的规则和限制快照
    Context,
    /// 在内存中演示委托、反馈与验收
    Demo,
    /// 工作树
    Tree,
    /// 工作树叠加终端状态
    Live {
        /// 订阅当前工作库关联的终端事件，Ctrl+C 结束
        #[arg(long)]
        watch: bool,
    },
    /// 核对目标、验收依据和历史
    Show { target: Id },
    /// 进入终端，Ctrl+\ 脱离
    Attach { target: Id },
    /// 读取终端现场
    Read { target: Id },
    /// 空闲时提醒会话查看记录
    #[command(hide = true)]
    Notify { target: Id },
    /// 联系直属上级 parent 或直属子目标编号
    #[command(hide = true)]
    Send {
        to: String,
        #[arg(value_parser=nonempty)]
        text: String,
        #[arg(long)]
        from: Option<Id>,
    },
    #[command(hide = true)]
    Deliver { target: Id },
    #[command(hide = true)]
    Dispatcher { core: String },
    /// 关联已有本机 hc 终端
    Bind {
        target: Id,
        address: String,
        #[arg(long)]
        role: Option<String>,
    },
    /// 启动或恢复承担者
    Launch {
        target: Id,
        host: Option<String>,
        /// 项目 .orchestrator/project.toml 中的运行配置
        #[arg(long,value_parser=nonempty)]
        profile: Option<String>,
        #[arg(long,value_parser=nonempty)]
        role: Option<String>,
    },
    /// 核对中断的启动操作
    Recover { target: Id },
    #[command(hide = true)]
    Worker {
        target: Id,
        ticket: String,
        program: String,
    },
    /// 用户指定承担者、目标、验收条件
    #[command(hide = true)]
    New {
        owner: String,
        title: String,
        /// 工作区短名称，默认取目标标题
        #[arg(long,value_parser=nonempty)]
        slug: Option<String>,
        check: String,
    },
    /// 指定承担者认领
    #[command(hide = true)]
    Claim {
        target: Id,
        session: String,
        #[arg(long)]
        role: Option<String>,
    },
    /// 暂停目标及其未结束的下级，尝试中断工作中的终端
    Pause {
        target: Id,
        #[arg(value_parser=nonempty)]
        reason: Option<String>,
    },
    /// 解除该目标发出的暂停，保留其他暂停来源
    Continue {
        target: Id,
        #[arg(long)]
        owner_only: bool,
    },
    /// 取消目标及其未结束的下级，保留已有成果
    Close { target: Id, reason: String },
    /// 关闭旧根目标，建立承接其成果的新根目标
    Replace {
        target: Id,
        owner: String,
        title: String,
        check: String,
        reason: String,
    },
    /// 手动会话恢复
    #[command(hide = true)]
    Resume { target: Id, session: String },
    /// 委托可独立验收的子目标
    #[command(hide = true)]
    Delegate {
        target: Id,
        owner: String,
        title: String,
        /// 工作区短名称，默认取目标标题
        #[arg(long,value_parser=nonempty)]
        slug: Option<String>,
        why: String,
        check: String,
    },
    /// 选用 包名/方法 或一次性 Markdown 文件
    #[command(hide = true)]
    Use {
        target: Id,
        path: String,
        reason: String,
    },
    /// 停用当前目标选用的方法，保留历史
    #[command(hide = true)]
    Stop {
        target: Id,
        path: String,
        reason: String,
    },
    /// 记录方案与依据
    #[command(hide = true)]
    Plan { target: Id, text: String },
    /// 用户直接反馈
    #[command(hide = true)]
    Feedback {
        target: Id,
        text: String,
        #[command(flatten)]
        delivery: Delivery,
    },
    /// 答复指定反馈
    #[command(hide = true)]
    Reply {
        target: Id,
        feedback: Id,
        text: String,
    },
    /// 提交结果与证据
    #[command(hide = true)]
    Submit {
        target: Id,
        result: String,
        evidence: String,
        #[command(flatten)]
        delivery: Delivery,
    },
    /// 通过指定验收请求
    #[command(hide = true)]
    Accept {
        target: Id,
        request: Id,
        reason: String,
    },
    /// 退回指定验收请求
    #[command(hide = true)]
    Reject {
        target: Id,
        request: Id,
        reason: String,
        #[command(flatten)]
        delivery: Delivery,
    },
}

#[derive(Args, Default)]
struct Delivery {
    /// 保存后提醒接收者
    #[arg(long)]
    notify: bool,
}

fn nonempty(value: &str) -> Result<String, String> {
    if value.trim().is_empty() {
        Err("内容不能为空".into())
    } else {
        Ok(value.trim().to_string())
    }
}

fn show(store: &mut Store, id: Id, actor: Option<&Actor>) -> Result<()> {
    let view = query::View::load(store, actor)?;
    let goals = &view.goals;
    let g = view.get(id)?;
    println!(
        "G{id}  {} · {}\n承担者  {}  |  会话  {}\n验收条件  {}",
        g.title,
        g.status(),
        g.owner,
        g.session.as_deref().unwrap_or("待认领"),
        g.check
    );
    if g.parent != 0 {
        if let Some(parent) = goals.get(&g.parent) {
            println!("上级  G{} · {} · {}", g.parent, parent.owner, g.why)
        } else {
            println!("上级  G{} · {}", g.parent, g.why)
        }
    }
    if let Some(b) = &g.binding {
        println!(
            "herdr-core  {} · {} · {}",
            b.address,
            b.host,
            b.role.as_deref().unwrap_or("原角色")
        )
    }
    for (n, msg) in &g.pending {
        println!("待答复 #{n}  {msg}");
    }
    if view.full(id) {
        for message in store.messages(id)? {
            println!("消息 {message}");
        }
    }
    if !g.evidence.is_empty() {
        println!("最近送审依据  {}", g.evidence)
    }
    if !view.full(id) {
        live::feedback_notice(&view, id, "");
        println!("交付  {}", g.result);
        return Ok(());
    }
    println!("工作历史（UTC）");
    for line in store.history(id)? {
        println!("{line}");
    }
    tree(&view, id, "  ", None);
    if let Some(r) = &g.role_snapshot {
        println!(
            "角色快照 {} @ {} · {}\n{}",
            r.reference, r.pack_version, r.version, r.content
        );
    }
    let rules = store.context()?.instructions();
    if !rules.is_empty() {
        println!("项目当前配置（新启动的托管进程加载）\n{rules}");
    }
    for m in g.methods() {
        println!("方法快照 {} @ {}\n{}", m.path, m.version, m.content)
    }
    Ok(())
}

fn mutate(store: &mut Store, actor: &Actor, cmd: Command) -> Result<()> {
    use Command::*;
    let notify = match &cmd {
        Feedback { delivery, .. } | Submit { delivery, .. } | Reject { delivery, .. } => {
            delivery.notify
        }
        _ => false,
    };
    let (id, fact) = match cmd {
        New {
            owner,
            title,
            slug,
            check,
        } => (
            0,
            Fact::New {
                strategy: None,
                owner,
                title,
                slug,
                check,
            },
        ),
        Claim {
            target,
            session,
            role,
        } => (
            target,
            workflow::participation(store, session, role, false)?,
        ),
        Resume { target, session } => {
            (target, workflow::participation(store, session, None, true)?)
        }
        Delegate {
            target,
            owner,
            title,
            slug,
            why,
            check,
        } => (
            target,
            Fact::Delegate {
                strategy: None,
                parent: target,
                owner,
                title,
                slug,
                why,
                check,
            },
        ),
        Use {
            target,
            path,
            reason,
        } => (
            target,
            Fact::Select(pack::cli_method(store.catalog(), path, reason)?),
        ),
        Stop {
            target,
            path,
            reason,
        } => (
            target,
            Fact::Stop {
                path: pack::cli_method_id(path),
                reason,
            },
        ),
        Plan { target, text } => (target, Fact::Plan { text }),
        Feedback { target, text, .. } => (target, Fact::Feedback { text }),
        Reply {
            target,
            feedback,
            text,
        } => (target, Fact::Reply { feedback, text }),
        Submit {
            target,
            result,
            evidence,
            ..
        } => (target, Fact::Submit { result, evidence }),
        Accept {
            target,
            request,
            reason,
        } => (target, Fact::Accept { request, reason }),
        Reject {
            target,
            request,
            reason,
            ..
        } => (target, Fact::Reject { request, reason }),
        _ => bail!("无效工作操作"),
    };
    if matches!(fact, Fact::New { .. }) {
        let result =
            workflow::create_goal(store, actor, Some(&env::current_dir()?), fact, None, None)?;
        let receipt = result.receipt;
        if let Some(warning) = receipt.strategy_warning {
            eprintln!("{warning}");
        }
        println!(
            "G{} · #{} · {}",
            receipt.target, receipt.event, receipt.action
        );
        return Ok(());
    }
    let participates = fact.participates();
    let Receipt {
        target,
        event,
        action,
        recipient,
        ..
    } = record(
        store,
        actor,
        Change {
            target: id,
            fact,
            notify,
        },
    )?;
    println!("G{target} · #{event} · {action}");
    if participates {
        show(store, target, Some(actor))?;
    }
    if recipient == Some(0) {
        println!("等待用户验收");
    }
    Ok(())
}

fn console(store: &mut Store, id: Id, actor: Actor) -> Result<()> {
    println!(
        "本地交互台 · show | send parent 消息 | plan 方案 | reply 反馈编号 答复 | submit 结果 证据 | exit"
    );
    show(store, id, Some(&actor))?;
    loop {
        print!("G{id} > ");
        io::stdout().flush()?;
        let mut line = String::new();
        if io::stdin().read_line(&mut line)? == 0 || line.trim() == "exit" {
            return Ok(());
        }
        if line.trim() == "show" {
            show(store, id, Some(&actor))?;
            continue;
        }
        let Some(mut args) = shlex::split(&line) else {
            println!("引号未闭合");
            continue;
        };
        if !matches!(
            args.first().map(String::as_str),
            Some("plan" | "reply" | "submit" | "send")
        ) {
            println!("未知指令");
            continue;
        }
        if args[0] != "send" {
            args.insert(1, id.to_string());
        }
        match Cli::try_parse_from(std::iter::once("orch".into()).chain(args)) {
            Ok(Cli {
                command: Command::Send { to, text, .. },
                ..
            }) => {
                if let Err(error) = delivery::send(store, &actor, Some(id), &to, &text) {
                    println!("{error}");
                }
            }
            Ok(c) => {
                if let Err(e) = mutate(store, &actor, c.command) {
                    println!("{e}")
                }
            }
            Err(e) => println!("{e}"),
        }
    }
}

fn demo() -> Result<()> {
    let mut store = Store::in_memory()?;
    for line in [
        "user new A 支持增量同步 增删改均可同步",
        "A claim 1 终端A",
        "A delegate 1 B 追踪删除 主表物理删除 按版本查询",
        "B claim 2 终端B",
        "B plan 2 新增日志表",
        "user feedback 2 请核对audit_log",
        "B reply 2 6 已确认覆盖",
        "B plan 2 复用audit_log",
        "B submit 2 完成查询 单条验证",
        "A reject 2 9 缺批量样本",
        "B resume 2 终端B2",
        "B submit 2 覆盖两种删除 单条及批量报告",
        "A accept 2 12 已复查",
        "A submit 1 已整合 集成报告",
        "user accept 1 14 已核实",
    ] {
        let cmd = Cli::try_parse_from(["orch", "--as"].into_iter().chain(line.split_whitespace()))?;
        let actor = Actor {
            name: cmd.actor.unwrap(),
            ticket: None,
            address: None,
        };
        mutate(&mut store, &actor, cmd.command)?;
    }
    tree(&query::View::load(&mut store, None)?, 0, "", None);
    Ok(())
}

fn main() -> Result<()> {
    let result = run_cli();
    herdr::pool::close_idle();
    result
}

fn run_cli() -> Result<()> {
    let mut args = env::args_os().skip(1);
    let first = args.next();
    if first.is_none()
        || (args.next().is_none() && first.is_some_and(|a| a == "-h" || a == "--help"))
    {
        println!(
            "Orchestrator · 多 Agent 工作追踪

  orch install    安装或更新
  orch doctor     检查环境

在 Agent 对话中发起或继续工作，在浏览器查看目标图。

  查看工作    status · tree · live · show · track
  执行现场    host · workspace · attach · read · bind · launch · recover
  工作控制    pause · continue · close · replace
  项目资源    project · init · pack · role · playbook · policy · skill · lint · context
  服务维护    serve · mcp · uninstall

运行 orch help 查看完整命令，或 orch <命令> --help 查看用法。"
        );
        return Ok(());
    }
    let cli = Cli::parse();
    if let Command::Headers {
        home,
        port,
        managed,
    } = cli.command
    {
        return mcp::http::headers(home, port, managed);
    }
    if let Command::Track {
        project,
        port,
        no_open,
        target,
    } = cli.command
    {
        ensure!(
            cli.actor.as_deref().is_none_or(|a| a == "user"),
            "追踪界面需要用户身份"
        );
        ensure!(
            cli.project.is_none() || project.is_none(),
            "请只指定一次 --project"
        );
        return service::track(
            cli.db.as_deref(),
            cli.project.or(project),
            port,
            no_open,
            target,
        );
    }
    if let Command::Serve {
        action,
        web_port,
        login,
    } = cli.command
    {
        ensure!(
            cli.project.is_none() && cli.db.is_none() && cli.actor.is_none(),
            "serve 使用用户工作库"
        );
        if login {
            ensure!(action.is_none(), "登录任务仅用于启动服务");
            return service::manager::login();
        }
        return service::run(action, web_port);
    }
    if matches!(cli.command, Command::Demo) {
        return demo();
    }
    if let Command::Host { action } = cli.command {
        return host::show(action);
    }
    let actor_name = cli.actor.or_else(|| env::var("ORCH_ACTOR").ok());
    if matches!(
        cli.command,
        Command::Install(_) | Command::Uninstall(_) | Command::Doctor(_)
    ) {
        ensure!(
            cli.project.is_none() && cli.db.is_none(),
            "全局安装使用 ORCH_HOME"
        );
        ensure!(
            env::var_os("ORCH_TICKET").is_none()
                && actor_name.as_deref().is_none_or(|a| a == "user"),
            "需要用户身份"
        );
        return install::run(cli.command);
    }
    if project::global(&cli.command, actor_name.as_deref(), cli.db.as_deref())? {
        return Ok(());
    }
    let mut store = project::open(&cli.command, cli.db, cli.project)?;
    let db = PathBuf::from(store.path()?);
    let actor = actor_name.map(|name| Actor {
        name,
        ticket: env::var("ORCH_TICKET").ok(),
        address: env::var("HC_TERMINAL_ID").ok(),
    });
    if env::var_os("ORCH_TICKET").is_some() && !matches!(cli.command, Command::Mcp { .. }) {
        ensure!(actor.is_some(), "托管进程缺少身份");
    }
    let command = match cli.command {
        Command::Init { host, migrate_mcp } => {
            if let Some(actor) = actor.as_ref() {
                actor.authorize("user", None)?;
            }
            ensure!(
                env::var_os("ORCH_TICKET").is_none(),
                "托管进程不能初始化项目"
            );
            return store.init_hosts(&host, migrate_mcp);
        }
        Command::Workspace { action } => {
            return workspace::manage(&mut store, actor.as_ref(), action);
        }
        Command::Mcp {
            interactive,
            managed,
        } => return mcp::run(store, actor, interactive, managed),
        Command::Pack { action, local, .. } => {
            return pack::manage(&mut store, actor.as_ref(), action, local);
        }
        Command::Playbook { action } => {
            return pack::playbook(store.catalog(), action, actor.as_ref());
        }
        Command::Role { action } => return pack::browse(store.catalog(), pack::Kind::Role, action),
        Command::Skill { action } => {
            return pack::browse(store.catalog(), pack::Kind::Skill, action);
        }
        Command::Policy { action } => {
            return rules_cli::manage(&mut store, actor.as_ref(), pack::Kind::Policy, action);
        }
        Command::Lint { action } => return rules_cli::lint(&mut store, actor.as_ref(), action),
        Command::Context => {
            println!("{}", serde_json::to_string_pretty(&store.context()?)?);
            return Ok(());
        }
        Command::Live { watch: true } => return live::watch(&mut store, actor.as_ref()),
        Command::Status { .. } | Command::Tree | Command::Live { .. } => {
            let view = query::View::load(&mut store, actor.as_ref())?;
            let goals = &view.goals;
            let core = if matches!(cli.command, Command::Live { .. })
                && goals.keys().any(|id| view.terminal(*id).is_some())
            {
                herdr::Snapshot::query(true)
                    .map_err(|e| eprintln!("终端状态未知：{e}"))
                    .ok()
            } else {
                None
            };
            if goals.is_empty() {
                println!("尚无目标，在 Agent 对话中说明希望完成的工作即可")
            }
            tree(&view, 0, "", core.as_ref());
            return Ok(());
        }
        Command::Show { target } => return show(&mut store, target, actor.as_ref()),
        Command::Read { target } | Command::Attach { target } => {
            let action = if matches!(cli.command, Command::Read { .. }) {
                "read"
            } else {
                "attach"
            };
            let view = query::View::load(&mut store, actor.as_ref())?;
            return herdr::interact(view.private(target)?, action);
        }
        Command::Deliver { target } => {
            delivery::kick(&mut store, target);
            return Ok(());
        }
        Command::Dispatcher { core } => return delivery::dispatcher::run(store, &core),
        Command::Worker {
            target,
            ticket,
            program,
        } => return runtime::worker(&mut store, &db, target, ticket, program),
        other => other,
    };
    let actor = actor.context("需要 --as user 或 --as 承担者")?;
    use work::control::Control;
    match command {
        Command::Pause { target, reason } => {
            show_control(&mut store, &actor, target, Control::Pause { reason })
        }
        Command::Continue { target, owner_only } => {
            show_control(&mut store, &actor, target, Control::Continue { owner_only })
        }
        Command::Close { target, reason } => {
            show_control(&mut store, &actor, target, Control::Close { reason })
        }
        Command::Replace {
            target,
            owner,
            title,
            check,
            reason,
        } => show_control(
            &mut store,
            &actor,
            target,
            Control::Replace {
                owner,
                title,
                check,
                reason,
            },
        ),
        Command::Launch {
            target,
            host,
            role,
            profile,
        } => {
            let address = runtime::launch(
                &mut store,
                &actor,
                target,
                host,
                role,
                profile,
                Default::default(),
            )?;
            println!(
                "G{target} · {} {address}",
                store
                    .goal(target)?
                    .binding
                    .as_ref()
                    .context("缺少绑定")?
                    .host
            );
            Ok(())
        }
        Command::Bind {
            target,
            address,
            role,
        } => {
            runtime::bind(&mut store, &actor, target, &address, role, None)?;
            delivery::kick(&mut store, target);
            show(&mut store, target, Some(&actor))
        }
        Command::Recover { target } => {
            match runtime::recover(&mut store, &actor, target)? {
                Some((host, address)) => println!("G{target} · {host} {address}"),
                None => println!("未找到对应终端，已作废旧启动凭据，可重新 launch"),
            }
            Ok(())
        }
        Command::Send { to, text, from } => {
            let target = delivery::send(&mut store, &actor, from, &to, &text)?;
            println!("发往 G{target} 的消息已保存");
            Ok(())
        }
        Command::Notify { target } => {
            delivery::notify(&mut store, &actor, target, None)?;
            println!("G{target} 提醒已保存");
            Ok(())
        }
        other => mutate(&mut store, &actor, other),
    }
}

fn show_control(
    store: &mut Store,
    actor: &Actor,
    target: Id,
    action: work::control::Control,
) -> Result<()> {
    let report = control::apply(store, actor, target, action)?;
    println!("G{target} · {}", report.status);
    if let Some(warning) = report.strategy_warning {
        eprintln!("{warning}");
    }
    if let Some(id) = report.successor {
        println!("新目标 G{id} · 待认领");
    }
    for (id, message) in report.terminals {
        println!("G{id} · {message}");
    }
    Ok(())
}
