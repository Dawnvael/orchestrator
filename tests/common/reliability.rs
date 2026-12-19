use super::Project;
use std::fs;

#[test]
fn review_checks_direct_children_and_closes_unanswered_feedback() {
    let p = Project::new();
    p.run(&["--as", "user", "new", "A", "root", "proof"]);
    p.run(&["--as", "A", "claim", "1", "manual"]);
    p.run(&[
        "--as", "A", "delegate", "1", "B", "child", "review", "proof",
    ]);
    p.run(&["--as", "B", "claim", "2", "worker"]);
    p.fails(
        &["--as", "B", "delegate", "2", "A", "loop", "review", "proof"],
        "上级",
    );
    let submit = ["--as", "A", "submit", "1", "done", "report"];
    p.fails(&submit, "仍有子目标");
    p.fails(&["--as", "B", "submit", "2", "done", " "], "内容不能为空");
    p.run(&["--as", "B", "submit", "2", "done", "proof"]);
    p.run(&["--as", "user", "feedback", "2", "late feedback"]);
    p.run(&["--as", "user", "feedback", "2", "another private note"]);
    for args in [
        &["--as", "A", "show", "2"][..],
        &["--as", "A", "show", "1"],
        &["--as", "A", "tree"],
    ] {
        let summary = p.run(args);
        assert!(summary.contains("待答复用户反馈 2 条"), "{summary}");
        assert!(!summary.contains("late feedback"));
        assert!(!summary.contains("another private note"));
    }
    assert!(
        p.run(&["--as", "B", "show", "2"])
            .contains("another private note")
    );
    p.run(&["--as", "B", "reply", "2", "7", "checked"]);
    assert!(
        p.run(&["--as", "A", "show", "2"])
            .contains("待答复用户反馈 1 条")
    );
    p.run(&["--as", "A", "accept", "2", "5", "checked"]);
    assert!(!p.run(&["--as", "A", "tree"]).contains("待答复用户反馈"));
    let child = p.run(&["show", "2"]);
    assert!(child.contains("late feedback"));
    assert!(!child.contains("待答复"));
    p.run(&submit);
}

#[test]
fn one_claim_and_one_review_survive_races() {
    let p = Project::new();
    p.run(&["--as", "user", "new", "A", "root", "proof"]);
    let race = |args: &[&str]| {
        let mut first = p.orch(args);
        let mut second = p.orch(args);
        std::thread::scope(|scope| {
            let a = scope.spawn(|| first.output().unwrap());
            let b = scope.spawn(|| second.output().unwrap());
            let results = [a.join().unwrap(), b.join().unwrap()];
            assert_eq!(
                results.iter().filter(|o| o.status.success()).count(),
                1,
                "{results:?}"
            );
        });
    };
    race(&["--as", "A", "claim", "1", "manual"]);
    race(&["--as", "A", "submit", "1", "ok", "proof"]);
    race(&["--as", "user", "accept", "1", "3", "review"]);
    assert!(p.run(&["show", "1"]).contains("· 完成"));
}

#[test]
fn two_projects_share_methods_but_choose_policies_independently() {
    let a = Project::new();
    let b = Project::new();
    a.run(&["--as", "user", "pack", "init", "common"]);
    let root = a.path().join("common");
    let policy = root.join("policies/proof.md");
    fs::write(&policy, "# 核对版本\n\n说明受测版本").unwrap();
    fs::write(
        root.join("playbooks/fix.md"),
        "# 修复\n## 复测\n[规则](../policies/proof.md)",
    )
    .unwrap();
    for p in [&a, &b] {
        p.run(&["pack", "add", root.to_str().unwrap()]);
        p.run(&["--as", "user", "new", "A", "fix", "proof"]);
        p.run(&["--as", "A", "claim", "1", "manual"]);
        p.run(&["--as", "A", "use", "1", "common/fix", "regression"]);
    }
    let enable = ["--as", "user", "policy", "enable", "common/proof"];
    a.fails(
        &["--as", "A", "policy", "enable", "common/proof"],
        "需要 user",
    );
    a.run(&enable);
    fs::write(policy, "# 新版\n\n核实运行产物").unwrap();
    fs::write(
        root.join("playbooks/fix.md"),
        "# 修复\n## 新流程\n核实运行产物",
    )
    .unwrap();
    assert!(a.run(&["policy", "active"]).contains("说明受测版本"));
    assert!(!b.run(&["context"]).contains("common/proof"));
    b.run(&enable);
    assert!(b.run(&["policy", "active"]).contains("核实运行产物"));
    assert!(a.run(&["show", "1"]).contains("## 复测"));
    b.run(&["--as", "A", "use", "1", "common/fix", "new"]);
    assert!(b.run(&["show", "1"]).contains("## 新流程"));
    a.fails(&["--as", "user", "pack", "remove", "common"], "先停用");
    a.run(&["--as", "user", "policy", "disable", "common/proof"]);
    a.run(&["--as", "user", "pack", "remove", "common"]);
    assert!(a.run(&["show", "1"]).contains("## 复测"));
}

