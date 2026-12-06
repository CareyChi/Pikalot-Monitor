use std::{fs, io, path::Path};

#[cfg(any(target_os = "linux", test))]
const LINUX_LAUNCHER: &[u8] = b"#!/bin/bash\n# Pikalot manager launcher\nif [[ -x /opt/pikalot/master/pikalot-master ]]; then exec /opt/pikalot/master/pikalot-master manage \"$@\"; fi\nif [[ -x /opt/pikalot/agent/pikalot-agent ]]; then exec /opt/pikalot/agent/pikalot-agent manage \"$@\"; fi\nprintf \"Pikalot \xe6\x9c\xaa\xe5\xae\x89\xe8\xa3\x85\xe3\x80\x82\\n\" >&2\nexit 1\n";
#[cfg(any(target_os = "linux", test))]
const MARKER: &[u8] = b"# Pikalot manager launcher";
#[cfg(any(windows, test))]
const WINDOWS_LAUNCHER: &[u8] = b"@echo off\r\n\"%ProgramFiles%\\Pikalot Agent\\pikalot-agent.exe\" manage %*\r\nexit /b %errorlevel%\r\n";

#[cfg(any(target_os = "linux", test))]
fn has_marker(contents: &[u8]) -> bool {
    contents
        .split(|byte| *byte == b'\n')
        .any(|line| line == MARKER)
}

#[cfg(target_os = "linux")]
#[derive(Debug, PartialEq, Eq)]
enum EntryState {
    Ready,
    Occupied,
}

#[cfg(target_os = "linux")]
fn ensure_linux_entry(path: &Path) -> io::Result<EntryState> {
    use std::io::Write;
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};

    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            let contents = match fs::read(path) {
                Err(error) if metadata.is_symlink() && error.kind() == io::ErrorKind::NotFound => {
                    return Ok(EntryState::Occupied);
                }
                result => result?,
            };
            if contents == LINUX_LAUNCHER {
                return Ok(EntryState::Ready);
            }
            if !has_marker(&contents) {
                return Ok(EntryState::Occupied);
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "入口缺少上级目录"))?;
    if !parent.try_exists()? {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o755)
            .create(parent)?;
        fs::set_permissions(parent, fs::Permissions::from_mode(0o755))?;
    }
    let mut candidate = tempfile::Builder::new()
        .prefix(".pika.")
        .tempfile_in(parent)?;
    candidate.write_all(LINUX_LAUNCHER)?;
    candidate
        .as_file()
        .set_permissions(fs::Permissions::from_mode(0o755))?;
    candidate.persist(path).map_err(|error| error.error)?;
    Ok(EntryState::Ready)
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn remove_linux_entry(path: &Path, master: &Path) -> io::Result<()> {
    if master.try_exists()? {
        return Ok(());
    }
    match fs::read(path) {
        Ok(contents) if has_marker(&contents) => fs::remove_file(path),
        Ok(_) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

#[cfg(any(windows, test))]
fn write_windows_entry(dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    fs::write(dir.join("pika.cmd"), WINDOWS_LAUNCHER)
}

#[cfg(windows)]
fn windows_manager_dir() -> io::Result<std::path::PathBuf> {
    std::env::var_os("ProgramFiles")
        .map(|path| std::path::PathBuf::from(path).join("Pikalot Manager"))
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "缺少 ProgramFiles"))
}

#[cfg(windows)]
fn update_machine_path(dir: &Path, install: bool) -> io::Result<()> {
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

    let script = if install {
        "$entries = @([Environment]::GetEnvironmentVariable('Path', 'Machine') -split ';' | Where-Object { $_ }); if ($entries -notcontains $env:PIKALOT_MANAGER_DIR) { [Environment]::SetEnvironmentVariable('Path', (($entries + $env:PIKALOT_MANAGER_DIR) -join ';'), 'Machine') }"
    } else {
        "$entries = @([Environment]::GetEnvironmentVariable('Path', 'Machine') -split ';' | Where-Object { $_ -and $_ -ne $env:PIKALOT_MANAGER_DIR }); [Environment]::SetEnvironmentVariable('Path', ($entries -join ';'), 'Machine')"
    };
    let output = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .env("PIKALOT_MANAGER_DIR", dir)
        .creation_flags(CREATE_NO_WINDOW)
        .output()?;
    if !output.status.success() {
        return Err(io::Error::other(
            String::from_utf8_lossy(&output.stderr).into_owned(),
        ));
    }
    Ok(())
}

#[cfg(any(windows, test))]
fn remove_windows_entry(dir: &Path) -> io::Result<()> {
    match fs::remove_file(dir.join("pika.cmd")) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    match fs::remove_dir(dir) {
        Ok(()) => {}
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::DirectoryNotEmpty
            ) => {}
        Err(error) => return Err(error),
    }
    Ok(())
}

