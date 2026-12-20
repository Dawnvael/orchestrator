//! Undo host configuration changes when a later operation fails.
use anyhow::{Result, ensure};
use std::{fs, io::Write, path::PathBuf};

enum Undo {
    Unlink(PathBuf, PathBuf),
    Restore(PathBuf, PathBuf),
    Config(PathBuf, Vec<u8>, Option<Vec<u8>>),
}

#[derive(Default)]
pub(crate) struct Changes(Vec<Undo>);

impl Drop for Changes {
    fn drop(&mut self) {
        for change in self.0.drain(..).rev() {
            let result = match change {
                Undo::Unlink(path, source) if crate::platform::link_matches(&path, &source) => {
                    crate::platform::unlink_directory(path)
                }
                Undo::Restore(path, source) => crate::platform::link_directory(source, path),
                Undo::Config(path, written, old)
                    if fs::read(&path).ok().as_ref() == Some(&written) =>
                {
                    match old {
                        Some(bytes) => fs::write(path, bytes),
                        None => fs::remove_file(path),
                    }
                }
                _ => continue,
            };
            if let Err(error) = result {
                eprintln!("恢复安装现场失败：{error}");
            }
        }
    }
}

impl Changes {
    pub fn config(&mut self, path: PathBuf, bytes: Vec<u8>, old: Option<Vec<u8>>) -> Result<()> {
        let temp = path.with_extension(format!("orch-{}.tmp", std::process::id()));
        let mut file = crate::platform::create_private_file(&temp)?;
        let mut write = || -> Result<()> {
            file.write_all(&bytes)?;
            if old.is_some() {
                ensure!(fs::read(&path).ok() == old, "配置已变化，请重试");
                fs::set_permissions(&temp, fs::metadata(&path)?.permissions())?;
                fs::rename(&temp, &path)?;
            } else {
                fs::hard_link(&temp, &path)?;
            }
            Ok(())
        };
        let result = write();
        let _ = fs::remove_file(temp);
        result?;
        self.0.push(Undo::Config(path, bytes, old));
        Ok(())
    }

    pub fn link(&mut self, path: PathBuf, source: PathBuf) -> Result<()> {
        crate::platform::link_directory(&source, &path)?;
        self.0.push(Undo::Unlink(path, source));
        Ok(())
    }

    pub fn unlink(&mut self, path: &std::path::Path, source: &std::path::Path) -> Result<()> {
        ensure!(
            crate::platform::link_matches(path, source),
            "Skill 链接已变化"
        );
        crate::platform::unlink_directory(path)?;
        self.0
            .push(Undo::Restore(path.to_owned(), source.to_owned()));
        Ok(())
    }

    pub fn commit(mut self) {
        self.0.clear();
    }
}
