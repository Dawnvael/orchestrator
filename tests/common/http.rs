//! Exercise the real HTTP listener, including overlapping goal numbers and
//! the credential issued for an actual Herdr child. No user config is used.
use super::{Project, failure, output};
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    process::{Child, Command, Stdio},
    time::Duration,
};

struct Service<'a> {
    project: &'a Project,
    port: u16,
    child: Child,
}

impl Drop for Service<'_> {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn command(project: &Project, port: u16) -> Command {
    let mut cmd = project.command(env!("CARGO_BIN_EXE_orch"));
    let path = std::env::var_os("PATH").unwrap();
    let dirs = std::iter::once(project.path().to_path_buf()).chain(std::env::split_paths(&path));
    cmd.env("PATH", std::env::join_paths(dirs).unwrap());
    cmd.env("ORCH_HOME", project.path().join("library"))
        .env("ORCH_PORT", port.to_string())
        .env_remove("ORCH_DB")
        .env_remove("ORCH_PROJECT_ID");
    cmd
}

impl<'a> Service<'a> {
    fn start(project: &'a Project) -> Self {
        let port = TcpListener::bind(("127.0.0.1", 0))
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let mut child = command(project, port)
            .arg("serve")
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(child.stderr.as_mut().unwrap())
            .read_line(&mut line)
            .unwrap();
        assert!(line.contains("/mcp"), "{line}");
        Self {
            project,
            port,
            child,
        }
    }

    fn user(&self) -> String {
        let headers: Value =
            serde_json::from_str(&output(command(self.project, self.port).arg("headers"))).unwrap();
        headers["Authorization"].as_str().unwrap().to_owned()
    }

    fn rpc(&self, auth: &str, method: &str, params: Value, status: u16) -> Value {
        let mut conn = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        conn.set_read_timeout(Some(Duration::from_secs(15)))
            .unwrap();
        let body = json!({"jsonrpc":"2.0","id":1,"method":method,"params":params}).to_string();
        write!(conn,"POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: {auth}\r\nAccept: application/json, text/event-stream\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",self.port,body.len()).unwrap();
        let mut response = String::new();
        conn.read_to_string(&mut response).unwrap();
        let (headers, body) = response.split_once("\r\n\r\n").unwrap();
        assert!(
            headers.starts_with(&format!("HTTP/1.1 {status} ")),
            "{headers}"
        );
        if status != 200 {
            return Value::Null;
        }
        let result: Value = serde_json::from_str(body).unwrap();
        assert!(result["error"].is_null(), "{result}");
        result["result"].clone()
    }

    fn call(&self, auth: &str, name: &str, args: Value) -> Value {
        let result = self.rpc(
            auth,
            "tools/call",
            json!({"name":name,"arguments":args}),
            200,
        );
        assert_ne!(result["isError"], true, "{name}: {result}");
        result["structuredContent"].clone()
    }

    fn error(&self, auth: &str, name: &str, args: Value) -> Value {
        let response = self.rpc(
            auth,
            "tools/call",
            json!({"name":name, "arguments":args}),
            200,
        );
        assert_eq!(response["isError"], true, "{response}");
        assert!(response["content"][0]["text"].is_string());
        assert!(response["structuredContent"]["retryable"].is_boolean());
        response["structuredContent"].clone()
    }

    fn start_goal(&self, name: &str) -> String {
        let user = self.user();
        let root = self.project.path().join(name);
        fs::create_dir(&root).unwrap();
        let info = self.call(&user, "get_session", json!({"cwd":root}));
        assert_eq!(info["project"]["registered"], false);
        let start = json!({"goal":{"owner":"A","title":name,"check":"proof"},"session":"main"});
        assert_eq!(self.call(&user, "start_goal", start)["target"], 1);
        user
    }
}

