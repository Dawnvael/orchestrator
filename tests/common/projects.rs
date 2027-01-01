use super::Core;
use super::{Project, failure, mcp::Client, output};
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
    let selection = json!({"target":1,"id":"basic/fix","reason":"test","operation_id":"pick"});
    let original = client.call("use_playbook", selection.clone());
    fs::remove_file(p.path().join(file)).unwrap();
    assert_eq!(client.call("use_playbook", selection), original);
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
fn write_playbook_creates_project_overrides_and_preserves_selected_snapshots() {
    let p = Project::new();
    p.shared_pack();
    p.in_dir("app", &["--as", "user", "new", "A", "fix", "proof"]);
    let mut client = Client::start(p.scoped("app", &["--as", "A", "mcp"]));
    client.call("claim_goal", json!({"target":1,"session":"main"}));
    let session = client.call("get_session", json!({}));
    assert_eq!(session["capabilities"]["write_playbook"], true);
    assert_eq!(session["capabilities"]["manage_pack"], false);
    let first = "# 修复\n\n## 复现\n请[开发者](../roles/dev.md)复现。";
    let request = json!({"id":"basic/fix","content":first,"operation_id":"create-fix"});
    let created = client.call("write_playbook", request.clone());
    assert_eq!(
        created,
        json!({
            "id":"basic/fix","source":"project","action":"created","title":"修复","sections":["复现"]
        })
    );
    let read = json!({"kind":"playbook","id":"basic/fix"});
    assert_eq!(client.text("read_resource", read.clone()), first);
    let select = json!({"target":1,"id":"basic/fix","reason":"test"});
    client.call("use_playbook", select.clone());
    let next = "# 修复\n\n## 回归\n验证原始场景。";
    let updated = client.call("write_playbook", json!({"id":"basic/fix","content":next}));
    assert_eq!(updated["action"], "updated");
    assert_eq!(client.call("write_playbook", request), created);
    client.denied(
        "write_playbook",
        json!({"id":"basic/fix","content":next,"operation_id":"create-fix"}),
    );
    assert_eq!(client.text("read_resource", read), next);
    assert_eq!(
        client.text(
            "read_resource",
            json!({"kind":"playbook","id":"user:basic/fix"})
        ),
        "Shared method"
    );
    let target = json!({"target":1});
    assert_eq!(
        client.call("get_goal_resources", target.clone())["playbook"]["content"],
        first
    );
    client.call("use_playbook", select);
    assert_eq!(
        client.call("get_goal_resources", target)["playbook"]["content"],
        next
    );
    let new_method = json!({"id":"custom/check","content":"# 检查\n\n## 测试\n执行测试。"});
    client.call("write_playbook", new_method);
    let list = client.call("list_resources", json!({"kind":"playbook"}));
    assert!(
        list["resources"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["id"] == "custom/check")
    );
    assert!(
        client
            .text(
                "read_resource",
                json!({"kind":"playbook","id":"custom/check","section":"测试"})
            )
            .contains("执行测试")
    );
}

#[test]
fn write_playbook_validates_scope_content_and_destinations_before_writing() {
    let p = Project::new();
    p.shared_pack();
    let mut client = Client::start(p.scoped("app", &["mcp", "--interactive"]));
    let write = json!({"id":"basic/fix","content":"# 新方法"});
    client.denied("write_playbook", write.clone());
    client.call("register_project", json!({}));
    for id in ["user:basic/fix", "../fix", "basic/../fix", "basic/fix.md"] {
        client.denied("write_playbook", json!({"id":id,"content":"Test"}));
    }
    for content in [
        "  ",
        "---\ndescription: [\n---\n# broken",
        "[missing](absent.md)",
    ] {
        client.denied(
            "write_playbook",
            json!({"id":"basic/fix","content":content}),
        );
    }
    let directory = p.path().join("app/.orchestrator/packs/basic");
    assert!(!directory.exists());
    p.put(
        "app/.orchestrator/packs/basic/roles/dev.md",
        "Unregistered role",
    );
    client.denied("write_playbook", write.clone());
    assert!(!directory.join("pack.toml").exists());
    p.put(
        "app/.orchestrator/packs/basic/pack.toml",
        "[pack]\nname='basic'\nversion='1'\nschema=1",
    );
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(
            p.path().join("user/packs/basic/playbooks"),
            directory.join("playbooks"),
        )
        .unwrap();
        client.denied("write_playbook", write.clone());
        fs::remove_file(directory.join("playbooks")).unwrap();
    }
    p.put(
        "app/.orchestrator/project.toml",
        "[lints]\nenabled=['basic/protect']",
    );
    p.put(
        "app/.orchestrator/packs/basic/lints/protect.toml",
        "description='protect'\ndeny_write=['.orchestrator/packs']",
    );
    client.denied("write_playbook", write);
    assert!(!directory.join("playbooks/fix.md").exists());
    let shared = p.path().join("app/shared");
    client.call("manage_pack", json!({"action":"init","path":shared}));
    p.put("app/shared/playbooks/check.md", "Shared");
    for user in [true, false] {
        client.call(
            "manage_pack",
            json!({"action":"add","path":shared,"user":user}),
        );
    }
    client.denied(
        "write_playbook",
        json!({"id":"shared/check","content":"Modified"}),
    );
    assert_eq!(
        fs::read_to_string(shared.join("playbooks/check.md")).unwrap(),
        "Shared"
    );
    assert_eq!(
        fs::read_to_string(p.path().join("user/packs/basic/playbooks/fix.md")).unwrap(),
        "Shared method"
    );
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
fn migration_preserves_edited_entries_and_accepts_older_codex_environment() {
    let p = Project::new();
    output(&mut p.global_entry(&["install", "--host", "codex", "--without-basic"]));
    output(&mut p.global_entry(&["init", "--host", "codex"]));
    let db = p
        .path()
        .join("user/orchestrator.sqlite3")
        .canonicalize()
        .unwrap();
    let entry = json!({"command":env!("CARGO_BIN_EXE_orch"), "args":["--db",db,"--project","1","mcp"],
        "env_vars":["ORCH_TICKET","ORCH_ACTOR","ORCH_TARGET","HC_TERMINAL_ID","HC_SOCKET","HC_SESSION","ORCH_PROJECT_ID","ORCH_DB"]});
    let generated = format!(
        "# original\n\n[mcp_servers.orch]\n{}",
        toml::to_string(&entry).unwrap()
    );
    let edited = generated.replace("HC_SOCKET", "CUSTOM");
    let path = "app/.codex/config.toml";
    let migrate = ["init", "--host", "codex", "--migrate-mcp"];
    p.put(path, &edited);
    failure(&mut p.global_entry(&migrate), "已有其他");
    assert_eq!(fs::read_to_string(p.path().join(path)).unwrap(), edited);
    p.put(path, &generated);
    output(&mut p.global_entry(&migrate));
    assert_eq!(
        fs::read_to_string(p.path().join(path)).unwrap(),
        "# original\n"
    );
}

