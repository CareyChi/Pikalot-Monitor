use std::{
    env, fs,
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::{ffi::OsStrExt, fs::OpenOptionsExt, process::CommandExt},
    },
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};

use super::Size;

pub(super) const MAX_DIMENSION: u32 = u16::MAX as u32;

pub(crate) fn supports_terminal() -> bool {
    true
}

static EXIT_REQUESTED: AtomicBool = AtomicBool::new(false);

extern "C" fn request_exit(_: libc::c_int) {
    EXIT_REQUESTED.store(true, Ordering::Relaxed);
}

pub(crate) struct ShutdownSignals {
    previous: Vec<(libc::c_int, libc::sigaction)>,
}

impl ShutdownSignals {
    pub(crate) fn install() -> io::Result<Self> {
        EXIT_REQUESTED.store(false, Ordering::Relaxed);
        let mut signals = Self {
            previous: Vec::with_capacity(2),
        };
        let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
        action.sa_sigaction = request_exit as *const () as libc::sighandler_t;
        unsafe { libc::sigemptyset(&mut action.sa_mask) };
        for signal in [libc::SIGTERM, libc::SIGINT] {
            let mut previous = std::mem::MaybeUninit::uninit();
            if unsafe { libc::sigaction(signal, &action, previous.as_mut_ptr()) } < 0 {
                return Err(io::Error::last_os_error());
            }
            signals
                .previous
                .push((signal, unsafe { previous.assume_init() }));
        }
        Ok(signals)
    }

    pub(crate) async fn wait(&self) {
        while !EXIT_REQUESTED.load(Ordering::Relaxed) {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}

impl Drop for ShutdownSignals {
    fn drop(&mut self) {
        for (signal, previous) in &self.previous {
            unsafe { libc::sigaction(*signal, previous, std::ptr::null_mut()) };
        }
    }
}

fn find_shell() -> io::Result<PathBuf> {
    let path = env::var_os("PATH").unwrap_or_else(|| "/bin:/usr/bin".into());
    for name in ["zsh", "fish", "bash", "sh"] {
        for directory in env::split_paths(&path) {
            let candidate = directory.join(name);
            if candidate.is_file() {
                return std::path::absolute(candidate);
            }
        }
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        "找不到可用的 shell",
    ))
}

pub(super) fn start(size: Size) -> io::Result<(Process, Pipe, Pipe, Resizer)> {
    let shell = find_shell()?;
    let master = unsafe {
        let fd =
            libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC | libc::O_NONBLOCK);
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        File::from_raw_fd(fd)
    };
    let fd = master.as_raw_fd();
    let mut name = [0; 128];
    unsafe {
        if libc::grantpt(fd) < 0 || libc::unlockpt(fd) < 0 {
            return Err(io::Error::last_os_error());
        }
        let status = libc::ptsname_r(fd, name.as_mut_ptr(), name.len());
        if status != 0 {
            return Err(io::Error::from_raw_os_error(status));
        }
    }
    let name = unsafe { std::ffi::CStr::from_ptr(name.as_ptr()) };
    let slave = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOCTTY)
        .open(std::ffi::OsStr::from_bytes(name.to_bytes()))?;
    let resizer = Resizer(master.try_clone()?);
    resizer.resize(size)?;
    let stop = unsafe {
        let fd = libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK);
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        Arc::new(File::from_raw_fd(fd))
    };
    let input = Pipe {
        file: master.try_clone()?,
        stop: Arc::clone(&stop),
    };
    let output = Pipe {
        file: master,
        stop: Arc::clone(&stop),
    };
    let mut limits = std::mem::MaybeUninit::uninit();
    if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, limits.as_mut_ptr()) } < 0 {
        return Err(io::Error::last_os_error());
    }
    let limit = unsafe { limits.assume_init() }.rlim_max.min(i32::MAX as _) as i32;
    let mut command = Command::new(shell);
    command
        .env("TERM", "xterm")
        .stdin(Stdio::from(slave.try_clone()?))
        .stdout(Stdio::from(slave.try_clone()?))
        .stderr(Stdio::from(slave));
    unsafe {
        command.pre_exec(move || {
            // 这里已 fork，直到 exec 只调用异步信号安全的系统操作。
            if libc::setsid() < 0 || libc::ioctl(0, libc::TIOCSCTTY, 0) < 0 {
                return Err(io::Error::last_os_error());
            }
            // 标记而不关闭，保留 Command 用于回传 exec 失败的描述符。
            if libc::syscall(
                libc::SYS_close_range,
                3u32,
                u32::MAX,
                libc::CLOSE_RANGE_CLOEXEC,
            ) < 0
            {
                let error = io::Error::last_os_error();
                if !matches!(error.raw_os_error(), Some(libc::ENOSYS | libc::EINVAL)) {
                    return Err(error);
                }
                for fd in 3..limit {
                    if libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) < 0 {
                        let error = io::Error::last_os_error();
                        if error.raw_os_error() != Some(libc::EBADF) {
                            return Err(error);
                        }
                    }
                }
            }
            Ok(())
        });
    }
    let child = command.spawn()?;
    Ok((Process { child, stop }, input, output, resizer))
}