#[test]
fn shared_http_isolates_projects_and_callers() {
    let p = Project::new();
    let service = Service::start(&p);
    failure(command(&p, service.port).arg("serve"), "已有 orch serve");
    failure(
        command(&p, service.port)
            .env("ORCH_MANAGED", "1")
            .arg("headers"),
        "托管进程",
    );
    service.rpc("Bearer invalid", "tools/list", json!({}), 401);
    let user = service.user();
    service.rpc(
        &format!("{user}\r\nOrigin: https://example.org"),
        "tools/list",
        json!({}),
        403,
    );
    let init = service.rpc(&user, "initialize", json!({
        "protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"orch-test","version":"1"}
    }), 200);
    super::mcp::assert_dispatch_instructions(&init, false);
    let tools = service.rpc(&user, "tools/list", json!({}), 200);
    let routes = tools["tools"].as_array().unwrap();
    let visible = |name: &str| routes.iter().any(|tool| tool["name"] == name);
    for name in [
        "open_goal",
        "review_goal",
        "create_goal",
        "delegate",
        "write_playbook",
    ] {
        assert!(visible(name), "{name}");
    }
    for alias in ["start_goal", "accept", "reject"] {
        assert!(!visible(alias), "{alias}");
    }
    for tool in routes {
        assert!(
            tool["description"]
                .as_str()
                .is_some_and(|s| !s.trim().is_empty()),
            "{}",
            tool["name"]
        );
    }
    let analysis = routes
        .iter()
        .find(|tool| tool["name"] == "analyze_work")
        .unwrap();
    assert_eq!(analysis["annotations"]["readOnlyHint"], false);
    assert_eq!(
        analysis["inputSchema"]["required"],
        json!(["scope", "work_items"])
    );
    assert!(routes.iter().any(|tool| tool["name"] == "use_strategy"));
    let launch = routes
        .iter()
        .find(|tool| tool["name"] == "launch_agent")
        .unwrap();
    let schema = &launch["inputSchema"];
    assert_eq!(schema["required"], json!(["target"]));
    for field in ["model", "reasoning_effort"] {
        assert!(schema["properties"][field].is_object());
    }
    let write = routes
        .iter()
        .find(|tool| tool["name"] == "write_playbook")
        .unwrap();
    assert_eq!(write["annotations"]["readOnlyHint"], false);
    assert_eq!(write["inputSchema"]["required"], json!(["id", "content"]));
    assert!(
        write["description"]
            .as_str()
            .unwrap()
            .contains("use_playbook")
    );
    for index in 1..=10 {
        service.start_goal(&format!("app{index}"));
    }
    std::thread::scope(|scope| {
        for i in 0..50 {
            let service = &service;
            scope.spawn(move || {
                let caller = service.user();
                let id = i % 10 + 1;
                let goal = service.call(&caller, "get_goal", json!({"project":id,"target":1}));
                assert_eq!(goal["title"], format!("app{id}"));
                let link = goal["tracking_url"].as_str().unwrap();
                assert!(link.ends_with(&format!("/projects/{id}/goals/1")));
                assert!(!link.contains('?'));
                let cross = service.rpc(
                    &caller,
                    "tools/call",
                    json!({"name":"get_goal","arguments":{"project":id%10+1,"target":1}}),
                    200,
                );
                assert_eq!(cross["isError"], true);
                let created = service.call(
                    &caller,
                    "create_goal",
                    json!({"project":id,"owner":"other","title":format!("task{i}"),"check":"ok"}),
                );
                assert!((2..=6).contains(&created["target"].as_i64().unwrap()));
            });
        }
    });
    drop(service);
    let restarted = Service::start(&p);
    assert_eq!(
        restarted.call(&user, "get_goal", json!({"project":1,"target":1}))["title"],
        "app1"
    );
}

