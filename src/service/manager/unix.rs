use super::*;
use std::{fs, process::Command};

#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod os;
#[cfg(not(target_os = "macos"))]
#[path = "systemd.rs"]
mod os;
pub(super) use os::{NAME, available, enable, enabled, job_path, start};

fn run(cmd: &mut Command) -> Result<()> {
    let output = cmd.output()?;
    ensure!(
        output.status.success(),
        "{} 操作失败 · {}",
        NAME,
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(())
}

pub(super) fn signature(home: &Path) -> Result<Option<String>> {
    Ok(crate::changes::read_config(&job_path(home))?.map(|text| crate::fingerprint(&text)))
}

pub(super) fn register(
    home: &Path,
    launch: &Launch,
    expected: Option<&str>,
    changes: &mut Changes,
) -> Result<String> {
    let path = job_path(home);
    let old = crate::changes::read_config(&path)?;
    ensure!(
        old.as_deref().map(crate::fingerprint).as_deref() == expected,
        "登录服务配置已变化"
    );
    let body = os::render(&launch.exe)?;
    if old.as_deref() != Some(&body) {
        fs::create_dir_all(path.parent().context("缺少服务配置目录")?)?;
        changes.config(path, body.as_bytes().to_vec(), old.map(String::into_bytes))?;
    }
    Ok(crate::fingerprint(&body))
}

pub(super) fn remove(home: &Path, expected: &str, changes: &mut Changes) -> Result<()> {
    let path = job_path(home);
    let old = crate::changes::read_config(&path)?.context("登录服务配置已变化")?;
    ensure!(crate::fingerprint(&old) == expected, "登录服务配置已变化");
    os::disable(home)?;
    changes.remove_config(path, old.into_bytes())?;
    os::reload()
}

#[test]
fn login_job_is_owned_and_repairable_offline() -> Result<()> {
    let root = tempfile::Builder::new()
        .prefix("orch & login ")
        .tempdir_in(env::current_dir()?)?;
    let home = root.path().join(".orchestrator");
    fs::create_dir(&home)?;
    let mut changes = Changes::default();
    let launch = Launch::current()?;
    let hash = register(&home, &launch, None, &mut changes)?;
    changes.commit();
    let mut changes = Changes::default();
    assert_eq!(signature(&home)?, Some(hash.clone()));
    let job = job_path(&home);
    #[cfg(target_os = "macos")]
    run(Command::new("/usr/bin/plutil").arg("-lint").arg(&job))?;
    assert_eq!(register(&home, &launch, Some(&hash), &mut changes)?, hash);
    fs::write(&job, "local")?;
    assert!(register(&home, &launch, Some(&hash), &mut changes).is_err());
    assert!(remove(&home, &hash, &mut changes).is_err());
    assert_eq!(fs::read_to_string(job)?, "local");
    Ok(())
}
