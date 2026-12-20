#[cfg(unix)]
use super::{Core, output};
use super::{Project, mcp::Client};
use serde_json::json;

fn tree(p: &Project) {
    p.run(&["--as", "user", "new", "A", "root", "proof"]);
    p.run(&["--as", "A", "claim", "1", "main"]);
    p.run(&["--as", "A", "delegate", "1", "B", "child", "why", "proof"]);
    p.run(&["--as", "B", "claim", "2", "child"]);
    p.run(&["--as", "B", "delegate", "2", "C", "leaf", "why", "proof"]);
}

#[test]
fn pause_sources_survive_replay_and_guard_all_writers() {
    let p = Project::new();
    tree(&p);
    p.fails(&["--as", "A", "pause", "1"], "user");
    p.run(&["--as", "user", "pause", "2", "design"]);
    p.run(&["--as", "user", "pause", "1"]);
    p.run(&["--as", "user", "pause", "1"]);
    p.run(&["--as", "user", "feedback", "2", "recheck"]);
    p.fails(&["--as", "A", "plan", "1", "new"], "已暂停");
    p.fails(
        &[
            "--as", "A", "delegate", "1", "D", "title", "reason", "check",
        ],
        "已暂停",
    );
    p.fails(&["--as", "B", "resume", "2", "new"], "已暂停");
    p.fails(&["--as", "C", "claim", "3", "new"], "已暂停");
    p.fails(&["--as", "user", "launch", "3", "console"], "已暂停");
    rusqlite::Connection::open(p.path().join("work.sqlite3"))
        .unwrap()
        .execute("DELETE FROM goal_view_v1", [])
        .unwrap();
    p.run(&["--as", "user", "continue", "1"]);
    p.run(&["--as", "A", "plan", "1", "new"]);
    assert!(p.run(&["show", "2"]).contains("recheck"));
    p.fails(&["--as", "C", "claim", "3", "new"], "已暂停");
    p.run(&["--as", "user", "continue", "2"]);
    p.run(&["--as", "C", "claim", "3", "new"]);
    p.run(&["--as", "user", "pause", "1"]);
    p.run(&["--as", "user", "continue", "1", "--owner-only"]);
    p.fails(&["--as", "C", "submit", "3", "ok", "proof"], "已暂停");
    p.run(&["--as", "user", "continue", "2"]);
    p.run(&["--as", "C", "submit", "3", "ok", "proof"]);
}

