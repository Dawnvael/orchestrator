use super::Project;
use std::{fs, path::PathBuf};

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
    assert!(!root.join(".codex/config.toml").exists());
    assert!(!root.join(".mcp.json").exists());
    project.run(&["--as", "user", "pack", "init", "local"]);
    let source = create_skill(&project, "local", "report");
    project.run(&["pack", "add", "local"]);
    let codex = root.join(".agents/skills/report");
    let native = root.join(".claude/skills/report");
    for path in [&codex, &native] {
        assert_eq!(path.canonicalize().unwrap(), source.canonicalize().unwrap());
        assert!(path.join("scripts").is_dir());
    }
    project.run(&init);
    create_skill(&project, "local", "second");
    fs::remove_dir_all(&source).unwrap();
    project.run(&["--as", "user", "pack", "refresh", "local"]);
    assert!(codex.symlink_metadata().is_err() && native.symlink_metadata().is_err());
    let second = root.join(".agents/skills/second");
    assert!(second.read_link().is_ok());
    project.run(&["--as", "user", "pack", "disable", "local"]);
    assert!(second.symlink_metadata().is_err());
    project.run(&["--as", "user", "pack", "enable", "local"]);
    assert!(second.read_link().is_ok());
    let replacement = root.join("replacement");
    fs::create_dir(&replacement).unwrap();
    #[cfg(unix)]
    {
        fs::remove_file(&second).unwrap();
        std::os::unix::fs::symlink(&replacement, &second).unwrap();
    }
    #[cfg(windows)]
    {
        fs::remove_dir(&second).unwrap();
        junction::create(&replacement, &second).unwrap();
    }
    project.run(&["--as", "user", "pack", "remove", "local"]);
    assert_eq!(
        second.canonicalize().unwrap(),
        replacement.canonicalize().unwrap()
    );
    assert!(
        root.join(".claude/skills/second")
            .symlink_metadata()
            .is_err()
    );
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
    assert!(
        project
            .path()
            .join(".agents/skills/report")
            .symlink_metadata()
            .is_err()
    );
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
    project.run(&["init", "--host", "codex,claude"]);
    assert_eq!(
        fs::read_to_string(&config).unwrap(),
        r#"{"mcpServers":{"orch":{"command":"custom"}}}"#
    );
    assert!(!project.path().join(".codex/config.toml").exists());
    fs::write(&config, r#"{"mcpServers":{"other":{"command":"custom"}}}"#).unwrap();
    project.run(&["init", "--host", "claude"]);
    assert!(fs::read_to_string(config).unwrap().contains("custom"));
    assert!(
        project
            .path()
            .join(".claude/skills/report")
            .read_link()
            .is_ok()
    );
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
    assert!(
        project
            .path()
            .join(".claude/skills/report")
            .symlink_metadata()
            .is_err()
    );
}

#[cfg(windows)]
#[test]
fn windows_host_probe_handles_batch_paths_without_shell_concatenation() {
    let project = Project::new();
    let dir = project.path().join("测试 工具");
    fs::create_dir(&dir).unwrap();
    for (host, extension) in [("claude", "cmd"), ("codex", "bat")] {
        fs::write(
            dir.join(format!("{host}.{extension}")),
            "@echo off\r\nif \"%~1\"==\"--version\" echo test-host\r\n",
        )
        .unwrap();
        let result = super::output(
            project
                .orch(&["host", "inspect", host])
                .env("PATH", &dir)
                .env("PATHEXT", ".EXE;.CMD;.BAT"),
        );
        let info: serde_json::Value = serde_json::from_str(&result).unwrap();
        assert_eq!(info["version"], "test-host");
    }
}
