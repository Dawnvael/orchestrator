//! OS primitives used by the launcher, installer and workspace publisher.
use anyhow::{Context, Result, ensure};
use std::{
    env,
    fs::File,
    path::{Path, PathBuf},
    process::Command,
};

#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub use unix::*;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;

pub fn home_dir() -> Result<PathBuf> {
    let dir = env::home_dir().context("无法定位用户主目录")?;
    ensure!(dir.is_absolute(), "用户主目录必须为绝对路径");
    Ok(dir)
}

pub fn executable(name: &str) -> Result<PathBuf> {
    let path = env::var_os("PATH").context("缺少 PATH")?;
    let bin = env::split_paths(&path)
        .find_map(|dir| find_in(&dir, name))
        .with_context(|| format!("未安装 {name}"))?;
    Ok(std::path::absolute(bin)?)
}

pub fn lock_file(path: impl AsRef<Path>) -> std::io::Result<File> {
    File::options()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(path)
}

pub fn open(path: impl AsRef<std::ffi::OsStr>) -> Result<()> {
    let opener = if cfg!(windows) {
        "explorer.exe"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let mut command = Command::new(opener);
    command.arg(path);
    if cfg!(windows) {
        // Explorer may hand the request to another process and return a nonzero code.
        command.spawn()?;
    } else {
        ensure!(command.status()?.success(), "无法打开目录或链接");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_directory_link_and_locks() -> Result<()> {
        let root = tempfile::Builder::new()
            .prefix("平台 test ")
            .tempdir_in(env::current_dir()?)?;
        let source = root.path().join("源目录");
        create_private_dir(&source)?;
        let file = source.join("data");
        create_private_file(&file)?;
        let link = root.path().join("link");
        link_directory(&source, &link)?;
        assert!(link_matches(&link, &source));
        unlink_directory(&link)?;
        assert!(file.is_file());
        let path = root.path().join("test.lock");
        let first = lock_file(&path)?;
        let second = lock_file(&path)?;
        first.lock_shared()?;
        assert!(matches!(
            second.try_lock(),
            Err(std::fs::TryLockError::WouldBlock)
        ));
        drop(first);
        second.try_lock()?;
        Ok(())
    }
}