pub(super) struct Resizer(File);

impl Resizer {
    pub(super) fn resize(&self, size: Size) -> io::Result<()> {
        let window = libc::winsize {
            ws_row: size.rows.get(),
            ws_col: size.cols.get(),
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        if unsafe { libc::ioctl(self.0.as_raw_fd(), libc::TIOCSWINSZ, &window) } < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

pub(super) struct Pipe {
    file: File,
    stop: Arc<File>,
}

impl Pipe {
    fn poll(&self, events: libc::c_short) -> io::Result<()> {
        let mut fds = [
            libc::pollfd {
                fd: self.stop.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: self.file.as_raw_fd(),
                events,
                revents: 0,
            },
        ];
        loop {
            if unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, -1) } >= 0 {
                return if fds[0].revents != 0 {
                    Err(io::ErrorKind::BrokenPipe.into())
                } else {
                    Ok(())
                };
            }
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                return Err(error);
            }
        }
    }
}

impl Read for Pipe {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        loop {
            self.poll(libc::POLLIN)?;
            match self.file.read(buffer) {
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => continue,
                result => return result,
            }
        }
    }
}

impl Write for Pipe {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        loop {
            self.poll(libc::POLLOUT)?;
            match self.file.write(buffer) {
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => continue,
                result => return result,
            }
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

pub(super) struct Process {
    child: Child,
    stop: Arc<File>,
}

impl Process {
    pub(super) fn exited(&self) -> io::Result<bool> {
        let mut info = std::mem::MaybeUninit::<libc::siginfo_t>::zeroed();
        // 回收前保留 shell PID，以免杀进程组时 PID 已被系统复用。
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

    pub(super) fn stop(mut self) -> io::Result<()> {
        // 唤醒两个阻塞的 I/O 线程，终端作业持有从端时也能关闭主端。
        let signal = (&*self.stop).write_all(&1u64.to_ne_bytes());
        let sid = self.child.id() as libc::pid_t;
        let group = kill_group(sid);
        // 交互式 shell 的前后台作业可能各自创建进程组，仍归属同一终端会话。
        let jobs = kill_session_jobs(sid);
        let reaped = self.child.wait();
        signal.and(group).and(jobs).and(reaped.map(|_| ()))
    }
}

fn kill_group(group: libc::pid_t) -> io::Result<()> {
    if unsafe { libc::kill(-group, libc::SIGKILL) } < 0 {
        let error = io::Error::last_os_error();
        if error.raw_os_error() != Some(libc::ESRCH) {
            return Err(error);
        }
    }
    Ok(())
}

fn kill_session_jobs(sid: libc::pid_t) -> io::Result<()> {
    for entry in fs::read_dir("/proc")? {
        let entry = entry?;
        let Ok(pid) = entry.file_name().to_string_lossy().parse::<libc::pid_t>() else {
            continue;
        };
        if unsafe { libc::getsid(pid) } == sid {
            let group = unsafe { libc::getpgid(pid) };
            if group > 0 && group != sid && unsafe { libc::getsid(pid) } == sid {
                kill_group(group)?;
            }
        }
    }
    Ok(())
}

pub(super) fn output_closed(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::BrokenPipe || error.raw_os_error() == Some(libc::EIO)
}
