use super::*;

pub(crate) const NAME: &str = "LaunchAgent";
const LABEL: &str = "local.orchestrator.serve";

pub(crate) fn job_path(home: &Path) -> PathBuf {
    home.parent()
        .unwrap_or(home)
        .join("Library/LaunchAgents")
        .join(format!("{LABEL}.plist"))
}

pub(super) fn render(exe: &Path) -> Result<String> {
    let exe = exe
        .to_str()
        .context("程序路径无效")?
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    Ok(format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>Label</key><string>{LABEL}</string>
<key>ProgramArguments</key><array><string>{exe}</string><string>serve</string><string>--login</string></array>
<key>RunAtLoad</key><true/>
<key>KeepAlive</key><dict><key>SuccessfulExit</key><false/></dict>
<key>ThrottleInterval</key><integer>15</integer>
</dict></plist>
"#
    ))
}

fn domain() -> String {
    // SAFETY: getuid has no preconditions.
    format!("gui/{}", unsafe { libc::getuid() })
}

fn launchctl() -> Command {
    Command::new("/bin/launchctl")
}

pub(crate) fn available() -> bool {
    launchctl()
        .args(["print", &domain()])
        .output()
        .is_ok_and(|o| o.status.success())
}

pub(crate) fn enabled(_: &Path) -> Result<bool> {
    Ok(launchctl()
        .args(["print", &format!("{}/{LABEL}", domain())])
        .output()?
        .status
        .success())
}

pub(crate) fn enable(home: &Path) -> Result<()> {
    disable(home)?;
    run(launchctl()
        .args(["bootstrap", &domain()])
        .arg(job_path(home)))
}

pub(super) fn disable(home: &Path) -> Result<()> {
    if enabled(home)? {
        run(launchctl().args(["bootout", &format!("{}/{LABEL}", domain())]))?;
    }
    Ok(())
}

pub(super) fn reload() -> Result<()> {
    Ok(())
}

pub(crate) fn start(_: &Path, _: &str) -> Result<()> {
    run(launchctl().args(["kickstart", &format!("{}/{LABEL}", domain())]))
}
