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

pub fn host_command(path: &Path) -> anyhow::Result<Command> {
    Ok(Command::new(path))
}

pub fn foreground(command: &mut Command) -> anyhow::Result<()> {
    Err(command.exec().into())
}

pub fn background(command: &mut Command) -> io::Result<Child> {
    // A shell or a concurrently spawning macOS host can pass unrelated pipes
    // through the helper. A long-lived child must not keep their writers alive.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        let mut inherited = Vec::new();
        let directory = if cfg!(target_os = "linux") {
            "/proc/self/fd"
        } else {
            "/dev/fd"
        };
        let entries = match fs::read_dir(directory) {
            Ok(entries) => entries,
            Err(_) if cfg!(target_os = "linux") => return command.process_group(0).spawn(),
            Err(error) => return Err(error),
        };
        for entry in entries {
            if let Ok(fd) = entry?.file_name().to_string_lossy().parse::<i32>()
                && fd > libc::STDERR_FILENO
            {
                inherited.push(fd);
            }
        }
        // SAFETY: only async-signal-safe fcntl runs between fork and exec.
        // An fd that has already closed needs no action. Marking rather than
        // closing preserves Rust's ability to report an exec error to the parent.
        unsafe {
            command.pre_exec(move || {
                for &fd in &inherited {
                    libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
                }
                Ok(())
            });
        }
    }
    command.process_group(0).spawn()
}

pub fn desktop_available() -> bool {
    if cfg!(target_os = "macos") {
        return std::env::var_os("SSH_CONNECTION").is_none()
            && Path::new("/usr/bin/open").is_file();
    }
    ["DISPLAY", "WAYLAND_DISPLAY"]
        .iter()
        .any(|key| std::env::var_os(key).is_some_and(|s| !s.is_empty()))
        && super::executable("xdg-open").is_ok()
}

pub(super) fn open_desktop(target: &std::ffi::OsStr) -> anyhow::Result<()> {
    anyhow::ensure!(desktop_available(), "当前会话没有可用桌面");
    let opener = if cfg!(target_os = "macos") {
        "/usr/bin/open"
    } else {
        "xdg-open"
    };
    anyhow::ensure!(
        Command::new(opener).arg(target).status()?.success(),
        "无法打开目录或链接"
    );
    Ok(())
}
