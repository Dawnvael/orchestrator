//! Black-box tests invoke the Cargo-built binary in a fresh project per test.
#![allow(unused_crate_dependencies)]
use std::{path::Path, process::Command};
use tempfile::TempDir;

#[path = "common/control.rs"]
mod control;
#[cfg(unix)]
#[path = "common/herdr.rs"]
mod herdr;
#[cfg(unix)]
#[path = "common/hosts.rs"]
mod hosts;
#[path = "common/http.rs"]
mod http;
#[path = "common/mcp.rs"]
mod mcp;
#[path = "common/pack.rs"]
mod pack;
#[path = "common/projects.rs"]
mod projects;

#[path = "common/reliability.rs"]
mod reliability;
#[path = "common/track.rs"]
mod track;
#[cfg(unix)]
#[path = "common/workspaces.rs"]
mod workspaces;

struct Project(TempDir, TempDir);
struct Core(Project);
impl Drop for Core {
    fn drop(&mut self) {
        let _ = self.0.command("hc").args(["server", "stop"]).output();
    }
}

impl Project {
    fn new() -> Self {
        let temp = || {
            tempfile::Builder::new()
                .prefix("orch-")
                .tempdir_in(std::env::current_dir().unwrap())
                .unwrap()
        };
        let project = Self(temp(), temp());
        project.run(&["project", "add", "."]);
        project
    }

    fn database(&self) -> std::path::PathBuf {
        self.1.path().join("orchestrator.sqlite3")
    }

    fn path(&self) -> &Path {
        self.0.path()
    }

    fn command(&self, program: &str) -> Command {
        let mut cmd = Command::new(program);
        cmd.current_dir(self.path())
            .env("HC_SESSION", self.path().file_name().unwrap())
            .env_remove("HC_SOCKET")
            .env_remove("ORCH_HC")
            .env_remove("HC_TERMINAL_ID")
            .env_remove("ORCH_ACTOR")
            .env_remove("ORCH_TARGET")
            .env_remove("ORCH_TICKET");
        #[cfg(unix)]
        cmd.env("HC_SOCKET", self.path().join("h.sock"));
        for key in [
            "XDG_STATE_HOME",
            "XDG_DATA_HOME",
            "XDG_CONFIG_HOME",
            "XDG_CACHE_HOME",
            "XDG_RUNTIME_DIR",
        ] {
            cmd.env(key, self.path());
        }
        cmd
    }

    fn orch(&self, args: &[&str]) -> Command {
        let mut cmd = self.command(env!("CARGO_BIN_EXE_orch"));
        cmd.env("ORCH_HOME", self.1.path())
            .env_remove("ORCH_DB")
            .env_remove("ORCH_PROJECT_ID")
            .args(args);
        cmd
    }

    fn run(&self, args: &[&str]) -> String {
        output(&mut self.orch(args))
    }

    fn fails(&self, args: &[&str], reason: &str) {
        failure(&mut self.orch(args), reason);
    }
}

fn output(cmd: &mut Command) -> String {
    let result = cmd.output().unwrap();
    assert!(
        result.status.success(),
        "{cmd:?}: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8(result.stdout).unwrap()
}

fn failure(cmd: &mut Command, reason: &str) {
    let result = cmd.output().unwrap();
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(
        !result.status.success() && stderr.contains(reason),
        "{cmd:?}: {stderr}"
    );
}
