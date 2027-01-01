use super::Project;
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    process::{Child, ChildStdout, Stdio},
};

pub(super) struct Client {
    child: Child,
    output: BufReader<ChildStdout>,
    id: u64,
}

impl Client {
    fn connect(project: &Project, actor: &str) -> Self {
        Self::start(project.orch(&["--as", actor, "mcp"]))
    }

    pub(super) fn start(mut command: std::process::Command) -> Self {
        let managed = command
            .get_envs()
            .any(|(key, value)| key == "ORCH_TICKET" && value.is_some());
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let output = BufReader::new(child.stdout.take().unwrap());
        let mut client = Self {
            child,
            output,
            id: 0,
        };
        let init = client.request("initialize",json!({
            "protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"orch-test","version":"1"}
        }));
        assert!(init["capabilities"]["tools"].is_object());
        assert_dispatch_instructions(&init, managed);
        client.send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}));
        client
    }

    fn send(&mut self, value: Value) {
        writeln!(self.child.stdin.as_mut().unwrap(), "{value}").unwrap();
    }

    pub(super) fn request(&mut self, method: &str, params: Value) -> Value {
        self.id += 1;
        self.send(json!({"jsonrpc":"2.0","id":self.id,"method":method,"params":params}));
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        let response: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(response["id"], self.id, "{line}");
        assert!(response.get("error").is_none(), "{line}");
        response["result"].clone()
    }

    pub(super) fn call(&mut self, name: &str, arguments: Value) -> Value {
        let result = self.request("tools/call", json!({"name":name,"arguments":arguments}));
        assert_ne!(result["isError"], true, "{result}");
        result["structuredContent"].clone()
    }
}

pub(super) fn assert_dispatch_instructions(init: &Value, managed: bool) {
    let instructions = init["instructions"].as_str().unwrap();
    let principles = include_str!("../../core/principles.md").trim();
    assert_eq!(
        instructions.matches(principles).count(),
        usize::from(!managed)
    );
    for term in [
        "herdr-core",
        "delegate",
        "launch_agent",
        "get_runtime",
        "recover_launch",
    ] {
        assert!(instructions.contains(term), "missing {term}");
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.child.stdin.take();
        let _ = self.child.wait();
    }
}

impl Client {
    pub(super) fn text(&mut self, name: &str, arguments: Value) -> String {
        let result = self.request("tools/call", json!({"name":name,"arguments":arguments}));
        assert_ne!(result["isError"], true, "{result}");
        result["content"][0]["text"].as_str().unwrap().to_owned()
    }

    pub(super) fn denied(&mut self, name: &str, arguments: Value) {
        let result = self.request("tools/call", json!({"name":name,"arguments":arguments}));
        assert_eq!(result["isError"], true, "{result}");
    }
}

#[test]
fn combined_goal_operations_restore_only_active_manual_work() {
    let p = Project::new();
    let interactive = || Client::start(p.orch(&["mcp", "--interactive"]));
    let mut owner = interactive();
    let start = json!({"owner":"A","title":"root","check":"sample","claim":{"session":"main"},"operation_id":"new"});
    let created = owner.call("create_goal", start.clone());
    assert_eq!(created["claimed"], true);
    assert_eq!(created["goal"]["phase"], "active");
    assert_eq!(
        created["participation"]["participation_id"],
        created["claim_event"]
    );
    assert_eq!(owner.call("create_goal", start), created);
    let context = owner.call("get_session", json!({"include":["context","hosts"]}));
    assert_eq!(context["context"].get("strategy"), Some(&Value::Null));
    assert!(context["hosts"].is_array());
    owner.call("update_plan", json!({"text":"verify samples"}));
    let mut resumed = interactive();
    resumed.denied("open_goal", json!({"target":1,"participation_id":999}));
    let original = resumed.call("get_goal", json!({"target":1}));
    assert_eq!(
        original["next_actions"][0]["arguments"]["participation_id"],
        created["claim_event"]
    );
    assert!(resumed.call("get_session", json!({}))["participant"].is_null());
    let open = resumed.call("open_goal", json!({"target":1}));
    assert_eq!(open["status"], "ready");
    assert_eq!(open["restored"], true);
    assert_eq!(open["plan"], "verify samples");
    assert_eq!(open["participation_id"], created["claim_event"]);
    assert_eq!(resumed.call("open_goal", json!({}))["restored"], false);
    owner.call("pause_goal", json!({"target":1}));
    let mut fresh = interactive();
    let paused = fresh.call("open_goal", json!({"target":1}));
    assert_eq!(paused["status"], "decision_required");
    assert_eq!(paused["decision"]["type"], "continue");
    assert_eq!(paused["next_actions"][0]["requires_authorization"], true);
    assert!(fresh.call("get_session", json!({}))["participant"].is_null());
    owner.call("continue_goal", json!({"target":1}));
    let sent = resumed.call("submit", json!({"result":"ok","evidence":"test"}));
    assert_eq!(sent["request"], sent["event"]);
    assert_eq!(sent["reviewer"], "user");
    let pending = fresh.call("open_goal", json!({"target":1}));
    assert_eq!(pending["decision"]["request"], sent["request"]);
    let reject = json!({"target":1,"request":sent["request"],"decision":"reject","reason":"missing evidence"});
    fresh.call("review_goal", reject.clone());
    let second = owner.call("submit", json!({"result":"ok","evidence":"complete"}));
    fresh.denied("review_goal", reject);
    fresh.call(
        "review_goal",
        json!({"target":1,"request":second["request"],"decision":"accept","reason":"checked"}),
    );
    assert_eq!(owner.call("open_goal", json!({}))["status"], "ended");
}

