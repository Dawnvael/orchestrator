use super::Project;
use std::{fs, os::unix::fs::symlink, path::PathBuf};

fn create_skill(project: &Project, pack: &str, name: &str) -> PathBuf {
    let folder = project.path().join(pack).join("skills").join(name);
    fs::create_dir_all(&folder).unwrap();
    fs::write(
        folder.join("SKILL.md"),
        format!("---\nname: {name}\ndescription: Check a local report\n---\nRead report."),
    )
    .unwrap();
    fs::create_dir_all(folder.join("scripts")).unwrap();
    folder
}

#[test]
fn project_hosts_and_pack_lifecycle() {
    let project = Project::new();
    let root = project.path();
    let init = ["init", "--host", "codex,claude"];
    project.run(&init);
    project.run(&init);
    let config = fs::read_to_string(root.join(".codex/config.toml"))
        .unwrap()
        .parse::<toml::Table>()
        .unwrap();
    assert_eq!(
        config["mcp_servers"]["orch"]["args"][0].as_str(),
        Some("--db")
    );
    let claude: serde_json::Value =
        serde_json::from_slice(&fs::read(root.join(".mcp.json")).unwrap()).unwrap();
    assert_eq!(claude["mcpServers"]["orch"]["args"][2], "mcp");
    project.run(&["--as", "user", "pack", "init", "local"]);
    let source = create_skill(&project, "local", "report");
    project.run(&["pack", "add", "local"]);
    let codex = root.join(".agents/skills/report");
    let native = root.join(".claude/skills/report");
    for path in [&codex, &native] {
        assert_eq!(path.read_link().unwrap(), source);
        assert!(path.join("scripts").is_dir());
    }
    project.run(&init);
    create_skill(&project, "local", "second");
    fs::remove_dir_all(&source).unwrap();
    project.run(&["--as", "user", "pack", "refresh", "local"]);
    assert!(!codex.is_symlink() && !native.is_symlink());
    let second = root.join(".agents/skills/second");
    assert!(second.is_symlink());
    project.run(&["--as", "user", "pack", "disable", "local"]);
    assert!(!second.is_symlink());
    project.run(&["--as", "user", "pack", "enable", "local"]);
    assert!(second.is_symlink());
    fs::remove_file(&second).unwrap();
    symlink(root.join("replacement"), &second).unwrap();
    project.run(&["--as", "user", "pack", "remove", "local"]);
    assert_eq!(second.read_link().unwrap(), root.join("replacement"));
    assert!(!root.join(".claude/skills/second").is_symlink());
    assert!(root.join("local/skills/second/SKILL.md").exists());
}

#[test]
fn conflict_rolls_back_registration_and_preserves_user_skill() {
    let project = Project::new();
    project.run(&["init", "--host", "codex,claude"]);
    project.run(&["--as", "user", "pack", "init", "local"]);
    create_skill(&project, "local", "report");
    let existing = project.path().join(".claude/skills/report");
    fs::create_dir(&existing).unwrap();
    project.fails(&["pack", "add", "local"], "同名冲突");
    assert!(existing.is_dir());
    assert!(!project.path().join(".agents/skills/report").is_symlink());
    assert!(project.run(&["pack", "list"]).is_empty());
}

#[test]
fn init_existing_pack_and_preserve_config() {
    let project = Project::new();
    project.run(&["--as", "user", "pack", "init", "local"]);
    create_skill(&project, "local", "report");
    project.run(&["pack", "add", "local"]);
    let config = project.path().join(".mcp.json");
    fs::write(&config, r#"{"mcpServers":{"orch":{"command":"custom"}}}"#).unwrap();
    project.fails(&["init", "--host", "codex,claude"], "已有其他");
    assert!(!project.path().join(".codex/config.toml").exists());
    fs::write(&config, r#"{"mcpServers":{"other":{"command":"custom"}}}"#).unwrap();
    project.run(&["init", "--host", "claude"]);
    assert!(fs::read_to_string(config).unwrap().contains("custom"));
    assert!(project.path().join(".claude/skills/report").is_symlink());
}

#[test]
fn refresh_removes_last_skill() {
    let project = Project::new();
    project.run(&["init", "--host", "claude"]);
    project.run(&["--as", "user", "pack", "init", "local"]);
    let source = create_skill(&project, "local", "report");
    project.run(&["pack", "add", "local"]);
    fs::remove_dir_all(source).unwrap();
    project.run(&["--as", "user", "pack", "refresh", "local"]);
    assert!(!project.path().join(".claude/skills/report").is_symlink());
}