#[test]
#[cfg(unix)]
#[ignore = "requires hc"]
fn shared_http_managed_delivery() {
    let super::Core(ref p) = super::Core(Project::new());
    p.script(
        "codex",
        r#"
test -n "$ORCH_MCP_TOKEN" || exit 42
test "$ORCH_MCP_TOKEN" = "$ORCH_PROJECT_ID.$ORCH_TARGET.$ORCH_TICKET.$HC_TERMINAL_ID" || exit 43
printf '%s\n' "$@" > "$ORCH_PROJECT/args.txt"
cp "$ORCH_RUN/.codex/config.toml" "$ORCH_PROJECT/client.toml"
exec /bin/cat"#,
    );
    let service = Service::start(p);
    let owner = service.start_goal("app");
    let pack = p.path().join("app/.orchestrator/packs/basic");
    fs::create_dir_all(pack.join("roles")).unwrap();
    fs::write(
        pack.join("pack.toml"),
        "[pack]\nname='basic'\nversion='1'\nschema=1",
    )
    .unwrap();
    fs::write(pack.join("roles/engineer.md"), "Check historic data").unwrap();
    fs::create_dir_all(pack.join("strategies")).unwrap();
    let strategy = pack.join("strategies/review.md");
    fs::write(&strategy, "Verify with independent samples").unwrap();
    service.call(
        &owner,
        "use_strategy",
        json!({"id":"basic/review","reason":"coverage"}),
    );
    fs::write(&strategy, "Changed after selection").unwrap();
    let delegation = json!({
        "owner":"B","title":"check","check":"proof","why":"independent",
        "launch":{"host":"codex","model":"vendor/test-model","reasoning_effort":"high","role":"basic/engineer"},
        "operation_id":"delegate-and-launch"
    });
    let launch = service.call(&owner, "delegate", delegation.clone());
    assert_eq!(launch["status"], "success", "{launch}");
    assert_eq!(launch["target"], 2);
    assert_eq!(launch["launch"]["host"], "codex");
    assert_eq!(launch["result"]["launched"], true);
    assert_eq!(service.call(&owner, "delegate", delegation), launch);
    let next = &launch["next_action"];
    let runtime = service.call(
        &owner,
        next["tool"].as_str().unwrap(),
        next["arguments"].clone(),
    );
    assert_eq!(runtime["goals"][0]["terminal"], launch["terminal"]);
    let recovered = service.error(&owner, "recover_launch", json!({"target":2}));
    assert_eq!(recovered["code"], "NO_PENDING_LAUNCH");
    assert_eq!(recovered["recovery_tool"], "get_goal");
    let db = rusqlite::Connection::open(p.path().join("library/orchestrator.sqlite3")).unwrap();
    let ticket: String = db
        .query_row(
            "SELECT json_extract(state,'$.binding.ticket') FROM scoped_goal_view_v1
         WHERE project_id=1 AND target=2",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let terminal = launch["terminal"].as_str().unwrap();
    let worker = format!("Bearer 1.2.{ticket}.{terminal}");
    service.rpc(&format!("{worker}x"), "tools/list", json!({}), 401);
    let init = service.rpc(&worker, "initialize", json!({
        "protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"orch-test","version":"1"}
    }), 200);
    super::mcp::assert_dispatch_instructions(&init, true);
    let tools = service.rpc(&worker, "tools/list", json!({}), 200);
    for tool in tools["tools"].as_array().unwrap() {
        assert!(!matches!(
            tool["name"].as_str().unwrap(),
            "manage_pack" | "create_goal" | "feedback" | "list_projects"
        ));
    }
    let session = service.call(&worker, "get_session", json!({}));
    assert_eq!(session["actor"], "B");
    assert_eq!(session["capabilities"]["write_playbook"], true);
    service.call(
        &worker,
        "write_playbook",
        json!({"id":"checks/review","content":"# Review"}),
    );
    assert_eq!(
        service.call(
            &owner,
            "read_resource",
            json!({"kind":"playbook","id":"checks/review"})
        )["source"],
        "project"
    );
    assert_eq!(session["agent_orchestration"]["runtime"], "herdr-core");
    assert_eq!(
        session["agent_orchestration"]["native_subagents_allowed"],
        false
    );
    let config = p.path().join("app/client.toml");
    for _ in 0..100 {
        if config.is_file() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let text = fs::read_to_string(config).unwrap();
    assert!(!text.contains(&ticket));
    let doc = text.parse::<toml::Table>().unwrap();
    assert_eq!(doc["model"].as_str(), Some("vendor/test-model"));
    assert_eq!(doc["model_reasoning_effort"].as_str(), Some("high"));
    let args = fs::read_to_string(p.path().join("app/args.txt")).unwrap();
    assert!(args.contains("--model\nvendor/test-model\n"));
    assert!(args.contains("-c\nmodel_reasoning_effort=\"high\"\n"));
    assert!(args.contains("Check historic data"));
    assert_eq!(
        args.matches(include_str!("../../core/principles.md").trim())
            .count(),
        1
    );
    assert!(args.contains("Verify with independent samples"));
    assert!(!args.contains("Changed after selection"));
    let entry = &doc["mcp_servers"]["orch"];
    assert_eq!(
        entry["bearer_token_env_var"].as_str(),
        Some("ORCH_MCP_TOKEN")
    );
    assert_eq!(
        entry["url"].as_str().unwrap(),
        format!("http://127.0.0.1:{}/mcp", service.port)
    );
    let review = service.call(
        &worker,
        "submit",
        json!({"result":"done","evidence":"verified"}),
    );
    service.call(
        &owner,
        "accept",
        json!({"target":2,"request":review["event"],"reason":"checked"}),
    );
    let review = service.call(
        &owner,
        "submit",
        json!({"result":"ready","evidence":"passed"}),
    );
    service.call(
        &owner,
        "accept",
        json!({"target":1,"request":review["event"],"reason":"confirmed"}),
    );
    assert_eq!(
        service.call(&owner, "get_goal", json!({"target":1}))["status"],
        "完成"
    );
}

#[test]
fn first_goal_is_atomic_and_retries_survive_restart() {
    let p = Project::new();
    let service = Service::start(&p);
    let root = p.path().join("app");
    fs::create_dir(&root).unwrap();
    let caller = service.user();
    let start = json!({"cwd":root, "operation_id":"start-1",
        "goal":{"owner":"A","title":"fix","check":"test"}, "session":"main"});
    let mut bad = start.clone();
    bad["role"] = "missing/role".into();
    let failure = service.error(&caller, "start_goal", bad);
    assert_eq!(failure["code"], "RESOURCE_NOT_FOUND");
    assert_eq!(failure["recovery_tool"], "list_resources");
    assert_eq!(
        service.call(&caller, "list_projects", json!({}))["projects"],
        json!([])
    );
    assert_eq!(
        service.call(&caller, "get_session", json!({}))["project"]["registered"],
        false
    );
    let receipt = service.call(&caller, "start_goal", start.clone());
    assert_eq!(receipt["target"], 1);
    assert_eq!(receipt, service.call(&caller, "start_goal", start.clone()));
    let mut changed = start.clone();
    changed["goal"]["title"] = "another".into();
    assert_eq!(
        service.error(&caller, "start_goal", changed)["code"],
        "OPERATION_CONFLICT"
    );
    let session = service.call(&caller, "get_session", json!({}));
    assert_eq!(session["principal"], "user");
    assert_eq!(session["read_as"], "A");
    assert_eq!(session["participation_id"], receipt["claim_event"]);
    let delegation =
        json!({"operation_id":"invite","owner":"B","title":"check","check":"test","why":"review"});
    let child = service.call(&caller, "delegate", delegation.clone());
    assert_eq!(child["target"], 2);
    drop(service);

    let service = Service::start(&p);
    let fresh = service.user();
    assert_eq!(service.call(&fresh, "start_goal", start.clone()), receipt);
    assert!(service.call(&fresh, "get_session", json!({}))["actor"].is_null());
    let restore = json!({"project":1,"target":1,"participation_id":receipt["claim_event"]});
    assert_eq!(
        service.error(
            &fresh,
            "restore_participation",
            json!({"project":1,"target":1,"participation_id":99})
        )["code"],
        "PARTICIPATION_STALE"
    );
    assert_eq!(
        service.call(&fresh, "restore_participation", restore)["actor"],
        "A"
    );
    assert_eq!(service.call(&fresh, "delegate", delegation), child);
    assert_eq!(service.call(&fresh, "start_goal", start), receipt);
    let message = json!({"operation_id":"msg", "to":"2","text":"ping"});
    for _ in 0..2 {
        service.call(&fresh, "send_message", message.clone());
        service.call(
            &fresh,
            "feedback",
            json!({"operation_id":"feedback","target":2,"text":"check"}),
        );
    }
    let db = rusqlite::Connection::open(p.path().join("library/orchestrator.sqlite3")).unwrap();
    for (table, count) in [
        ("scoped_events", 4),
        ("scoped_deliveries", 2),
        ("operation_receipts", 4),
    ] {
        let sql = format!("SELECT count(*) FROM {table}");
        assert_eq!(
            db.query_row(&sql, [], |r| r.get::<_, i64>(0)).unwrap(),
            count,
            "{table}"
        );
    }
}

#[test]
fn concurrent_callers_share_receipts_only_within_one_project() {
    let p = Project::new();
    let service = Service::start(&p);
    for name in ["first", "second"] {
        let root = p.path().join(name);
        fs::create_dir(&root).unwrap();
        let args =
            json!({"cwd":root,"owner":"A","title":"test","check":"check","operation_id":"same"});
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    let result = service.call(&service.user(), "create_goal", args.clone());
                    assert_eq!(result["target"], 1);
                    assert_eq!(result["event"], 1);
                });
            }
        });
    }
    let db = rusqlite::Connection::open(p.path().join("library/orchestrator.sqlite3")).unwrap();
    assert_eq!(
        db.query_row("SELECT count(*) FROM scoped_events", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        2
    );
}

