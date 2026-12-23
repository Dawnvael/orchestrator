use super::*;

pub(crate) const NAME: &str = "systemd --user";
const UNIT: &str = "local.orchestrator.serve.service";

pub(crate) fn job_path(home: &Path) -> PathBuf {
    let config = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && default_home(home))
        .unwrap_or_else(|| home.parent().unwrap_or(home).join(".config"));
    config.join("systemd/user").join(UNIT)
}

pub(super) fn render(exe: &Path) -> Result<String> {
    let path = exe.to_str().context("程序路径无效")?;
    ensure!(
        exe.is_absolute() && !path.chars().any(char::is_control),
        "登录服务程序路径无效"
    );
    // ':' disables variable expansion. Specifiers are expanded even in quotes.
    let exe = path
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('%', "%%");
    Ok(format!(
        r#"[Unit]
Description=Orchestrator Backend

[Service]
Type=exec
ExecStart=":{exe}" serve --login
KillMode=process
Restart=on-failure
RestartSec=10

[Install]
WantedBy=default.target
"#
    ))
}

fn systemctl() -> Command {
    let mut cmd = Command::new("systemctl");
    cmd.args(["--user", "--no-pager", "--no-ask-password"]);
    cmd
}

pub(crate) fn available() -> bool {
    cfg!(target_os = "linux")
        && systemctl()
            .arg("show")
            .output()
            .is_ok_and(|o| o.status.success())
}

pub(crate) fn enabled(_: &Path) -> Result<bool> {
    Ok(systemctl()
        .args(["is-enabled", "--quiet", UNIT])
        .output()?
        .status
        .success())
}

pub(crate) fn enable(_: &Path) -> Result<()> {
    reload()?;
    run(systemctl().args(["enable", UNIT]))
}

pub(super) fn disable(_: &Path) -> Result<()> {
    run(systemctl().args(["disable", UNIT]))
}

pub(super) fn reload() -> Result<()> {
    run(systemctl().arg("daemon-reload"))
}

pub(crate) fn start(_: &Path, _: &str) -> Result<()> {
    run(systemctl().args(["start", UNIT]))
}

#[test]
fn quotes_executable_as_a_single_systemd_argument() {
    let unit = render(Path::new("/用户/50% $test/\"orch\"")).unwrap();
    assert!(unit.contains(r#"ExecStart=":/用户/50%% $test/\"orch\"" serve --login"#));
    assert!(render(Path::new("/bad\npath")).is_err());
}
