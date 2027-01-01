use super::Project;
#[cfg(unix)]
use super::{Core, output};
use serde_json::{Value, json};
use std::fs;
#[cfg(unix)]
use std::{os::unix::fs::symlink, path::PathBuf};

fn init(p: &Project) {
    fs::create_dir_all(p.path().join(".orchestrator")).unwrap();
    fs::write(
        p.path().join(".orchestrator/project.toml"),
        r#"
[profiles.deep]
host="codex"
model="test-model"
mode="workspace"
reasoning_effort="high"
access="read-only"

[profiles.review]
host="claude"
model="test-claude"
mode="workspace"
reasoning_effort="medium"
"#,
    )
    .unwrap();
    p.run(&[
        "--as",
        "user",
        "new",
        "A",
        "数据库 报告",
        "proof",
        "--slug",
        "../DB // 核对",
    ]);
}

#[test]
fn profiles_and_registry_are_checked_before_reservation() {
    let p = Project::new();
    init(&p);
    let hosts: Value = serde_json::from_str(&p.run(&["host", "list"])).unwrap();
    assert!(
        hosts
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["host"] == "console")
    );
    p.fails(
        &["--as", "A", "launch", "1", "console", "--profile", "deep"],
        "不匹配",
    );
    p.fails(
        &["--as", "A", "launch", "1", "console", "--profile", "typo"],
        "未知运行配置",
    );
    p.fails(&["--as", "A", "launch", "1", "unknown"], "未知宿主");
    let mut client = super::mcp::Client::start(p.orch(&["--as", "user", "mcp"]));
    for args in [
        json!({"target":1,"host":"console","model":"test"}),
        json!({"target":1,"host":"console","reasoning_effort":"high"}),
        json!({"target":1,"host":"codex","model":"--invalid"}),
        json!({"target":1,"profile":"deep","reasoning_effort":" "}),
    ] {
        client.denied("launch_agent", args);
    }
    assert!(p.run(&["workspace", "list"]).is_empty());
    assert!(!p.path().join(".orchestrator/workspaces").exists());
}

#[test]
#[cfg(unix)]
#[ignore = "requires hc"]
fn mcp_launch_overrides_survive_restart_and_keep_inherited_fields() {
    let Core(ref p) = Core(Project::new());
    init(p);
    p.script(
        "claude",
        r#"printf '%s\n' "$@" > "$ORCH_RUN/args.txt"
echo ready
exec /bin/cat"#,
    );
    let mut client = super::mcp::Client::start(p.with_scripts(&["--as", "user", "mcp"]));
    let first = client.call(
        "launch_agent",
        json!({"target":1,"profile":"review","model":"direct-model"}),
    );
    p.until(&["read", "1"], "ready");
    p.hc(&["kill", first["terminal"].as_str().unwrap()]);
    p.until(&["live"], "已退出");
    for field in ["model", "reasoning_effort"] {
        client.denied(
            "launch_agent",
            json!({"target":1,"restart":true,(field):"high"}),
        );
    }
    let profile = p.path().join(".orchestrator/project.toml");
    let original = fs::read_to_string(&profile).unwrap();
    fs::write(&profile, original.replace("medium", "high")).unwrap();
    client.denied("launch_agent", json!({"target":1,"restart":true}));
    fs::write(&profile, original).unwrap();
    client.call("launch_agent", json!({"target":1,"restart":true}));
    p.until(&["read", "1"], "ready");
    let view = client.call("get_workspace", json!({"target":1}));
    let runs = view["workspaces"][0]["runs"].as_array().unwrap();
    assert_eq!(runs.len(), 2);
    for run in runs {
        assert_eq!(run["config"]["model"], "direct-model");
        assert_eq!(run["config"]["reasoning_effort"], "medium");
        assert_eq!(run["config"]["mode"], "workspace");
        let args =
            fs::read_to_string(PathBuf::from(run["path"].as_str().unwrap()).join("args.txt"))
                .unwrap();
        assert!(args.contains("--model\ndirect-model\n--effort\nmedium\n"));
    }
}

