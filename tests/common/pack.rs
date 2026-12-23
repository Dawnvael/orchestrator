use super::Project;
use std::fs;

fn project() -> Project {
    let p = Project::new();
    p.run(&["--as", "user", "pack", "init", "local"]);
    fs::write(p.path().join("local/roles/engineer.md"), "role-one").unwrap();
    fs::write(p.path().join("local/playbooks/fix.md"), "method-one").unwrap();
    p.run(&["pack", "validate", "local"]);
    p.run(&["--as", "user", "pack", "add", "--link", "local"]);
    p
}

#[test]
fn live_markdown_and_pinned_history() {
    let p = project();
    let role = p.path().join("local/roles/engineer.md");
    let method = p.path().join("local/playbooks/fix.md");
    fs::write(&role, "role-two").unwrap();
    fs::write(&method, "method-two").unwrap();
    assert_eq!(p.run(&["playbook", "show", "local/fix"]), "method-two");
    assert!(p.run(&["pack", "diff", "local"]).contains("~ playbook/fix"));
    p.fails(&["--as", "A", "pack", "refresh", "local"], "user");
    p.run(&["--as", "user", "new", "A", "first", "check"]);
    p.run(&[
        "--as",
        "A",
        "claim",
        "1",
        "session",
        "--role",
        "local/engineer",
    ]);
    p.run(&["--as", "A", "use", "1", method.to_str().unwrap(), "check"]);
    let old = p.run(&["show", "1"]);
    assert!(old.contains("method-two") && old.contains("role-two"));
    fs::write(&role, "  ").unwrap();
    let refresh = ["--as", "user", "pack", "refresh", "local"];
    p.fails(&refresh, "空文件");
    fs::write(&method, "method-three").unwrap();
    fs::write(&role, "role-three").unwrap();
    p.run(&refresh);
    assert!(p.run(&refresh).contains("无变化"));
    p.run(&["--as", "user", "new", "B", "second", "check"]);
    p.run(&[
        "--as",
        "B",
        "claim",
        "2",
        "other",
        "--role",
        "local/engineer",
    ]);
    let select = ["--as", "B", "use", "2", "local/fix", "check"];
    p.run(&select);
    p.run(&["--as", "user", "pack", "disable", "local"]);
    p.fails(&select, "停用");
    assert_eq!(p.run(&["role", "list"]), "");
    p.run(&["--as", "user", "pack", "enable", "local"]);
    fs::remove_dir_all(p.path().join("local")).unwrap();
    p.fails(&refresh, "No such file");
    p.fails(&["role", "show", "local/engineer"], "No such file");
    p.run(&["--as", "user", "pack", "remove", "local"]);
    p.run(&["--as", "A", "resume", "1", "recovered"]);
    for (id, revision) in [("1", "two"), ("2", "three")] {
        let view = p.run(&["show", id]);
        assert!(view.contains(&format!("role-{revision}")));
        assert!(view.contains(&format!("method-{revision}")));
    }
}

#[test]
fn namespaces_and_skill_discovery() {
    let p = project();
    p.fails(&["--as", "user", "pack", "add", "local"], "已经登记");
    p.run(&["--as", "user", "pack", "init", "other"]);
    let other = p.path().join("other");
    fs::write(other.join("playbooks/fix.md"), "different").unwrap();
    fs::create_dir_all(other.join("skills/example")).unwrap();
    fs::write(other.join("skills/example/SKILL.md"), "example").unwrap();
    p.run(&["--as", "user", "pack", "add", "other"]);
    assert_eq!(p.run(&["skill", "show", "other/example"]), "example");
    assert_eq!(p.run(&["playbook", "show", "other/fix"]), "different");
    assert_eq!(p.run(&["playbook", "show", "local/fix"]), "method-one");
    fs::remove_file(other.join("playbooks/fix.md")).unwrap();
    p.run(&["--as", "user", "pack", "refresh", "other"]);
    p.fails(&["playbook", "show", "other/fix"], "找不到");
    p.run(&["--as", "user", "pack", "remove", "other"]);
    assert!(other.join("pack.toml").exists());
}

#[test]
fn live_nodes_and_validation() {
    let project = project();
    let playbook = project.path().join("local/playbooks/fix.md");
    let refresh = ["--as", "user", "pack", "refresh", "local"];
    let content = "---\ndescription: 缺陷定位\n---\n# **修复**\n\n## 复现\n\n[协作者][role]\n\n### 细节\n\n~~~\n## 示例\n[x](missing.md)\n~~~\n\n## 复现\n\n第二段\n\n[role]: ../roles/engineer.md#职责\n";
    fs::write(&playbook, content.replace('\n', "\r\n")).unwrap();
    project.run(&refresh);
    let listing = project.run(&["playbook", "list", "--filter", "缺陷", "--limit", "1"]);
    assert!(listing.contains("修复 · 缺陷定位"));
    let outline: serde_json::Value =
        serde_json::from_str(&project.run(&["playbook", "outline", "local/fix"])).unwrap();

    assert_eq!(outline["nodes"].as_array().unwrap().len(), 2);
    assert_eq!(outline["nodes"][0]["references"][0]["id"], "local/engineer");
    assert!(outline["nodes"][0].get("body").is_none());
    project.fails(&["playbook", "node", "local/fix", "复现"], "重复");
    fs::write(&playbook, "---\ndescription: [\n---\n# broken").unwrap();
    project.fails(&refresh, "YAML");
    fs::write(&playbook, "## broken\n[缺失](../skills/missing/SKILL.md)").unwrap();
    project.fails(&refresh, "skill/missing");
    fs::write(&playbook, content).unwrap();
    assert!(
        project
            .run(&["playbook", "node", "local/fix", "1"])
            .contains("### 细节")
    );
    fs::write(&playbook, "## 新版\n新正文").unwrap();
    project.run(&refresh);
    project.fails(&["playbook", "node", "local/fix", "复现"], "找不到");
    assert!(
        project
            .run(&["playbook", "node", "local/fix", "新版"])
            .contains("新正文")
    );
}

#[test]
fn index_old_database_from_activated_snapshot() {
    let project = Project::new();
    let db = rusqlite::Connection::open(project.path().join("work.sqlite3")).unwrap();
    db.execute_batch("CREATE TABLE events(id INTEGER, actor TEXT, action TEXT, target INTEGER, body TEXT); CREATE TABLE packs(name TEXT PRIMARY KEY, path TEXT, enabled INTEGER, revision TEXT, catalog TEXT)").unwrap();
    let catalog = serde_json::json!({"meta":{"name":"legacy","version":"1","schema":1},
        "entries":{"playbook/first":"# Old\n## Step\nSaved body","role/test":"legacy text"}});
    db.execute(
        "INSERT INTO packs VALUES('legacy','missing',1,'legacy-revision',?)",
        [catalog.to_string()],
    )
    .unwrap();
    drop(db);
    project.run(&["project", "import", "work.sqlite3"]);
    assert!(
        project
            .run(&["playbook", "node", "legacy/first", "Step"])
            .contains("Saved body")
    );
    assert_eq!(project.run(&["role", "show", "legacy/test"]), "legacy text");
}