#[test]
fn opening_a_ready_goal_updates_the_default_but_inspecting_one_does_not() {
    let p = Project::new();
    let mut client = Client::start(p.orch(&["mcp", "--interactive"]));
    for title in ["first", "second"] {
        client.call(
            "create_goal",
            json!({"owner":"A","title":title,"check":"proof","claim":{"session":"main"}}),
        );
    }
    client.call("get_goal", json!({"target":1}));
    assert_eq!(client.call("get_session", json!({}))["target"], 2);
    assert_eq!(
        client.call("open_goal", json!({"target":1}))["status"],
        "ready"
    );
    assert_eq!(
        client.call("update_plan", json!({"text":"next step"}))["target"],
        1
    );
}

#[test]
fn write_and_use_only_commits_for_the_active_owner() {
    let p = Project::new();
    let mut owner = Client::start(p.orch(&["mcp", "--interactive"]));
    owner.call(
        "create_goal",
        json!({"owner":"A","title":"fix","check":"done","claim":{"session":"main"}}),
    );
    let request = json!({"id":"local/check","content":"# Check\n## Step\noriginal","use":{"reason":"verify"},"operation_id":"write"});
    let mut other = Client::connect(&p, "B");
    other.denied(
        "write_playbook",
        json!({"id":"local/check","content":"wrong","use":{"target":1,"reason":"test"}}),
    );
    assert!(!p.path().join(".orchestrator/packs/local").exists());
    let written = owner.call("write_playbook", request.clone());
    assert_eq!(written["selection"]["target"], 1);
    assert_eq!(written["sections"], json!(["Step"]));
    owner.call(
        "write_playbook",
        json!({"id":"local/check","content":"# next"}),
    );
    assert_eq!(owner.call("write_playbook", request), written);
    let goal = owner.call("open_goal", json!({}));
    assert_eq!(
        goal["resources"]["playbook"]["content"],
        "# Check\n## Step\noriginal"
    );
    assert_eq!(
        owner.text(
            "read_resource",
            json!({"kind":"playbook","id":"local/check"})
        ),
        "# next"
    );
}