#[test]
#[cfg(unix)]
#[ignore = "requires hc"]
fn native_runs_share_scratch_and_keep_role_and_credentials_separate() {
    let Core(ref p) = Core(Project::new());
    init(p);
    p.run(&["init", "--host", "codex,claude"]);
    p.run(&["--as", "user", "pack", "init", "demo"]);
    let role = p.path().join("demo/roles/dev.md");
    fs::write(&role, "# Role\nPinned role").unwrap();
    let skill = p.path().join("demo/skills/sample");
    fs::create_dir_all(&skill).unwrap();
    fs::write(skill.join("SKILL.md"), "# sample").unwrap();
    p.run(&["pack", "add", "demo"]);
    for host in ["codex", "claude"] {
        p.script(
            host,
            r#"test "$PWD" = "$ORCH_RUN" || exit 23
test -n "$ORCH_TICKET" || exit 24
printf '%s\n' "$@" > "$ORCH_SCRATCH/$ORCH_TARGET-$ORCH_ACTOR-$(basename "$0")"
echo "ready"
exec /bin/cat"#,
        );
    }
    output(&mut p.with_scripts(&[
        "--as",
        "user",
        "launch",
        "1",
        "codex",
        "--role",
        "demo/dev",
        "--profile",
        "deep",
    ]));
    p.until(&["read", "1"], "ready");
    let root = PathBuf::from(p.run(&["workspace", "path", "1"]).trim());
    assert!(root.ends_with("g001-dev-DB-核对-e01"));
    let run = root.join("runs/r01-codex");
    let args = fs::read_to_string(root.join("scratch/1-A-codex")).unwrap();
    assert!(
        args.contains("--no-daemon")
            && args.contains("read-only")
            && !args.contains("--add-dir")
            && !args.contains("Pinned role")
    );
    let config = fs::read_to_string(run.join(".codex/config.toml"))
        .unwrap()
        .parse::<toml::Table>()
        .unwrap();
    assert_eq!(config["model"].as_str(), Some("test-model"));
    assert_eq!(config["model_reasoning_effort"].as_str(), Some("high"));
    let guide = fs::read_to_string(run.join("AGENTS.md")).unwrap();
    let principles = include_str!("../../core/principles.md").trim();
    assert_eq!(guide.matches(principles).count(), 1);
    assert!(guide.contains("负责人（Owner）") && guide.contains("Pinned role"));
    assert!(!guide.contains("当前工作策略"));
    assert!(guide.contains("get_session({})") && guide.contains("orchestrator Skill"));
    assert!(
        guide.contains("delegate")
            && guide.contains("launch_agent")
            && guide.contains("herdr-core")
    );
    assert_eq!(
        fs::read_link(run.join(".agents/skills/sample")).unwrap(),
        skill
    );
    fs::write(role, "# Role\nUpdated").unwrap();
    let first = p.worker_address("1");
    let ticket = p.hc(&["get", &first])["labels"]["orch"]
        .as_str()
        .unwrap()
        .to_owned();
    p.hc(&["kill", &first]);
    p.until(&["live"], "已退出");
    output(&mut p.with_scripts(&[
        "--as",
        "user",
        "launch",
        "1",
        "claude",
        "--profile",
        "review",
    ]));
    p.until(&["read", "1"], "ready");
    let second = root.join("runs/r02-claude");
    assert_eq!(
        fs::read_link(second.join(".claude/skills/sample")).unwrap(),
        skill
    );
    let guide = fs::read_to_string(second.join("CLAUDE.md")).unwrap();
    assert_eq!(guide.matches(principles).count(), 1);
    assert!(guide.contains("负责人（Owner）") && guide.contains("Pinned role"));
    assert!(!guide.contains("当前工作策略"));
    assert!(second.join(".mcp.json").is_file());
    let args = fs::read_to_string(root.join("scratch/1-A-claude")).unwrap();
    assert!(
        args.contains("--effort\nmedium")
            && args.contains("--add-dir")
            && args.contains("test-claude")
    );
    let view = p.run(&["workspace", "show", "1"]);
    assert!(!view.contains(&ticket));
    for path in [
        "workspace.toml",
        "runs/r01-codex/AGENTS.md",
        "runs/r01-codex/.codex/config.toml",
    ] {
        assert!(
            !fs::read_to_string(root.join(path))
                .unwrap()
                .contains(&ticket)
        );
    }
    let view: Value = serde_json::from_str(&view).unwrap();
    assert_eq!(view["workspaces"].as_array().unwrap().len(), 1);
    assert_eq!(view["workspaces"][0]["runs"].as_array().unwrap().len(), 2);
    assert_eq!(view["workspaces"][0]["runs"][0]["state"], "finished");
    assert_eq!(view["workspaces"][0]["runs"][1]["state"], "live");
}