#[cfg(windows)]
pub(crate) fn remove_windows_system_entry() -> io::Result<()> {
    let dir = windows_manager_dir()?;
    remove_windows_entry(&dir)?;
    update_machine_path(&dir, false)
}

pub fn ensure_system_entry() {
    #[cfg(target_os = "linux")]
    match ensure_linux_entry(Path::new("/usr/local/bin/pika")) {
        Ok(EntryState::Ready) => {}
        Ok(EntryState::Occupied) => tracing::warn!("pika 管理入口已被其他程序占用"),
        Err(error) => tracing::error!(%error, "创建 pika 管理入口失败"),
    }
    #[cfg(windows)]
    if let Err(error) = windows_manager_dir().and_then(|dir| {
        write_windows_entry(&dir)?;
        update_machine_path(&dir, true)
    }) {
        tracing::error!(%error, "创建 pika 管理入口失败");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linux_launcher_matches_script_output() {
        let expected = concat!(
            "#!/bin/bash\n# Pikalot manager launcher\n",
            "if [[ -x /opt/pikalot/master/pikalot-master ]]; then exec /opt/pikalot/master/pikalot-master manage \"$@\"; fi\n",
            "if [[ -x /opt/pikalot/agent/pikalot-agent ]]; then exec /opt/pikalot/agent/pikalot-agent manage \"$@\"; fi\n",
            "printf \"Pikalot 未安装。\\n\" >&2\nexit 1\n",
        );
        assert_eq!(LINUX_LAUNCHER, expected.as_bytes());
    }

    #[test]
    fn windows_launcher_matches_script_output() {
        let dir = tempfile::tempdir().unwrap();
        write_windows_entry(dir.path()).unwrap();
        assert_eq!(fs::read(dir.path().join("pika.cmd")).unwrap(), b"@echo off\r\n\"%ProgramFiles%\\Pikalot Agent\\pikalot-agent.exe\" manage %*\r\nexit /b %errorlevel%\r\n");
        assert!(write_windows_entry(&dir.path().join("pika.cmd")).is_err());
    }

    #[test]
    fn windows_uninstall_removes_entry_and_only_empty_directory() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("Pikalot Manager");
        write_windows_entry(&dir).unwrap();
        fs::write(dir.join("other"), b"other").unwrap();
        remove_windows_entry(&dir).unwrap();
        assert!(!dir.join("pika.cmd").exists());
        assert!(dir.join("other").exists());
        fs::remove_file(dir.join("other")).unwrap();
        remove_windows_entry(&dir).unwrap();
        assert!(!dir.exists());
        remove_windows_entry(&dir).unwrap();
        fs::write(&dir, b"not a directory").unwrap();
        assert!(remove_windows_entry(&dir).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn linux_dangling_symlink_is_occupied() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pika");
        let target = dir.path().join("missing");
        symlink(&target, &path).unwrap();

        assert_eq!(ensure_linux_entry(&path).unwrap(), EntryState::Occupied);
        assert_eq!(fs::read_link(&path).unwrap(), target);
        assert!(!target.exists());
    }

    #[cfg(unix)]
    #[test]
    fn linux_create_preserve_and_replace() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let parent = dir.path().join("bin");
        let path = parent.join("pika");
        assert_eq!(ensure_linux_entry(&path).unwrap(), EntryState::Ready);
        assert_eq!(fs::read(&path).unwrap(), LINUX_LAUNCHER);
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o755
        );
        assert_eq!(
            fs::metadata(&parent).unwrap().permissions().mode() & 0o777,
            0o755
        );
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(ensure_linux_entry(&path).unwrap(), EntryState::Ready);
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o700
        );
        fs::write(&path, b"third party\n").unwrap();
        assert_eq!(ensure_linux_entry(&path).unwrap(), EntryState::Occupied);
        assert_eq!(fs::read(&path).unwrap(), b"third party\n");
        fs::write(&path, b"# Pikalot manager launcher\nold\n").unwrap();
        assert_eq!(ensure_linux_entry(&path).unwrap(), EntryState::Ready);
        assert_eq!(fs::read(&path).unwrap(), LINUX_LAUNCHER);
        assert!(ensure_linux_entry(&path.join("pika")).is_err());
    }

    #[test]
    fn uninstall_preserves_master_and_third_party_entries() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pika");
        let master = dir.path().join("master");
        fs::write(&path, LINUX_LAUNCHER).unwrap();
        fs::write(&master, b"master").unwrap();
        remove_linux_entry(&path, &master).unwrap();
        assert!(path.exists());
        fs::remove_file(&master).unwrap();
        remove_linux_entry(&path, &master).unwrap();
        assert!(!path.exists());
        remove_linux_entry(&path, &master).unwrap();
        fs::write(&path, b"third party\n").unwrap();
        remove_linux_entry(&path, &master).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"third party\n");
        assert!(remove_linux_entry(dir.path(), &master).is_err());
    }
}
