use crate::context::ProjectContext;
use anyhow::Result;
use std::{ffi::OsStr, process::Command};

#[cfg(target_os = "macos")]
mod macos;

pub fn available() -> bool {
    #[cfg(target_os = "macos")]
    {
        macos::available()
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

pub fn command(context: &ProjectContext, program: &OsStr) -> Result<Command> {
    if context.lints.is_empty() {
        return Ok(Command::new(program));
    }

    #[cfg(target_os = "macos")]
    {
        macos::command(context, program)
    }
    #[cfg(not(target_os = "macos"))]
    {
        anyhow::bail!("当前平台无法实施目录保护")
    }
}
