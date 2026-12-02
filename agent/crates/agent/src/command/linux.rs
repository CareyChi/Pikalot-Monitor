use std::{
    fs::File,
    io,
    os::{
        fd::{AsRawFd, OwnedFd},
        unix::process::CommandExt,
    },
    path::Path,
    process::{Child, Command, ExitStatus, Stdio},
};

pub(super) fn start(command: &str) -> io::Result<(Process, File, File)> {
    start_with_shell(Path::new("sh"), command)
}

pub(super) fn start_with_shell(shell: &Path, command: &str) -> io::Result<(Process, File, File)> {
    let mut child = Command::new(shell)
        .arg("-c")
        .arg(command)
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let stdout = File::from(OwnedFd::from(
        child.stdout.take().expect("标准输出已重定向"),
    ));
    let stderr = File::from(OwnedFd::from(
        child.stderr.take().expect("标准错误已重定向"),
    ));
    let process = Process { child };
    if let Err(error) = nonblocking(&stdout).and_then(|()| nonblocking(&stderr)) {
        let _ = process.finish();
        return Err(error);
    }
    Ok((process, stdout, stderr))
}

fn nonblocking(file: &File) -> io::Result<()> {
    let flags = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETFL) };
    if flags < 0
        || unsafe { libc::fcntl(file.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub(super) struct Process {
    child: Child,
}

impl Process {
    pub(super) fn exited(&self) -> io::Result<bool> {
        let mut info = std::mem::MaybeUninit::<libc::siginfo_t>::zeroed();
        if unsafe {
            libc::waitid(
                libc::P_PID,
                self.child.id(),
                info.as_mut_ptr(),
                libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
            )
        } < 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(unsafe { info.assume_init().si_pid() } != 0)
    }

    pub(super) fn finish(mut self) -> io::Result<ExitStatus> {
        let killed = if unsafe { libc::kill(-(self.child.id() as libc::pid_t), libc::SIGKILL) } < 0
        {
            let error = io::Error::last_os_error();
            if error.raw_os_error() == Some(libc::ESRCH) {
                Ok(())
            } else {
                Err(error)
            }
        } else {
            Ok(())
        };
        let status = self.child.wait();
        killed.and(status)
    }
}
