use super::{Project, failure, herdr::Core, mcp::Client, output};
use serde_json::{Value, json};
use std::{fs, process::Command};

impl Project {
    fn scoped(&self, dir: &str, args: &[&str]) -> Command {
        let root = self.path().join(dir);
        fs::create_dir_all(&root).unwrap();
        let mut cmd = self.command(env!("CARGO_BIN_EXE_orch"));
        cmd.current_dir(root)
            .env("ORCH_HOME", self.path().join("user"))
            .env_remove("ORCH_DB")
            .env_remove("ORCH_PROJECT_ID")
            .args(args);
        cmd
    }
    fn in_dir(&self, dir: &str, args: &[&str]) -> String {
        output(&mut self.scoped(dir, args))
    }
    fn put(&self, file: &str, text: &str) {
        let path = self.path().join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    fn shared_pack(&self) {
        self.put(
            "user/packs/basic/pack.toml",
            "[pack]\nname='basic'\nversion='1'\nschema=1",
        );
        self.put("user/packs/basic/roles/dev.md", "Shared role");
        self.put("user/packs/basic/playbooks/fix.md", "Shared method");
        self.put("user/packs/basic/playbooks/check.md", "Review");
        self.put("user/packs/basic/skills/tool/SKILL.md", "Global tool");
    }
}

#[test]
fn review_checks_only_children_of_the_selected_project() {
    let p = Project::new();
    for dir in ["alpha", "beta"] {
        p.in_dir(dir, &["--as", "user", "new", "A", dir, "proof"]);
        p.in_dir(dir, &["--as", "A", "claim", "1", "manual"]);
    }
    p.in_dir(
        "alpha",
        &[
            "--as", "A", "delegate", "1", "B", "child", "review", "proof",
        ],
    );
    let submit = ["--as", "A", "submit", "1", "done", "report"];
    failure(&mut p.scoped("alpha", &submit), "仍有子目标");
    assert!(p.in_dir("beta", &submit).contains("#3"));
}

#[test]
fn scoped_goals_and_live_overrides_with_pinned_mcp_history() {
    let p = Project::new();
    p.shared_pack();
    for dir in ["alpha", "beta"] {
        p.in_dir(dir, &["init", "--host", "codex,claude"]);
        p.in_dir(dir, &["--as", "user", "new", "A", dir, "ok"]);
        assert!(
            !p.path()
                .join(dir)
                .join(".orchestrator/work.sqlite3")
                .exists()
        );
    }
    p.put(
        "alpha/.orchestrator/packs/basic/pack.toml",
        "[pack]\nname='basic'\nversion='2'\nschema=1",
    );
    let file = "alpha/.orchestrator/packs/basic/playbooks/fix.md";
    p.put(file, "Local [engineer](../roles/dev.md)");
    p.in_dir(
        "alpha",
        &["pack", "add", "--project", ".orchestrator/packs/basic"],
    );
    let list = p.in_dir("alpha/src", &["playbook", "list"]);
    assert_eq!(list.lines().count(), 2);
    assert!(list.contains("basic/fix @ 2 · project") && list.contains("basic/check @ 1 · user"));
    assert_eq!(
        p.in_dir("alpha", &["playbook", "show", "user:basic/fix"]),
        "Shared method"
    );
    assert_eq!(
        p.in_dir(
            "alpha",
            &["--project", "beta", "playbook", "show", "basic/fix"]
        ),
        "Shared method"
    );
    let a = p.in_dir("beta", &["--project", "1", "show", "1"]);
    assert!(a.contains("alpha") && !a.contains("beta"));
    let all = p.in_dir("", &["status", "--all"]);
    assert!(all.contains("alpha") && all.contains("beta"));
    let mut client = Client::start(p.scoped("beta", &["--project", "1", "--as", "A", "mcp"]));
    client.call(
        "claim_goal",
        json!({"target":1,"session":"main","role":"basic/dev"}),
    );
    client.call(
        "use_playbook",
        json!({"target":1,"id":"basic/fix","reason":"test"}),
    );
    fs::remove_file(p.path().join(file)).unwrap();
    assert_eq!(
        client.text("read_resource", json!({"kind":"playbook","id":"basic/fix"})),
        "Shared method"
    );
    let pinned = client.call("get_goal_resources", json!({"target":1}));
    assert_eq!(pinned["playbook"]["source"], "project", "{pinned}");
    assert_eq!(pinned["role"]["source"], "user");
    assert!(!p.in_dir("beta", &["show", "1"]).contains("Shared role"));
}

#[test]
fn single_method_promotion_and_skill_fallback() {
    let p = Project::new();
    p.shared_pack();
    p.in_dir("one", &["init", "--host", "codex,claude"]);
    p.in_dir(
        "one",
        &["--as", "user", "playbook", "customize", "basic/fix"],
    );
    p.put("one/.orchestrator/packs/basic/playbooks/fix.md", "Improved");
    p.put(
        "one/.orchestrator/packs/basic/skills/tool/SKILL.md",
        "Local tool",
    );
    p.in_dir("one", &["--as", "user", "pack", "sync"]);
    let skill = |host: &str| {
        fs::read_to_string(p.path().join(format!("one/{host}/skills/tool/SKILL.md"))).unwrap()
    };
    assert_eq!(skill(".agents"), "Local tool");
    assert_eq!(skill(".claude"), "Local tool");
    let diff = p.in_dir("one", &["playbook", "diff", "basic/fix"]);
    assert!(diff.contains("+ Improved"));
    let explain: Value =
        serde_json::from_str(&p.in_dir("one", &["playbook", "explain", "user:basic/fix"])).unwrap();
    let args = [
        "--as",
        "user",
        "playbook",
        "promote",
        "basic/fix",
        "--expected",
        explain["hash"].as_str().unwrap(),
    ];
    p.in_dir("one", &args);
    failure(&mut p.scoped("one", &args), "已变化");
    assert_eq!(
        p.in_dir("two", &["playbook", "show", "basic/fix"]),
        "Improved"
    );
    p.in_dir("one", &["--as", "user", "pack", "disable", "basic"]);
    assert_eq!(skill(".agents"), "Global tool");
    assert_eq!(skill(".claude"), "Global tool");
    assert_eq!(
        p.in_dir("two", &["skill", "show", "basic/tool"]),
        "Global tool"
    );
}

#[test]
fn migration_retargets_only_owned_hosts_and_replays_local_events() {
    let p = Project::new();
    let old = ".orchestrator/work.sqlite3";
    p.put("a/.codex/config.toml", "# custom\n");
    p.in_dir("a", &["--db", old, "init", "--host", "codex,claude"]);
    p.in_dir(
        "a",
        &["--db", old, "--as", "user", "new", "A", "legacy", "proof"],
    );
    failure(&mut p.scoped("a", &["tree"]), "project import");
    failure(
        &mut p.scoped(
            "wrong",
            &["project", "import", "../a/.orchestrator/work.sqlite3"],
        ),
        "其他项目",
    );
    assert!(p.in_dir("", &["project", "list"]).is_empty());
    p.in_dir("a", &["project", "import"]);
    p.in_dir("a", &["init", "--host", "codex,claude"]);
    for file in [".codex/config.toml", ".mcp.json"] {
        let text = fs::read_to_string(p.path().join("a").join(file)).unwrap();
        assert!(text.contains("--project") && text.contains("orchestrator.sqlite3"));
    }
    assert!(p.in_dir("a", &["show", "1"]).contains("legacy"));
    p.in_dir("a", &["--as", "user", "new", "A", "fresh", "proof"]);
    assert!(p.in_dir("a", &["show", "2"]).contains("fresh"));
    assert!(!p.in_dir("a", &["--db", old, "tree"]).contains("fresh"));
    failure(&mut p.scoped("a", &["project", "import"]), "已导入");
}

#[test]
fn project_can_disable_policy_but_user_lint_stays_bound() {
    let p = Project::new();
    p.shared_pack();
    p.put("user/packs/basic/policies/review.md", "Check");
    p.put(
        "user/packs/basic/lints/protect.toml",
        "description='Global'\ndeny_write=['data']",
    );
    p.put(
        "user/config.toml",
        "[policies]\nenabled=['basic/review']\n[lints]\nenabled=['basic/protect']",
    );
    p.put(
        "a/.orchestrator/project.toml",
        "[policies]\ndisabled=['basic/review']\n[packs]\ndisabled=['basic']",
    );
    for dir in ["a", "b"] {
        p.in_dir(dir, &["project", "add"]);
        let context = p.in_dir(dir, &["context"]);
        assert_eq!(context.contains("Check"), dir == "b");
        assert!(context.contains("user:basic/protect") && context.contains("Global"));
    }
}

#[test]
#[ignore = "requires hc"]
fn same_goal_and_actor_have_distinct_managed_workspaces() {
    let Core(ref p) = Core(Project::new());
    p.put(
        "user/config.toml",
        "[defaults]\nprofile='runner'\n[profiles.runner]\nhost='console'",
    );
    for dir in ["first", "second"] {
        p.in_dir(dir, &["--as", "user", "new", "A", dir, "proof"]);
        p.in_dir(dir, &["--as", "user", "launch", "1"]);
        let work = p.in_dir(dir, &["workspace", "list"]);
        assert!(
            work.contains(&format!("/{dir}/.orchestrator/workspaces/")),
            "{work}"
        );
    }
    let db = rusqlite::Connection::open(p.path().join("user/orchestrator.sqlite3")).unwrap();
    let ticket: String = db
        .query_row(
            "SELECT ticket FROM scoped_workspace_runs WHERE project_id=1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let mut command = p.scoped("second", &["--project", "1", "mcp"]);
    command
        .env("ORCH_TICKET", &ticket)
        .env("ORCH_PROJECT_ID", "1");
    let mut client = Client::start(command);
    let current = client.call("get_goal", json!({}));
    assert!(current.to_string().contains("first"), "{current}");
    failure(
        p.scoped("second", &["--as", "A", "tree"])
            .env("ORCH_TICKET", ticket),
        "有效参与",
    );
}

#[test]
fn concurrent_writers_keep_local_numbers_in_each_project() {
    let p = Project::new();
    for root in ["left", "right"] {
        p.in_dir(root, &["project", "add"]);
    }
    std::thread::scope(|pool| {
        for root in ["left", "right"] {
            let project = &p;
            for index in 0..6 {
                pool.spawn(move || {
                    project.in_dir(
                        root,
                        &[
                            "--as",
                            "user",
                            "new",
                            "A",
                            &format!("{root}-{index}"),
                            "proof",
                        ],
                    );
                });
            }
        }
    });
    for root in ["left", "right"] {
        for number in 1..=6 {
            assert!(
                p.in_dir(root, &["show", &number.to_string()])
                    .contains(&format!("{root}-"))
            );
        }
    }
}

#[test]
fn project_profile_replaces_user_entry() {
    let p = Project::new();
    p.put(
        "user/config.toml",
        "[defaults]\nprofile='local'\n[profiles.local]\nhost='codex'\nmodel='some-model'",
    );
    p.put(
        "a/.orchestrator/project.toml",
        "[profiles.local]\nhost='console'\nmodel='unsupported'",
    );
    p.in_dir("a", &["--as", "user", "new", "A", "one", "proof"]);
    failure(
        &mut p.scoped("a", &["--as", "user", "launch", "1"]),
        "宿主不支持指定模型",
    );
    failure(
        &mut p.scoped(
            "a",
            &["--as", "user", "launch", "1", "codex", "--profile", "local"],
        ),
        "运行配置与宿主不匹配",
    );
}