#[test]
fn failed_combined_launch_keeps_exactly_one_child() {
    let p = Project::new();
    let mut owner = Client::start(p.orch(&["mcp", "--interactive"]));
    owner.call(
        "create_goal",
        json!({"owner":"A","title":"fix","check":"done","claim":{"session":"main"}}),
    );
    let mut args = json!({"owner":"B","title":"review","check":"proof","why":"test","launch":{"host":"missing"},"operation_id":"child"});
    let response = owner.call("delegate", args.clone());
    assert_eq!(response["status"], "partial");
    assert_eq!(response["target"], 2);
    assert_eq!(response["result"]["launched"], false);
    assert_eq!(response["blockers"][0]["code"], "HOST_UNAVAILABLE");
    assert_eq!(
        response["next_actions"][0]["arguments"]["include"],
        json!(["hosts"])
    );
    assert_eq!(response["next_actions"][1]["arguments"]["target"], 2);
    assert_eq!(response["next_actions"][1]["requires_authorization"], true);
    assert_eq!(response, owner.call("delegate", args.clone()));
    args["launch"]["host"] = json!("console");
    owner.denied("delegate", args);
    assert_eq!(
        owner.call("get_tree", json!({}))["goals"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let child = owner.call("open_goal", json!({"target":2}));
    assert_eq!(child["status"], "action_required");
    assert!(child["resources"].is_null());
    assert_eq!(child["next_actions"][0]["tool"], "launch_agent");
    let mut worker = Client::connect(&p, "B");
    worker.call("claim_goal", json!({"target":2,"session":"worker"}));
    let report = worker.call(
        "submit",
        json!({"target":2,"result":"checked","evidence":"test"}),
    );
    assert_eq!(report["reviewer"], "A");
    owner.call(
        "review_goal",
        json!({"target":2,"request":report["request"],"decision":"accept","reason":"checked"}),
    );
}

#[test]
fn progressive_disclosure_and_live_updates() {
    let project = Project::new();
    let mut client = Client::connect(&project, "A");
    let tools = client.request("tools/list", json!({}));
    assert!(!tools.to_string().contains("get_skill"));
    assert!(!tools.to_string().contains("list_skills"));
    assert!(!tools.to_string().contains("manage_pack"));
    assert_eq!(
        client.call("list_resources", json!({"kind":"role"}))["resources"],
        json!([])
    );
    let mut context = client.call("get_context", json!({}));
    let strategy = context.as_object_mut().unwrap().remove("strategy").unwrap();
    assert!(strategy.is_null());
    assert_eq!(
        client.call("list_resources", json!({"kind":"strategy"}))["resources"],
        json!([])
    );
    client.denied(
        "read_resource",
        json!({"kind":"strategy","id":"basic/balanced"}),
    );
    assert_eq!(context, json!({"policies":[],"lints":[]}));
    project.run(&["--as", "user", "pack", "init", "demo"]);
    let pack = project.path().join("demo");
    fs::write(pack.join("roles/dev.md"), "# 工程师\n## 职责\n实现").unwrap();
    for index in 0..15 {
        fs::write(
            pack.join(format!("playbooks/task{index}.md")),
            format!(
                "---\ndescription: 方法 {index}\n---\n# 工作\n## 复现\n检查 A\n## 定位\n检查 B"
            ),
        )
        .unwrap();
    }
    project.run(&["pack", "add", "demo"]);
    let list = client.text("list_resources", json!({"kind":"playbook"}));
    assert_eq!(list.lines().count(), 15);
    assert!(!list.contains("检查"));
    let entries = client.call("list_resources", json!({"kind":"playbook"}));
    assert_eq!(entries["resources"].as_array().unwrap().len(), 15);
    assert_eq!(entries["resources"][0]["kind"], "playbook");
    assert!(!entries.to_string().contains("检查"));
    let inspect = client.text(
        "inspect_resources",
        json!({"kind":"playbook","ids":["demo/task2","demo/task1"]}),
    );
    assert!(inspect.find("task2").unwrap() < inspect.find("task1").unwrap());
    assert!(inspect.contains("复现") && !inspect.contains("检查"));
    let overview = client.call(
        "inspect_resources",
        json!({"kind":"playbook","ids":["demo/task2","demo/task1"]}),
    );
    assert_eq!(overview["resources"][0]["id"], "demo/task2");
    assert_eq!(
        overview["resources"][0]["sections"],
        json!(["复现", "定位"])
    );
    assert!(!overview.to_string().contains("检查"));
    let read = json!({"kind":"playbook","id":"demo/task2","section":"复现"});
    let section = client.text("read_resource", read.clone());
    assert!(section.contains("检查 A") && !section.contains("检查 B"));
    let metadata = client.call("read_resource", read.clone());
    assert_eq!(metadata["section"], "复现");
    assert_eq!(metadata["source"], "project");
    assert_eq!(metadata["pack_version"], "0.1.0");
    project.run(&["--as", "user", "new", "A", "test", "proof"]);
    client.call(
        "claim_goal",
        json!({"target":1,"session":"main","role":"demo/dev"}),
    );
    client.call(
        "use_playbook",
        json!({"target":1,"id":"demo/task2","reason":"reproduce"}),
    );
    fs::write(pack.join("playbooks/task2.md"), "# 更新\n## 复现\n新版").unwrap();
    assert!(client.text("read_resource", read).contains("新版"));
    assert!(
        client
            .text(
                "inspect_resources",
                json!({"kind":"playbook","ids":["demo/task2"]})
            )
            .contains("更新")
    );
    assert_eq!(
        client.text(
            "read_resource",
            json!({"kind":"role","id":"demo/dev","section":"职责"})
        ),
        "## 职责\n\n实现"
    );
    project.run(&["--as", "user", "pack", "remove", "demo"]);
    assert!(
        client
            .text("list_resources", json!({"kind":"role"}))
            .contains("暂无")
    );
    let pinned = client.call("get_goal_resources", json!({"target":1}));
    assert_eq!(pinned["playbook"]["version"], metadata["hash"]);
    assert!(
        pinned["playbook"]["content"]
            .as_str()
            .unwrap()
            .contains("检查 A")
    );
    assert_eq!(client.request("tools/list", json!({})), tools);
}

#[test]
fn optional_analysis_records_scope_and_replays_the_original_strategy() {
    let p = Project::new();
    p.run(&["--as", "user", "pack", "init", "kit"]);
    fs::write(
        p.path().join("kit/strategies/review.md"),
        "Review independently",
    )
    .unwrap();
    p.run(&["pack", "add", "kit"]);
    let mut owner = Client::start(p.orch(&["mcp", "--interactive"]));
    let created = owner.call(
        "start_goal",
        json!({"goal":{"owner":"A","title":"Windows","check":"install and restart"},"session":"main"}),
    );
    owner.call("update_plan", json!({"text":"check platform support"}));
    let input = json!({
        "scope":"installer and terminal",
        "work_items":[{"result":"installer","check":"fresh install"},{"result":"restart"}],
        "opportunities":"prepare an independent fixture",
        "operation_id":"scope-1"
    });
    let mut other = Client::connect(&p, "B");
    let mut unauthorized = input.clone();
    unauthorized["target"] = json!(1);
    other.denied("analyze_work", unauthorized);
    owner.denied("analyze_work", json!({"scope":"x","work_items":[]}));
    owner.denied(
        "analyze_work",
        json!({"scope":"x","work_items":[{"result":" "}]}),
    );

    let receipt = owner.call("analyze_work", input.clone());
    assert_eq!(receipt["action"], "analysis");
    assert_eq!(created.get("strategy"), Some(&Value::Null));
    assert_eq!(receipt.get("strategy"), created.get("strategy"));
    owner.call(
        "use_strategy",
        json!({"id":"kit/review","reason":"reconsider"}),
    );
    assert_eq!(owner.call("analyze_work", input), receipt);
    let history = owner.call("get_history", json!({}));
    assert_eq!(
        history.to_string().matches("independent fixture").count(),
        1
    );
    let detail = owner.call("get_goal", json!({"include":["history"]}));
    assert!(
        detail["history"]
            .to_string()
            .contains("installer and terminal")
    );
    assert_eq!(detail["plan"], "check platform support");
    assert_eq!(detail["children"], json!([]));
    let revised = owner.call(
        "analyze_work",
        json!({"scope":"remaining work","work_items":[{"result":"restart"}]}),
    );
    assert_eq!(revised["strategy"]["reason"], "reconsider");
    assert_ne!(revised["event"], receipt["event"]);
    owner.call("submit", json!({"result":"ok","evidence":"verified"}));
}

#[test]
fn work_lifecycle() {
    let project = Project::new();
    let mut user = Client::connect(&project, "user");
    let mut owner = Client::connect(&project, "A");
    let mut worker = Client::connect(&project, "B");
    let root = json!({"owner":"A","title":"root","check":"tests"});
    worker.denied("create_goal", root.clone());
    user.call("create_goal", root);
    owner.call("claim_goal", json!({"target":1,"session":"main"}));
    let args = json!({"target":1,"owner":"B","title":"test","why":"review","check":"proof","operation_id":"review-child"});
    let receipt = owner.call("delegate", args.clone());
    let next = &receipt["next_action"];
    assert_eq!(next["tool"], "get_goal");
    let check = next["arguments"].clone();
    let child = owner.call("get_goal", check.clone());
    assert_eq!(child["continuation"]["action"], "launch_agent");
    assert_eq!(child["continuation"]["target"], 2);
    assert_eq!(child["runtime"]["goals"][0]["state"], "unbound");
    user.call("pause_goal", json!({"target":2}));
    assert!(owner.call("get_goal", check.clone())["continuation"]["action"].is_null());
    user.call("continue_goal", json!({"target":2}));
    worker.call("claim_goal", json!({"target":2,"session":"worker"}));
    assert_eq!(owner.call("delegate", args), receipt);
    assert!(owner.call("get_goal", check)["continuation"]["action"].is_null());
    worker.call("send_message", json!({"to":"parent","text":"checking"}));
    assert!(
        owner.call("get_goal", json!({"target":1}))["messages"]
            .to_string()
            .contains("checking")
    );
    let feedback = user.call("feedback", json!({"target":2,"text":"check old data"}));
    worker.call(
        "reply",
        json!({"target":2,"feedback":feedback["event"],"text":"checked"}),
    );
    worker.call("update_plan", json!({"target":2,"text":"run tests"}));
    let submit = json!({"target":2,"result":"done","evidence":"report"});
    let first = worker.call("submit", submit.clone());
    let review = json!({"target":2,"request":first["event"],"reason":"missing version"});
    user.denied("accept", review.clone());
    owner.call("reject", review.clone());
    worker.call("resume", json!({"target":2,"session":"other"}));
    let second = worker.call("submit", submit);
    owner.denied("accept", review);
    user.call("feedback", json!({"target":2,"text":"late feedback"}));
    let child = owner.call("get_goal", json!({"target":2}));
    let parent = owner.call("get_goal", json!({"target":1}));
    let tree = owner.call("get_tree", json!({}));
    assert_eq!(child["feedback"], json!({}));
    assert_eq!(child["pending_feedback_count"], 1);
    assert_eq!(parent["children"][0]["pending_feedback_count"], 1);
    assert_eq!(tree["goals"][1]["pending_feedback_count"], 1);
    for summary in [child, parent, tree] {
        assert!(!summary.to_string().contains("late feedback"));
    }
    owner.denied("get_history", json!({"target":2}));
    owner.call(
        "accept",
        json!({"target":2,"request":second["event"],"reason":"checked"}),
    );
    let finished = worker.call("get_goal", json!({"target":2}));
    assert_eq!(finished["feedback"], json!({}));
    assert_eq!(
        owner.call("get_goal", json!({"target":2}))["pending_feedback_count"],
        0
    );
    assert_eq!(finished["request"], Value::Null);
    assert!(
        user.call("get_history", json!({"target":2}))
            .to_string()
            .contains("late feedback")
    );
    let final_request = owner.call(
        "submit",
        json!({"target":1,"result":"done","evidence":"review"}),
    );
    user.call(
        "accept",
        json!({"target":1,"request":final_request["event"],"reason":"verified"}),
    );
    assert_eq!(
        user.call("get_tree", json!({}))["goals"][0]["status"],
        "完成"
    );
    assert!(
        user.call("get_history", json!({"target":2}))
            .to_string()
            .contains("missing version")
    );
}

#[test]
#[cfg(unix)]
#[ignore = "requires hc"]
fn mcp_launch_and_bound_identity() {
    let super::Core(ref project) = super::Core(Project::new());
    project.run(&["--as", "user", "new", "A", "review", "proof"]);
    project.run(&["--as", "A", "claim", "1", "parent"]);
    let mut owner = Client::connect(project, "A");
    owner.call(
        "delegate",
        json!({"target":1,"owner":"B","title":"check","check":"proof","why":"tests","slug":"verify"}),
    );
    let terminal = owner.call("launch_agent", json!({"target":2,"host":"console"}));
    let next = &terminal["next_action"];
    assert_eq!(next["tool"], "get_runtime");
    let launched = owner.call("get_runtime", next["arguments"].clone());
    assert_eq!(launched["goals"][0]["terminal"], terminal["terminal"]);
    let detail = owner.call("get_goal", json!({"target":2,"include":["runtime"]}));
    assert_ne!(detail["continuation"]["action"], "launch_agent");
    project.until(&["read", "2"], "G2 >");
    let runtime = owner.call("get_runtime", json!({"target":1}));
    assert_eq!(runtime["goals"][0]["state"], "unbound");
    let child = &runtime["goals"][1];
    assert_eq!(child["state"], "live");
    assert_eq!(child["terminal"], terminal["terminal"]);
    assert!(child["parent"].is_null());
    assert!(child.get("foreground").is_none() && child.get("ticket").is_none());
    let db = rusqlite::Connection::open(project.database()).unwrap();
    let ticket:String=db.query_row("SELECT json_extract(body,'$.terminal.ticket') FROM scoped_events WHERE target=2 AND action='claim'",[],|row|row.get(0)).unwrap();
    let mut command = project.orch(&["mcp", "--interactive"]);
    command
        .env("ORCH_TICKET", ticket)
        .env("HC_TERMINAL_ID", terminal["terminal"].as_str().unwrap());
    let mut worker = Client::start(command);
    let info = worker.call("get_session", json!({}));
    assert_eq!(info["mode"], "managed");
    assert_eq!(info["actor"], "B");
    let tools = worker.request("tools/list", json!({}));
    for forbidden in [
        "register_project",
        "list_projects",
        "manage_pack",
        "create_goal",
        "pause_goal",
        "feedback",
    ] {
        assert!(
            !tools["tools"]
                .as_array()
                .unwrap()
                .iter()
                .any(|tool| tool["name"] == forbidden)
        );
    }
    assert_eq!(worker.call("get_goal", json!({}))["owner"], "B");
    worker.denied("get_runtime", json!({"target":1}));
    assert_eq!(
        worker.call("get_runtime", json!({}))["goals"][0]["state"],
        "live"
    );
    worker.denied("update_plan", json!({"target":1,"text":"wrong"}));
    owner.denied("get_workspace", json!({"target":2}));
    let workspace = worker.call("get_workspace", json!({}));
    assert!(
        workspace["workspaces"][0]["path"]
            .as_str()
            .unwrap()
            .ends_with("g002-工程师-verify-e01")
    );
    assert!(!workspace.to_string().contains("ticket"));
    let request = worker.call("submit", json!({"result":"ok","evidence":"report"}));
    owner.call(
        "accept",
        json!({"target":2,"request":request["event"],"reason":"checked"}),
    );
    assert_eq!(
        owner.call("get_goal", json!({"target":2}))["status"],
        "完成"
    );
}

#[test]
fn local_playbook_files_and_legacy_names_stay_cli_only() {
    let p = Project::new();
    p.run(&["--as", "user", "new", "A", "root", "check"]);
    p.run(&["--as", "A", "claim", "1", "manual"]);
    let mut client = Client::connect(&p, "A");
    fs::write(p.path().join("one-off.md"), "Local notes").unwrap();
    p.run(&["--as", "A", "use", "1", "one-off.md", "local"]);
    let local = client.call("get_goal_resources", json!({"target":1}));
    assert_eq!(local["playbook"]["content"], "Local notes");
    assert!(local["playbook"]["pack_version"].is_null());

    p.run(&["--as", "user", "pack", "init", "basic"]);
    fs::write(p.path().join("basic/playbooks/bug-fix.md"), "Example").unwrap();
    p.run(&["pack", "add", "basic"]);
    for id in ["bug-fix", "one-off.md"] {
        client.denied(
            "use_playbook",
            json!({"target":1, "id":id, "reason":"test"}),
        );
    }
    p.run(&["--as", "A", "use", "1", "bug-fix", "legacy"]);
    let selected = client.call("get_goal_resources", json!({"target":1}));
    assert_eq!(selected["playbook"]["path"], "basic/bug-fix");
    p.run(&["--as", "A", "stop", "1", "bug-fix", "done"]);
    assert_eq!(
        local,
        client.call("get_goal_resources", json!({"target":1}))
    );
}

#[test]
fn multiple_methods_replay_and_visibility() {
    let p = Project::new();
    p.run(&["--as", "user", "pack", "init", "kit"]);
    for name in ["one", "two"] {
        fs::write(p.path().join(format!("kit/playbooks/{name}.md")), name).unwrap();
    }
    fs::write(
        p.path().join("kit/policies/check.md"),
        "# Check\n## Version\ncheck version",
    )
    .unwrap();
    p.run(&["pack", "add", "kit"]);
    p.run(&["--as", "user", "policy", "enable", "kit/check"]);
    p.run(&["--as", "user", "new", "A", "root", "proof"]);
    let mut a = Client::connect(&p, "A");
    let claim = a.call("claim_goal", json!({"target":1,"session":"manual"}));
    let mut context = a.call("get_context", json!({}));
    let default = context.as_object_mut().unwrap().remove("strategy").unwrap();
    assert_eq!(claim["context"], context);
    assert!(default.is_null());
    assert_eq!(claim.get("strategy"), Some(&default));
    assert!(
        a.text(
            "read_resource",
            json!({"kind":"policy","id":"kit/check","section":"Version"})
        )
        .contains("check version")
    );
    p.run(&["--as", "A", "use", "1", "kit/one", "first"]);
    let second = json!({"target":1,"id":"kit/two","reason":"also"});
    a.call("use_playbook", second.clone());
    assert_eq!(
        a.call("get_goal", json!({"target":1}))["playbooks"],
        json!(["kit/one", "kit/two"])
    );
    a.call("stop_playbook", second.clone());
    a.denied("stop_playbook", second);
    rusqlite::Connection::open(p.database())
        .unwrap()
        .execute("DELETE FROM scoped_goal_view_v1", [])
        .unwrap();
    let snapshots = a.call("get_goal_resources", json!({"target":1}));
    assert_eq!(snapshots["playbook"]["content"], "one");
    assert_eq!(snapshots["playbooks"].as_array().unwrap().len(), 1);
    p.run(&["--as", "A", "delegate", "1", "B", "child", "test", "proof"]);
    p.run(&["--as", "B", "claim", "2", "worker"]);
    p.run(&["--as", "B", "plan", "2", "private-plan"]);
    p.run(&["--as", "B", "delegate", "2", "C", "nested", "why", "check"]);
    assert_eq!(
        a.call("get_tree", json!({}))["goals"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    for op in [
        "get_goal",
        "get_history",
        "get_goal_resources",
        "get_runtime",
    ] {
        a.denied(op, json!({"target":3}));
    }
    a.denied("get_history", json!({"target":2}));
    assert!(!p.run(&["--as", "A", "show", "2"]).contains("private-plan"));
    assert!(!p.run(&["--as", "A", "tree"]).contains("nested"));
    assert!(p.run(&["--as", "B", "tree"]).contains("nested"));
    assert!(p.run(&["tree"]).contains("private-plan"));
}

#[test]
fn partial_projection_and_repeated_selection_preserve_current_versions() {
    let p = Project::new();
    p.run(&["--as", "user", "new", "A", "first", "proof"]);
    p.run(&["--as", "A", "claim", "1", "manual"]);
    for (name, text) in [("one.md", "old"), ("two.md", "other"), ("one.md", "new")] {
        fs::write(p.path().join(name), text).unwrap();
        p.run(&["--as", "A", "use", "1", name, "practice"]);
    }
    p.run(&["--as", "user", "new", "B", "second", "proof"]);
    rusqlite::Connection::open(p.database())
        .unwrap()
        .execute("DELETE FROM scoped_goal_view_v1 WHERE target=1", [])
        .unwrap();
    let mut a = Client::connect(&p, "A");
    let current = a.call("get_goal_resources", json!({"target":1}));
    assert_eq!(current["playbooks"].as_array().unwrap().len(), 2);
    assert_eq!(current["playbook"]["content"], "new");
    p.run(&["--as", "A", "stop", "1", "one.md", "done"]);
    assert_eq!(
        a.call("get_goal_resources", json!({"target":1}))["playbook"]["content"],
        "other"
    );
    p.run(&["--as", "A", "submit", "1", "result", "proof"]);
    p.fails(&["--as", "A", "stop", "1", "two.md", "late"], "已送审");
}

#[test]
#[cfg(unix)]
#[ignore = "requires hc"]
fn runtime_observes_direct_reports_without_disclosing_terminal_details() {
    let super::Core(ref p) = super::Core(Project::new());
    p.run(&["--as", "user", "new", "A", "root", "proof"]);
    p.run(&["--as", "user", "launch", "1", "console"]);
    p.until(&["read", "1"], "G1 >");
    p.run(&["--as", "A", "delegate", "1", "B", "task", "why", "proof"]);
    p.script(
        "codex",
        r"printf '\033]7501;state=working:\007\033]7501;state=blocked:\007'
exec /bin/cat",
    );
    super::output(&mut p.with_scripts(&["--as", "A", "launch", "2", "codex"]));
    p.until(&["--as", "A", "live"], "blocked");
    let mut a = Client::connect(p, "A");
    let runtime = a.call("get_runtime", json!({"target":1}));
    let child = &runtime["goals"][1];
    assert_eq!(child["parent"], runtime["goals"][0]["terminal"]);
    assert_eq!(child["status"], "blocked");
    assert_eq!(child["turn"], 1);
    assert_eq!(child["reported"], true);
    assert_eq!(child["work_status"], "进行中");
    assert!(child["status_ms"].is_number());
    for key in [
        "msg",
        "title",
        "foreground",
        "argv",
        "labels",
        "ticket",
        "screen",
    ] {
        assert!(child.get(key).is_none());
    }
    assert_eq!(
        a.call("get_runtime", json!({"target":2}))["goals"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    a.denied("get_goal_resources", json!({"target":2}));
    p.fails(&["--as", "A", "read", "2"], "仅本人");
    let mut command = p.orch(&["--as", "A", "mcp"]);
    command.env("HC_SOCKET", p.path().join("missing.sock"));
    let mut offline = Client::start(command);
    let view = offline.call("get_runtime", json!({"target":1}));
    assert_eq!(view["goals"][1]["state"], "unavailable");
    assert!(!p.path().join("missing.sock").exists());
}

#[cfg(unix)]
#[test]
fn bad_rpc_id_discards_the_proxy_and_the_next_calls_share_one() {
    let p = Project::new();
    p.run(&["--as", "user", "new", "A", "root", "proof"]);
    let db = rusqlite::Connection::open(p.database()).unwrap();
    db.execute(
        "UPDATE scoped_goal_view_v1 SET state=json_set(state,'$.binding',json(?)) WHERE target=1",
        [json!({"core":"mock","address":"t1","created_ms":42,"host":"existing"}).to_string()],
    )
    .unwrap();
    p.script("proxy",r#"
echo "$$" >> proxies
read -r hello
echo '{"jsonrpc":"2.0","id":1,"result":{"generation":1,"framed":false,"core":{"id":"mock"}}}'
if [ ! -e failed ]; then
    touch failed
    read -r list
    echo '{"jsonrpc":"2.0","id":99,"result":{}}'
    read -r unexpected && touch reused_broken
    exit
fi
for id in 2 3; do
    read -r list
    echo '{"jsonrpc":"2.0","id":'$id',"result":{"terminals":[{"address":"t1","created_ms":42,"state":"live"}]}}'
done
"#);
    let mut command = p.orch(&["--as", "A", "mcp"]);
    command
        .env("ORCH_HC", p.path().join("proxy"))
        .env_remove("HC_SOCKET");
    let mut client = Client::start(command);
    for state in ["unavailable", "live", "live"] {
        let view = client.call("get_runtime", json!({"target":1}));
        assert_eq!(view["goals"][0]["state"], state, "{view}");
    }
    assert!(!p.path().join("reused_broken").exists());
    assert_eq!(
        fs::read_to_string(p.path().join("proxies"))
            .unwrap()
            .lines()
            .count(),
        2
    );
}

#[test]
fn participant_reads_are_scoped_and_user_queries_are_explicit() {
    let p = Project::new();
    let mut interactive = Client::start(p.orch(&["mcp", "--interactive"]));
    interactive.call(
        "start_goal",
        json!({"goal":{"owner":"A","title":"root","check":"ok"},"session":"main"}),
    );
    interactive.call(
        "delegate",
        json!({"owner":"B","title":"child","check":"ok","why":"test"}),
    );
    let mut worker = Client::connect(&p, "B");
    worker.call("claim_goal", json!({"target":2,"session":"manual"}));
    worker.call(
        "update_plan",
        json!({"target":2,"text":"private","operation_id":"plan"}),
    );
    worker.denied("get_goal", json!({"target":1,"as_user":true}));
    let mut fixed = Client::connect(&p, "A");
    let summary = interactive.call("get_goal", json!({"target":2}));
    assert_eq!(summary, fixed.call("get_goal", json!({"target":2})));
    assert_eq!(summary["plan"], "");
    interactive.denied("get_history", json!({"target":2}));
    assert_eq!(
        interactive.call("get_goal", json!({"target":2,"as_user":true}))["plan"],
        "private"
    );
    let first = interactive.call("get_history", json!({"target":2,"as_user":true,"limit":2}));
    let rest = interactive.call(
        "get_history",
        json!({"target":2,"as_user":true,"after":first["next_after"],"limit":2}),
    );
    assert_eq!(first["history"].as_array().unwrap().len(), 2);
    assert_eq!(rest["history"].as_array().unwrap().len(), 1);
    assert!(rest["next_after"].is_null());
    assert_eq!(interactive.call("get_session", json!({}))["read_as"], "A");
}

#[test]
fn upgrade_v2_retains_events_and_accepts_repeatable_writes() {
    let p = Project::new();
    p.run(&["--as", "user", "new", "A", "old", "proof"]);
    let db = rusqlite::Connection::open(p.database()).unwrap();
    db.execute_batch("DROP TABLE operation_receipts; PRAGMA user_version=2;")
        .unwrap();
    let mut client = Client::connect(&p, "user");
    for _ in 0..2 {
        let result = client.call(
            "create_goal",
            json!({"owner":"B","title":"second","check":"proof","operation_id":"create"}),
        );
        assert_eq!(result["target"], 2);
    }
    assert_eq!(client.call("get_goal", json!({"target":1}))["title"], "old");
    assert_eq!(
        db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        3
    );
}

#[test]
fn continuation_is_read_only_and_private_includes_respect_visibility() {
    let p = Project::new();
    p.run(&["--as", "user", "new", "A", "first", "check"]);
    let mut client = Client::start(p.orch(&["mcp", "--interactive"]));
    let fresh = client.call("get_goal", json!({}));
    assert_eq!(fresh["continuation"]["action"], "claim_goal");
    p.run(&["--as", "A", "claim", "1", "manual"]);
    let detail = client.call(
        "get_goal",
        json!({"include":["history","workspace","resources","runtime"]}),
    );
    assert_eq!(detail["continuation"]["action"], "restore_participation");
    assert_eq!(detail["runtime"]["goals"][0]["state"], "unbound");
    assert_eq!(detail["history"]["items"][0]["action"], "claim");
    assert_eq!(detail["workspace"]["target"], 1);
    assert_eq!(detail["resources"]["playbooks"], json!([]));
    assert!(client.call("get_session", json!({}))["participant"].is_null());
    p.run(&["--as", "A", "delegate", "1", "B", "child", "why", "proof"]);
    client.denied("get_goal", json!({}));
    let mut parent = Client::connect(&p, "A");
    for field in ["history", "workspace", "resources"] {
        parent.denied("get_goal", json!({"target":2,"include":[field]}));
    }
    p.run(&["--as", "B", "claim", "2", "manual"]);
    p.run(&["--as", "B", "submit", "2", "ready", "pass"]);
    p.run(&["--as", "user", "pause", "2", "checking"]);
    let paused = client.call("get_goal", json!({"target":2}));
    assert_eq!(paused["phase"], "review");
    assert_eq!(paused["paused_by"], json!([2]));
    assert_eq!(paused["continuation"]["action"], "continue_goal");
    p.run(&["--as", "user", "continue", "2"]);
    let review = client.call("get_goal", json!({"target":2}));
    assert_eq!(paused["request"], review["request"]);
    assert!(review["continuation"]["action"].is_null());
}
