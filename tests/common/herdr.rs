use super::{Core, Project, failure, output};
use nix::{
    poll::{PollFd, PollFlags, poll},
    pty::{Winsize, openpty},
};
use serde_json::{Value, json};
use std::{
    env,
    fs::{self, File},
    io::{BufRead, BufReader, Read, Write},
    os::{
        fd::AsFd,
        unix::{
            fs::PermissionsExt,
            net::{UnixListener, UnixStream},
        },
    },
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use wait_timeout::ChildExt;

impl Project {
    pub(super) fn hc(&self, args: &[&str]) -> Value {
        serde_json::from_str(&output(self.command("hc").arg("--json").args(args))).unwrap()
    }

    pub(super) fn until(&self, args: &[&str], text: &str) -> String {
        let deadline = Instant::now() + Duration::from_secs(6);
        loop {
            let view = self.run(args);
            if view.contains(text) {
                return view;
            }
            assert!(Instant::now() < deadline, "missing {text} in {view}");
            thread::sleep(Duration::from_millis(80));
        }
    }

    pub(super) fn worker_address(&self, id: &str) -> String {
        let list = self.hc(&["ls", "--label", &format!("goal={id}")]);
        let workers = list["terminals"].as_array().unwrap();
        assert_eq!(workers.len(), 1);
        workers[0]["address"].as_str().unwrap().to_owned()
    }

    pub(super) fn script(&self, name: &str, body: &str) {
        let path = self.path().join(name);
        fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    }

    pub(super) fn with_scripts(&self, args: &[&str]) -> Command {
        let mut cmd = self.orch(args);
        let paths = env::var_os("PATH").unwrap();
        let path = env::join_paths(
            std::iter::once(self.path().to_owned()).chain(env::split_paths(&paths)),
        )
        .unwrap();
        cmd.env("PATH", path);
        cmd
    }
}

#[test]
#[ignore = "requires hc"]
fn project_space_and_owner_tabs() {
    let Core(ref project) = Core(Project::new());
    let launch = |id: &str, owner: &str| {
        project.run(&["--as", "user", "new", owner, "review", "report"]);
        project.run(&["--as", "user", "launch", id, "console"]);
        project.until(&["read", id], &format!("G{id} >"));
        project.hc(&["get", &project.worker_address(id)])["labels"].clone()
    };
    let first = launch("1", "A");
    let second = launch("2", "B");
    let third = launch("3", "A");
    assert!(first["herdr.space"].is_string());
    assert!(first["herdr.tab"].is_string());
    assert_eq!(first["herdr.space"], second["herdr.space"]);
    assert_ne!(first["herdr.tab"], second["herdr.tab"]);
    assert_eq!(first["herdr.tab"], third["herdr.tab"]);
    assert_ne!(first["orch"], third["orch"]);
}

#[test]
#[ignore = "requires hc"]
fn inherit_bound_space_and_reuse_tab() {
    let Core(ref project) = Core(Project::new());
    let existing = project.hc(&[
        "run",
        "--bg",
        "--label",
        "herdr.space=workspace",
        "--label",
        "herdr.tab=original",
        "--",
        "/bin/cat",
    ]);
    let address = existing["address"].as_str().unwrap();
    project.run(&["--as", "user", "new", "A", "root", "report"]);
    project.run(&["--as", "A", "bind", "1", address]);
    assert!(project.run(&["workspace", "list"]).contains("外部"));
    assert_eq!(
        project.run(&["workspace", "path", "1"]).trim(),
        project.path().to_str().unwrap()
    );
    project.run(&["--as", "A", "delegate", "1", "B", "check", "why", "proof"]);
    project.run(&["--as", "A", "launch", "2", "console"]);
    let child = project.hc(&["get", &project.worker_address("2")]);
    assert_eq!(child["parent"], address);
    assert_eq!(child["die_with_parent"], false);
    assert_eq!(child["notify"], false);
    assert_eq!(child["labels"]["herdr.space"], "workspace");
    project.until(&["--as", "A", "live"], &format!("父终端 {address}"));
    assert_ne!(child["labels"]["herdr.tab"], "original");
    project.hc(&["kill", address]);
    project.until(&["live"], "已退出");
    project.run(&["--as", "user", "launch", "1", "console"]);
    assert_eq!(project.worker_address("2"), child["address"]);
    let resumed = project.hc(&["get", &project.worker_address("1")]);
    assert_eq!(resumed["labels"]["herdr.space"], "workspace");
    assert_eq!(resumed["labels"]["herdr.tab"], "original");
}

#[test]
#[ignore = "requires hc"]
fn inherit_calling_terminal_space() {
    let Core(ref project) = Core(Project::new());
    let existing = project.hc(&[
        "run",
        "--bg",
        "--label",
        "herdr.space=current",
        "--",
        "/bin/cat",
    ]);
    project.run(&["--as", "user", "new", "A", "root", "report"]);
    output(
        project
            .orch(&["--as", "user", "launch", "1", "console"])
            .env("HC_TERMINAL_ID", existing["address"].as_str().unwrap()),
    );
    let terminal = project.hc(&["get", &project.worker_address("1")]);
    assert_eq!(terminal["labels"]["herdr.space"], "current");
    assert!(terminal["parent"].is_null());
}

#[test]
fn direct_messages_follow_delegation() {
    let project = Project::new();
    project.run(&["--as", "user", "new", "A", "root", "report"]);
    project.run(&["--as", "A", "claim", "1", "manual"]);
    for owner in ["B", "C"] {
        project.run(&["--as", "A", "delegate", "1", owner, "check", "why", "proof"]);
    }
    project.run(&["--as", "B", "claim", "2", "manual"]);
    project.fails(&["--as", "B", "send", "3", "sibling"], "直属");
    project.run(&["--as", "A", "send", "2", "start"]);
    assert!(project.run(&["show", "2"]).contains("[G1 · A → G2] start"));
    project.run(&["--as", "B", "send", "parent", "ready"]);
    assert!(project.run(&["show", "1"]).contains("[G2 · B → G1] ready"));
}

#[test]
#[ignore = "requires hc"]
fn queued_message_follows_rebound_terminal() {
    let Core(ref project) = Core(Project::new());
    project.run(&["--as", "user", "new", "A", "root", "report"]);
    let start = |state: &str| {
        let script = format!("printf '\\033]7501;state={state}:\\007'\ncat");
        let terminal = project.hc(&["run", "--bg", "--no-parent", "--", "/bin/sh", "-c", &script]);
        let address = terminal["address"].as_str().unwrap();
        project.run(&["--as", "A", "bind", "1", address]);
        project.until(&["live"], state);
        address.to_owned()
    };
    let first = start("blocked");
    project.run(&["--as", "A", "delegate", "1", "B", "check", "why", "proof"]);
    project.run(&["--as", "B", "claim", "2", "manual"]);
    project.run(&["--as", "B", "send", "parent", "first-message"]);
    project.hc(&["kill", &first]);
    project.until(&["live"], "已退出");
    project.run(&["--as", "B", "send", "parent", "second-message"]);
    start("idle");
    let screen = project.until(&["read", "1"], "second-message");
    assert!(screen.contains("first-message"));
}

#[test]
#[ignore = "requires hc"]
fn deferred_message() {
    let Core(ref project) = Core(Project::new());
    project.run(&["--as", "user", "new", "A", "review", "report"]);
    project.run(&["--as", "A", "claim", "1", "manual"]);
    project.run(&["--as", "A", "delegate", "1", "B", "check", "why", "proof"]);
    project.run(&["--as", "B", "claim", "2", "manual"]);
    project.run(&["--as", "B", "send", "parent", "offline-message"]);
    project.script(
        "codex",
        r#"
printf '\033]7501;state=working:\007'
while [ ! -e ready ]; do sleep 0.05; done
printf '\033]7501;state=idle:\007'
cat > received
"#,
    );
    output(&mut project.with_scripts(&["--as", "A", "launch", "1", "codex"]));
    project.until(&["live"], "working");
    project.run(&["--as", "B", "send", "parent", "busy-message"]);
    project.run(&["--as", "B", "submit", "2", "done", "proof", "--notify"]);
    thread::sleep(Duration::from_millis(350));
    assert!(!project.run(&["read", "1"]).contains("message"));
    File::create(project.path().join("ready")).unwrap();
    project.until(&["read", "1"], "busy-message");
    let deadline = Instant::now() + Duration::from_secs(6);
    loop {
        let received = fs::read_to_string(project.path().join("received")).unwrap_or_default();
        if received.contains("直属送审") {
            assert_eq!(received.matches("offline-message").count(), 1);
            assert_eq!(received.matches("busy-message").count(), 1);
            break;
        }
        assert!(Instant::now() < deadline, "{received}");
        thread::sleep(Duration::from_millis(80));
    }
}

#[test]
#[ignore = "requires hc"]
fn pack_role_recovery() {
    let Core(ref p) = Core(Project::new());
    p.run(&["--as", "user", "pack", "init", "personal"]);
    let role = p.path().join("personal/roles/check.md");
    fs::write(&role, "original-instructions").unwrap();
    fs::write(
        p.path().join("personal/strategies/review.md"),
        "Independent checks",
    )
    .unwrap();
    fs::create_dir_all(p.path().join(".orchestrator")).unwrap();
    fs::write(
        p.path().join(".orchestrator/project.toml"),
        "[strategy]\ndefault='personal/review'",
    )
    .unwrap();
    p.run(&["--as", "user", "pack", "add", "personal"]);
    p.run(&["--as", "user", "new", "A", "review", "evidence"]);
    p.run(&[
        "--as",
        "user",
        "launch",
        "1",
        "console",
        "--role",
        "personal/check",
    ]);
    p.until(&["read", "1"], "original-instructions");
    p.until(&["read", "1"], "personal/review");
    fs::write(&role, "updated-instructions").unwrap();
    p.run(&["--as", "user", "pack", "refresh", "personal"]);
    p.run(&["--as", "user", "pack", "remove", "personal"]);
    p.hc(&["kill", &p.worker_address("1")]);
    p.until(&["live"], "已退出");
    p.run(&["--as", "user", "launch", "1", "console"]);
    p.until(&["read", "1"], "original-instructions");
    p.until(&["read", "1"], "personal/review");
    assert!(!p.run(&["show", "1"]).contains("updated-instructions"));
}

#[test]
#[ignore = "requires hc"]
fn interrupted_session() {
    let Core(ref p) = Core(Project::new());
    p.run(&["--as", "user", "new", "A", "排查", "给出依据"]);
    let start = ["--as", "user", "launch", "1", "console"];
    p.run(&["--as", "user", "launch", "1", "console", "--role", "调查员"]);
    p.until(&["read", "1"], "G1 >");
    let db = rusqlite::Connection::open(p.database()).unwrap();
    let ticket: String = db
        .query_row(
            "SELECT json_extract(body,'$.terminal.ticket') FROM scoped_events WHERE action='claim'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    p.hc(&["kill", &p.worker_address("1")]);
    p.until(&["live"], "已退出");
    p.run(&["--as", "user", "feedback", "1", "检查旧版本", "--notify"]);
    p.fails(
        &["--as", "user", "launch", "1", "console", "--role", "管理员"],
        "原角色",
    );
    p.run(&start);
    p.until(&["read", "1"], "检查旧版本");
    failure(
        p.orch(&["--as", "A", "plan", "1", "旧会话"])
            .env("ORCH_TICKET", ticket),
        "有效参与",
    );
    let view = p.run(&["show", "1"]);
    assert!(!view.contains("旧会话") && view.contains("调查员"));
    p.worker_address("1");
}

fn launch_with_lost_response(p: &Project) {
    p.run(&["--as", "user", "new", "A", "启动恢复", "只产生一个终端"]);
    p.hc(&["server", "start"]);
    let proxy = p.path().join("drop.sock");
    let listener = UnixListener::bind(&proxy).unwrap();
    let upstream = p.path().join("h.sock");
    // Relay the handshake, then discard the real server's successful run response.
    let relay = thread::spawn(move || {
        let (downstream, _) = listener.accept().unwrap();
        let mut client = BufReader::new(downstream);
        let mut server = BufReader::new(UnixStream::connect(upstream).unwrap());
        for method in ["hello", "terminal.run"] {
            let mut line = String::new();
            client.read_line(&mut line).unwrap();
            let request: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(request["method"], method);
            server.get_mut().write_all(line.as_bytes()).unwrap();
            line.clear();
            server.read_line(&mut line).unwrap();
            let reply: Value = serde_json::from_str(&line).unwrap();
            assert!(reply.get("result").is_some(), "{reply}");
            if method == "hello" {
                client.get_mut().write_all(line.as_bytes()).unwrap();
            }
        }
    });
    failure(
        p.orch(&["--as", "user", "launch", "1", "console"])
            .env("HC_SOCKET", &proxy),
        "recover",
    );
    relay.join().unwrap();
}

#[test]
#[ignore = "requires hc"]
fn mcp_launch_reconciles_pending_work_instead_of_spawning_again() {
    let Core(ref p) = Core(Project::new());
    launch_with_lost_response(p);
    let mut user = super::mcp::Client::start(p.orch(&["--as", "user", "mcp"]));
    let reply = user.call("launch_agent", json!({"target":1,"host":"console"}));
    assert_eq!(reply["launch"]["status"], "recovered");
    assert_eq!(reply["terminal"], p.worker_address("1"));
    p.until(&["read", "1"], "G1 >");
    let view = user.call("get_workspace", json!({"target":1}));
    assert_eq!(view["workspaces"][0]["runs"].as_array().unwrap().len(), 1);
}

#[test]
#[ignore = "requires hc"]
fn lost_launch_response() {
    let Core(ref p) = Core(Project::new());
    launch_with_lost_response(p);
    p.run(&["--as", "user", "recover", "1"]);
    p.until(&["read", "1"], "G1 >");
    p.worker_address("1");
}

#[test]
#[ignore = "requires hc"]
fn attach() {
    let Core(ref p) = Core(Project::new());
    p.run(&["--as", "user", "new", "A", "检查终端", "可交互"]);
    p.run(&["--as", "user", "launch", "1", "console"]);
    p.until(&["read", "1"], "G1 >");
    let size = Winsize {
        ws_row: 30,
        ws_col: 120,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    let tty = openpty(Some(&size), None).unwrap();
    let mut master = File::from(tty.master);
    let slave = File::from(tty.slave);
    let mut child = p
        .orch(&["attach", "1"])
        .stdin(slave.try_clone().unwrap())
        .stdout(slave.try_clone().unwrap())
        .stderr(slave)
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut screen = Vec::new();
    while !screen.windows(4).any(|bytes| bytes == b"G1 >") {
        assert!(Instant::now() < deadline, "attach timed out");
        let mut fds = [PollFd::new(master.as_fd(), PollFlags::POLLIN)];
        if poll(&mut fds, 300u16).unwrap() > 0 {
            let mut buf = [0; 8192];
            let n = master.read(&mut buf).unwrap();
            screen.extend_from_slice(&buf[..n]);
        }
    }
    master.write_all(b"plan attached-check\r").unwrap();
    p.until(&["tree"], "attached-check");
    master.write_all(&[28]).unwrap();
    assert!(
        child
            .wait_timeout(Duration::from_secs(5))
            .unwrap()
            .unwrap()
            .success()
    );
    assert!(p.run(&["live"]).contains("在线"));
}

#[test]
#[ignore = "requires hc"]
fn host_arguments() {
    let Core(ref p) = Core(Project::new());
    for (id, host) in [("1", "codex"), ("2", "claude")] {
        p.script(host, r#"printf '%s\n' "$@""#);
        p.run(&["--as", "user", "new", "A", "核查旧样本", "覆盖版本"]);
        output(&mut p.with_scripts(&["--as", "user", "launch", id, host, "--role", "核查员"]));
        let screen = p.until(&["read", id], "核查员");
        assert!(
            screen.contains("覆盖版本")
                && screen.contains("get_session")
                && !screen.contains("工作命令前缀")
        );
        assert_eq!(screen.contains("--no-daemon"), host == "codex");
    }
}

fn number(text: &str) -> &str {
    text.split_once('#')
        .unwrap()
        .1
        .split_whitespace()
        .next()
        .unwrap()
}

#[test]
#[ignore = "requires hc"]
fn workflow() {
    let Core(ref p) = Core(Project::new());
    p.run(&["--as", "user", "new", "A", "核对迁移", "兼容"]);
    let existing = p.hc(&["run", "--bg", "--no-parent", "--", "/bin/cat", "-"]);
    p.run(&[
        "--as",
        "A",
        "bind",
        "1",
        existing["address"].as_str().unwrap(),
    ]);
    p.run(&[
        "--as",
        "user",
        "pack",
        "add",
        concat!(env!("CARGO_MANIFEST_DIR"), "/orchestrator-packs/basic"),
    ]);
    p.run(&["--as", "A", "use", "1", "basic/bug-fix", "修复缺陷"]);
    p.run(&[
        "--as",
        "A",
        "delegate",
        "1",
        "B",
        "验证 v2",
        "独立检查",
        "旧样本通过",
    ]);
    let launch = ["--as", "A", "launch", "2", "console"];
    let mut first = p
        .orch(&launch)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let second = p.orch(&launch).output().unwrap();
    assert_ne!(first.wait().unwrap().success(), second.status.success());
    assert!(p.run(&["live"]).contains("在线"));
    p.until(&["read", "2"], "G2 >");
    let worker = p.worker_address("2");
    p.hc(&["send", &worker, "plan 只检查新样本"]);
    p.until(&["tree"], "只检查新样本");
    let msg = p.run(&["--as", "user", "feedback", "2", "请验证旧样本", "--notify"]);
    p.until(&["read", "2"], "请验证旧样本");
    p.hc(&["send", &worker, &format!("reply {} 已补充", number(&msg))]);
    p.until(&["show", "2"], "已补充");
    p.hc(&["send", &worker, "submit 已验证 v2报告"]);
    let status = p.until(&["tree"], "待验收 #");
    let request = number(&status);
    p.fails(&["--as", "A", "submit", "1", "整合", "报告"], "子目标");
    p.fails(&["--as", "user", "accept", "2", request, "越级"], "复查");
    p.run(&["--as", "A", "reject", "2", request, "补上版本"]);
    p.hc(&["send", &worker, "exit"]);
    p.until(&["live"], "已退出");
    p.run(&launch);
    p.until(&["read", "2"], "补上版本");
    p.fails(&["--as", "A", "accept", "2", request, "迟到"], "失效");
    let child = p.run(&["--as", "B", "submit", "2", "已验证", "rev-b"]);
    p.run(&["--as", "A", "accept", "2", number(&child), "已复核"]);
    let root = p.run(&["--as", "A", "submit", "1", "整合完成", "报告"]);
    p.run(&["--as", "user", "accept", "1", number(&root), "通过"]);
    assert!(p.run(&["live"]).contains("G1  核对迁移"));
    assert!(p.run(&["show", "1"]).contains("· 完成"));
}

#[test]
#[ignore = "requires hc"]
fn explicit_hc_and_live_events() {
    let Core(ref p) = Core(Project::new());
    p.hc(&["server", "start"]);
    let hc = env::split_paths(&env::var_os("PATH").unwrap())
        .map(|dir| dir.join("hc"))
        .find(|path| path.is_file())
        .unwrap();
    let direct =
        |args: &[&str]| output(p.orch(args).env("ORCH_HC", &hc).env("PATH", "/nonexistent"));
    direct(&["--as", "user", "new", "A", "观察", "收到退出事件"]);
    direct(&["--as", "user", "launch", "1", "console"]);
    p.until(&["read", "1"], "G1 >");
    assert!(direct(&["read", "1"]).contains("观察"));
    assert!(direct(&["live"]).contains("在线"));
    direct(&["--as", "user", "feedback", "1", "socket-only", "--notify"]);
    p.until(&["read", "1"], "socket-only");
    let mut watcher = p
        .orch(&["live", "--watch"])
        .env("ORCH_HC", &hc)
        .env("PATH", "/nonexistent")
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let stdout = watcher.stdout.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let reader = thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    let first = rx.recv_timeout(Duration::from_secs(5));
    let address = p.worker_address("1");
    p.hc(&["kill", &address]);
    let event = rx.recv_timeout(Duration::from_secs(5));
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut lines = event.into_iter().collect::<Vec<_>>();
    while !lines.iter().any(|line| line.contains("finished")) && Instant::now() < deadline {
        if let Ok(line) = rx.recv_timeout(Duration::from_millis(100)) {
            lines.push(line);
        }
    }
    p.hc(&["server", "stop"]);
    p.hc(&["server", "start"]);
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut reconnected = false;
    while Instant::now() < deadline {
        if let Ok(line) = rx.recv_timeout(Duration::from_millis(200))
            && line.contains("已订阅")
        {
            reconnected = true;
            break;
        }
    }
    let _ = watcher.kill();
    watcher.wait().unwrap();
    reader.join().unwrap();
    assert!(first.unwrap().contains("已订阅"));
    assert!(reconnected, "服务重启后应重新订阅");
    assert!(
        lines
            .iter()
            .any(|line| line.contains(&format!("G1 · {address} · finished"))),
        "{lines:?}"
    );
    assert!(direct(&["live"]).contains("已退出"));
    assert!(direct(&["show", "1"]).contains("进行中"));
}

#[test]
#[ignore = "requires hc"]
fn discover_runtime_socket() {
    let p = Project::new();
    let hc = |args: &[&str]| output(p.command("hc").env_remove("HC_SOCKET").args(args));
    hc(&["server", "start"]);
    let mut bind = p.orch(&["--as", "A", "bind", "1", "t1"]);
    bind.env_remove("HC_SOCKET");
    let result = {
        p.run(&["--as", "user", "new", "A", "test", "test"]);
        hc(&["run", "--bg", "--no-parent", "--", "/bin/cat", "-"]);
        bind.output().unwrap()
    };
    hc(&["server", "stop"]);
    assert!(result.status.success(), "{result:?}");
}

#[test]
#[cfg(target_os = "macos")]
#[ignore = "requires hc"]
fn managed_hosts_receive_policy_and_directory_protection() {
    let Core(ref p) = Core(Project::new());
    super::reliability::protect(p);
    for (id, host) in [("1", "codex"), ("2", "claude")] {
        p.script(
            host,
            r#"printf '%s\n' "$@"
if /usr/bin/touch 'test samples/blocked'; then echo UNPROTECTED; else echo PROTECTED_OK; fi"#,
        );
        p.run(&["--as", "user", "new", "A", "inspect", "proof"]);
        output(&mut p.with_scripts(&["--as", "user", "launch", id, host]));
        let screen = p.until(&["read", id], "PROTECTED_OK");
        assert!(screen.contains("Report actual version"), "{screen}");
        assert!(!p.path().join("test samples/blocked").exists());
    }
}

#[test]
#[ignore = "requires hc"]
fn nested_terminals_use_only_the_direct_goal_parent() {
    let Core(ref p) = Core(Project::new());
    p.run(&["--as", "user", "new", "A", "root", "verify"]);
    p.run(&["--as", "user", "launch", "1", "console"]);
    p.until(&["read", "1"], "G1 >");
    let root = p.worker_address("1");
    for (owner, parent, child, id) in [("A", "1", "B", "2"), ("B", "2", "C", "3")] {
        p.run(&[
            "--as", owner, "delegate", parent, child, "check", "why", "proof",
        ]);
        p.run(&["--as", "user", "launch", id, "console"]);
        p.until(&["read", id], &format!("G{id} >"));
        let terminal = p.hc(&["get", &p.worker_address(id)]);
        assert_eq!(terminal["parent"], p.worker_address(parent));
    }
    p.hc(&["kill", &root]);
    p.until(&["live"], "已退出");
    assert_eq!(p.hc(&["get", &p.worker_address("2")])["state"], "live");
    p.hc(&["kill", &p.worker_address("2")]);
    p.run(&["--as", "user", "launch", "2", "console"]);
    p.until(&["read", "2"], "G2 >");
    assert!(p.hc(&["get", &p.worker_address("2")])["parent"].is_null());
}