#[test]
fn database_arguments_cannot_create_or_select_another_store() {
    let p = Project::new();
    let old = ".orchestrator/work.sqlite3";
    failure(&mut p.scoped("a", &["--db", old, "init"]), "当前用户工作库");
    failure(
        p.scoped("a", &["project", "list"]).env("ORCH_DB", old),
        "当前用户工作库",
    );
    assert!(!p.path().join("a/.orchestrator").exists());
    p.in_dir("a", &["init"]);
    let other = p.database();
    failure(
        p.scoped("a", &["tree"]).env("ORCH_DB", other),
        "当前用户工作库",
    );
    let user = p.path().join("user/orchestrator.sqlite3");
    p.in_dir("a", &["--db", user.to_str().unwrap(), "tree"]);
}

#[test]
fn import_replays_legacy_events_and_explicit_migration_removes_owned_entries() {
    let p = Project::new();
    let old = ".orchestrator/work.sqlite3";
    let root = p.path().join("a");
    fs::create_dir_all(root.join(".orchestrator")).unwrap();
    let legacy = root.join(old);
    let db = rusqlite::Connection::open(&legacy).unwrap();
    db.execute_batch(r#"
        PRAGMA journal_mode=WAL;
        CREATE TABLE project_hosts(host TEXT PRIMARY KEY, root TEXT);
        CREATE TABLE events(id INTEGER PRIMARY KEY, actor TEXT, action TEXT, target INTEGER, body TEXT);
        INSERT INTO events VALUES(1,'user','new',1,'{"owner":"A","title":"legacy","check":"proof"}');
    "#).unwrap();
    for host in ["codex", "claude"] {
        db.execute(
            "INSERT INTO project_hosts VALUES(?,?)",
            (host, root.to_str()),
        )
        .unwrap();
    }
    drop(db);
    let before = fs::read(&legacy).unwrap();
    let entry = json!({"command":env!("CARGO_BIN_EXE_orch"),"args":["--db",legacy,"mcp"]});
    let mut codex = entry.clone();
    codex["env_vars"] = json!([
        "ORCH_TICKET",
        "ORCH_ACTOR",
        "ORCH_TARGET",
        "HC_TERMINAL_ID",
        "HC_SOCKET",
        "ORCH_HC",
        "HC_SESSION"
    ]);
    let original = format!(
        "# custom\n\n[mcp_servers.orch]\n{}",
        toml::to_string(&codex).unwrap()
    );
    p.put("a/.codex/config.toml", &original);
    p.put(
        "a/.mcp.json",
        &json!({"mcpServers":{"orch":entry}}).to_string(),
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
    assert_eq!(
        fs::read_to_string(root.join(".codex/config.toml")).unwrap(),
        original
    );
    assert!(
        !fs::read_to_string(root.join(".mcp.json"))
            .unwrap()
            .contains("--project")
    );
    output(&mut p.global_entry(&["install", "--host", "codex,claude", "--without-basic"]));
    output(
        p.global_entry(&["init", "--host", "codex,claude", "--migrate-mcp"])
            .current_dir(p.path().join("a")),
    );
    assert_eq!(
        fs::read_to_string(p.path().join("a/.codex/config.toml")).unwrap(),
        "# custom\n"
    );
    let migrated: Value =
        serde_json::from_slice(&fs::read(p.path().join("a/.mcp.json")).unwrap()).unwrap();
    assert!(migrated["mcpServers"].get("orch").is_none());
    assert!(p.in_dir("a", &["show", "1"]).contains("legacy"));
    p.in_dir("a", &["--as", "user", "new", "A", "fresh", "proof"]);
    assert!(p.in_dir("a", &["show", "2"]).contains("fresh"));
    failure(&mut p.scoped("a", &["--db", old, "tree"]), "当前用户工作库");
    assert_eq!(fs::read(&legacy).unwrap(), before);
    assert_eq!(fs::read_dir(root.join(".orchestrator")).unwrap().count(), 1);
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
#[cfg(unix)]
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

impl Project {
    fn global_entry(&self, args: &[&str]) -> Command {
        let mut cmd = self.scoped("app", args);
        cmd.env("HOME", self.path().join("fake-user"))
            .env("USERPROFILE", self.path().join("fake-user"))
            .env_remove("CODEX_HOME")
            .env_remove("CLAUDE_CONFIG_DIR");
        cmd
    }
}

#[test]
fn global_entries_are_independent_of_user_owned_pack() {
    let p = Project::new();
    let install = ["install", "--host", "codex,claude"];
    let guide = "fake-user/.codex/AGENTS.md";
    p.put(guide, "Original rules\n");
    output(&mut p.global_entry(&["install", "--host", "codex", "--dry-run"]));
    assert!(!p.path().join("user").exists());
    output(&mut p.global_entry(&install));
    output(&mut p.global_entry(&["doctor", "--host", "codex,claude"]));
    for file in [guide, "fake-user/.claude/CLAUDE.md"] {
        let content = fs::read_to_string(p.path().join(file)).unwrap();
        assert!(content.contains(include_str!("../../skills/guide.md")));
    }
    for host in [".agents", ".claude"] {
        for skill in ["orchestrator", "orchestrator-pack"] {
            let root = p
                .path()
                .join("fake-user")
                .join(host)
                .join("skills")
                .join(skill);
            assert!(root.read_link().is_ok() && root.join("SKILL.md").is_file());
            if skill == "orchestrator" {
                assert!(root.join("references/exceptions.md").is_file());
                for path in ["SKILL.md", "references/commands.md"] {
                    let content = fs::read_to_string(root.join(path)).unwrap();
                    assert!(content.contains("launch_agent") && content.contains("herdr-core"));
                }
            }
        }
    }
    let basic = p.path().join("user/packs/basic");
    p.in_dir(
        "app",
        &["pack", "validate", "--user", basic.to_str().unwrap()],
    );
    let ctx: Value = serde_json::from_str(&p.in_dir("app", &["context"])).unwrap();
    assert_eq!(ctx["policies"].as_array().unwrap().len(), 5);
    assert!(p.in_dir("app", &["project", "list"]).trim().is_empty());
    p.put("user/packs/basic/policies/decision.md", "My own choices");
    output(&mut p.global_entry(&install));
    assert!(p.in_dir("app", &["context"]).contains("My own choices"));
    p.put(
        "user/config.toml",
        "[policies]\ndisabled=['basic/decision']",
    );
    assert!(!p.in_dir("app", &["context"]).contains("My own choices"));
    p.put("user/config.toml", "");
    let text = fs::read_to_string(p.path().join(guide)).unwrap();
    assert_eq!(text.matches("orchestrator:begin").count(), 1);
    p.in_dir("app", &["project", "add", "."]);
    assert!(p.in_dir("app", &["context"]).contains("My own choices"));
    p.put(
        "app/.orchestrator/project.toml",
        "[policies]\ndisabled=['basic/decision']",
    );
    assert!(!p.in_dir("app", &["context"]).contains("My own choices"));
    p.put(
        "app/.orchestrator/project.toml",
        "[packs]\ndisabled=['basic']",
    );
    assert!(!p.in_dir("app", &["context"]).contains("basic/"));
    let link = p.path().join("fake-user/.agents/skills/orchestrator");
    #[cfg(unix)]
    fs::remove_file(&link).unwrap();
    #[cfg(windows)]
    fs::remove_dir(&link).unwrap();
    failure(
        &mut p.global_entry(&["doctor", "--host", "codex"]),
        "需要更新",
    );
    output(&mut p.global_entry(&["install", "--host", "codex", "--repair"]));
    assert!(link.read_link().is_ok());
    output(&mut p.global_entry(&["uninstall", "--host", "codex"]));
    assert!(link.symlink_metadata().is_err());
    assert_eq!(
        fs::read_to_string(p.path().join(guide)).unwrap(),
        "Original rules\n"
    );
    assert!(
        p.in_dir("elsewhere", &["context"])
            .contains("My own choices")
    );
    fs::remove_dir_all(&basic).unwrap();
    output(&mut p.global_entry(&install));
    assert!(!basic.exists());
}

#[test]
fn install_rolls_back_on_collision_and_works_without_pack() {
    let p = Project::new();
    let collision = p.path().join("fake-user/.agents/skills/orchestrator-pack");
    fs::create_dir_all(&collision).unwrap();
    let args = ["install", "--host", "codex,claude", "--without-basic"];
    failure(&mut p.global_entry(&args), "同名冲突");
    assert!(!p.path().join("fake-user/.claude/CLAUDE.md").exists());
    assert!(
        !p.path()
            .join("fake-user/.agents/skills/orchestrator")
            .is_symlink()
    );
    fs::remove_dir(collision).unwrap();
    output(&mut p.global_entry(&args));
    output(&mut p.global_entry(&["install", "--host", "codex"]));
    assert!(!p.path().join("user/packs/basic").exists());
    p.in_dir("app", &["--as", "user", "new", "A", "work", "check"]);
    p.in_dir("app", &["--as", "A", "claim", "1", "test"]);
    failure(
        p.global_entry(&args).env("ORCH_TICKET", "managed"),
        "需要用户身份",
    );
}

#[test]
fn concurrent_replacements_affect_only_the_selected_project() {
    let p = Project::new();
    for project in ["first", "second"] {
        p.in_dir(project, &["--as", "user", "new", "A", "root", "proof"]);
    }
    p.in_dir("first", &["--as", "user", "pause", "1"]);
    assert!(!p.in_dir("second", &["tree"]).contains("已暂停"));
    let replace = [
        "--as", "user", "replace", "1", "B", "revised", "check", "scope",
    ];
    let mut a = p.scoped("first", &replace);
    let mut b = p.scoped("first", &replace);
    std::thread::scope(|scope| {
        let job = scope.spawn(|| a.output().unwrap());
        let other = b.output().unwrap();
        assert_ne!(job.join().unwrap().status.success(), other.status.success());
    });
    let tree = p.in_dir("first", &["tree"]);
    assert!(
        tree.contains("承接 G1") && tree.contains("已由 G2 替代") && !tree.contains("G3"),
        "{tree}"
    );
    assert!(!p.in_dir("second", &["tree"]).contains("G2"));
}

#[test]
#[ignore = "requires hc"]
fn dispatcher_drains_two_projects_with_overlapping_goal_numbers() {
    let Core(ref p) = Core(Project::new());
    for dir in ["first project", "第二个项目"] {
        for id in 1..=4 {
            p.in_dir(dir, &["--as", "user", "new", "A", dir, "proof"]);
            p.in_dir(dir, &["--as", "user", "launch", &id.to_string(), "console"]);
            // The worker runs its own startup kick before printing this prompt.
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(6);
            while !p
                .in_dir(dir, &["read", &id.to_string()])
                .contains(&format!("G{id} >"))
            {
                assert!(
                    std::time::Instant::now() < deadline,
                    "worker G{id} unavailable"
                );
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
    }
    let db = rusqlite::Connection::open(p.path().join("user/orchestrator.sqlite3")).unwrap();
    let pending = || {
        db.query_row(
            "SELECT count(*) FROM scoped_deliveries WHERE delivered=0",
            [],
            |row| row.get::<_, usize>(0),
        )
        .unwrap()
    };
    // Simulate durable messages left by a previous dispatcher. One wakeup
    // from the first project must drain both scopes, including their G1s.
    db.execute(
        "INSERT INTO scoped_deliveries(project_id,id,target,message)
        SELECT project_id,target,target,'pending' FROM scoped_goal_view_v1",
        [],
    )
    .unwrap();
    assert_eq!(pending(), 8);
    let mut wake = p.scoped("first project", &["deliver", "1"]);
    #[cfg(unix)]
    {
        p.script(
            "monitor",
            r#"echo "$$" >> "$XDG_STATE_HOME/proxies"
exec hc "$@""#,
        );
        wake.env("ORCH_HC", p.path().join("monitor"));
    }
    output(&mut wake);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(12);
    while pending() > 0 {
        assert!(
            std::time::Instant::now() < deadline,
            "remaining: {}",
            pending()
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    #[cfg(unix)]
    {
        let count = fs::read_to_string(p.path().join("proxies"))
            .unwrap()
            .lines()
            .count();
        assert!(
            (2..=5).contains(&count),
            "created {count} proxies for eight terminals"
        );
    }
}

#[test]
fn global_mcp_first_goal_review_and_restart() {
    let p = Project::new();
    p.shared_pack();
    let mut session = Client::start(p.scoped("app", &["mcp", "--interactive"]));
    let info = session.call("get_session", json!({}));
    assert_eq!(info["mode"], "interactive");
    assert_eq!(info["project"]["registered"], false);
    assert_eq!(session.call("get_tree", json!({}))["goals"], json!([]));
    assert_eq!(
        session.call("list_packs", json!({}))["packs"][0]["scope"],
        "user"
    );
    session.denied(
        "create_goal",
        json!({"owner":"user","title":"bad","check":"proof"}),
    );
    assert_eq!(
        session.call("list_projects", json!({}))["projects"],
        json!([])
    );
    let goal = session.call(
        "create_goal",
        json!({"owner":"A","title":"root","check":"proof"}),
    );
    assert_eq!(goal["target"], 1);
    assert!(goal["context"].is_object());
    assert_eq!(session.call("get_session", json!({}))["project"]["id"], 1);
    session.denied("register_project", json!({"root":p.path()}));
    session.denied("update_plan", json!({"target":1,"text":"not claimed"}));
    session.call("claim_goal", json!({"target":1,"session":"interactive"}));
    let info = session.call("get_session", json!({}));
    assert_eq!(info["actor"], "A");
    assert_eq!(info["target"], 1);
    session.call("update_plan", json!({"text":"fix"}));
    let feedback = session.call("feedback", json!({"target":1,"text":"include recovery"}));
    session.call("reply", json!({"feedback":feedback["event"],"text":"done"}));
    session.call("pause_goal", json!({"target":1}));
    session.denied("submit", json!({"result":"done","evidence":"proof"}));
    session.call("continue_goal", json!({"target":1}));
    let request = session.call("submit", json!({"result":"done","evidence":"proof"}));
    drop(session);
    let mut client = Client::start(p.scoped("app/nested", &["mcp", "--interactive"]));
    assert_eq!(client.call("get_session", json!({}))["project"]["id"], 1);
    client.call(
        "accept",
        json!({"target":1,"request":request["event"],"reason":"confirmed"}),
    );
    assert_eq!(
        client.call("get_goal", json!({"target":1}))["status"],
        "完成"
    );
    assert!(!p.path().join("app/.mcp.json").exists());
    assert!(!p.path().join("app/.codex/config.toml").exists());
}

#[test]
fn migrate_user_stdio_receipts_to_shared_http() {
    let p = Project::new();
    let mut old = json!({
        "command": env!("CARGO_BIN_EXE_orch"),
        "args": ["mcp","--interactive"],
        "env_vars": ["ORCH_TICKET","ORCH_ACTOR","ORCH_TARGET","HC_TERMINAL_ID","HC_SOCKET",
                     "ORCH_HC","HC_SESSION","ORCH_MANAGED","ORCH_HOME","ORCH_PROJECT_ID","ORCH_DB","ORCH_RUN"]
    });
    let codex = "fake-user/.codex/config.toml";
    let claude = "fake-user/.claude.json";
    p.put(
        codex,
        &format!(
            "# original\n\n[mcp_servers.orch]\n{}",
            toml::to_string(&old).unwrap()
        ),
    );
    p.put("user/.codex-mcp.json", &old.to_string());
    old.as_object_mut().unwrap().remove("env_vars");
    old["type"] = "stdio".into();
    p.put(
        claude,
        &json!({"setting":true,"mcpServers":{"orch":old}}).to_string(),
    );
    p.put("user/.claude-mcp.json", &old.to_string());
    output(&mut p.global_entry(&["install", "--host", "codex,claude"]));
    let text = fs::read_to_string(p.path().join(codex)).unwrap();
    assert!(text.starts_with("# original") && text.contains("http_headers_helper"));
    assert!(!text.contains("--interactive"));
    let config: Value = serde_json::from_slice(&fs::read(p.path().join(claude)).unwrap()).unwrap();
    assert_eq!(config["setting"], true);
    assert_eq!(config["mcpServers"]["orch"]["type"], "http");
    assert!(config["mcpServers"]["orch"]["headersHelper"].is_string());
}

#[test]
fn user_mcp_install_repair_conflicts_and_migration() {
    let p = Project::new();
    let codex = "fake-user/.codex/config.toml";
    let claude = "fake-user/.claude.json";
    p.put(codex, "# retained\nmodel = 'custom'\n");
    p.put(
        claude,
        r#"{"setting":"keep","mcpServers":{"other":{"command":"custom"}}}"#,
    );
    let install = ["install", "--host", "codex,claude"];
    output(&mut p.global_entry(&install));
    let read = |path: &str| fs::read_to_string(p.path().join(path)).unwrap();
    let config = read(codex).parse::<toml::Table>().unwrap();
    assert_eq!(
        config["mcp_servers"]["orch"]["url"].as_str(),
        Some("http://127.0.0.1:18765/mcp")
    );
    let c: Value = serde_json::from_str(&read(claude)).unwrap();
    assert_eq!(c["mcpServers"]["orch"]["url"], "http://127.0.0.1:18765/mcp");
    assert_eq!(c["setting"], "keep");
    // If Codex is installed, exercise its own parser against the temporary registration.
    let codex_cli = std::process::Command::new("codex")
        .current_dir(p.path().join("app"))
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("CODEX_HOME", p.path().join("fake-user/.codex"))
        .env("TMPDIR", p.path())
        .args(["mcp", "get", "orch", "--json"])
        .output();
    if let Ok(result) = codex_cli {
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let registered: Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(registered["transport"]["type"], "streamable_http");
    }
    let before = read(claude);
    output(&mut p.global_entry(&install));
    assert_eq!(before, read(claude));
    p.put(codex, "# retained\nmodel = 'custom'\n");
    failure(
        &mut p.global_entry(&["doctor", "--host", "codex"]),
        "需要更新",
    );
    output(&mut p.global_entry(&["install", "--repair", "--host", "codex"]));
    output(&mut p.global_entry(&["init", "--host", "codex,claude"]));
    assert!(!p.path().join("app/.mcp.json").exists());
    let project = p.path().join("app/.mcp.json");
    let db = p
        .path()
        .join("user/orchestrator.sqlite3")
        .canonicalize()
        .unwrap();
    let old =
        json!({"command":env!("CARGO_BIN_EXE_orch"),"args":["--db",db,"--project","1","mcp"]});
    p.put(
        "app/.mcp.json",
        &json!({"mcpServers":{"orch":old,"custom":{"command":"test"}}}).to_string(),
    );
    output(&mut p.global_entry(&["init", "--host", "claude", "--migrate-mcp"]));
    let updated: Value = serde_json::from_slice(&fs::read(project).unwrap()).unwrap();
    assert_eq!(updated["mcpServers"], json!({"custom":{"command":"test"}}));
    p.put(claude, r#"{"mcpServers":{"orch":{"command":"custom"}}}"#);
    failure(&mut p.global_entry(&install), "已有其他");
    output(&mut p.global_entry(&["uninstall", "--host", "codex,claude"]));
    assert_eq!(read(codex), "# retained\nmodel = 'custom'\n");
    assert_eq!(
        read(claude),
        r#"{"mcpServers":{"orch":{"command":"custom"}}}"#
    );
}

#[test]
fn unbound_reader_and_managed_credentials_fail_closed() {
    let p = Project::new();
    let mut client = Client::start(p.scoped("app", &["mcp"]));
    assert_eq!(client.call("get_session", json!({}))["mode"], "read_only");
    let tools = client.request("tools/list", json!({}));
    assert!(
        tools["tools"]
            .as_array()
            .unwrap()
            .iter()
            .all(|tool| tool["annotations"]["readOnlyHint"] == true)
    );
    failure(&mut p.scoped("app", &["mcp", "--managed"]), "缺少凭据");
    failure(
        p.scoped("app", &["mcp", "--interactive"])
            .env("ORCH_MANAGED", "1"),
        "缺少凭据",
    );
    assert!(p.in_dir("app", &["project", "list"]).is_empty());
}

#[test]
fn interactive_pack_maintenance_shares_cli_fingerprints() {
    let p = Project::new();
    let mut session = Client::start(p.scoped("app", &["mcp", "--interactive"]));
    session.call("register_project", json!({}));
    let path = p.path().join("methods");
    session.call("manage_pack", json!({"action":"init","path":path}));
    p.put("methods/playbooks/fix.md", "# first");
    session.call("validate_pack", json!({"path":path}));
    session.call("manage_pack", json!({"action":"add","path":path}));
    assert_eq!(
        session.call("get_pack", json!({"name":"methods"}))["packs"][0]["name"],
        "methods"
    );
    assert_eq!(
        session.call(
            "explain_resource",
            json!({"kind":"playbook","id":"methods/fix"})
        )["source"],
        "project"
    );
    let user_path = p.path().join("shared");
    session.call(
        "manage_pack",
        json!({"action":"init","path":user_path,"user":true}),
    );
    p.put("shared/playbooks/other.md", "# global");
    session.call(
        "manage_pack",
        json!({"action":"add","path":user_path,"user":true}),
    );
    let visible = session.call("list_resources", json!({"kind":"playbook"}));
    let resources = visible["resources"].as_array().unwrap();
    assert_eq!(resources.len(), 2);
    assert_eq!(resources[0]["id"], "methods/fix");
    assert_eq!(resources[0]["source"], "project");
    assert_eq!(resources[1]["id"], "shared/other");
    assert_eq!(resources[1]["source"], "user");
    p.put("methods/playbooks/fix.md", "# next");
    assert_eq!(
        session.call("diff_pack", json!({"name":"methods"}))["changed"],
        true
    );
    session.call("refresh_pack", json!({"name":"methods"}));
    session.call("sync_skills", json!({}));
    assert!(
        p.in_dir("app", &["pack", "diff", "methods"])
            .contains("无变化")
    );
}

#[test]
fn first_cli_write_rolls_back_on_invalid_project_config() {
    let p = Project::new();
    p.put("app/.orchestrator/project.toml", "broken = [");
    let create = ["--as", "user", "new", "A", "root", "proof"];
    assert!(!p.scoped("app", &create).output().unwrap().status.success());
    assert!(p.in_dir("", &["project", "list"]).is_empty());
    p.put("app/.orchestrator/project.toml", "[defaults]");
    assert!(p.in_dir("app", &create).contains("G1"));
}

#[test]
fn optional_strategy_respects_project_opt_out_and_pins_absence() {
    let p = Project::new();
    p.shared_pack();
    p.put(
        "user/packs/basic/strategies/balanced.md",
        "Consider parallel work",
    );
    p.in_dir("app", &["project", "add", "."]);
    let mut owner = Client::start(p.scoped("app", &["mcp", "--interactive"]));
    let context = owner.call("get_context", json!({}));
    assert_eq!(context.get("strategy"), Some(&Value::Null));
    assert!(context.get("strategy_warning").is_none());
    p.put("user/config.toml", "[strategy]\ndefault='basic/balanced'");
    p.put(
        "app/.orchestrator/project.toml",
        "[strategy]\nenabled=false",
    );
    let created = owner.call(
        "create_goal",
        json!({
            "owner":"A","title":"root","check":"proof","claim":{"session":"main"}
        }),
    );
    assert_eq!(created.get("strategy"), Some(&Value::Null));
    assert!(created.get("strategy_warning").is_none());
    p.put("app/.orchestrator/project.toml", "");
    assert_eq!(
        owner.call("get_context", json!({}))["strategy"]["source"],
        "user"
    );
    assert_eq!(
        owner.call("open_goal", json!({"target":1}))["resources"].get("strategy"),
        Some(&Value::Null)
    );
    owner.call(
        "use_strategy",
        json!({"id":"basic/balanced","reason":"review"}),
    );
    owner.denied(
        "use_strategy",
        json!({"id":"basic/missing","reason":"missing"}),
    );
    owner.denied(
        "use_strategy",
        json!({"action":"clear","id":"basic/balanced","reason":"ambiguous"}),
    );
    owner.denied("use_strategy", json!({"reason":"missing id"}));
    owner.denied("use_strategy", json!({"action":"clear","reason":" "}));
    assert_eq!(
        owner.call("get_goal", json!({}))["strategy"],
        "basic/balanced"
    );

    let clear = json!({"action":"clear","reason":"work independently","operation_id":"clear"});
    let receipt = owner.call("use_strategy", clear.clone());
    assert_eq!(receipt.get("strategy"), Some(&Value::Null));
    assert_eq!(
        owner.call("get_goal_resources", json!({})).get("strategy"),
        Some(&Value::Null)
    );
    owner.call(
        "delegate",
        json!({"owner":"B","title":"child","why":"independent","check":"proof"}),
    );
    owner.call(
        "use_strategy",
        json!({"action":"set","id":"basic/balanced","reason":"review again"}),
    );
    assert_eq!(owner.call("use_strategy", clear), receipt);
    assert_eq!(
        owner.call("get_goal", json!({}))["strategy"],
        "basic/balanced"
    );
    let mut child = Client::start(p.scoped("app", &["--as", "B", "mcp"]));
    let claim = child.call("claim_goal", json!({"target":2,"session":"worker"}));
    assert_eq!(claim.get("strategy"), Some(&Value::Null));
    child.denied(
        "use_strategy",
        json!({"target":1,"action":"clear","reason":"forbidden"}),
    );
}

#[test]
fn broken_default_warns_on_creation_but_required_rules_still_fail() {
    let p = Project::new();
    p.shared_pack();
    p.put("user/config.toml", "[strategy]\ndefault='basic/review'");
    let mut owner = Client::start(p.scoped("app", &["mcp", "--interactive"]));
    let context = owner.call("get_context", json!({}));
    assert_eq!(context.get("strategy"), Some(&Value::Null));
    assert!(
        context["strategy_warning"]
            .as_str()
            .unwrap()
            .contains("basic/review")
    );
    p.put("user/packs/basic/strategies/review.md", "# Empty");
    let args = json!({"owner":"A","title":"root","check":"proof","operation_id":"start","claim":{"session":"main"}});
    let created = owner.call("create_goal", args.clone());
    assert_eq!(created.get("strategy"), Some(&Value::Null));
    assert!(
        created["strategy_warning"]
            .as_str()
            .unwrap()
            .contains("规则正文为空")
    );
    owner.denied(
        "use_strategy",
        json!({"id":"basic/review","reason":"invalid"}),
    );
    p.put(
        "user/packs/basic/strategies/review.md",
        "Review independently",
    );
    assert_eq!(owner.call("create_goal", args), created);
    assert_eq!(
        owner.call("get_context", json!({}))["strategy"]["reference"],
        "basic/review"
    );
    assert_eq!(
        owner.call("get_goal_resources", json!({})).get("strategy"),
        Some(&Value::Null)
    );
    for kind in ["policies", "lints"] {
        p.put(
            "app/.orchestrator/project.toml",
            &format!("[{kind}]\nenabled=['basic/missing']"),
        );
        owner.denied("get_context", json!({}));
        owner.denied(
            "create_goal",
            json!({"owner":"A","title":"blocked","check":"proof"}),
        );
    }
}

#[test]
fn strategy_defaults_switching_and_delegation_pin_the_original_content() {
    let p = Project::new();
    p.shared_pack();
    p.put(
        "user/packs/basic/strategies/fast.md",
        "# Fast\n## Parallel\nSplit work",
    );
    p.put(
        "user/packs/basic/strategies/careful.md",
        "# Careful\nReview independently",
    );
    p.put("user/config.toml", "[strategy]\ndefault='basic/fast'");
    p.put(
        "app/.orchestrator/project.toml",
        "[strategy]\ndefault='basic/careful'",
    );
    let mut owner = Client::start(p.scoped("app", &["mcp", "--interactive"]));
    let created = owner.call(
        "start_goal",
        json!({
            "goal":{"owner":"A","title":"root","check":"proof"}, "session":"main"
        }),
    );
    assert_eq!(created["strategy"]["reference"], "basic/careful");
    assert_eq!(
        owner.call("list_resources", json!({"kind":"strategy"}))["resources"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert!(
        owner
            .text(
                "read_resource",
                json!({"kind":"strategy","id":"basic/fast","section":"Parallel"})
            )
            .contains("Split work")
    );
    let selection = json!({"id":"basic/fast","reason":"parallel modules","operation_id":"choose"});
    let receipt = owner.call("use_strategy", selection.clone());
    owner.call(
        "delegate",
        json!({"owner":"B","title":"child","why":"independent","check":"proof"}),
    );
    p.put("user/packs/basic/strategies/fast.md", "Different strategy");
    p.put("app/.orchestrator/project.toml", "");
    assert_eq!(owner.call("use_strategy", selection), receipt);
    let pinned = owner.call("get_goal_resources", json!({}));
    assert_eq!(pinned["strategy"]["reason"], "parallel modules");
    assert_eq!(
        pinned["strategy"]["content"],
        "# Fast\n## Parallel\nSplit work"
    );
    owner.call(
        "use_strategy",
        json!({"id":"basic/careful","reason":"review"}),
    );
    let mut worker = Client::start(p.scoped("app", &["--as", "B", "mcp"]));
    let claim = worker.call("claim_goal", json!({"target":2,"session":"child"}));
    assert_eq!(claim["strategy"]["version"], pinned["strategy"]["version"]);
    assert_eq!(
        worker.call("get_context", json!({}))["strategy"]["content"],
        "Different strategy"
    );
    let detail = worker.call("get_goal", json!({"target":2,"include":["resources"]}));
    assert_eq!(detail["resources"]["strategy"], claim["strategy"]);
    assert_eq!(detail["strategy"], "basic/fast");
    worker.denied(
        "use_strategy",
        json!({"target":1,"id":"basic/fast","reason":"forbidden"}),
    );
    let root = owner.call("get_goal", json!({}));
    assert_eq!(root["strategy"], "basic/careful");
    assert_eq!(root["strategy_reason"], "review");
}

#[test]
fn interactive_owner_delegates_and_only_reviews_direct_reports() {
    let p = Project::new();
    let mut owner = Client::start(p.scoped("app", &["mcp", "--interactive"]));
    let start = json!({"goal":{"owner":"A","title":"root","check":"proof"},"session":"main"});
    owner.denied("start_goal",json!({"goal":{"owner":"A","title":"root","check":"proof"},"session":"main","role":"missing/role"}));
    assert_eq!(owner.call("get_tree", json!({}))["goals"], json!([]));
    assert_eq!(
        owner.call("list_projects", json!({}))["projects"],
        json!([])
    );
    assert_eq!(
        owner.call("get_session", json!({}))["project"]["registered"],
        false
    );
    let receipt = owner.call("start_goal", start);
    assert_eq!(receipt["target"], 1);
    assert_eq!(receipt["claimed"], true);
    owner.call(
        "delegate",
        json!({"owner":"B","title":"child","why":"independent","check":"evidence"}),
    );
    owner.denied("claim_goal", json!({"target":2,"session":"wrong"}));
    let mut worker = Client::start(p.scoped("app", &["--as", "B", "mcp"]));
    worker.call("claim_goal", json!({"target":2,"session":"independent"}));
    let review = worker.call(
        "submit",
        json!({"target":2,"result":"done","evidence":"ok"}),
    );
    owner.call(
        "accept",
        json!({"target":2,"request":review["event"],"reason":"checked"}),
    );
    let request = owner.call("submit", json!({"result":"all done","evidence":"ok"}));
    owner.call(
        "accept",
        json!({"target":1,"request":request["event"],"reason":"user confirmed"}),
    );
    let db = rusqlite::Connection::open(p.path().join("user/orchestrator.sqlite3")).unwrap();
    let actors = db
        .prepare("SELECT actor FROM scoped_events WHERE action='accept' ORDER BY id")
        .unwrap()
        .query_map([], |r| r.get::<_, String>(0))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(actors, ["A", "user"]);
}

#[test]
fn external_service_choice_survives_repair_and_partial_uninstall() {
    let p = Project::new();
    let install = [
        "install",
        "--host",
        "codex,claude",
        "--without-basic",
        "--service",
        "external",
    ];
    let mut preview = install.to_vec();
    preview.push("--dry-run");
    output(&mut p.global_entry(&preview));
    assert!(!p.path().join("user").exists());
    output(&mut p.global_entry(&install));
    output(&mut p.global_entry(&["install", "--host", "claude", "--repair"]));
    output(&mut p.global_entry(&["uninstall", "--host", "codex"]));
    let status = output(&mut p.global_entry(&["serve", "status"]));
    assert!(status.contains("外部托管") && status.contains("离线"));
    for args in [
        &["serve", "restart"][..],
        &["serve", "stop"],
        &["headers"],
        &["track", "--no-open"],
    ] {
        failure(&mut p.global_entry(args), "外部服务管理器");
    }
    assert!(!p.path().join("user/http").exists());
    output(&mut p.global_entry(&["uninstall", "--host", "claude"]));
    assert!(output(&mut p.global_entry(&["serve", "status"])).contains("按需启动"));
}

#[test]
fn project_identity_survives_normal_and_extended_paths() {
    let p = Project::new();
    let dir = "含 空格 & Unicode";
    p.in_dir(dir, &["project", "add"]);
    let root = p.path().join(dir);
    let db = rusqlite::Connection::open(p.path().join("user/orchestrator.sqlite3")).unwrap();
    db.execute("UPDATE projects SET root=? WHERE id=1", [root.to_str()])
        .unwrap();
    p.in_dir(dir, &["project", "add", "."]);
    assert_eq!(p.in_dir(dir, &["project", "list"]).lines().count(), 1);
    p.in_dir(dir, &["--as", "user", "new", "A", "test", "proof"]);
    assert!(
        p.in_dir("", &["--project", root.to_str().unwrap(), "show", "1"])
            .contains("test")
    );
}

#[cfg(target_os = "linux")]
#[test]
fn systemd_helper_restart_and_uninstall_use_the_owned_job() {
    let p = Project::new();
    let profile = p.path().join("user profile");
    let home = profile.join(".orchestrator");
    let unit = p
        .path()
        .join("systemd/user/local.orchestrator.serve.service");
    let port = std::net::TcpListener::bind(("127.0.0.1", 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
        .to_string();
    p.script(
        "systemctl",
        r#"
case "$4" in
show|daemon-reload) exit 0 ;;
enable) touch "$HOME/enabled" ;;
disable) rm "$HOME/enabled" ;;
is-enabled) test -e "$HOME/enabled" ;;
start)
  echo started >> "$HOME/starts"
  "$TEST_ORCH" serve --login </dev/null >/dev/null 2>&1 &
  ;;
*) exit 1 ;;
esac"#,
    );
    let run = |args: &[&str]| {
        output(
            p.with_scripts(args)
                .env("HOME", &profile)
                .env("ORCH_HOME", &home)
                .env("TEST_ORCH", env!("CARGO_BIN_EXE_orch"))
                .env("ORCH_PORT", &port)
                .env_remove("DISPLAY")
                .env_remove("WAYLAND_DISPLAY")
                .env_remove("CODEX_HOME"),
        )
    };
    run(&["install", "--host", "codex", "--dry-run"]);
    assert!(!unit.exists());
    run(&["install", "--host", "codex", "--without-basic"]);
    assert!(fs::read_to_string(&unit).unwrap().contains("serve --login"));
    run(&["doctor", "--host", "codex"]);
    run(&["serve", "restart"]);
    run(&["serve", "stop"]);
    run(&["headers"]);
    assert_eq!(
        fs::read_to_string(profile.join("starts"))
            .unwrap()
            .lines()
            .count(),
        3
    );
    run(&["uninstall", "--host", "codex"]);
    assert!(!unit.exists() && !profile.join("enabled").exists());
    assert!(run(&["serve", "status"]).contains("离线"));
}