#[test]
fn invalid_lint_cannot_escape_the_project() {
    let p = Project::new();
    p.run(&["--as", "user", "pack", "init", "guard"]);
    fs::write(
        p.path().join("guard/lints/base.toml"),
        "description='test'\ndeny_write=['../other']",
    )
    .unwrap();
    p.fails(&["pack", "add", "guard"], "相对路径");
    p.fails(&["lint", "run", "--", "/usr/bin/true"], "没有已启用");
}

#[cfg(target_os = "macos")]
pub(super) fn protect(p: &Project) {
    p.run(&["--as", "user", "pack", "init", "guard"]);
    fs::create_dir(p.path().join("test samples")).unwrap();
    fs::write(p.path().join("test samples/base"), "original").unwrap();
    fs::write(
        p.path().join("guard/lints/base.toml"),
        "description='protect originals'\ndeny_write=['test samples']",
    )
    .unwrap();
    fs::write(
        p.path().join("guard/policies/version.md"),
        "# Reporting\nReport actual version",
    )
    .unwrap();
    p.run(&["pack", "add", "guard"]);
    p.run(&["--as", "user", "lint", "enable", "guard/base"]);
    p.run(&["--as", "user", "policy", "enable", "guard/version"]);
}

#[test]
#[cfg(target_os = "macos")]
fn lint_denies_subprocess_and_alias_writes_and_allows_scratch() {
    let p = Project::new();
    protect(&p);
    std::os::unix::fs::symlink("test samples", p.path().join("alias")).unwrap();
    for args in [
        vec!["/usr/bin/touch", "test samples/new"],
        vec!["/bin/sh", "-c", "echo changed > alias/base"],
        vec!["/bin/sh", "-c", "/bin/rm 'test samples/base'"],
        vec!["/bin/mv", "test samples", "elsewhere"],
    ] {
        let mut run = vec!["lint", "run", "--"];
        run.extend(args);
        p.fails(&run, "guard/base");
    }
    assert_eq!(
        fs::read_to_string(p.path().join("test samples/base")).unwrap(),
        "original"
    );
    p.run(&["lint", "run", "--", "/usr/bin/touch", "allowed"]);
    assert!(p.path().join("allowed").exists());
    fs::rename(p.path().join("test samples"), p.path().join("missing")).unwrap();
    p.fails(
        &["lint", "run", "--", "/usr/bin/touch", "unexpected"],
        "无法应用",
    );
    assert!(!p.path().join("unexpected").exists());
}

#[test]
#[cfg(target_os = "macos")]
fn invalid_rule_updates_leave_protection_in_place() {
    let p = Project::new();
    protect(&p);
    let active = p.run(&["context"]);
    fs::write(
        p.path().join("guard/lints/base.toml"),
        "description='changed'\ndeny_write=['absent']",
    )
    .unwrap();
    p.fails(
        &["--as", "user", "lint", "enable", "guard/base"],
        "目录不可用",
    );
    p.fails(&["--as", "user", "pack", "disable", "guard"], "先停用");
    fs::write(
        p.path().join("guard/policies/version.md"),
        "---\ndescription: broken\n---\n",
    )
    .unwrap();
    p.fails(
        &["--as", "user", "policy", "enable", "guard/version"],
        "规则正文为空",
    );
    assert_eq!(active, p.run(&["context"]));
    p.fails(
        &[
            "lint",
            "run",
            "--",
            "/usr/bin/touch",
            "test samples/blocked",
        ],
        "guard/base",
    );
    assert!(!p.path().join("test samples/blocked").exists());
    p.run(&["--as", "user", "lint", "disable", "guard/base"]);
    assert!(!p.run(&["context"]).contains("guard/base"));
}

#[test]
#[cfg(target_os = "macos")]
fn nested_lint_protects_parent_rename_but_allows_siblings() {
    let p = Project::new();
    p.run(&["--as", "user", "pack", "init", "guard"]);
    fs::create_dir_all(p.path().join("samples/base")).unwrap();
    fs::write(
        p.path().join("guard/lints/test.toml"),
        "description='test'\ndeny_write=['samples/base']",
    )
    .unwrap();
    p.run(&["pack", "add", "guard"]);
    p.run(&["--as", "user", "lint", "enable", "guard/test"]);
    p.fails(
        &["lint", "run", "--", "/bin/mv", "samples", "elsewhere"],
        "guard/test",
    );
    assert!(p.path().join("samples/base").is_dir());
    p.run(&["lint", "run", "--", "/usr/bin/touch", "samples/sibling"]);
}
