use std::{
    fs::{self, File},
    io,
    os::unix::{
        fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Child, Command},
};

pub use std::fs::remove_file as unlink_directory;
pub use std::os::unix::fs::symlink as link_directory;

pub fn link_matches(link: &Path, source: &Path) -> bool {
    link.read_link().is_ok_and(|target| target == source)
}

pub(super) fn find_in(dir: &Path, name: &str) -> Option<PathBuf> {
    let bin = dir.join(name);
    let meta = bin.metadata().ok()?;
    (meta.is_file() && meta.permissions().mode() & 0o111 != 0).then_some(bin)
}

pub fn create_private_dir(path: &Path) -> io::Result<()> {
    fs::DirBuilder::new().mode(0o700).create(path)
}

pub fn create_private_file(path: &Path) -> io::Result<File> {
    File::options()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
}

pub fn foreground(command: &mut Command) -> anyhow::Result<()> {
    Err(command.exec().into())
}

pub fn background(command: &mut Command) -> io::Result<Child> {
    command.process_group(0).spawn()
}
