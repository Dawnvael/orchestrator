use std::{
    env,
    fs::{self, File},
    io,
    os::windows::{ffi::OsStrExt, fs::symlink_dir, process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, Command},
};
use windows_sys::{
    Win32::{
        Foundation::LocalFree,
        Security::{
            Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW,
            SECURITY_ATTRIBUTES,
        },
        Storage::FileSystem::CreateDirectoryW,
    },
    core::w,
};

pub(super) fn find_in(dir: &Path, name: &str) -> Option<PathBuf> {
    let extensions = env::var("PATHEXT").unwrap_or_else(|_| ".EXE;.CMD;.BAT;.COM".into());
    extensions
        .split(';')
        .filter(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                ".exe" | ".cmd" | ".bat" | ".com"
            )
        })
        .map(|ext| dir.join(format!("{name}{ext}")))
        .find(|path| path.is_file())
}

pub fn create_private_dir(path: &Path) -> io::Result<()> {
    let mut wide: Vec<_> = path.as_os_str().encode_wide().collect();
    if wide.contains(&0) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    wide.push(0);
    let mut descriptor = std::ptr::null_mut();
    // Protected DACL, inherited by children. Only the owner and SYSTEM have access.
    // SAFETY: the NUL-terminated buffers and descriptor remain live across the calls.
    unsafe {
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            w!("D:P(A;OICI;FA;;;OW)(A;OICI;FA;;;SY)"),
            1,
            &mut descriptor,
            std::ptr::null_mut(),
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        let attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        let result = if CreateDirectoryW(wide.as_ptr(), &attributes) == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        };
        LocalFree(descriptor);
        result
    }
}

// Workspace files are always published under a newly created private directory.
pub fn create_private_file(path: &Path) -> io::Result<File> {
    File::create_new(path)
}

pub fn link_directory(source: impl AsRef<Path>, path: impl AsRef<Path>) -> io::Result<()> {
    match symlink_dir(&source, &path) {
        Err(e) if e.raw_os_error() == Some(1314) => junction::create(source, path),
        result => result,
    }
}

pub fn unlink_directory(path: impl AsRef<Path>) -> io::Result<()> {
    fs::read_link(&path)?;
    fs::remove_dir(path)
}

pub fn foreground(command: &mut Command) -> anyhow::Result<()> {
    let status = command.status()?;
    std::process::exit(status.code().unwrap_or(1))
}

pub fn background(command: &mut Command) -> io::Result<Child> {
    const CREATE_NO_WINDOW: u32 = 0x08000000;
    command.creation_flags(CREATE_NO_WINDOW).spawn()
}

// Compare recorded paths lexically, including long drive and UNC forms.
// Never resolve links here, as this also checks the literal target on uninstall.
pub fn same_path(a: &Path, b: &Path) -> bool {
    use std::path::{Component, Prefix};
    fn prefix(component: Component<'_>) -> Option<Prefix<'_>> {
        let Component::Prefix(p) = component else {
            return None;
        };
        Some(match p.kind() {
            Prefix::VerbatimDisk(drive) => Prefix::Disk(drive),
            Prefix::VerbatimUNC(server, share) => Prefix::UNC(server, share),
            other => other,
        })
    }
    if a == b {
        return true;
    }
    let (mut left, mut right) = (a.components(), b.components());
    matches!((left.next().and_then(prefix), right.next().and_then(prefix)),
        (Some(x),Some(y)) if x == y && left.eq(right))
}

pub fn link_matches(link: &Path, source: &Path) -> bool {
    // Junctions may return verbatim drive or UNC names. Compare link text,
    // never follow a replacement link even if it resolves to the same file.
    link.read_link()
        .is_ok_and(|target| super::same_path(&target, source))
}

pub fn desktop_available() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetShellWindow;
    // SAFETY: this queries the interactive shell without accessing the returned window.
    !unsafe { GetShellWindow() }.is_null()
}