#[test]
fn replacement_is_atomic_and_retains_completed_children() {
    let p = Project::new();
    tree(&p);
    p.run(&["--as", "C", "claim", "3", "leaf"]);
    p.run(&["--as", "C", "submit", "3", "ok", "proof"]);
    p.run(&["--as", "B", "accept", "3", "7", "checked"]);
    p.run(&["--as", "B", "submit", "2", "ok", "proof"]);
    let mut user = Client::start(p.orch(&["--as", "user", "mcp"]));
    user.call("pause_goal", json!({"target":1}));
    p.fails(&["--as", "A", "accept", "2", "9", "ok"], "已暂停");
    p.fails(
        &["--as", "user", "replace", "1", "A", "new", "proof", " "],
        "原因",
    );
    assert_eq!(
        user.call("get_tree", json!({}))["goals"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    assert_eq!(user.call("get_goal", json!({"target":2}))["request"], 9);
    let report = user.call(
        "replace_goal",
        json!({"target":1,"owner":"A","title":"next","check":"test","reason":"change"}),
    );
    assert_eq!(report["successor"], 4);
    p.fails(
        &["--as", "user", "replace", "1", "A", "new", "proof", "retry"],
        "已关闭",
    );
    p.fails(&["--as", "A", "accept", "2", "9", "ok"], "已关闭");
    let child = user.call("get_goal", json!({"target":2}));
    assert_eq!(child["closed"], true);
    assert!(child["request"].is_null());
    assert_eq!(user.call("get_goal", json!({"target":3}))["status"], "完成");
    assert_eq!(user.call("get_goal", json!({"target":4}))["predecessor"], 1);
    assert_eq!(user.call("get_goal", json!({"target":1}))["replacement"], 4);
    p.run(&["--as", "A", "claim", "4", "next"]);
    user.call("pause_goal", json!({"target":4}));
    user.call("continue_goal", json!({"target":4}));
    user.call("close_goal", json!({"target":4,"reason":"drop"}));
    p.fails(&["--as", "A", "submit", "4", "done", "proof"], "已关闭");
}

#[test]
#[cfg(unix)]
#[ignore = "requires hc"]
fn interrupt_holds_queued_input_until_continue() {
    let Core(ref p) = Core(Project::new());
    p.run(&["--as", "user", "new", "A", "root", "proof"]);
    p.script(
        "codex",
        r#"
stty raw -echo
printf '\033]7501;state=working:\007'
dd bs=1 count=1 of=key 2>/dev/null
printf '\033]7501;state=idle:\007'
cat > received
"#,
    );
    output(&mut p.with_scripts(&["--as", "user", "launch", "1", "codex"]));
    p.until(&["live"], "working");
    p.run(&["--as", "user", "feedback", "1", "review", "--notify"]);
    let report = p.run(&["--as", "user", "pause", "1"]);
    assert!(report.contains("已中断"), "{report}");
    p.until(&["live"], "idle");
    assert_eq!(std::fs::read(p.path().join("key")).unwrap(), [27]);
    p.run(&["deliver", "1"]);
    assert!(std::fs::read(p.path().join("received")).unwrap().is_empty());
    p.run(&["--as", "user", "continue", "1"]);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(6);
    loop {
        let received = std::fs::read_to_string(p.path().join("received")).unwrap();
        if received.contains("已恢复") && received.contains("直属送审") {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "{received}");
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

#[test]
#[cfg(unix)]
#[ignore = "requires hc"]
fn continue_relaunches_an_exited_managed_owner() {
    let Core(ref p) = Core(Project::new());
    p.run(&["--as", "user", "new", "A", "root", "proof"]);
    p.run(&["--as", "user", "launch", "1", "console"]);
    p.until(&["read", "1"], "G1 >");
    let terminal = p.worker_address("1");
    p.hc(&["send", &terminal, "exit"]);
    p.until(&["live"], "已退出");
    p.run(&["--as", "user", "pause", "1"]);
    let result = p.run(&["--as", "user", "continue", "1"]);
    assert!(result.contains("已重新启动 console"), "{result}");
    p.until(&["read", "1"], "G1 >");
    assert_ne!(p.worker_address("1"), terminal);
}

#[test]
#[cfg(unix)]
#[ignore = "requires hc"]
fn pausing_a_shared_terminal_preserves_the_other_active_goal() {
    let Core(ref p) = Core(Project::new());
    let external = p.hc(&["run", "--bg", "--no-parent", "--", "/bin/cat", "-"]);
    let address = external["address"].as_str().unwrap();
    for id in ["1", "2"] {
        p.run(&["--as", "user", "new", "A", "work", "proof"]);
        p.run(&["--as", "A", "bind", id, address]);
    }
    let report = p.run(&["--as", "user", "pause", "1"]);
    assert!(report.contains("共享"), "{report}");
    assert_eq!(p.hc(&["get", address])["state"], "live");
    p.run(&["--as", "A", "plan", "2", "still active"]);
}

#[test]
fn cancelled_branch_is_withdrawn_and_review_survives_pause() {
    let p = Project::new();
    tree(&p);
    p.run(&["--as", "user", "close", "2", "removed from scope"]);
    p.fails(&["--as", "C", "claim", "3", "manual"], "已关闭");
    p.run(&["--as", "A", "submit", "1", "implementation", "tests"]);
    let mut user = Client::start(p.orch(&["--as", "user", "mcp"]));
    let request = user.call("get_goal", json!({"target":1}))["request"].clone();
    p.run(&["--as", "user", "pause", "1"]);
    p.run(&["--as", "user", "feedback", "1", "one"]);
    p.run(&["--as", "user", "feedback", "1", "two"]);
    p.run(&["--as", "user", "continue", "1"]);
    let result = user.call("get_goal", json!({"target":1}));
    assert_eq!(result["request"], request);
    assert_eq!(result["pending_feedback_count"], 2);
    user.call(
        "reject",
        json!({"target":1,"request":request,"reason":"fix both"}),
    );
    p.run(&["--as", "A", "submit", "1", "updated", "retested"]);
}
