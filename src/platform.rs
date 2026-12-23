//! OS primitives used by the launcher, installer and workspace publisher.
use anyhow::{Context, Result, ensure};
use std::{
    env,
    fs::File,
    path::{Path, PathBuf},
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

/// Keep extended paths when shortening them would change Windows file semantics.
pub use dunce::simplified as external_path;

#[cfg(unix)]
pub fn same_path(a: &Path, b: &Path) -> bool {
    a == b
}

/// A resolved destination alone cannot certify that the original path is safe.
pub fn real_path(path: &Path) -> std::io::Result<bool> {
    #[cfg(windows)]
    for part in path.ancestors() {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        if part.symlink_metadata()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Ok(false);
        }
    }
    Ok(same_path(path, &path.canonicalize()?))
}

pub fn open_url(url: &str) -> Result<()> {
    ensure!(url.starts_with("http://127.0.0.1:"), "需要本机追踪链接");
    open_desktop(url.as_ref())
}

pub fn open_directory(path: &Path) -> Result<()> {
    ensure!(path.is_dir() && real_path(path)?, "工作区路径已变化");
    open_desktop(external_path(path).as_os_str())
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
        assert!(real_path(&source)?);
        assert!(!real_path(&link)?);
        assert!(!real_path(&link.join("data"))?);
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
