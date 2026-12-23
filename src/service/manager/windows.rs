use super::*;
use std::{
    os::windows::process::CommandExt,
    process::{Command, Stdio},
};

pub(super) const NAME: &str = "Windows 任务计划程序";

fn scheduler(action: &str, expected: Option<&str>, exe: Option<&Path>) -> Result<String> {
    let shell = env::var_os("SystemRoot").context("缺少 SystemRoot")?;
    let output =
        Command::new(PathBuf::from(shell).join(r"System32\WindowsPowerShell\v1.0\powershell.exe"))
            .args([
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                include_str!("scheduler.ps1"),
            ])
            .env("ORCH_TASK_ACTION", action)
            .env("ORCH_TASK_HASH", expected.unwrap_or_default())
            .env(
                "ORCH_TASK_EXE",
                exe.map(platform::external_path).unwrap_or(Path::new("")),
            )
            .creation_flags(0x08000000) // CREATE_NO_WINDOW
            .stdin(Stdio::null())
            .output()?;
    ensure!(
        output.status.success(),
        "计划任务操作失败 · {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(String::from_utf8(output.stdout)?.trim().to_owned())
}

pub(super) fn available() -> bool {
    scheduler("probe", None, None).is_ok()
}

pub(super) fn signature(_: &Path) -> Result<Option<String>> {
    let hash = scheduler("inspect", None, None)?;
    Ok((!hash.is_empty()).then_some(hash))
}

pub(super) fn enabled(_: &Path) -> Result<bool> {
    // Enabled is part of the signed task definition.
    Ok(true)
}

pub(super) fn register(
    _: &Path,
    launch: &Launch,
    expected: Option<&str>,
    _: &mut Changes,
) -> Result<String> {
    let hash = scheduler("register", expected, Some(&launch.exe))?;
    ensure!(hash.len() == 64, "无法读取计划任务记录");
    Ok(hash)
}

pub(super) fn remove(_: &Path, expected: &str, _: &mut Changes) -> Result<()> {
    scheduler("remove", Some(expected), None)?;
    Ok(())
}

pub(super) fn enable(_: &Path) -> Result<()> {
    Ok(())
}

pub(super) fn start(_: &Path, expected: &str) -> Result<()> {
    scheduler("start", Some(expected), None)?;
    Ok(())
}
