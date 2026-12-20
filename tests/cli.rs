//! Black-box tests invoke the Cargo-built binary in a fresh project per test.
#![allow(unused_crate_dependencies)]
use std::{path::Path, process::Command};
use tempfile::TempDir;

#[path = "common/control.rs"]
mod control;
#[path = "common/herdr.rs"]
mod herdr;
#[path = "common/hosts.rs"]
mod hosts;
#[path = "common/mcp.rs"]
mod mcp;
#[path = "common/pack.rs"]
mod pack;
#[path = "common/projects.rs"]
mod projects;

#[path = "common/reliability.rs"]
mod reliability;
#[path = "common/workspaces.rs"]
mod workspaces;

struct Project(TempDir);

impl Project {
    fn new() -> Self {
        Self(
            tempfile::Builder::new()
                .prefix("orch-")
                .tempdir_in(std::env::current_dir().unwrap())
                .unwrap(),
        )
    }

    fn path(&self) -> &Path {
        self.0.path()
    }

    fn command(&self, program: &str) -> Command {
        let mut cmd = Command::new(program);
        cmd.current_dir(self.path())
            .env("HC_SESSION", self.path().file_name().unwrap())
            .env("HC_SOCKET", self.path().join("h.sock"))
            .env_remove("HC_TERMINAL_ID")
            .env_remove("ORCH_ACTOR")
            .env_remove("ORCH_TARGET")
            .env_remove("ORCH_TICKET");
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
        cmd.arg("--db")
            .arg(self.path().join("work.sqlite3"))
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