#[test]
#[cfg(unix)]
#[ignore = "requires hc"]
fn collected_only_when_finished_unmodified_and_empty() {
    let Core(ref p) = Core(Project::new());
    init(p);
    p.run(&["--as", "user", "launch", "1", "console"]);
    p.until(&["read", "1"], "G1 >");
    let path = PathBuf::from(p.run(&["workspace", "path", "1"]).trim());
    let gc = ["--as", "user", "workspace", "gc"];
    assert!(p.run(&gc).contains("目标未完成"));
    p.fails(&["--as", "A", "workspace", "gc"], "需要 user");
    let receipt = p.run(&["--as", "A", "submit", "1", "ok", "proof"]);
    let request = receipt
        .split_once('#')
        .unwrap()
        .1
        .split_whitespace()
        .next()
        .unwrap();
    p.run(&["--as", "user", "accept", "1", request, "checked"]);
    assert!(p.run(&gc).contains("终端仍在线"));
    p.hc(&["kill", &p.worker_address("1")]);
    p.until(&["live"], "已退出");
    let note = path.join("scratch/note");
    fs::write(&note, "preserve").unwrap();
    assert!(p.run(&gc).contains("未托管文件"));
    assert_eq!(fs::read_to_string(&note).unwrap(), "preserve");
    fs::remove_file(note).unwrap();
    assert!(
        p.run(&["--as", "user", "workspace", "gc", "--dry-run"])
            .contains("可清理")
    );
    assert!(path.exists());
    // Simulate interruption after the preflight and removal of the last run.
    rusqlite::Connection::open(p.database())
        .unwrap()
        .execute("UPDATE scoped_workspaces SET cleaned=2 WHERE goal=1", [])
        .unwrap();
    fs::remove_dir(path.join("runs/r01-console")).unwrap();
    assert!(p.run(&gc).contains("已清理"));
    assert!(!path.exists());
    assert!(p.run(&["show", "1"]).contains("完成"));
    assert!(p.run(&gc).is_empty());
}

#[test]
#[cfg(unix)]
#[ignore = "requires hc"]
fn rejected_workspace_symlink_rolls_back_reservation() {
    let Core(ref p) = Core(Project::new());
    init(p);
    let link = p.path().join(".orchestrator/workspaces");
    let other = p.path().join("other");
    fs::create_dir(&other).unwrap();
    symlink(&other, &link).unwrap();
    let launch = ["--as", "user", "launch", "1", "console"];
    p.fails(&launch, "工作区路径");
    assert_eq!(fs::read_dir(other).unwrap().count(), 0);
    assert!(p.run(&["workspace", "list"]).is_empty());
    fs::remove_file(link).unwrap();
    p.run(&launch);
    p.until(&["read", "1"], "G1 >");
    assert!(p.run(&["workspace", "list"]).contains("e01"));
}

#[test]
#[cfg(unix)]
#[ignore = "requires hc"]
fn competing_launchers_publish_only_one_run() {
    let Core(ref p) = Core(Project::new());
    init(p);
    p.hc(&["server", "start"]);
    let args = ["--as", "user", "launch", "1", "console"];
    let mut a = p.orch(&args);
    let mut b = p.orch(&args);
    std::thread::scope(|scope| {
        let other = scope.spawn(|| a.output().unwrap());
        let result = b.output().unwrap();
        assert_ne!(
            result.status.success(),
            other.join().unwrap().status.success()
        );
    });
    p.until(&["read", "1"], "G1 >");
    let details: Value = serde_json::from_str(&p.run(&["workspace", "show", "1"])).unwrap();
    assert_eq!(
        details["workspaces"][0]["runs"].as_array().unwrap().len(),
        1
    );
}

#[test]
#[cfg(unix)]
#[ignore = "requires hc"]
fn edited_instructions_prevent_gc_and_symlink_targets_survive() {
    let Core(ref p) = Core(Project::new());
    init(p);
    p.run(&["init", "--host", "codex"]);
    p.run(&["--as", "user", "pack", "init", "local"]);
    let skill = p.path().join("local/skills/tool");
    fs::create_dir_all(&skill).unwrap();
    fs::write(skill.join("SKILL.md"), "# Tool").unwrap();
    p.run(&["pack", "add", "local"]);
    p.script("codex", "exit 0");
    output(&mut p.with_scripts(&["--as", "user", "launch", "1", "codex", "--profile", "deep"]));
    p.until(&["live"], "已退出");
    let root = PathBuf::from(p.run(&["workspace", "path", "1"]).trim());
    let file = root.join("runs/r01-codex/AGENTS.md");
    let original = fs::read(&file).unwrap();
    fs::write(&file, "custom").unwrap();
    let receipt = p.run(&["--as", "A", "submit", "1", "ok", "proof"]);
    let request = receipt
        .split_once('#')
        .unwrap()
        .1
        .split_whitespace()
        .next()
        .unwrap();
    p.run(&["--as", "user", "accept", "1", request, "checked"]);
    let gc = ["--as", "user", "workspace", "gc"];
    assert!(p.run(&gc).contains("文件已被改动"));
    assert_eq!(fs::read_to_string(&file).unwrap(), "custom");
    fs::write(&file, original).unwrap();
    assert!(p.run(&gc).contains("已清理"));
    assert!(!root.exists());
    assert!(skill.join("SKILL.md").exists());
}