pub(super) fn open_desktop(target: &std::ffi::OsStr) -> anyhow::Result<()> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    anyhow::ensure!(desktop_available(), "当前会话没有可用桌面");
    let mut wide: Vec<_> = target.encode_wide().collect();
    anyhow::ensure!(!wide.contains(&0), "无效的桌面路径");
    wide.push(0);
    // SAFETY: the only input buffer is NUL-terminated and valid for this call.
    let status = unsafe {
        ShellExecuteW(
            null_mut(),
            w!("open"),
            wide.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        )
    } as isize;
    anyhow::ensure!(status > 32, "无法打开目录或链接 (ShellExecute {status})");
    Ok(())
}

// npm batch shims go through cmd.exe, which cannot forward multiline prompts.
// Recognize its simple Node launch form only. Leave custom wrappers intact.
pub fn host_command(path: &Path) -> anyhow::Result<Command> {
    if let Some(script) = npm_script(path) {
        let local = path.with_file_name("node.exe");
        let node = if local.is_file() {
            local
        } else {
            super::executable("node")?
        };
        let mut cmd = Command::new(node);
        cmd.arg(script);
        return Ok(cmd);
    }
    Ok(Command::new(path))
}

fn npm_script(path: &Path) -> Option<PathBuf> {
    let ext = path.extension()?.to_str()?;
    if !ext.eq_ignore_ascii_case("cmd") && !ext.eq_ignore_ascii_case("bat") {
        return None;
    }
    let script = match path.file_stem()?.to_str()?.to_ascii_lowercase().as_str() {
        "codex" => r"node_modules\@openai\codex\bin\codex.js",
        "claude" => r"node_modules\@anthropic-ai\claude-code\cli.js",
        _ => return None,
    };
    let target = path.parent()?.join(script);
    if !target.is_file() || fs::metadata(path).ok()?.len() > 16384 {
        return None;
    }
    let shim = fs::read_to_string(path)
        .ok()?
        .to_ascii_lowercase()
        .replace('/', "\\");
    let invocation = format!(r#""%_prog%" "%dp0%\{script}" %*"#);
    let last = shim
        .lines()
        .last()?
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    last.ends_with(&invocation).then_some(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compare_extended_drive_and_network_paths() {
        assert!(same_path(
            Path::new(r"\\?\C:\代码\test"),
            Path::new("C:/代码/test")
        ));
        assert!(same_path(
            Path::new(r"\\?\UNC\server\share\工作"),
            Path::new(r"\\server\share\工作")
        ));
        assert!(!same_path(Path::new(r"C:\work"), Path::new(r"D:\work")));
        assert!(!same_path(
            Path::new(r"\\?\C:\work"),
            Path::new(r"C:\other")
        ));
    }

    #[test]
    fn npm_wrapper_preserves_multiline_arguments() -> anyhow::Result<()> {
        let root = tempfile::Builder::new()
            .prefix("工作 目录 ")
            .tempdir_in(env::current_dir()?)?;
        let shim = root.path().join("codex.cmd");
        let script = root.path().join(r"node_modules\@openai\codex\bin\codex.js");
        fs::create_dir_all(script.parent().unwrap())?;
        fs::write(&script, "")?;
        fs::write(root.path().join("node.exe"), "")?;
        fs::write(
            &shim,
            r#"endLocal & "%_prog%"  "%dp0%\node_modules\@openai\codex\bin\codex.js" %*"#,
        )?;
        let mut cmd = host_command(&shim)?;
        cmd.arg("任务\n验收 & %PATH%");
        assert_eq!(cmd.get_program(), root.path().join("node.exe"));
        assert_eq!(cmd.get_args().next().unwrap(), script);
        assert_eq!(cmd.get_args().nth(1).unwrap(), "任务\n验收 & %PATH%");
        fs::write(&shim, "@echo custom")?;
        assert_eq!(host_command(&shim)?.get_program(), shim);
        Ok(())
    }
}