#[test]
fn external_supervisor_retains_control_of_a_running_instance() {
    let project = Project::new();
    let install = |args: &[&str]| {
        let mut cmd = command(&project, 18765);
        let user = project.path().join("fake user");
        cmd.env("HOME", &user)
            .env("USERPROFILE", &user)
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("CODEX_HOME")
            .args(args);
        output(&mut cmd)
    };
    install(&[
        "install",
        "--host",
        "codex",
        "--service",
        "external",
        "--without-basic",
    ]);
    let service = Service::start(&project);
    for action in ["stop", "restart"] {
        failure(
            command(&project, service.port).args(["serve", action]),
            "外部服务管理器",
        );
    }
    assert!(service.user().starts_with("Bearer "));
    install(&["uninstall", "--host", "codex"]);
    assert!(service.user().starts_with("Bearer "));
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn termination_drains_and_removes_published_endpoints() {
    use wait_timeout::ChildExt;
    let project = Project::new();
    let mut service = Service::start(&project);
    let pid = service.child.id();
    // SAFETY: this is our still-owned foreground child.
    assert_eq!(unsafe { libc::kill(pid as i32, libc::SIGTERM) }, 0);
    assert!(
        service
            .child
            .wait_timeout(Duration::from_secs(8))
            .unwrap()
            .unwrap()
            .success()
    );
    for name in ["port", "service.json"] {
        assert!(!project.path().join("library/http").join(name).exists());
    }
}

#[test]
fn login_uses_recorded_library_port_and_search_path() {
    let p = Project::new();
    let profile = p.path().join("用户 profile");
    let home = profile.join(".orchestrator");
    fs::create_dir_all(&home).unwrap();
    let bin = profile.join("bin");
    fs::create_dir(&bin).unwrap();
    let shim = bin.join(if cfg!(windows) { "codex.cmd" } else { "codex" });
    fs::write(&shim, "").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&shim, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let port = TcpListener::bind(("127.0.0.1", 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let record = json!({"Login":{"signature":"test","launch":{
        "exe":env!("CARGO_BIN_EXE_orch"),"port":port,"dirs":[bin],"hc":null
    }}});
    fs::write(home.join(".desktop.json"), record.to_string()).unwrap();
    let mut child = p
        .orch(&["serve", "--login"])
        .env("HOME", &profile)
        .env("USERPROFILE", &profile)
        .env("ORCH_PORT", "0")
        .env("PATH", "")
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stderr.as_mut().unwrap())
        .read_line(&mut line)
        .unwrap();
    let mut service = Service {
        project: &p,
        child,
        port,
    };
    assert!(line.contains(&format!(":{port}/mcp")), "{line}");
    let status = output(p.orch(&["serve", "status"]).env("ORCH_HOME", &home));
    assert!(
        status.contains("登录服务") && status.contains("codex"),
        "{status}"
    );
    // This simulated job has no scheduler in the CLI's default profile.
    failure(
        p.orch(&["serve", "restart"]).env("ORCH_HOME", &home),
        "原登录服务不可用",
    );
    assert_eq!(
        output(p.orch(&["serve", "status"]).env("ORCH_HOME", &home)),
        status
    );
    output(p.orch(&["serve", "stop"]).env("ORCH_HOME", &home));
    assert!(service.child.wait().unwrap().success());
}
