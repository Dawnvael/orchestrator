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

pub fn link_matches(link: &Path, source: &Path) -> bool {
    // Junctions may return verbatim drive or UNC names. Compare link text,
    // never follow a replacement link even if it resolves to the same file.
    fn normalized(path: &Path) -> PathBuf {
        let Some(text) = path.to_str() else {
            return path.to_owned();
        };
        if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{rest}"));
        }
        PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(text))
    }
    link.read_link()
        .is_ok_and(|target| normalized(&target) == normalized(source))
}
